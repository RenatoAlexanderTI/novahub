//! Excepción controlada: hilos con la suspensión **pendiente en el núcleo**.
//!
//! `NtSuspendProcess` encola en cada hilo una petición de suspensión y sube su contador. Un hilo
//! bloqueado en una espera del núcleo que no admite esa petición (p. ej. `Executive` con las APC
//! deshabilitadas) no pasa a `Waiting/Suspended` hasta que despierta, y despierta ya suspendido:
//! antes de volver a modo usuario atiende la petición. Es lo que se midió en
//! `crs-handler.exe` (Marvel's Spider-Man: Miles Morales): 2 de 11 hilos, `Waiting/Executive`,
//! contador 0 → 1, sin CPU ni cambios de contexto durante 3 s, en 7 de 7 intentos.
//!
//! Este módulo **solo decide** con muestras ya tomadas (función pura, sin llamadas al sistema).
//! Se usa únicamente después de que la verificación normal haya fallado. Cada hilo que no está en
//! `Waiting/Suspended` debe cumplir **todas** las condiciones en **todas** las muestras:
//!
//! 1. sigue existiendo;
//! 2. pertenece al proceso esperado (mismo PID que en la foto inicial, y del árbol);
//! 3. estaba en la foto inicial, con la misma hora de creación;
//! 4. su contador de suspensión se leyó, es ≥ 1 y es mayor que el inicial;
//! 5. está en una espera del núcleo conocida y verificable (lista cerrada) y no cambia de motivo;
//! 6. su CPU de usuario no aumenta;
//! 7. su CPU de núcleo no aumenta;
//! 8. sus cambios de contexto no aumentan;
//! 9. no aparece ningún hilo nuevo sin suspender, y ningún hilo verificado deja de estarlo;
//! 10. todo lo anterior se mantiene durante al menos [`MIN_OBSERVATION_MS`] (≥ 2 muestras).
//!
//! Además, como límite de alcance: como mucho [`MAX_PENDING_TOTAL`] hilos pendientes en todo el
//! árbol; en el proceso principal del juego (el último del árbol, ordenado hojas → raíz), como
//! mucho 1 de cada [`MAX_PENDING_SHARE`] de sus hilos, y en cada proceso auxiliar como mucho 1 de
//! cada [`MAX_PENDING_SHARE_AUX`]. Un proceso con la mayoría de sus hilos sin suspender no es
//! «casi suspendido»: se rechaza.
//!
//! Por qué los auxiliares tienen más margen: el reportador de fallos `crs-handler.exe` de los
//! juegos de PlayStation para PC tiene siempre 2 hilos en `Waiting/Executive`, y pocos hilos en
//! total. Con Spider-Man: Miles Morales eran 2 de 11 (cabe en 1 de cada 4); con God of War, 2 de 7
//! (`GoW.exe` 96/96 suspendido, medido 2 veces): con 1 de cada 4 se rechazaba un árbol que cumple
//! todas las demás condiciones. El juego en sí conserva el límite estricto.
//!
//! Lo que no se puede leer (contador, detalle de hilos) **no** se da por bueno: el resultado es
//! «verificación inconclusa» y la suspensión se deshace.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diag::ThreadDetail;

/// Observación adicional mínima (ms) entre la primera y la última muestra.
pub const MIN_OBSERVATION_MS: u64 = 300;
/// Muestras mínimas (la primera y la última, como poco).
pub const MIN_SAMPLES: usize = 2;
/// Hilos pendientes como máximo en todo el árbol.
pub const MAX_PENDING_TOTAL: usize = 4;
/// En el proceso principal: pendientes × MAX_PENDING_SHARE ≤ hilos del proceso.
pub const MAX_PENDING_SHARE: usize = 4;
/// En cada proceso auxiliar: pendientes × MAX_PENDING_SHARE_AUX ≤ hilos del proceso.
pub const MAX_PENDING_SHARE_AUX: usize = 2;

