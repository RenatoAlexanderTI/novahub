//! `ProcessController` transaccional (ADR-0004).
//!
//! Reglas:
//! 1. La suspensión de un árbol es **todo o nada**.
//! 2. Tras suspender se verifica, hilo por hilo, que todo quedó suspendido y que no apareció un
//!    proceso nuevo en el árbol. Si no se puede garantizar → rollback y error.
//! 3. Rollback = reanudar en orden inverso **solo** lo que NOVA suspendió (una vez cada proceso) y
//!    comprobar que cada hilo volvió a su contador inicial; si no se puede confirmar, se informa
//!    «recuperación incompleta» (nunca se da por bueno).
//! 4. Excepción controlada ([`crate::kernel_wait`]): solo tras fallar la verificación normal, con
//!    foto previa de los hilos, varias muestras durante ≥ 300 ms y todas las condiciones.
//! 5. Nunca se usa `SuspendThread` sobre juegos: la plataforma Windows usa `NtSuspendProcess`.
//! 6. Toda operación (suspender, reanudar, recortar) comprueba la identidad (PID + creación) sobre
//!    el mismo handle con el que actúa: un PID reutilizado nunca se toca.
//! 7. El recorte del working set es una **petición** a Windows; lo que cuenta es lo medido después.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::kernel_wait::{self, KernelWaitCheck, PendingThread, PreThread, Sample, SampledThread};
use crate::platform::{OpError, ProcId, ProcessPlatform, ThreadCounts};

/// Resultado medido de una suspensión correcta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspendReceipt {
    /// Procesos en el orden en que se suspendieron (hojas → raíz).
    pub suspended: Vec<ProcId>,
    /// Hilos que ya estaban suspendidos antes (línea base para verificar la reanudación).
    pub baseline_suspended: HashMap<u32, u32>,
    /// RAM residente del árbol antes del recorte (medida).
    pub working_set_before: u64,
    /// RAM residente después del recorte; `None` si no se pudo recortar o medir.
    pub working_set_after: Option<u64>,
    /// Memoria comprometida privada del árbol (no cambia al suspender).
    pub committed: u64,
    /// Working set privado antes/después del recorte; `None` si no se pudo medir en todos.
    #[serde(default)]
    pub private_ws_before: Option<u64>,
    #[serde(default)]
    pub private_ws_after: Option<u64>,
    /// Procesos en los que Windows rechazó la petición de recorte.
    #[serde(default)]
    pub trim_failed: Vec<u32>,
    /// Tiempo de CPU acumulado por el árbol al quedar suspendido (ms); `None` si no se pudo medir.
    #[serde(default)]
    pub cpu_time_ms: Option<u64>,
    /// Hilos aceptados por la excepción controlada (suspensión pendiente en el núcleo). Vacío en
    /// una suspensión normal.
    #[serde(default)]
    pub pending_kernel: Vec<PendingThread>,
    /// Evaluación completa de la excepción, con todas sus muestras (solo si se usó).
    #[serde(default)]
    pub kernel_wait: Option<KernelWaitCheck>,
    /// Tiempos medidos: foto previa de hilos, verificación normal y excepción (ms).
    #[serde(default)]
    pub timings: SuspendTimings,
}

/// Coste de cada fase de la suspensión (ms).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspendTimings {
    /// Foto previa de los hilos (TID, creación, contador). `None`: la plataforma no la entrega.
    pub pre_snapshot_ms: Option<u64>,
    pub suspend_calls_ms: u64,
    pub verify_ms: u64,
    pub verify_attempts: u32,
    /// Observación adicional de la excepción (solo si se usó).
    pub kernel_wait_ms: Option<u64>,
}