/// Motivos de espera aceptados para un hilo pendiente: esperas del núcleo de tipo `Executive`.
/// Lista cerrada y basada en evidencia (es el único motivo observado en los casos reales). Los
/// motivos de espera de modo usuario (`UserRequest`, `DelayExecution`, `WrQueue`…) **no** están:
/// esos hilos sí atienden la petición de suspensión, y si no la atendieron algo no cuadra.
pub const ACCEPTED_WAIT_REASONS: &[u32] = &[0 /* Executive */, 7 /* WrExecutive */];

const STATE_WAITING: u32 = 5;

/// Un hilo en la foto previa a la suspensión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreThread {
    pub tid: u32,
    pub pid: u32,
    pub create_time: u64,
    /// Contador antes de suspender, o el error al leerlo.
    pub suspend_count: Result<u32, String>,
}

/// Un hilo en una muestra posterior a la suspensión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampledThread {
    #[serde(flatten)]
    pub detail: ThreadDetail,
    /// Contador leído en esta muestra (solo se lee para los hilos no verificados).
    pub suspend_count: Option<u32>,
    pub suspend_count_error: Option<String>,
}

/// Una muestra de todos los hilos del árbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    /// Milisegundos desde la primera llamada a `NtSuspendProcess`.
    pub at_ms: u64,
    pub threads: Vec<SampledThread>,
}

/// Un hilo aceptado como «suspensión pendiente en el núcleo».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingThread {
    pub tid: u32,
    pub pid: u32,
    pub wait_reason: u32,
    pub wait_reason_name: String,
    pub suspend_count_before: u32,
    pub suspend_count: u32,
    pub user_time: u64,
    pub kernel_time: u64,
    pub context_switches: u32,
}

/// Por qué se rechaza la excepción. `inconclusive`: faltaba un dato (no se pudo leer), no hay
/// prueba de que el hilo esté activo; aun así no se acepta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub code: String,
    pub tid: Option<u32>,
    pub pid: Option<u32>,
    pub detail: String,
    pub inconclusive: bool,
}

impl Rejection {
    fn new(code: &str, tid: Option<u32>, pid: Option<u32>, detail: impl Into<String>) -> Self {
        Self { code: code.into(), tid, pid, detail: detail.into(), inconclusive: false }
    }
    fn unknown(code: &str, tid: Option<u32>, pid: Option<u32>, detail: impl Into<String>) -> Self {
        Self { inconclusive: true, ..Self::new(code, tid, pid, detail) }
    }
}

/// Resultado de la excepción, con todas las muestras (para el diagnóstico de la sesión).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelWaitCheck {
    /// `Ok(pendientes)`: aceptada (lista vacía si en las muestras ya estaba todo suspendido).
    pub result: Result<Vec<PendingThread>, Rejection>,
    pub samples: Vec<Sample>,
    pub pre_threads: usize,
}

impl KernelWaitCheck {
    pub fn accepted(&self) -> bool {
        self.result.is_ok()
    }
}

fn wait_name(r: u32) -> String {
    crate::diag::wait_reason_name(r).to_string()
}

/// ¿El hilo está en una espera del núcleo aceptada?
fn kernel_wait(d: &ThreadDetail) -> bool {
    d.state == STATE_WAITING && ACCEPTED_WAIT_REASONS.contains(&d.wait_reason)
}

/// Evalúa la excepción. `pre`: foto previa a la suspensión (por TID). `tree`: PID del árbol en
/// el orden de suspensión (hojas → raíz): el último es el proceso principal del juego.
pub fn evaluate(pre: &HashMap<u32, PreThread>, tree: &[u32], samples: &[Sample]) -> Result<Vec<PendingThread>, Rejection> {
    // 10. Observación suficiente.
    if samples.len() < MIN_SAMPLES {
        return Err(Rejection::unknown("TOO_FEW_SAMPLES", None, None, format!("{} muestra(s); se necesitan {MIN_SAMPLES}", samples.len())));
    }
    let span = samples.last().map(|s| s.at_ms).unwrap_or(0).saturating_sub(samples[0].at_ms);
    if span < MIN_OBSERVATION_MS {
        return Err(Rejection::unknown(
            "WINDOW_TOO_SHORT",
            None,
            None,
            format!("observación de {span} ms; se necesitan {MIN_OBSERVATION_MS} ms"),
        ));
    }
    if pre.is_empty() {
        return Err(Rejection::unknown("NO_INITIAL_SNAPSHOT", None, None, "no hay foto de los hilos anterior a la suspensión"));
    }
    for (i, s) in samples.iter().enumerate() {
        if s.threads.is_empty() {
            return Err(Rejection::unknown("EMPTY_SAMPLE", None, None, format!("la muestra {i} no trae hilos")));
        }
        for pid in tree {
            if !s.threads.iter().any(|t| t.detail.pid == *pid) {
                return Err(Rejection::new(
                    "PROCESS_WITHOUT_THREADS",
                    None,
                    Some(*pid),
                    format!("el proceso {pid} no tiene hilos en la muestra {i} (terminó o no se pudo leer)"),
                ));
            }
        }
    }

    // Estado de cada hilo en la muestra anterior (para comparar).
    let mut prev: HashMap<u32, &SampledThread> = HashMap::new();
    let first_tids: HashSet<u32> = samples[0].threads.iter().map(|t| t.detail.tid).collect();
    for (i, s) in samples.iter().enumerate() {
        let tids: HashSet<u32> = s.threads.iter().map(|t| t.detail.tid).collect();
        // 1. Ningún hilo desaparece entre muestras (un árbol suspendido no termina hilos).
        if let Some(gone) = prev.keys().find(|t| !tids.contains(t)) {
            let pid = prev[gone].detail.pid;
            return Err(Rejection::new(
                "THREAD_GONE",
                Some(*gone),
                Some(pid),
                format!("el hilo {gone} dejó de existir durante la observación (muestra {i})"),
            ));
        }
        for t in &s.threads {
            let d = &t.detail;
            // 2. Del árbol.
            if !tree.contains(&d.pid) {
                return Err(Rejection::new(
                    "WRONG_PROCESS",
                    Some(d.tid),
                    Some(d.pid),
                    format!("el hilo {} es del proceso {}, que no es del árbol", d.tid, d.pid),
                ));
            }
            let before = prev.get(&d.tid).copied();
            if let Some(b) = before {
                if b.detail.pid != d.pid || b.detail.create_time != d.create_time {
                    return Err(Rejection::new(
                        "WRONG_PROCESS",
                        Some(d.tid),
                        Some(d.pid),
                        format!("el TID {} pasó a ser otro hilo durante la observación", d.tid),
                    ));
                }
            }
            if d.suspended_wait() {
                // Un hilo que llega a «suspendido» no puede haber ejecutado código de usuario.
                if let Some(b) = before {
                    if d.user_time > b.detail.user_time {
                        return Err(Rejection::new(
                            "USER_CPU",
                            Some(d.tid),
                            Some(d.pid),
                            format!("el hilo {} consumió CPU de usuario antes de quedar suspendido", d.tid),
                        ));
                    }
                }
                continue;
            }
            // Hilo NO verificado.
            // 9. Uno nuevo (no estaba al principio de la observación o no estaba en la foto inicial).
            if i > 0 && !first_tids.contains(&d.tid) {
                return Err(Rejection::new(
                    "NEW_THREAD",
                    Some(d.tid),
                    Some(d.pid),
                    format!("apareció el hilo {} sin suspender durante la observación", d.tid),
                ));
            }
            // 9. Un hilo verificado no puede dejar de estarlo.
            if before.is_some_and(|b| b.detail.suspended_wait()) {
                return Err(Rejection::new(
                    "VERIFIED_REGRESSED",
                    Some(d.tid),
                    Some(d.pid),
                    format!("el hilo {} estaba suspendido y dejó de estarlo", d.tid),
                ));
            }
            // 3. Presente en la foto inicial, mismo proceso y misma hora de creación.
            let Some(p) = pre.get(&d.tid) else {
                return Err(Rejection::new(
                    "NOT_IN_INITIAL",
                    Some(d.tid),
                    Some(d.pid),
                    format!("el hilo {} no estaba en la enumeración inicial (es nuevo y no está suspendido)", d.tid),
                ));
            };
            if p.pid != d.pid || p.create_time != d.create_time {
                return Err(Rejection::new(
                    "NOT_IN_INITIAL",
                    Some(d.tid),
                    Some(d.pid),
                    format!("el TID {} es de otro hilo distinto del de la enumeración inicial", d.tid),
                ));
            }
            // 5. Espera del núcleo conocida y estable.
            if d.state != STATE_WAITING {
                return Err(Rejection::new(
                    "NOT_WAITING",
                    Some(d.tid),
                    Some(d.pid),
                    format!("el hilo {} está en {} (no en espera)", d.tid, crate::diag::state_name(d.state)),
                ));
            }
            if !kernel_wait(d) {
                return Err(Rejection::new(
                    "WAIT_REASON_NOT_ACCEPTED",
                    Some(d.tid),
                    Some(d.pid),
                    format!(
                        "el hilo {} espera por {} ({}), que no es una espera del núcleo aceptada",
                        d.tid,
                        wait_name(d.wait_reason),
                        d.wait_reason
                    ),
                ));
            }
            if let Some(b) = before {
                if b.detail.state != d.state || b.detail.wait_reason != d.wait_reason {
                    return Err(Rejection::new(
                        "WAIT_REASON_CHANGED",
                        Some(d.tid),
                        Some(d.pid),
                        format!("el hilo {} cambió de {} a {}", d.tid, wait_name(b.detail.wait_reason), wait_name(d.wait_reason)),
                    ));
                }
                // 6, 7, 8. Sin actividad.
                if d.user_time > b.detail.user_time {
                    return Err(Rejection::new(
                        "USER_CPU",
                        Some(d.tid),
                        Some(d.pid),
                        format!("la CPU de usuario del hilo {} aumentó", d.tid),
                    ));
                }
                if d.kernel_time > b.detail.kernel_time {
                    return Err(Rejection::new(
                        "KERNEL_CPU",
                        Some(d.tid),
                        Some(d.pid),
                        format!("la CPU de núcleo del hilo {} aumentó", d.tid),
                    ));
                }
                if d.context_switches > b.detail.context_switches {
                    return Err(Rejection::new(
                        "CONTEXT_SWITCHES",
                        Some(d.tid),
                        Some(d.pid),
                        format!("los cambios de contexto del hilo {} aumentaron", d.tid),
                    ));
                }
            }
            // 4. Contador leído, ≥ 1 y mayor que el inicial.
            let Some(now) = t.suspend_count else {
                return Err(Rejection::unknown(
                    "COUNT_UNREADABLE",
                    Some(d.tid),
                    Some(d.pid),
                    format!(
                        "no se pudo leer el contador de suspensión del hilo {}: {}",
                        d.tid,
                        t.suspend_count_error.as_deref().unwrap_or("sin dato")
                    ),
                ));
            };
            let before_count = match &p.suspend_count {
                Ok(c) => *c,
                Err(e) => {
                    return Err(Rejection::unknown(
                        "INITIAL_COUNT_UNREADABLE",
                        Some(d.tid),
                        Some(d.pid),
                        format!("no se pudo leer el contador inicial del hilo {}: {e}", d.tid),
                    ))
                }
            };
            if now < 1 || now <= before_count {
                return Err(Rejection::new(
                    "COUNT_NOT_INCREASED",
                    Some(d.tid),
                    Some(d.pid),
                    format!(
                        "el contador de suspensión del hilo {} es {now} (antes {before_count}): la petición de suspensión no consta",
                        d.tid
                    ),
                ));
            }
        }
        prev = s.threads.iter().map(|t| (t.detail.tid, t)).collect();
    }

    // Pendientes = no verificados en la última muestra (lo fueron en todas: un hilo verificado
    // nunca vuelve atrás y los no verificados no pueden aparecer a mitad).
    let last = samples.last().expect("hay muestras");
    let pending: Vec<PendingThread> = last
        .threads
        .iter()
        .filter(|t| !t.detail.suspended_wait())
        .map(|t| {
            let d = &t.detail;
            PendingThread {
                tid: d.tid,
                pid: d.pid,
                wait_reason: d.wait_reason,
                wait_reason_name: wait_name(d.wait_reason),
                suspend_count_before: pre.get(&d.tid).and_then(|p| p.suspend_count.clone().ok()).unwrap_or(0),
                suspend_count: t.suspend_count.unwrap_or(0),
                user_time: d.user_time,
                kernel_time: d.kernel_time,
                context_switches: d.context_switches,
            }
        })
        .collect();
    // Límite de alcance.
    if pending.len() > MAX_PENDING_TOTAL {
        return Err(Rejection::new(
            "TOO_MANY_PENDING",
            None,
            None,
            format!("{} hilos sin suspender (máximo {MAX_PENDING_TOTAL})", pending.len()),
        ));
    }
    let main = tree.last().copied();
    for pid in tree {
        let total = last.threads.iter().filter(|t| t.detail.pid == *pid).count();
        let n = pending.iter().filter(|p| p.pid == *pid).count();
        let (share, role) = if Some(*pid) == main { (MAX_PENDING_SHARE, "principal") } else { (MAX_PENDING_SHARE_AUX, "auxiliar") };
        if n * share > total {
            return Err(Rejection::new(
                "TOO_MANY_PENDING",
                None,
                Some(*pid),
                format!("el proceso {role} {pid} tiene {n} de {total} hilos sin suspender (máximo 1 de cada {share})"),
            ));
        }
    }
    Ok(pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hilo con valores por defecto: Waiting/Suspended (verificado).
    fn d(tid: u32, pid: u32) -> ThreadDetail {
        ThreadDetail {
            tid,
            pid,
            create_time: 1000 + tid as u64,
            kernel_time: 0,
            user_time: 0,
            wait_time: 7,
            context_switches: 1,
            priority: 8,
            state: 5,
            wait_reason: 5,
        }
    }
    fn ok(d: ThreadDetail) -> SampledThread {
        SampledThread { detail: d, suspend_count: None, suspend_count_error: None }
    }
    /// Hilo en Waiting/Executive con contador `count`.
    fn kw(tid: u32, pid: u32, count: Option<u32>) -> SampledThread {
        SampledThread {
            detail: ThreadDetail { wait_reason: 0, ..d(tid, pid) },
            suspend_count: count,
            suspend_count_error: count.is_none().then(|| "OpenThread: 5".to_string()),
        }
    }
    fn pre_of(threads: &[(u32, u32)]) -> HashMap<u32, PreThread> {
        threads
            .iter()
            .map(|(tid, pid)| (*tid, PreThread { tid: *tid, pid: *pid, create_time: 1000 + *tid as u64, suspend_count: Ok(0) }))
            .collect()
    }
    /// Árbol: proceso 1 con 8 hilos (10..18) y proceso 2 con 11 hilos (20..31); 20 y 21 pendientes.
    fn base() -> (HashMap<u32, PreThread>, Vec<u32>, Vec<SampledThread>) {
        let mut ids: Vec<(u32, u32)> = (10..18).map(|t| (t, 1)).collect();
        ids.extend((20..31).map(|t| (t, 2)));
        let pre = pre_of(&ids);
        let threads = ids.iter().map(|(t, p)| if *t == 20 || *t == 21 { kw(*t, *p, Some(1)) } else { ok(d(*t, *p)) }).collect();
        (pre, vec![1, 2], threads)
    }
    fn samples(threads: &[SampledThread], times: &[u64]) -> Vec<Sample> {
        times.iter().map(|t| Sample { at_ms: *t, threads: threads.to_vec() }).collect()
    }
    fn code(r: Result<Vec<PendingThread>, Rejection>) -> String {
        r.unwrap_err().code
    }

    #[test]
    fn accepts_the_measured_pattern() {
        let (pre, tree, th) = base();
        let r = evaluate(&pre, &tree, &samples(&th, &[600, 750, 900])).unwrap();
        assert_eq!(r.iter().map(|p| p.tid).collect::<Vec<_>>(), vec![20, 21]);
        assert!(r.iter().all(|p| p.suspend_count == 1 && p.suspend_count_before == 0 && p.wait_reason_name == "Executive"));
    }

    #[test]
    fn everything_suspended_in_the_samples_is_accepted_with_no_pending() {
        let (pre, tree, mut th) = base();
        for t in th.iter_mut() {
            t.detail.wait_reason = 5;
        }
        assert_eq!(evaluate(&pre, &tree, &samples(&th, &[600, 900])).unwrap(), vec![]);
    }

    #[test]
    fn a_single_reading_is_never_enough() {
        let (pre, tree, th) = base();
        let r = evaluate(&pre, &tree, &samples(&th, &[600]));
        let e = r.unwrap_err();
        assert_eq!(e.code, "TOO_FEW_SAMPLES");
        assert!(e.inconclusive);
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 800]))), "WINDOW_TOO_SHORT");
    }

    #[test]
    fn rejects_a_thread_that_terminates() {
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        s[2].threads.retain(|t| t.detail.tid != 21);
        assert_eq!(code(evaluate(&pre, &tree, &s)), "THREAD_GONE");
        // Termina un hilo ya suspendido: también (un árbol suspendido no termina hilos).
        let mut s = samples(&th, &[600, 750, 900]);
        s[1].threads.retain(|t| t.detail.tid != 12);
        assert_eq!(code(evaluate(&pre, &tree, &s)), "THREAD_GONE");
    }

    #[test]
    fn rejects_a_thread_of_another_process() {
        let (pre, tree, mut th) = base();
        th.push(ok(d(99, 7)));
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "WRONG_PROCESS");
        // El TID ahora es de otro hilo (misma TID, otra creación).
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        s[2].threads.iter_mut().find(|t| t.detail.tid == 20).unwrap().detail.create_time = 5;
        assert_eq!(code(evaluate(&pre, &tree, &s)), "WRONG_PROCESS");
    }

    #[test]
    fn rejects_a_pending_thread_missing_from_the_initial_enumeration() {
        let (mut pre, tree, th) = base();
        pre.remove(&21);
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "NOT_IN_INITIAL");
        let (mut pre, tree, th) = base();
        pre.get_mut(&21).unwrap().create_time = 1;
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "NOT_IN_INITIAL");
    }

    #[test]
    fn rejects_a_counter_that_did_not_rise() {
        let (pre, tree, mut th) = base();
        th.iter_mut().find(|t| t.detail.tid == 20).unwrap().suspend_count = Some(0);
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "COUNT_NOT_INCREASED");
        // Ya estaba suspendido por otra causa (1) y sigue en 1: NOVA no lo incrementó.
        let (mut pre, tree, th) = base();
        pre.get_mut(&20).unwrap().suspend_count = Ok(1);
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "COUNT_NOT_INCREASED");
    }

    #[test]
    fn unreadable_counters_are_inconclusive_not_accepted() {
        let (pre, tree, mut th) = base();
        th.iter_mut().find(|t| t.detail.tid == 20).unwrap().suspend_count = None;
        let e = evaluate(&pre, &tree, &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.inconclusive), ("COUNT_UNREADABLE", true));
        let (mut pre, tree, th) = base();
        pre.get_mut(&20).unwrap().suspend_count = Err("acceso denegado".into());
        let e = evaluate(&pre, &tree, &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.inconclusive), ("INITIAL_COUNT_UNREADABLE", true));
    }

    #[test]
    fn rejects_unknown_or_user_mode_wait_states() {
        for (state, reason, expect) in [
            (2, 0, "NOT_WAITING"),
            (1, 0, "NOT_WAITING"),
            (6, 0, "NOT_WAITING"),
            (5, 6, "WAIT_REASON_NOT_ACCEPTED"),
            (5, 15, "WAIT_REASON_NOT_ACCEPTED"),
            (5, 99, "WAIT_REASON_NOT_ACCEPTED"),
            (5, 12, "WAIT_REASON_NOT_ACCEPTED"),
        ] {
            let (pre, tree, mut th) = base();
            let t = th.iter_mut().find(|t| t.detail.tid == 20).unwrap();
            t.detail.state = state;
            t.detail.wait_reason = reason;
            assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), expect, "state {state} reason {reason}");
        }
        // Cambia de motivo durante la observación.
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        s[1].threads.iter_mut().find(|t| t.detail.tid == 20).unwrap().detail.wait_reason = 7;
        assert_eq!(code(evaluate(&pre, &tree, &s)), "WAIT_REASON_CHANGED");
    }

    #[test]
    fn rejects_any_activity() {
        for (field, expect) in [("user", "USER_CPU"), ("kernel", "KERNEL_CPU"), ("cs", "CONTEXT_SWITCHES")] {
            let (pre, tree, th) = base();
            let mut s = samples(&th, &[600, 750, 900]);
            let t = &mut s[2].threads.iter_mut().find(|t| t.detail.tid == 21).unwrap().detail;
            match field {
                "user" => t.user_time += 1,
                "kernel" => t.kernel_time += 1,
                _ => t.context_switches += 1,
            }
            assert_eq!(code(evaluate(&pre, &tree, &s)), expect);
        }
    }

    #[test]
    fn rejects_new_unsuspended_threads_and_regressions() {
        // Un hilo nuevo (no estaba en la primera muestra ni en la foto inicial) sin suspender.
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        s[2].threads.push(kw(40, 1, Some(1)));
        assert_eq!(code(evaluate(&pre, &tree, &s)), "NEW_THREAD");
        // Nuevo desde la primera muestra, sin suspender: no estaba en la enumeración inicial.
        let (pre, tree, mut th) = base();
        th.push(SampledThread {
            detail: ThreadDetail { state: 2, wait_reason: 0, ..d(41, 1) },
            suspend_count: Some(0),
            suspend_count_error: None,
        });
        assert_eq!(code(evaluate(&pre, &tree, &samples(&th, &[600, 900]))), "NOT_IN_INITIAL");
        // Un hilo suspendido que deja de estarlo.
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        s[2].threads.iter_mut().find(|t| t.detail.tid == 12).unwrap().detail.wait_reason = 0;
        assert_eq!(code(evaluate(&pre, &tree, &s)), "VERIFIED_REGRESSED");
        // Un hilo nuevo pero ya suspendido (creado antes de la llamada): no impide nada.
        let (pre, tree, mut th) = base();
        th.push(ok(d(42, 1)));
        assert!(evaluate(&pre, &tree, &samples(&th, &[600, 900])).is_ok());
    }

    #[test]
    fn a_pending_thread_that_reaches_suspended_is_fine_without_user_cpu() {
        let (pre, tree, th) = base();
        let mut s = samples(&th, &[600, 750, 900]);
        {
            let t = s[2].threads.iter_mut().find(|t| t.detail.tid == 20).unwrap();
            t.detail.wait_reason = 5;
            t.detail.context_switches += 1;
            t.detail.kernel_time += 10;
        }
        assert_eq!(evaluate(&pre, &tree, &s).unwrap().iter().map(|p| p.tid).collect::<Vec<_>>(), vec![21]);
        let mut s2 = s.clone();
        s2[2].threads.iter_mut().find(|t| t.detail.tid == 20).unwrap().detail.user_time += 1;
        assert_eq!(code(evaluate(&pre, &tree, &s2)), "USER_CPU");
    }

    /// Árbol medido con God of War: `crs-handler.exe` (auxiliar, PID 18008) con 7 hilos, 2 en
    /// Waiting/Executive; `GoW.exe` (principal, último del árbol) con 96 hilos, todos suspendidos.
    fn god_of_war(pending: &[u32]) -> (HashMap<u32, PreThread>, Vec<SampledThread>) {
        let mut ids: Vec<(u32, u32)> = (300..307).map(|t| (t, 18008)).collect();
        ids.extend((400..496).map(|t| (t, 18268)));
        let pre = pre_of(&ids);
        let th = ids.iter().map(|(t, p)| if pending.contains(t) { kw(*t, *p, Some(1)) } else { ok(d(*t, *p)) }).collect();
        (pre, th)
    }

    #[test]
    fn small_auxiliary_crash_handler_is_accepted() {
        let (pre, th) = god_of_war(&[305, 306]);
        let r = evaluate(&pre, &[18008, 18268], &samples(&th, &[600, 750, 900])).unwrap();
        assert_eq!(r.iter().map(|p| (p.pid, p.tid)).collect::<Vec<_>>(), vec![(18008, 305), (18008, 306)]);
    }

    #[test]
    fn the_same_share_in_the_main_process_is_rejected() {
        // Si el proceso de 7 hilos con 2 pendientes fuera el principal (último del árbol): 2 × 4 > 7.
        let (pre, th) = god_of_war(&[305, 306]);
        let e = evaluate(&pre, &[18268, 18008], &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.pid), ("TOO_MANY_PENDING", Some(18008)));
        assert!(e.detail.contains("principal"), "{}", e.detail);
    }

    #[test]
    fn scope_limits() {
        // Proceso principal 2 (11 hilos) con 3 pendientes: 3 × 4 > 11.
        let (pre, tree, mut th) = base();
        *th.iter_mut().find(|t| t.detail.tid == 22).unwrap() = kw(22, 2, Some(1));
        let e = evaluate(&pre, &tree, &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.pid), ("TOO_MANY_PENDING", Some(2)));
        // Proceso auxiliar 1 (8 hilos) con 3 pendientes: 3 × 2 ≤ 8, cabe; con 4 de 7, no (4 × 2 > 7).
        let (pre, tree, mut th) = base();
        for tid in [20, 21] {
            *th.iter_mut().find(|t| t.detail.tid == tid).unwrap() = ok(d(tid, 2));
        }
        for tid in [10, 11, 12] {
            *th.iter_mut().find(|t| t.detail.tid == tid).unwrap() = kw(tid, 1, Some(1));
        }
        assert_eq!(evaluate(&pre, &tree, &samples(&th, &[600, 900])).unwrap().len(), 3);
        let (pre, th) = god_of_war(&[300, 301, 302, 303]);
        let e = evaluate(&pre, &[18008, 18268], &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.pid), ("TOO_MANY_PENDING", Some(18008)));
        assert!(e.detail.contains("auxiliar"), "{}", e.detail);
        // Más de MAX_PENDING_TOTAL en el árbol.
        let mut ids: Vec<(u32, u32)> = (100..140).map(|t| (t, 3)).collect();
        ids.extend((200..240).map(|t| (t, 4)));
        let pre = pre_of(&ids);
        let th: Vec<_> =
            ids.iter().map(|(t, p)| if [100, 101, 102, 200, 201].contains(t) { kw(*t, *p, Some(1)) } else { ok(d(*t, *p)) }).collect();
        let e = evaluate(&pre, &[3, 4], &samples(&th, &[600, 900])).unwrap_err();
        assert_eq!((e.code.as_str(), e.pid), ("TOO_MANY_PENDING", None));
    }

    #[test]
    fn missing_data_is_never_accepted() {
        let (pre, tree, th) = base();
        assert_eq!(code(evaluate(&HashMap::new(), &tree, &samples(&th, &[600, 900]))), "NO_INITIAL_SNAPSHOT");
        let mut s = samples(&th, &[600, 900]);
        s[1].threads.clear();
        assert_eq!(code(evaluate(&pre, &tree, &s)), "EMPTY_SAMPLE");
        let mut s = samples(&th, &[600, 900]);
        s[1].threads.retain(|t| t.detail.pid != 1);
        // Faltan todos los hilos del proceso 1 en la segunda muestra.
        let e = evaluate(&pre, &tree, &s).unwrap_err();
        assert!(e.code == "PROCESS_WITHOUT_THREADS" || e.code == "THREAD_GONE", "{}", e.code);
    }
}