impl SuspendReceipt {
    /// RAM que salió del proceso, solo si se midió antes y después. No es RAM libre: Windows puede
    /// conservarla comprimida.
    pub fn resident_freed(&self) -> Option<u64> {
        self.working_set_after.map(|after| self.working_set_before.saturating_sub(after))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeReport {
    pub resumed: Vec<ProcId>,
    /// Procesos que ya no existían.
    pub gone: Vec<ProcId>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SuspendError {
    #[error("el árbol de procesos está vacío")]
    EmptyTree,
    #[error("el proceso {pid} ya no existe")]
    Gone { pid: u32 },
    #[error("no se pudo suspender el proceso {pid}: {detail}")]
    Failed { pid: u32, detail: String },
    #[error("el proceso {pid} no quedó completamente suspendido ({suspended}/{total} hilos)")]
    Incomplete { pid: u32, suspended: u32, total: u32 },
    #[error("apareció el proceso {pid} en el árbol durante la suspensión")]
    NewProcess { pid: u32 },
    /// Recuperación incompleta: tras cancelar, no se pudo confirmar que todo lo que NOVA suspendió
    /// volviera a su estado inicial. `pids`: procesos sin confirmar.
    #[error("recuperación incompleta: la suspensión se canceló pero no se pudo confirmar la reanudación de {pids:?}")]
    RollbackFailed { pids: Vec<u32> },
}

/// Resultado del rollback de una suspensión cancelada.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackReport {
    /// Procesos reanudados (una sola vez cada uno).
    pub resumed: Vec<u32>,
    /// Procesos que ya no existían (o cuyo PID ya es de otro proceso): no se tocan.
    pub gone: Vec<u32>,
    /// Procesos cuya reanudación falló (tras un reintento), con el error.
    pub failed: Vec<(u32, String)>,
    /// Procesos que siguen con más hilos suspendidos que antes de NOVA.
    pub still_suspended: Vec<u32>,
    /// Hilos cuyo contador sigue por encima del inicial (NOVA no deshizo su incremento).
    pub threads_above_initial: Vec<u32>,
    /// Hilos que no se pudieron comprobar (contador ilegible ahora, legible antes).
    pub threads_unverified: Vec<u32>,
    /// ¿Se confirmó la recuperación completa?
    pub verified: bool,
    pub elapsed_ms: u64,
}

impl RollbackReport {
    /// Procesos sin recuperación confirmada.
    pub fn unrecovered(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.failed.iter().map(|(p, _)| *p).chain(self.still_suspended.iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResumeError {
    #[error("ninguno de los procesos del juego sigue vivo")]
    AllGone,
    #[error("no se pudo reanudar el proceso {pid}: {detail}")]
    Failed { pid: u32, detail: String },
    #[error("el proceso {pid} sigue con hilos suspendidos tras reanudar")]
    StillSuspended { pid: u32 },
}

const VERIFY_ATTEMPTS: u32 = 12;
const VERIFY_INTERVAL_MS: u64 = 50;
/// Muestras de la excepción controlada (repartidas en `kernel_wait::MIN_OBSERVATION_MS`).
const KERNEL_WAIT_SAMPLES: usize = 3;

/// Un hilo en el momento en que la verificación de la suspensión falló (antes del rollback).
#[derive(Debug, Clone, Serialize)]
pub struct ThreadEvidence {
    pub tid: u32,
    pub pid: u32,
    /// `KTHREAD_STATE` y su nombre (5 = Waiting).
    pub state: u32,
    pub state_name: &'static str,
    /// `KWAIT_REASON` y su nombre (5 = Suspended). Solo significa algo con `state == 5`.
    pub wait_reason: u32,
    pub wait_reason_name: &'static str,
    /// Ticks en el estado de espera actual.
    pub wait_time: u32,
    pub user_time: u64,
    pub kernel_time: u64,
    pub create_time: u64,
    /// Creado después de empezar la suspensión (`NtSuspendProcess` no cubre hilos nuevos).
    pub created_after_suspend: bool,
    /// Contador de suspensión, o el error del sistema al consultarlo (nunca se inventa).
    pub suspend_count: Option<u32>,
    pub suspend_count_error: Option<String>,
    /// ¿Cumple el criterio de NOVA (Waiting + Suspended)?
    pub verified: bool,
}

/// Resultado de la verificación de un proceso del árbol.
#[derive(Debug, Clone, Serialize)]
pub struct ProcessVerification {
    pub pid: u32,
    /// Hilos que cumplen el criterio / hilos totales en la última comprobación.
    pub suspended: u32,
    pub total: u32,
    pub baseline_suspended: u32,
    /// Resultado de `NtSuspendProcess` para este proceso: «ok», el error, o «no llamado».
    pub suspend_call: String,
}

/// Evidencia de una suspensión que no se pudo verificar. Se toma antes de deshacerla y no cambia
/// ninguna decisión: solo se registra (`take_failure_report`).
#[derive(Debug, Clone, Serialize)]
pub struct SuspendFailureReport {
    pub error: String,
    /// Tipo de fallo: `FAILED`, `INCOMPLETE`, `NEW_PROCESS` (clasificación de compatibilidad).
    pub kind: &'static str,
    /// Proceso que hizo fallar la operación (si fue uno concreto).
    pub failed_pid: Option<u32>,
    /// Proceso nuevo que apareció en el árbol (fallo `NewProcess`).
    pub new_pid: Option<u32>,
    /// Comprobaciones hechas y tiempo desde la primera llamada a `NtSuspendProcess`.
    pub verify_attempts: u32,
    pub elapsed_ms: u64,
    pub processes: Vec<ProcessVerification>,
    /// Detalle de cada hilo del árbol; `None` si el sistema no lo entregó.
    pub threads: Option<Vec<ThreadEvidence>>,
    /// Excepción controlada: si se evaluó, con todas sus muestras y el motivo del rechazo.
    pub kernel_wait: Option<KernelWaitCheck>,
    /// Resultado del rollback (se añade después de deshacer).
    pub rollback: Option<RollbackReport>,
}

pub struct ProcessController {
    platform: Arc<dyn ProcessPlatform>,
    last_failure: std::sync::Mutex<Option<SuspendFailureReport>>,
}

impl ProcessController {
    pub fn new(platform: Arc<dyn ProcessPlatform>) -> Self {
        Self { platform, last_failure: std::sync::Mutex::new(None) }
    }

    /// Evidencia de la última suspensión fallida (se entrega una vez).
    pub fn take_failure_report(&self) -> Option<SuspendFailureReport> {
        self.last_failure.lock().ok().and_then(|mut f| f.take())
    }

    /// Foto de la evidencia en el momento del fallo (antes del rollback). Solo lectura.
    #[allow(clippy::too_many_arguments)]
    fn record_failure(
        &self,
        error: &SuspendError,
        failed_pid: Option<u32>,
        new_pid: Option<u32>,
        pids: &[u32],
        calls: &HashMap<u32, String>,
        baseline: &HashMap<u32, u32>,
        counts: Option<&HashMap<u32, ThreadCounts>>,
        verify_attempts: u32,
        started: (std::time::Instant, u64),
    ) {
        let p = &self.platform;
        let fresh;
        let counts = match counts {
            Some(c) => c,
            None => {
                fresh = p.threads(pids);
                &fresh
            }
        };
        let processes = pids
            .iter()
            .map(|pid| {
                let c = counts.get(pid).copied().unwrap_or_default();
                ProcessVerification {
                    pid: *pid,
                    suspended: c.suspended,
                    total: c.total,
                    baseline_suspended: baseline.get(pid).copied().unwrap_or(0),
                    suspend_call: calls.get(pid).cloned().unwrap_or_else(|| "no llamado".into()),
                }
            })
            .collect();
        let threads = p.thread_details(pids).map(|ts| {
            ts.into_iter()
                .map(|t| {
                    let sc = p.thread_suspend_count(t.tid);
                    ThreadEvidence {
                        tid: t.tid,
                        pid: t.pid,
                        state: t.state,
                        state_name: crate::diag::state_name(t.state),
                        wait_reason: t.wait_reason,
                        wait_reason_name: crate::diag::wait_reason_name(t.wait_reason),
                        wait_time: t.wait_time,
                        user_time: t.user_time,
                        kernel_time: t.kernel_time,
                        create_time: t.create_time,
                        created_after_suspend: started.1 != 0 && t.create_time >= started.1,
                        suspend_count: sc.as_ref().ok().copied(),
                        suspend_count_error: sc.err(),
                        verified: t.suspended_wait(),
                    }
                })
                .collect()
        });
        let kind = match error {
            SuspendError::Failed { .. } => "FAILED",
            SuspendError::Incomplete { .. } => "INCOMPLETE",
            SuspendError::NewProcess { .. } => "NEW_PROCESS",
            SuspendError::Gone { .. } => "GONE",
            SuspendError::EmptyTree => "EMPTY_TREE",
            SuspendError::RollbackFailed { .. } => "ROLLBACK_FAILED",
        };
        let report = SuspendFailureReport {
            error: error.to_string(),
            kind,
            failed_pid,
            new_pid,
            verify_attempts,
            elapsed_ms: started.0.elapsed().as_millis() as u64,
            processes,
            threads,
            kernel_wait: None,
            rollback: None,
        };
        if let Ok(mut f) = self.last_failure.lock() {
            *f = Some(report);
        }
    }

    /// Completa el informe del último fallo (excepción evaluada, resultado del rollback).
    fn amend_failure(&self, f: impl FnOnce(&mut SuspendFailureReport)) {
        if let Ok(mut g) = self.last_failure.lock() {
            if let Some(r) = g.as_mut() {
                f(r);
            }
        }
    }

    pub fn platform(&self) -> &Arc<dyn ProcessPlatform> {
        &self.platform
    }

    /// Foto de los hilos antes de suspender: TID, proceso, hora de creación y contador de
    /// suspensión. Solo lectura. `None` si la plataforma no da el detalle de hilos.
    fn pre_snapshot(&self, pids: &[u32]) -> Option<HashMap<u32, PreThread>> {
        let p = &self.platform;
        p.thread_details(pids).map(|ts| {
            ts.into_iter()
                .map(|t| {
                    (t.tid, PreThread { tid: t.tid, pid: t.pid, create_time: t.create_time, suspend_count: p.thread_suspend_count(t.tid) })
                })
                .collect()
        })
    }

    /// Una muestra de todos los hilos del árbol; el contador solo se lee en los no verificados.
    fn sample(&self, pids: &[u32], at_ms: u64) -> Option<Sample> {
        let p = &self.platform;
        let ts = p.thread_details(pids)?;
        let threads = ts
            .into_iter()
            .map(|d| {
                let (suspend_count, suspend_count_error) = if d.suspended_wait() {
                    (None, None)
                } else {
                    match p.thread_suspend_count(d.tid) {
                        Ok(c) => (Some(c), None),
                        Err(e) => (None, Some(e)),
                    }
                };
                SampledThread { detail: d, suspend_count, suspend_count_error }
            })
            .collect();
        Some(Sample { at_ms, threads })
    }

    /// Excepción controlada (ver [`crate::kernel_wait`]). Solo se llama cuando la verificación
    /// normal ya falló. Toma [`KERNEL_WAIT_SAMPLES`] muestras repartidas en
    /// [`kernel_wait::MIN_OBSERVATION_MS`] y las evalúa. Tiempo acotado: no se reintenta.
    fn confirm_kernel_wait(&self, pids: &[u32], pre: Option<&HashMap<u32, PreThread>>, t0: std::time::Instant) -> KernelWaitCheck {
        let step = kernel_wait::MIN_OBSERVATION_MS / (KERNEL_WAIT_SAMPLES as u64 - 1);
        let mut samples = Vec::with_capacity(KERNEL_WAIT_SAMPLES);
        let mut missing = false;
        for i in 0..KERNEL_WAIT_SAMPLES {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(step));
            }
            match self.sample(pids, t0.elapsed().as_millis() as u64) {
                Some(s) => samples.push(s),
                None => {
                    missing = true;
                    break;
                }
            }
        }
        let empty = HashMap::new();
        let result = match pre {
            None => Err(kernel_wait::Rejection {
                code: "NO_THREAD_DETAIL".into(),
                tid: None,
                pid: None,
                detail: "la plataforma no entrega el detalle de hilos: no se puede verificar".into(),
                inconclusive: true,
            }),
            Some(_) if missing => Err(kernel_wait::Rejection {
                code: "NO_THREAD_DETAIL".into(),
                tid: None,
                pid: None,
                detail: "el sistema no entregó el detalle de hilos durante la observación".into(),
                inconclusive: true,
            }),
            Some(pre) => kernel_wait::evaluate(pre, pids, &samples),
        };
        KernelWaitCheck { result, samples, pre_threads: pre.unwrap_or(&empty).len() }
    }

    /// Suspende el árbol (ya ordenado hojas → raíz). `trim`: recortar el working set después.
    pub fn suspend_tree(&self, tree: &[ProcId], trim: bool) -> Result<SuspendReceipt, SuspendError> {
        if let Ok(mut f) = self.last_failure.lock() {
            *f = None;
        }
        if tree.is_empty() {
            return Err(SuspendError::EmptyTree);
        }
        let p = &self.platform;
        let pids: Vec<u32> = tree.iter().map(|t| t.pid).collect();
        for id in tree {
            if !p.alive(id) {
                return Err(SuspendError::Gone { pid: id.pid });
            }
        }
        let mut timings = SuspendTimings::default();
        let baseline: HashMap<u32, u32> = p.threads(&pids).into_iter().map(|(k, v)| (k, v.suspended)).collect();
        // Foto previa por hilo (solo lectura): base para la excepción controlada y para comprobar
        // que el rollback devuelve cada contador a su valor inicial.
        let t_pre = std::time::Instant::now();
        let pre = self.pre_snapshot(&pids);
        timings.pre_snapshot_ms = pre.as_ref().map(|_| t_pre.elapsed().as_millis() as u64);
        // Procesos que ya existían: un hijo previo que no forma parte del juego (p. ej. conhost.exe
        // de un programa de consola) no es un proceso nuevo.
        let existing: std::collections::HashSet<ProcId> = p.snapshot().iter().map(|s| s.id()).collect();
        let mut ws_before = 0u64;
        let mut committed = 0u64;
        let mut pws_before: Option<u64> = Some(0);
        for pid in &pids {
            match p.memory(*pid) {
                Some(m) => {
                    ws_before += m.working_set;
                    committed += m.private;
                    pws_before = pws_before.zip(m.private_ws).map(|(a, b)| a + b);
                }
                None => pws_before = None,
            }
        }

        let started = (std::time::Instant::now(), crate::diag::now_filetime());
        let mut calls: HashMap<u32, String> = HashMap::new();
        let mut done: Vec<ProcId> = Vec::new();
        for id in tree {
            match p.suspend(id) {
                Ok(()) => {
                    done.push(*id);
                    calls.insert(id.pid, "ok".into());
                }
                Err(e) => {
                    let err = match e {
                        // Terminó o su PID ya es de otro proceso: no se tocó y se cancela todo.
                        OpError::Gone => SuspendError::Gone { pid: id.pid },
                        OpError::Failed(detail) => SuspendError::Failed { pid: id.pid, detail },
                    };
                    if let SuspendError::Failed { detail, .. } = &err {
                        calls.insert(id.pid, detail.clone());
                        self.record_failure(&err, Some(id.pid), None, &pids, &calls, &baseline, None, 0, started);
                    }
                    return Err(self.cancel(err, &done, &baseline, pre.as_ref()));
                }
            }
        }
        timings.suspend_calls_ms = started.0.elapsed().as_millis() as u64;

        // Verificación 1: todos los hilos suspendidos. Un hilo bloqueado en el kernel tarda unos
        // milisegundos en llegar al estado "suspendido", así que se consulta durante ~0,6 s.
        let t_verify = std::time::Instant::now();
        let mut pending: Option<(u32, u32, u32)> = None;
        let mut last_counts: HashMap<u32, ThreadCounts> = HashMap::new();
        let mut attempts = 0;
        for attempt in 0..VERIFY_ATTEMPTS {
            attempts = attempt + 1;
            let counts = p.threads(&pids);
            pending = pids.iter().find_map(|pid| {
                let c = counts.get(pid).copied().unwrap_or_default();
                (c.total == 0 || c.suspended < c.total).then_some((*pid, c.suspended, c.total))
            });
            last_counts = counts;
            if pending.is_none() {
                break;
            }
            if attempt + 1 < VERIFY_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(VERIFY_INTERVAL_MS));
            }
        }
        timings.verify_ms = t_verify.elapsed().as_millis() as u64;
        timings.verify_attempts = attempts;
        let mut kernel_check: Option<KernelWaitCheck> = None;
        if let Some((pid, suspended, total)) = pending {
            // La verificación normal falló. Un proceso sin hilos (terminó o no se pudo leer) no
            // entra en la excepción.
            let err = SuspendError::Incomplete { pid, suspended, total };
            if total == 0 {
                self.record_failure(&err, Some(pid), None, &pids, &calls, &baseline, Some(&last_counts), attempts, started);
                return Err(self.cancel(err, &done, &baseline, pre.as_ref()));
            }
            // Evidencia del fallo normal (antes de la excepción y del rollback).
            self.record_failure(&err, Some(pid), None, &pids, &calls, &baseline, Some(&last_counts), attempts, started);
            let t_kw = std::time::Instant::now();
            let check = self.confirm_kernel_wait(&pids, pre.as_ref(), started.0);
            timings.kernel_wait_ms = Some(t_kw.elapsed().as_millis() as u64);
            if !check.accepted() {
                self.amend_failure(|r| r.kernel_wait = Some(check));
                return Err(self.cancel(err, &done, &baseline, pre.as_ref()));
            }
            // Aceptada: el informe del fallo normal se descarta (la suspensión es válida).
            let _ = self.take_failure_report();
            kernel_check = Some(check);
        }
        // Verificación 2: ningún proceso nuevo (creado durante la suspensión) colgando del árbol.
        let snap = p.snapshot();
        if let Some(newcomer) = snap.iter().find(|s| pids.contains(&s.ppid) && !pids.contains(&s.pid) && !existing.contains(&s.id())) {
            let err = SuspendError::NewProcess { pid: newcomer.pid };
            self.record_failure(&err, None, Some(newcomer.pid), &pids, &calls, &baseline, None, attempts, started);
            if let Some(c) = kernel_check {
                self.amend_failure(|r| r.kernel_wait = Some(c));
            }
            return Err(self.cancel(err, &done, &baseline, pre.as_ref()));
        }

        // Recorte del working set (solo con todo ya suspendido). Es una petición: el resultado real
        // es lo que se mide después, proceso a proceso.
        let mut trim_failed = Vec::new();
        let (working_set_after, private_ws_after) = if trim && p.can_trim() {
            for id in tree {
                if !p.trim(id) {
                    trim_failed.push(id.pid);
                }
            }
            let mut after = 0u64;
            let mut pws_after: Option<u64> = Some(0);
            let mut measured = true;
            for pid in &pids {
                match p.memory(*pid) {
                    Some(m) => {
                        after += m.working_set;
                        pws_after = pws_after.zip(m.private_ws).map(|(a, b)| a + b);
                    }
                    None => {
                        measured = false;
                        pws_after = None;
                    }
                }
            }
            // Si ningún recorte se aceptó, no hay «después del recorte» que informar.
            let any_trimmed = trim_failed.len() < tree.len();
            (if measured && any_trimmed { Some(after) } else { None }, if any_trimmed { pws_after } else { None })
        } else {
            (None, None)
        };
        let cpu_time_ms: Option<u64> = tree.iter().map(|id| p.cpu_time_ms(id)).sum();

        Ok(SuspendReceipt {
            suspended: done,
            baseline_suspended: baseline,
            working_set_before: ws_before,
            working_set_after,
            committed,
            private_ws_before: pws_before,
            private_ws_after,
            trim_failed,
            cpu_time_ms,
            pending_kernel: kernel_check.as_ref().and_then(|c| c.result.clone().ok()).unwrap_or_default(),
            kernel_wait: kernel_check,
            timings,
        })
    }

    /// Cancela una suspensión: rollback verificado y el resultado en el informe del fallo.
    /// Devuelve el error original, o «recuperación incompleta» si no se pudo confirmar.
    fn cancel(
        &self,
        err: SuspendError,
        done: &[ProcId],
        baseline: &HashMap<u32, u32>,
        pre: Option<&HashMap<u32, PreThread>>,
    ) -> SuspendError {
        let rb = self.rollback(done, baseline, pre);
        let unrecovered = rb.unrecovered();
        let verified = rb.verified;
        if let Ok(mut f) = self.last_failure.lock() {
            match f.as_mut() {
                Some(r) => r.rollback = Some(rb),
                // Fallos sin informe previo (p. ej. el proceso desapareció): se crea uno mínimo
                // solo si la recuperación quedó incompleta, para no perder ese dato.
                None if !verified => {
                    *f = Some(SuspendFailureReport {
                        error: err.to_string(),
                        kind: "GONE",
                        failed_pid: None,
                        new_pid: None,
                        verify_attempts: 0,
                        elapsed_ms: 0,
                        processes: Vec::new(),
                        threads: None,
                        kernel_wait: None,
                        rollback: Some(rb),
                    })
                }
                None => {}
            }
        }
        if verified {
            err
        } else {
            SuspendError::RollbackFailed { pids: if unrecovered.is_empty() { done.iter().map(|d| d.pid).collect() } else { unrecovered } }
        }
    }

    /// Reanuda en orden inverso y verifica.
    pub fn resume(&self, receipt: &SuspendReceipt) -> Result<ResumeReport, ResumeError> {
        let p = &self.platform;
        let mut resumed = Vec::new();
        let mut gone = Vec::new();
        for id in receipt.suspended.iter().rev() {
            match p.resume(id) {
                Ok(()) => resumed.push(*id),
                // Terminó (o su PID ya es de otro proceso): no se toca.
                Err(OpError::Gone) => gone.push(*id),
                Err(OpError::Failed(detail)) => return Err(ResumeError::Failed { pid: id.pid, detail }),
            }
        }
        if resumed.is_empty() {
            return Err(ResumeError::AllGone);
        }
        let pids: Vec<u32> = resumed.iter().map(|r| r.pid).collect();
        let mut stuck = None;
        for attempt in 0..VERIFY_ATTEMPTS {
            let counts = p.threads(&pids);
            stuck = pids.iter().copied().find(|pid| {
                let base = receipt.baseline_suspended.get(pid).copied().unwrap_or(0);
                counts.get(pid).map(|c| c.suspended).unwrap_or(0) > base
            });
            if stuck.is_none() {
                break;
            }
            if attempt + 1 < VERIFY_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        if let Some(pid) = stuck {
            return Err(ResumeError::StillSuspended { pid });
        }
        // Hilos que estaban con la suspensión pendiente en el núcleo: su contador debe haber vuelto
        // al valor inicial (no se ven como «suspendidos», así que lo de arriba no basta).
        for t in &receipt.pending_kernel {
            if !pids.contains(&t.pid) {
                continue;
            }
            if let Ok(now) = p.thread_suspend_count(t.tid) {
                if now > t.suspend_count_before {
                    return Err(ResumeError::StillSuspended { pid: t.pid });
                }
            }
        }
        Ok(ResumeReport { resumed, gone })
    }

    /// Rollback de una suspensión cancelada.
    ///
    /// - Reanuda **solo** los procesos que NOVA suspendió con éxito (`done`), en orden inverso y
    ///   una vez cada uno: `NtResumeProcess` resta exactamente lo que `NtSuspendProcess` sumó, y lo
    ///   que otro programa hubiera suspendido sigue suspendido.
    /// - Cada llamada comprueba la identidad (PID + creación): un PID reutilizado no se toca y un
    ///   proceso que terminó se informa como desaparecido.
    /// - Si una reanudación falla se reintenta una vez (la llamada fallida no cambió contadores).
    /// - Después comprueba que cada proceso volvió a su línea base de hilos suspendidos y, si hay
    ///   foto previa, que cada hilo volvió a su contador inicial. Si no se puede confirmar, el
    ///   informe dice `verified: false` («recuperación incompleta»).
    fn rollback(&self, done: &[ProcId], baseline: &HashMap<u32, u32>, pre: Option<&HashMap<u32, PreThread>>) -> RollbackReport {
        let p = &self.platform;
        let t0 = std::time::Instant::now();
        let mut rep = RollbackReport::default();
        let mut resumed_ids: Vec<ProcId> = Vec::new();
        for id in done.iter().rev() {
            if resumed_ids.contains(id) {
                continue; // idempotente: nunca dos veces el mismo proceso
            }
            let mut r = p.resume(id);
            if matches!(r, Err(OpError::Failed(_))) {
                std::thread::sleep(std::time::Duration::from_millis(VERIFY_INTERVAL_MS));
                r = p.resume(id);
            }
            match r {
                Ok(()) => {
                    rep.resumed.push(id.pid);
                    resumed_ids.push(*id);
                }
                Err(OpError::Gone) => rep.gone.push(id.pid),
                Err(OpError::Failed(e)) => rep.failed.push((id.pid, e)),
            }
        }
        // Comprobación por proceso: hilos suspendidos de vuelta a la línea base.
        let pids: Vec<u32> = resumed_ids.iter().map(|i| i.pid).collect();
        let mut stuck: Vec<u32> = Vec::new();
        for attempt in 0..VERIFY_ATTEMPTS {
            let counts = p.threads(&pids);
            stuck = resumed_ids
                .iter()
                .filter(|id| p.alive(id))
                .map(|id| id.pid)
                .filter(|pid| counts.get(pid).map(|c| c.suspended).unwrap_or(0) > baseline.get(pid).copied().unwrap_or(0))
                .collect();
            if stuck.is_empty() {
                break;
            }
            if attempt + 1 < VERIFY_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_millis(VERIFY_INTERVAL_MS));
            }
        }
        rep.still_suspended = stuck;
        // Comprobación por hilo: contador de vuelta al inicial (cubre los hilos que nunca llegaron a
        // verse «suspendidos», como los de la excepción).
        if let Some(pre) = pre {
            let alive: Vec<u32> = resumed_ids.iter().filter(|id| p.alive(id)).map(|id| id.pid).collect();
            if let Some(now) = p.thread_details(&alive) {
                for t in now {
                    let Some(b) = pre.get(&t.tid) else { continue };
                    if b.pid != t.pid || b.create_time != t.create_time {
                        continue; // otro hilo con el mismo TID: no es de la foto
                    }
                    let Ok(before) = b.suspend_count.clone() else { continue };
                    match p.thread_suspend_count(t.tid) {
                        Ok(c) if c > before => rep.threads_above_initial.push(t.tid),
                        Ok(_) => {}
                        Err(_) => rep.threads_unverified.push(t.tid),
                    }
                }
                for tid in &rep.threads_above_initial {
                    if let Some(b) = pre.get(tid) {
                        if !rep.still_suspended.contains(&b.pid) {
                            rep.still_suspended.push(b.pid);
                        }
                    }
                }
            } else {
                // Había foto previa y ahora no hay detalle: no se puede confirmar por hilo.
                rep.threads_unverified.extend(pre.values().filter(|b| alive.contains(&b.pid)).map(|b| b.tid));
            }
        }
        rep.verified = rep.failed.is_empty() && rep.still_suspended.is_empty() && rep.threads_unverified.is_empty();
        rep.elapsed_ms = t0.elapsed().as_millis() as u64;
        rep
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! Plataforma en memoria SOLO para probar la lógica transaccional (rollback, verificación).
    //! Las pruebas con procesos reales están en `tests/real_processes.rs` y en el laboratorio
    //! de Windows (`nova-qr-lab`).
    use std::collections::HashMap;
    use std::sync::Mutex;

    use crate::platform::*;

    #[derive(Default)]
    pub struct FakePlatform {
        pub procs: Mutex<Vec<ProcInfo>>,
        /// pid → (hilos, suspend count)
        pub state: Mutex<HashMap<u32, (u32, u32)>>,
        pub fail_suspend: Mutex<Option<u32>>,
        /// pid cuyos hilos no se suspenden del todo
        pub partial: Mutex<Option<u32>>,
        /// pid que aparece como hijo nuevo tras suspender
        pub spawn_on_suspend: Mutex<Option<ProcInfo>>,
        /// (pid, nueva creación): tras la siguiente suspensión ese PID pasa a ser otro proceso.
        pub reuse_after_suspend: Mutex<Option<(u32, u64)>>,
        /// Detalle de hilos para el diagnóstico (`None`: la plataforma no lo entrega).
        pub details: Mutex<Option<Vec<crate::diag::ThreadDetail>>>,
        /// Modo dinámico del detalle: con el proceso suspendido, sus hilos pasan a Waiting/Suspended
        /// salvo los de `kernel_wait` (se quedan como en la plantilla); el contador de cada hilo es
        /// el del proceso.
        pub dynamic: Mutex<bool>,
        pub kernel_wait: Mutex<Vec<u32>>,
        /// TID cuyo tiempo de usuario sube en cada lectura (hilo que sigue ejecutando).
        pub busy_tid: Mutex<Option<u32>>,
        /// TID cuyo contador no se puede leer.
        pub unreadable_tid: Mutex<Option<u32>>,
        /// (pid, fallos): la reanudación de ese proceso falla esas veces.
        pub fail_resume: Mutex<Option<(u32, u32)>>,
        /// pid cuya reanudación «funciona» pero no resta el contador.
        pub resume_noop: Mutex<Option<u32>>,
        /// pid que termina en cuanto se suspende el proceso siguiente (desaparece durante la operación).
        pub vanish_on_next_suspend: Mutex<Option<u32>>,
        pub reads: Mutex<u32>,
    }

    impl FakePlatform {
        pub fn with(pids: &[(u32, u32)]) -> Self {
            let f = Self::default();
            for (pid, ppid) in pids {
                f.procs.lock().unwrap().push(ProcInfo { pid: *pid, ppid: *ppid, name: format!("p{pid}"), image: None, start: 1 });
                f.state.lock().unwrap().insert(*pid, (4, 0));
            }
            f
        }
        pub fn suspended(&self, pid: u32) -> u32 {
            self.state.lock().unwrap()[&pid].1
        }
        /// Activa el detalle dinámico: `threads` = (tid, pid) con plantilla Waiting/UserRequest.
        pub fn dynamic_details(&self, threads: &[(u32, u32)], kernel_wait: &[u32]) {
            let v = threads
                .iter()
                .map(|(tid, pid)| crate::diag::ThreadDetail {
                    tid: *tid,
                    pid: *pid,
                    create_time: 1000 + *tid as u64,
                    kernel_time: 0,
                    user_time: 0,
                    wait_time: 7,
                    context_switches: 1,
                    priority: 8,
                    state: 5,
                    wait_reason: if kernel_wait.contains(tid) { 0 } else { 6 },
                })
                .collect();
            *self.details.lock().unwrap() = Some(v);
            *self.dynamic.lock().unwrap() = true;
            *self.kernel_wait.lock().unwrap() = kernel_wait.to_vec();
            let mut st = self.state.lock().unwrap();
            for (_, pid) in threads {
                st.get_mut(pid).unwrap().0 = threads.iter().filter(|(_, p)| p == pid).count() as u32;
            }
        }
    }

    impl ProcessPlatform for FakePlatform {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn snapshot(&self) -> Vec<ProcInfo> {
            self.procs.lock().unwrap().clone()
        }
        fn alive(&self, id: &ProcId) -> bool {
            self.procs.lock().unwrap().iter().any(|p| p.pid == id.pid && p.start == id.start)
        }
        fn check_access(&self, _pid: u32) -> Access {
            Access::Ok
        }
        fn suspend(&self, id: &ProcId) -> Result<(), OpError> {
            if !self.alive(id) {
                return Err(OpError::Gone);
            }
            let pid = id.pid;
            if *self.fail_suspend.lock().unwrap() == Some(pid) {
                return Err(OpError::Failed("acceso denegado".into()));
            }
            let vanish = *self.vanish_on_next_suspend.lock().unwrap();
            if let Some(v) = vanish {
                if v != pid {
                    *self.vanish_on_next_suspend.lock().unwrap() = None;
                    self.procs.lock().unwrap().retain(|p| p.pid != v);
                }
            }
            self.state.lock().unwrap().get_mut(&pid).unwrap().1 += 1;
            if let Some(newp) = self.spawn_on_suspend.lock().unwrap().take() {
                self.procs.lock().unwrap().push(newp);
            }
            if let Some((victim, new_start)) = self.reuse_after_suspend.lock().unwrap().take() {
                // Simula que `victim` termina y su PID lo hereda otro proceso.
                for p in self.procs.lock().unwrap().iter_mut().filter(|p| p.pid == victim) {
                    p.start = new_start;
                }
                self.state.lock().unwrap().insert(victim, (4, 0));
            }
            Ok(())
        }
        fn resume(&self, id: &ProcId) -> Result<(), OpError> {
            if !self.alive(id) {
                return Err(OpError::Gone);
            }
            {
                let mut fr = self.fail_resume.lock().unwrap();
                if let Some((pid, n)) = *fr {
                    if pid == id.pid && n > 0 {
                        *fr = Some((pid, n - 1));
                        return Err(OpError::Failed("acceso denegado".into()));
                    }
                }
            }
            if *self.resume_noop.lock().unwrap() == Some(id.pid) {
                return Ok(());
            }
            let mut s = self.state.lock().unwrap();
            let e = s.get_mut(&id.pid).unwrap();
            e.1 = e.1.saturating_sub(1);
            Ok(())
        }
        fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts> {
            if *self.dynamic.lock().unwrap() {
                let kw = self.kernel_wait.lock().unwrap().clone();
                let det = self.details.lock().unwrap().clone().unwrap_or_default();
                let st = self.state.lock().unwrap();
                let procs = self.procs.lock().unwrap();
                return pids
                    .iter()
                    .filter(|p| procs.iter().any(|x| x.pid == **p))
                    .map(|p| {
                        let mine: Vec<_> = det.iter().filter(|t| t.pid == *p).collect();
                        let total = mine.len() as u32;
                        let susp = if st[p].1 > 0 { mine.iter().filter(|t| !kw.contains(&t.tid)).count() as u32 } else { 0 };
                        (*p, ThreadCounts { total, suspended: susp })
                    })
                    .collect();
            }
            let s = self.state.lock().unwrap();
            let partial = *self.partial.lock().unwrap();
            pids.iter()
                .filter_map(|p| {
                    s.get(p).map(|(t, c)| {
                        let susp = if *c > 0 {
                            if Some(*p) == partial {
                                t - 1
                            } else {
                                *t
                            }
                        } else {
                            0
                        };
                        (*p, ThreadCounts { total: *t, suspended: susp })
                    })
                })
                .collect()
        }
        fn memory(&self, pid: u32) -> Option<MemCounters> {
            let c = self.state.lock().unwrap()[&pid].1;
            Some(MemCounters { working_set: if c > 0 { 10 } else { 100 }, private: 500, private_ws: Some(if c > 0 { 4 } else { 60 }) })
        }
        fn can_trim(&self) -> bool {
            true
        }
        fn trim(&self, id: &ProcId) -> bool {
            self.alive(id)
        }
        fn windows_of(&self, _pids: &[u32]) -> Vec<WindowRef> {
            vec![]
        }
        fn minimize(&self, _w: WindowRef) {}
        fn restore_focus(&self, _w: WindowRef) -> bool {
            false
        }
        fn responsive(&self, _w: WindowRef) -> Option<bool> {
            None
        }
        fn request_close(&self, _pids: &[u32]) {}
        fn foreground_pid(&self) -> Option<u32> {
            None
        }
        fn boot_time(&self) -> i64 {
            0
        }
        fn thread_details(&self, pids: &[u32]) -> Option<Vec<crate::diag::ThreadDetail>> {
            let mut reads = self.reads.lock().unwrap();
            *reads += 1;
            let dynamic = *self.dynamic.lock().unwrap();
            let kw = self.kernel_wait.lock().unwrap().clone();
            let busy = *self.busy_tid.lock().unwrap();
            let st = self.state.lock().unwrap();
            let procs = self.procs.lock().unwrap();
            self.details.lock().unwrap().clone().map(|v| {
                v.into_iter()
                    .filter(|t| pids.contains(&t.pid) && (!dynamic || procs.iter().any(|p| p.pid == t.pid)))
                    .map(|mut t| {
                        if dynamic {
                            let suspended = st.get(&t.pid).map(|x| x.1).unwrap_or(0) > 0;
                            if suspended && !kw.contains(&t.tid) {
                                t.wait_reason = 5;
                            }
                            if busy == Some(t.tid) {
                                t.user_time = *reads as u64;
                            }
                        }
                        t
                    })
                    .collect()
            })
        }
        fn thread_suspend_count(&self, tid: u32) -> Result<u32, String> {
            if *self.unreadable_tid.lock().unwrap() == Some(tid) {
                return Err("OpenThread: error de Windows 5".into());
            }
            if *self.dynamic.lock().unwrap() {
                let pid = self.details.lock().unwrap().as_ref().and_then(|v| v.iter().find(|t| t.tid == tid).map(|t| t.pid));
                return pid.and_then(|p| self.state.lock().unwrap().get(&p).map(|x| x.1)).ok_or_else(|| "hilo inexistente".into());
            }
            if tid == 99 {
                Err("OpenThread: error de Windows 5".into())
            } else {
                Ok(1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::fake::FakePlatform;
    use super::*;
    use crate::platform::ProcInfo;

    fn ids(v: &[u32]) -> Vec<ProcId> {
        v.iter().map(|p| ProcId { pid: *p, start: 1 }).collect()
    }

    #[test]
    fn suspends_measures_and_resumes() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        let c = ProcessController::new(f.clone());
        let r = c.suspend_tree(&ids(&[2, 1]), true).unwrap();
        assert_eq!((f.suspended(1), f.suspended(2)), (1, 1));
        assert_eq!(r.working_set_before, 200);
        assert_eq!(r.resident_freed(), Some(180));
        assert_eq!(r.committed, 1000);
        assert_eq!((r.private_ws_before, r.private_ws_after), (Some(120), Some(8)));
        assert!(r.trim_failed.is_empty());
        let rep = c.resume(&r).unwrap();
        assert_eq!(rep.resumed.len(), 2);
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));
    }

    #[test]
    fn failure_midway_rolls_back_everything() {
        let f = Arc::new(FakePlatform::with(&[(3, 2), (2, 1), (1, 0)]));
        *f.fail_suspend.lock().unwrap() = Some(1);
        let c = ProcessController::new(f.clone());
        let e = c.suspend_tree(&ids(&[3, 2, 1]), true).unwrap_err();
        assert!(matches!(e, SuspendError::Failed { pid: 1, .. }));
        assert_eq!((f.suspended(3), f.suspended(2), f.suspended(1)), (0, 0, 0));
    }

    #[test]
    fn incomplete_threads_roll_back() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        let c = ProcessController::new(f.clone());
        let e = c.suspend_tree(&ids(&[2, 1]), false).unwrap_err();
        assert_eq!(e, SuspendError::Incomplete { pid: 2, suspended: 3, total: 4 });
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));
    }

    fn td(tid: u32, pid: u32, state: u32, wait_reason: u32, create_time: u64) -> crate::diag::ThreadDetail {
        crate::diag::ThreadDetail {
            tid,
            pid,
            create_time,
            kernel_time: 0,
            user_time: 0,
            wait_time: 7,
            context_switches: 0,
            priority: 8,
            state,
            wait_reason,
        }
    }

    #[test]
    fn incomplete_records_thread_evidence_before_rollback() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        *f.details.lock().unwrap() = Some(vec![
            td(10, 2, 5, 5, 0),        // Waiting/Suspended: cumple el criterio
            td(11, 2, 5, 15, 0),       // Waiting/WrQueue: no lo cumple
            td(99, 2, 6, 0, u64::MAX), // Transition, creado después, hilo que no se pudo abrir
            td(20, 1, 5, 5, 0),
        ]);
        let c = ProcessController::new(f.clone());
        let e = c.suspend_tree(&ids(&[2, 1]), false).unwrap_err();
        assert_eq!(e, SuspendError::Incomplete { pid: 2, suspended: 3, total: 4 });
        // El rollback no cambia: todo reanudado.
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));

        let rep = c.take_failure_report().expect("informe del fallo");
        assert_eq!(rep.failed_pid, Some(2));
        assert_eq!(rep.verify_attempts, VERIFY_ATTEMPTS);
        assert!(rep.error.contains("3/4"));
        // Resultado de la verificación de TODOS los procesos, no solo del primero que falló.
        let p2 = rep.processes.iter().find(|p| p.pid == 2).unwrap();
        let p1 = rep.processes.iter().find(|p| p.pid == 1).unwrap();
        assert_eq!((p2.suspended, p2.total, p2.suspend_call.as_str()), (3, 4, "ok"));
        assert_eq!((p1.suspended, p1.total, p1.suspend_call.as_str()), (4, 4, "ok"));
        let th = rep.threads.expect("detalle de hilos");
        let t = |tid: u32| th.iter().find(|x| x.tid == tid).unwrap();
        assert!(t(10).verified && t(10).suspend_count == Some(1));
        assert!(!t(11).verified && t(11).wait_reason_name == "WrQueue" && t(11).state_name == "Waiting");
        assert!(!t(99).verified && t(99).state_name == "Transition" && t(99).created_after_suspend);
        assert_eq!((t(99).suspend_count, t(99).suspend_count_error.as_deref()), (None, Some("OpenThread: error de Windows 5")));
        assert!(!t(10).created_after_suspend);
        // Se entrega una sola vez.
        assert!(c.take_failure_report().is_none());
    }

    #[test]
    fn failed_call_records_which_process_and_the_error() {
        let f = Arc::new(FakePlatform::with(&[(3, 2), (2, 1), (1, 0)]));
        *f.fail_suspend.lock().unwrap() = Some(1);
        let c = ProcessController::new(f.clone());
        assert!(matches!(c.suspend_tree(&ids(&[3, 2, 1]), true).unwrap_err(), SuspendError::Failed { pid: 1, .. }));
        let rep = c.take_failure_report().expect("informe");
        assert_eq!(rep.failed_pid, Some(1));
        assert_eq!(rep.verify_attempts, 0);
        let call = |pid: u32| rep.processes.iter().find(|p| p.pid == pid).unwrap().suspend_call.clone();
        assert_eq!((call(3).as_str(), call(2).as_str(), call(1).as_str()), ("ok", "ok", "acceso denegado"));
        // Sin detalle de la plataforma, se dice (no se inventa).
        assert!(rep.threads.is_none());
        assert_eq!((f.suspended(3), f.suspended(2), f.suspended(1)), (0, 0, 0));
    }

    #[test]
    fn new_process_records_the_newcomer() {
        let f = Arc::new(FakePlatform::with(&[(1, 0)]));
        *f.spawn_on_suspend.lock().unwrap() = Some(ProcInfo { pid: 9, ppid: 1, name: "late".into(), image: None, start: 1 });
        let c = ProcessController::new(f.clone());
        assert_eq!(c.suspend_tree(&ids(&[1]), false).unwrap_err(), SuspendError::NewProcess { pid: 9 });
        let rep = c.take_failure_report().expect("informe");
        assert_eq!((rep.new_pid, rep.failed_pid), (Some(9), None));
    }

    #[test]
    fn success_leaves_no_report_and_clears_an_old_one() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        let c = ProcessController::new(f.clone());
        assert!(c.suspend_tree(&ids(&[2, 1]), false).is_err());
        // Un informe sin recoger no debe atribuirse a la suspensión siguiente.
        *f.partial.lock().unwrap() = None;
        let rc = c.suspend_tree(&ids(&[2, 1]), false).expect("suspensión correcta");
        assert!(c.take_failure_report().is_none());
        c.resume(&rc).unwrap();
    }

    #[test]
    fn new_child_during_suspend_rolls_back() {
        let f = Arc::new(FakePlatform::with(&[(1, 0)]));
        *f.spawn_on_suspend.lock().unwrap() = Some(ProcInfo { pid: 9, ppid: 1, name: "late".into(), image: None, start: 1 });
        let c = ProcessController::new(f.clone());
        assert_eq!(c.suspend_tree(&ids(&[1]), false).unwrap_err(), SuspendError::NewProcess { pid: 9 });
        assert_eq!(f.suspended(1), 0);
    }

    #[test]
    fn preexisting_child_outside_the_tree_is_not_new() {
        // Como conhost.exe de un programa de consola: hijo del juego, pero excluido del árbol.
        let f = Arc::new(FakePlatform::with(&[(1, 0), (7, 1)]));
        let c = ProcessController::new(f.clone());
        let r = c.suspend_tree(&ids(&[1]), false).unwrap();
        assert_eq!(f.suspended(1), 1);
        assert_eq!(f.suspended(7), 0, "el hijo excluido no se toca");
        c.resume(&r).unwrap();
    }

    #[test]
    fn resume_reports_gone_processes() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        let c = ProcessController::new(f.clone());
        let r = c.suspend_tree(&ids(&[2, 1]), false).unwrap();
        f.procs.lock().unwrap().retain(|p| p.pid != 2);
        let rep = c.resume(&r).unwrap();
        assert_eq!(rep.gone, ids(&[2]));
        f.procs.lock().unwrap().clear();
        assert_eq!(c.resume(&r).unwrap_err(), ResumeError::AllGone);
    }

    #[test]
    fn reused_pid_is_never_touched() {
        // Antes de suspender: el PID 2 ya es de otro proceso (otra hora de creación).
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        let c = ProcessController::new(f.clone());
        let stale = vec![ProcId { pid: 2, start: 99 }, ProcId { pid: 1, start: 1 }];
        assert_eq!(c.suspend_tree(&stale, false).unwrap_err(), SuspendError::Gone { pid: 2 });
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));

        // Mientras está suspendido, el proceso 2 termina y otro hereda su PID: al reanudar no se
        // toca el proceso nuevo y se informa como desaparecido.
        let r = c.suspend_tree(&ids(&[2, 1]), false).unwrap();
        for p in f.procs.lock().unwrap().iter_mut().filter(|p| p.pid == 2) {
            p.start = 77;
        }
        f.state.lock().unwrap().insert(2, (4, 0));
        let rep = c.resume(&r).unwrap();
        assert_eq!(rep.gone, ids(&[2]));
        assert_eq!(f.suspended(2), 0, "el proceso que heredó el PID no se reanudó ni se suspendió");
    }

    #[test]
    fn pid_reused_midway_cancels_and_rolls_back() {
        // El proceso 1 (último en suspenderse) es sustituido justo después de suspender el 2.
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.reuse_after_suspend.lock().unwrap() = Some((1, 55));
        let c = ProcessController::new(f.clone());
        assert_eq!(c.suspend_tree(&ids(&[2, 1]), false).unwrap_err(), SuspendError::Gone { pid: 1 });
        assert_eq!(f.suspended(2), 0, "rollback de lo ya suspendido");
        assert_eq!(f.suspended(1), 0, "el proceso nuevo con el PID 1 no se tocó");
    }

    // ---------------------------------------------------------------- excepción controlada

    /// Árbol como el de Spider-Man: 3 (hojas) → 2 (auxiliar con 2 hilos en espera del núcleo) → 1.
    fn spiderman_like() -> Arc<FakePlatform> {
        let f = Arc::new(FakePlatform::with(&[(3, 1), (2, 1), (1, 0)]));
        let mut th: Vec<(u32, u32)> = (10..20).map(|t| (t, 1)).collect();
        th.extend((20..31).map(|t| (t, 2)));
        th.extend((40..45).map(|t| (t, 3)));
        f.dynamic_details(&th, &[23, 24]);
        f
    }

    #[test]
    fn kernel_wait_exception_accepts_only_after_normal_verification_fails() {
        let f = spiderman_like();
        let c = ProcessController::new(f.clone());
        let r = c.suspend_tree(&ids(&[3, 2, 1]), true).expect("aceptada por la excepción");
        let mut tids: Vec<u32> = r.pending_kernel.iter().map(|p| p.tid).collect();
        tids.sort();
        assert_eq!(tids, vec![23, 24]);
        assert!(r.pending_kernel.iter().all(|p| p.pid == 2 && p.suspend_count == 1 && p.suspend_count_before == 0));
        let kw = r.kernel_wait.as_ref().unwrap();
        assert!(kw.samples.len() >= 2 && kw.samples.last().unwrap().at_ms - kw.samples[0].at_ms >= crate::kernel_wait::MIN_OBSERVATION_MS);
        assert_eq!(r.timings.verify_attempts, VERIFY_ATTEMPTS, "la verificación normal se agotó antes");
        assert!(r.timings.kernel_wait_ms.is_some() && r.timings.pre_snapshot_ms.is_some());
        assert!(c.take_failure_report().is_none(), "aceptada: no queda informe de fallo");
        // Reanudar devuelve todos los contadores a 0, también los de los hilos pendientes.
        c.resume(&r).unwrap();
        assert_eq!((f.suspended(1), f.suspended(2), f.suspended(3)), (0, 0, 0));
    }

    #[test]
    fn normal_games_never_enter_the_exception() {
        // Como Geometry Dash (1 proceso) y Sifu (2): todo suspendido a la primera.
        for tree in [vec![(1u32, 0u32)], vec![(2, 1), (1, 0)]] {
            let f = Arc::new(FakePlatform::with(&tree));
            let th: Vec<(u32, u32)> = tree.iter().flat_map(|(p, _)| (0..6).map(move |i| (p * 100 + i, *p))).collect();
            f.dynamic_details(&th, &[]);
            let c = ProcessController::new(f.clone());
            let order: Vec<u32> = tree.iter().map(|(p, _)| *p).collect();
            let r = c.suspend_tree(&ids(&order), true).unwrap();
            assert!(r.kernel_wait.is_none() && r.pending_kernel.is_empty());
            assert_eq!(r.timings.verify_attempts, 1);
            c.resume(&r).unwrap();
        }
    }

    #[test]
    fn exception_rejected_when_a_pending_thread_runs_and_everything_is_rolled_back() {
        let f = spiderman_like();
        *f.busy_tid.lock().unwrap() = Some(24);
        let c = ProcessController::new(f.clone());
        let e = c.suspend_tree(&ids(&[3, 2, 1]), true).unwrap_err();
        assert!(matches!(e, SuspendError::Incomplete { pid: 2, .. }), "{e:?}");
        assert_eq!((f.suspended(1), f.suspended(2), f.suspended(3)), (0, 0, 0));
        let rep = c.take_failure_report().unwrap();
        let rej = rep.kernel_wait.as_ref().unwrap().result.clone().unwrap_err();
        assert_eq!((rej.code.as_str(), rej.tid), ("USER_CPU", Some(24)));
        assert!(rep.kernel_wait.unwrap().samples.len() >= 2, "las muestras quedan registradas");
        let rb = rep.rollback.unwrap();
        assert!(rb.verified && rb.resumed == vec![1, 2, 3]);
    }

    #[test]
    fn exception_is_inconclusive_without_counters_or_thread_detail() {
        let f = spiderman_like();
        *f.unreadable_tid.lock().unwrap() = Some(23);
        let c = ProcessController::new(f.clone());
        assert!(matches!(c.suspend_tree(&ids(&[3, 2, 1]), false).unwrap_err(), SuspendError::Incomplete { .. }));
        let rej = c.take_failure_report().unwrap().kernel_wait.unwrap().result.unwrap_err();
        assert!(rej.inconclusive && rej.code.contains("COUNT_UNREADABLE"), "{rej:?}");
        assert_eq!(f.suspended(2), 0);
        // Sin detalle de hilos (plataforma sin diagnóstico).
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        let c = ProcessController::new(f.clone());
        assert!(c.suspend_tree(&ids(&[2, 1]), false).is_err());
        let rej = c.take_failure_report().unwrap().kernel_wait.unwrap().result.unwrap_err();
        assert!(rej.inconclusive && rej.code == "NO_THREAD_DETAIL");
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));
    }

    #[test]
    fn a_new_process_after_the_exception_still_cancels() {
        let f = spiderman_like();
        *f.spawn_on_suspend.lock().unwrap() = Some(ProcInfo { pid: 9, ppid: 1, name: "late".into(), image: None, start: 1 });
        let c = ProcessController::new(f.clone());
        assert_eq!(c.suspend_tree(&ids(&[3, 2, 1]), false).unwrap_err(), SuspendError::NewProcess { pid: 9 });
        let rep = c.take_failure_report().unwrap();
        assert!(rep.kernel_wait.unwrap().accepted(), "la excepción se aceptó, pero el proceso nuevo cancela");
        assert_eq!((f.suspended(1), f.suspended(2), f.suspended(3)), (0, 0, 0));
    }

    // ---------------------------------------------------------------- rollback

    #[test]
    fn rollback_after_failure_in_first_secondary_or_root_process() {
        for failing in [3u32, 2, 1] {
            let f = Arc::new(FakePlatform::with(&[(3, 2), (2, 1), (1, 0)]));
            *f.fail_suspend.lock().unwrap() = Some(failing);
            let c = ProcessController::new(f.clone());
            let e = c.suspend_tree(&ids(&[3, 2, 1]), true).unwrap_err();
            assert!(matches!(e, SuspendError::Failed { pid, .. } if pid == failing));
            assert_eq!((f.suspended(3), f.suspended(2), f.suspended(1)), (0, 0, 0));
            let rb = c.take_failure_report().unwrap().rollback.unwrap();
            assert!(rb.verified);
            // Solo se reanuda lo que NOVA llegó a suspender, en orden inverso.
            let expect: Vec<u32> =
                [3u32, 2, 1].iter().copied().take_while(|p| *p != failing).collect::<Vec<_>>().into_iter().rev().collect();
            assert_eq!(rb.resumed, expect);
        }
    }

    #[test]
    fn rollback_tolerates_a_process_that_terminates_midway() {
        let f = Arc::new(FakePlatform::with(&[(3, 1), (2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        let c = ProcessController::new(f.clone());
        // El 3 termina en cuanto se suspende el 2.
        *f.vanish_on_next_suspend.lock().unwrap() = Some(3);
        assert!(c.suspend_tree(&ids(&[3, 2, 1]), false).is_err());
        let rb = c.take_failure_report().unwrap().rollback.unwrap();
        assert_eq!(rb.gone, vec![3]);
        assert!(rb.verified, "lo que sigue vivo volvió a su estado: {rb:?}");
        assert_eq!((f.suspended(2), f.suspended(1)), (0, 0));
    }

    #[test]
    fn a_failed_resume_is_retried_once() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        *f.fail_resume.lock().unwrap() = Some((1, 1));
        let c = ProcessController::new(f.clone());
        assert!(matches!(c.suspend_tree(&ids(&[2, 1]), false).unwrap_err(), SuspendError::Incomplete { .. }));
        assert!(c.take_failure_report().unwrap().rollback.unwrap().verified);
        assert_eq!((f.suspended(1), f.suspended(2)), (0, 0));
    }

    #[test]
    fn partial_resume_is_reported_as_incomplete_recovery() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        *f.fail_resume.lock().unwrap() = Some((1, 5));
        let c = ProcessController::new(f.clone());
        let e = c.suspend_tree(&ids(&[2, 1]), false).unwrap_err();
        assert_eq!(e, SuspendError::RollbackFailed { pids: vec![1] });
        assert!(e.to_string().starts_with("recuperación incompleta"));
        let rep = c.take_failure_report().unwrap();
        assert_eq!(rep.kind, "INCOMPLETE", "el motivo original se conserva");
        let rb = rep.rollback.unwrap();
        assert!(!rb.verified && rb.resumed == vec![2] && rb.failed.len() == 1);
        assert_eq!(f.suspended(2), 0, "lo demás sí se reanudó");
    }

    #[test]
    fn a_resume_that_does_not_lower_the_counter_is_not_taken_as_recovered() {
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        *f.partial.lock().unwrap() = Some(2);
        *f.resume_noop.lock().unwrap() = Some(1);
        let c = ProcessController::new(f.clone());
        assert_eq!(c.suspend_tree(&ids(&[2, 1]), false).unwrap_err(), SuspendError::RollbackFailed { pids: vec![1] });
        let rb = c.take_failure_report().unwrap().rollback.unwrap();
        assert_eq!(rb.still_suspended, vec![1]);
    }

    #[test]
    fn kernel_wait_threads_are_checked_per_thread_on_rollback() {
        // Los hilos pendientes no se ven «suspendidos»: solo su contador dice si se deshizo.
        let f = spiderman_like();
        *f.busy_tid.lock().unwrap() = Some(24);
        *f.resume_noop.lock().unwrap() = Some(2);
        let c = ProcessController::new(f.clone());
        assert!(matches!(c.suspend_tree(&ids(&[3, 2, 1]), false).unwrap_err(), SuspendError::RollbackFailed { .. }));
        let rb = c.take_failure_report().unwrap().rollback.unwrap();
        assert!(rb.threads_above_initial.contains(&23) && rb.still_suspended.contains(&2));
    }

    #[test]
    fn rollback_never_resumes_a_suspension_that_was_not_novas() {
        // Otro programa ya tenía el proceso 2 suspendido (contador 1): NOVA suma 1 y resta 1.
        let f = Arc::new(FakePlatform::with(&[(2, 1), (1, 0)]));
        f.state.lock().unwrap().get_mut(&2).unwrap().1 = 1;
        *f.fail_suspend.lock().unwrap() = Some(1);
        let c = ProcessController::new(f.clone());
        assert!(c.suspend_tree(&ids(&[2, 1]), false).is_err());
        assert_eq!(f.suspended(2), 1, "sigue suspendido por su causa original");
        assert!(c.take_failure_report().unwrap().rollback.unwrap().verified);
    }

    #[test]
    fn repeated_failed_cycles_leave_nothing_suspended() {
        let f = spiderman_like();
        *f.busy_tid.lock().unwrap() = Some(23);
        let c = ProcessController::new(f.clone());
        for _ in 0..5 {
            assert!(c.suspend_tree(&ids(&[3, 2, 1]), true).is_err());
            assert!(c.take_failure_report().unwrap().rollback.unwrap().verified);
            assert_eq!((f.suspended(1), f.suspended(2), f.suspended(3)), (0, 0, 0));
        }
    }
}
