//! Motor de sesiones de Quick Resume (Fase 3).
//!
//! Ciclo de vida: `LAUNCHING → RUNNING ⇄ CAPTURING → SUSPENDED/SAVED ⇄ RESTORING → RUNNING`,
//! `RUNNING/SUSPENDED → CLOSING → ENDED` (o vuelta a `RUNNING` si el juego no se cierra a tiempo),
//! con salida a `FAILED` (perdida, error de recuperación, dañada) o `ENDED` (terminó/descartada).
//! Las transiciones válidas están en `SessionState::can_transition_to` y se comprueban siempre.
//!
//! Reglas:
//! - Las operaciones que tocan procesos (lanzar, suspender, reanudar, cambiar) se serializan con
//!   `qr_op`: nunca hay dos a la vez.
//! - Toda transición queda en `session_events`.
//! - QR-1 nunca promete sobrevivir a un reinicio, al cierre del proceso ni a que el usuario lo
//!   termine. QR-0 nunca se suspende.
//! - Ninguna cifra de memoria se estima: solo se guarda lo medido.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nova_core::library::{CompatLevel, Game, GameId, InstallState};
use nova_core::qrx::{self, QrxFault};
use nova_core::sessions::{
    Checkpoint, FailureKind, HiddenWindow, Lifecycle, Measurement, ResumeStage, Session, SessionId, SessionProc, SessionState, SessionTier,
};
use nova_database::sessions::SessionRepo;
use nova_ipc::{ApiError, Event};
use nova_restore::admission::{self, AdmissionInput, SuspendedLoad};
use nova_restore::emulators::{self, EmuProfile, SavedState};
use nova_restore::kernel_wait::PendingThread;
use nova_restore::platform::OpError;
use nova_restore::platform::{FocusAttempt, ProcId, ProcInfo, ProcessPlatform, ThreadCounts, WindowInfo, WindowRef};
use nova_restore::preflight::{self, PreflightInput};
use nova_restore::process::{ResumeError, RollbackReport, SuspendError, SuspendFailureReport, SuspendReceipt, ThreadEvidence};
use nova_restore::tree;
use nova_restore::window::{self, pick_main_window};
use serde::Serialize;
use serde_json::{json, Value};

use crate::qr_compat::{self, Attempt, CompatStatus, History, Outcome};
use crate::{now, to_json, ApiResult, Engine};

/// Tiempo máximo para encontrar el proceso de un juego recién lanzado (los launchers tardan).
pub const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(180);
pub const WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// Sesiones terminadas que se conservan en el historial.
const ENDED_RETENTION_SECS: i64 = 7 * 24 * 3600;
/// Margen al comparar el arranque de Windows (la medida se deriva de un contador de ms).
const REBOOT_TOLERANCE_SECS: i64 = 120;
const QRE_SAVE_TIMEOUT: Duration = Duration::from_secs(15);
const QRE_START_TIMEOUT: Duration = Duration::from_secs(40);
const QRE_LOAD_TIMEOUT: Duration = Duration::from_secs(10);
/// Bloqueos del preflight que hacen al juego no compatible de forma estable (no transitoria).
const PERMANENT_BLOCKS: &[&str] = &["ANTICHEAT", "TREE_TOO_LARGE", "PROTECTED", "SYSTEM_PROCESS"];
/// Bloqueos del preflight por permisos: se registran como «Error de permisos» y se vuelven a
/// comprobar en cada intento (el juego puede abrirse sin elevar la próxima vez).
const PERMISSION_BLOCKS: &[&str] = &["ELEVATED", "ACCESS_DENIED"];
/// Texto de los bloqueos que guardaban las versiones anteriores tras un único fallo de verificación.
const LEGACY_VERIFY_BLOCK: &str = "La suspensión no fue segura";
/// Tiempo que se espera a que un juego termine tras pedirle que se cierre.
#[cfg(not(test))]
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(test)]
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// Tiempo que se espera tras terminar los procesos en un cierre forzado.
const FORCE_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Tiempo máximo para que la ventana real del juego vuelva a ser visible tras reanudar: si estuvo
/// congelado varios segundos, Windows la oculta tras un «fantasma» («No responde») hasta que el
/// juego vuelve a atender mensajes (comportamiento observado y documentado en Scarlett).
const RESUME_WINDOW_TIMEOUT: Duration = Duration::from_secs(10);
/// Si el juego no tenía ventana al suspenderse (o la sesión es anterior a esta versión), solo se
/// busca brevemente: no se hace esperar al usuario por una ventana que quizá no existe.
const NO_WINDOW_GRACE: Duration = Duration::from_millis(600);
/// Tiempo máximo para que una ventana minimizada u oculta vuelva a mostrarse tras pedirlo.
const WINDOW_RESTORE_TIMEOUT: Duration = Duration::from_secs(2);
/// Tiempo para confirmar con `GetForegroundWindow` que Windows aceptó el cambio.
/// Si la interfaz no informa del resultado de su activación, el vigilante lo resuelve pasado este
/// tiempo leyendo el primer plano real.
const FOCUS_RESOLVE_SECS: i64 = 4;
/// Mensaje cuando el juego quedó detrás de otra ventana.
pub const BACKGROUND_MSG: &str = "El juego está activo en segundo plano. Selecciónalo para volver a él.";
/// Ventana de tiempo para calcular la tendencia de la memoria comprometida.
const TREND_WINDOW: Duration = Duration::from_secs(180);

pub const SETTING_MAX_NATIVE: &str = "qr.max_native_suspended";
/// Suspensión profunda (recortar el working set tras congelar). Por defecto activada.
pub const SETTING_DEEP: &str = "qr.deep";
/// Perfil de recursos (`BALANCED`, `PERFORMANCE`, `CAPACITY`). Ver `admission::ResourceProfile`.
pub const SETTING_PROFILE: &str = "qr.resource_profile";
fn setting_peak(game: &GameId) -> String {
    format!("qr.peak_commit.{game}")
}
fn setting_blocked(game: &GameId) -> String {
    format!("qr.blocked.{game}")
}
fn setting_never(game: &GameId) -> String {
    format!("qr.never.{game}")
}

/// Lo que la UI recibe por cada sesión.
#[derive(Debug, Clone, Serialize)]
pub struct SessionView {
    #[serde(flatten)]
    pub session: Session,
    /// ¿Se puede recuperar en este momento?
    pub recoverable: bool,
    /// Explicación cuando no se puede recuperar.
    pub recover_note: Option<String>,
    /// ¿El juego sigue en la biblioteca e instalado?
    pub game_installed: bool,
    pub emulator: Option<String>,
    pub active: bool,
    /// Acciones disponibles: `resume`, `suspend`, `close`, `discard`, `focus`.
    pub actions: Vec<&'static str>,
    /// Consumo medido **ahora** (no al suspender). `None` si no aplica o no se pudo medir.
    pub live: Option<LiveMem>,
    /// Mediana de las últimas reanudaciones medidas de este juego (ms).
    pub resume_median_ms: Option<u64>,
    /// Ciclo de vida público: RUNNING, SUSPENDING, SUSPENDED, RESUMING, CLOSING, CLOSED, FAILED,
    /// ORPHANED (sus procesos ya no existen: no recuperable).
    pub lifecycle: Lifecycle,
    /// Etapa de la reanudación (proceso ≠ ventana): SUSPENDED, RESUMING, PROCESS_RESUMED,
    /// WINDOW_DISCOVERY, WINDOW_RESTORING, FOCUS_REQUESTED, FOREGROUND_CONFIRMED,
    /// BACKGROUND_ACTIVE, NO_WINDOW o RESUME_FAILED.
    pub resume_stage: Option<ResumeStage>,
    /// Mecanismo, persistencia, continuidad y validación (ver `qrx`).
    pub qrx: crate::qrx::QrxView,
}

/// Recursos que el juego retiene en este momento, medidos.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveMem {
    /// RAM física residente (working set) de sus procesos.
    pub working_set: Option<u64>,
    /// Memoria comprometida privada.
    pub commit: Option<u64>,
    /// VRAM dedicada en uso.
    pub vram_dedicated: Option<u64>,
    /// Memoria GPU compartida (RAM usada por la GPU, incluido lo que Windows desplazó de la VRAM).
    pub gpu_shared: Option<u64>,
    /// Working set privado (páginas residentes no compartidas).
    pub private_ws: Option<u64>,
    /// Tiempo de CPU consumido desde que se suspendió (ms). Con la suspensión correcta es 0.
    pub cpu_ms_while_suspended: Option<u64>,
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError::new("INTERNAL", e.to_string()))
}

pub(crate) fn mib(b: u64) -> String {
    format!("{:.0} MB", b as f64 / 1_048_576.0)
}

/// Nombre y papel de un proceso del árbol. El ejecutable principal es la raíz (el último en el
/// orden hojas → raíz con el que se suspende); el resto son procesos auxiliares.
fn proc_role(tree: &[ProcInfo], pid: u32) -> String {
    let name = tree.iter().find(|p| p.pid == pid).map(|p| p.name.as_str()).unwrap_or("desconocido");
    if tree.last().map(|p| p.pid) == Some(pid) {
        format!("el ejecutable principal {name} (#{pid})")
    } else {
        format!("el proceso auxiliar {name} (#{pid})")
    }
}

/// Resumen legible de la evidencia de una suspensión no verificada (evento de la sesión).
fn failure_summary(rep: &SuspendFailureReport, tree: &[ProcInfo]) -> String {
    let name = |pid: u32| tree.iter().find(|p| p.pid == pid).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{pid}"));
    let main = tree.last().map(|p| p.pid);
    let procs: Vec<String> = rep
        .processes
        .iter()
        .map(|p| {
            let role = if Some(p.pid) == main { "principal" } else { "auxiliar" };
            let call = if p.suspend_call == "ok" { String::new() } else { format!(", suspensión: {}", p.suspend_call) };
            format!("{} #{} ({role}) {}/{} hilos{call}", name(p.pid), p.pid, p.suspended, p.total)
        })
        .collect();
    let mut out =
        format!("Verificación de la suspensión ({} comprobación(es), {} ms): {}.", rep.verify_attempts, rep.elapsed_ms, procs.join(" · "));
    match &rep.threads {
        None => out.push_str(" Windows no entregó el detalle de los hilos."),
        Some(ts) => {
            let bad: Vec<&ThreadEvidence> = ts.iter().filter(|t| !t.verified).collect();
            if bad.is_empty() {
                out.push_str(" En la foto posterior todos los hilos aparecen suspendidos.");
            } else {
                let shown: Vec<String> = bad
                    .iter()
                    .take(12)
                    .map(|t| {
                        let st = if t.state == 5 { format!("Waiting/{}", t.wait_reason_name) } else { t.state_name.to_string() };
                        let count = match (&t.suspend_count, &t.suspend_count_error) {
                            (Some(c), _) => format!("contador {c}"),
                            (None, Some(e)) => format!("contador no disponible ({e})"),
                            _ => "contador no disponible".into(),
                        };
                        format!(
                            "TID {} ({}): {st}, {count}{}",
                            t.tid,
                            name(t.pid),
                            if t.created_after_suspend { ", creado durante la suspensión" } else { "" }
                        )
                    })
                    .collect();
                out.push_str(&format!(" Hilos sin verificar: {}", shown.join("; ")));
                if bad.len() > 12 {
                    out.push_str(&format!("; y {} más (detalle completo en el diagnóstico de la sesión)", bad.len() - 12));
                }
                out.push('.');
            }
        }
    }
    if let Some(kw) = &rep.kernel_wait {
        let span = match (kw.samples.first(), kw.samples.last()) {
            (Some(a), Some(b)) => b.at_ms.saturating_sub(a.at_ms),
            _ => 0,
        };
        match &kw.result {
            Ok(p) => out.push_str(&format!(
                " Excepción controlada: aceptada ({} hilo(s) pendiente(s), {} muestras en {span} ms).",
                p.len(),
                kw.samples.len()
            )),
            Err(r) => out.push_str(&format!(
                " Excepción controlada: {} ({}: {}; {} muestras en {span} ms).",
                if r.inconclusive { "inconclusa" } else { "rechazada" },
                r.code,
                r.detail,
                kw.samples.len()
            )),
        }
    }
    if let Some(rb) = &rep.rollback {
        out.push_str(&format!(" Rollback {}.", rollback_text(rb)));
    }
    out
}

/// ¿Es un error de acceso de Windows? (`OpenProcess` error 5 o `STATUS_ACCESS_DENIED`).
fn is_access_denied(detail: &str) -> bool {
    detail.contains("(error 5)") || detail.contains("0xC0000022") || detail.contains("acceso denegado")
}

/// Nombre del proceso y su papel (`main` / `auxiliary`) para el historial.
fn proc_name_role(tree: &[ProcInfo], pid: u32) -> (String, &'static str) {
    let name = tree.iter().find(|p| p.pid == pid).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{pid}"));
    (name, if tree.last().map(|p| p.pid) == Some(pid) { "main" } else { "auxiliary" })
}

/// Texto breve del rollback para el historial y la interfaz.
fn rollback_text(rb: &RollbackReport) -> String {
    if rb.verified {
        let gone = if rb.gone.is_empty() { String::new() } else { format!("; {} ya no existía(n)", rb.gone.len()) };
        format!("verificado: {} proceso(s) reanudado(s) y comprobado(s) en {} ms{gone}", rb.resumed.len(), rb.elapsed_ms)
    } else {
        let mut parts = Vec::new();
        if !rb.failed.is_empty() {
            parts.push(format!("no se pudo reanudar {:?}", rb.failed.iter().map(|f| f.0).collect::<Vec<_>>()));
        }
        if !rb.still_suspended.is_empty() {
            parts.push(format!("siguen suspendidos {:?}", rb.still_suspended));
        }
        if !rb.threads_unverified.is_empty() {
            parts.push(format!("{} hilo(s) sin comprobar", rb.threads_unverified.len()));
        }
        format!("incompleto: {}", parts.join("; "))
    }
}

/// Intento del historial a partir del informe de un fallo de suspensión.
fn attempt_from_failure(
    e: &SuspendError,
    rep: Option<&SuspendFailureReport>,
    tree: &[ProcInfo],
    session: &SessionId,
    diag: Option<String>,
) -> Attempt {
    let kw_rejection = rep.and_then(|r| r.kernel_wait.as_ref()).and_then(|k| k.result.as_ref().err());
    let outcome = match e {
        SuspendError::RollbackFailed { .. } => Outcome::RecoveryIncomplete,
        SuspendError::Failed { detail, .. } if is_access_denied(detail) => Outcome::PermissionError,
        SuspendError::Incomplete { .. } if kw_rejection.is_some_and(|r| r.inconclusive) => Outcome::Inconclusive,
        SuspendError::Incomplete { .. } => Outcome::PartialSuspension,
        _ => Outcome::TemporaryFailure,
    };
    let pid = match e {
        SuspendError::Failed { pid, .. } | SuspendError::Incomplete { pid, .. } | SuspendError::NewProcess { pid } => Some(*pid),
        _ => rep.and_then(|r| r.failed_pid.or(r.new_pid)),
    };
    let cause = match (e, kw_rejection) {
        (SuspendError::Incomplete { pid, suspended, total }, Some(r)) => format!(
            "{} no quedó completamente suspendido ({suspended}/{total} hilos) y la excepción controlada lo rechazó: {}",
            proc_role(tree, *pid),
            r.detail
        ),
        (SuspendError::Incomplete { pid, suspended, total }, None) => {
            format!("{} no quedó completamente suspendido ({suspended}/{total} hilos)", proc_role(tree, *pid))
        }
        (SuspendError::Failed { pid, detail }, _) => format!("no se pudo suspender {}: {detail}", proc_role(tree, *pid)),
        (SuspendError::NewProcess { pid }, _) => format!("apareció un proceso nuevo (#{pid}) en el árbol del juego durante la suspensión"),
        (other, _) => {
            let original = rep.map(|r| format!(" (motivo original: {})", r.error)).unwrap_or_default();
            format!("{other}{original}")
        }
    };
    let mut a = Attempt::new(now(), Some(session.as_str().to_string()), outcome, cause);
    a.kind = Some(match kw_rejection {
        Some(r) => r.code.clone(),
        None => rep.map(|r| r.kind.to_string()).unwrap_or_else(|| "?".into()),
    });
    if let Some(pid) = pid {
        let (name, role) = proc_name_role(tree, pid);
        a.process = Some(name);
        a.process_role = Some(role.into());
        a.pid = Some(pid);
    }
    a.threads =
        rep.and_then(|r| r.threads.as_ref()).map(|ts| ts.iter().filter(|t| !t.verified).map(|t| t.tid).collect()).unwrap_or_default();
    if let Some(rb) = rep.and_then(|r| r.rollback.as_ref()) {
        a.rollback = Some(rollback_text(rb));
        a.recovery_ms = Some(rb.elapsed_ms);
    }
    a.diagnostic = diag;
    a
}

fn to_procs(tree: &[ProcInfo], baseline: &HashMap<u32, u32>) -> Vec<SessionProc> {
    tree.iter()
        .map(|p| SessionProc {
            pid: p.pid,
            start: p.start,
            name: p.name.clone(),
            baseline_suspended: baseline.get(&p.pid).copied().unwrap_or(0),
            kernel_pending: Vec::new(),
        })
        .collect()
}

/// Hilos aceptados por la excepción controlada, guardados en su proceso de la sesión.
fn attach_kernel_pending(procs: &mut [SessionProc], pending: &[PendingThread]) {
    for sp in procs.iter_mut() {
        sp.kernel_pending = pending
            .iter()
            .filter(|t| t.pid == sp.pid)
            .map(|t| nova_core::sessions::KernelPendingThread { tid: t.tid, count_before: t.suspend_count_before })
            .collect();
    }
}

/// Los hilos pendientes de la sesión, de vuelta al formato del controlador (para verificar la
/// reanudación por contador).
fn kernel_pending_of(s: &Session) -> Vec<PendingThread> {
    s.processes
        .iter()
        .flat_map(|sp| {
            sp.kernel_pending.iter().map(move |k| PendingThread {
                tid: k.tid,
                pid: sp.pid,
                wait_reason: 0,
                wait_reason_name: String::new(),
                suspend_count_before: k.count_before,
                suspend_count: 0,
                user_time: 0,
                kernel_time: 0,
                context_switches: 0,
            })
        })
        .collect()
}

pub(crate) fn proc_ids(s: &Session) -> Vec<ProcId> {
    s.processes.iter().map(|p| ProcId { pid: p.pid, start: p.start }).collect()
}

/// Proceso principal del juego: el último del árbol (orden hojas → raíz).
pub(crate) fn main_proc(s: &Session) -> Option<ProcId> {
    s.processes.last().map(|p| ProcId { pid: p.pid, start: p.start })
}

/// ¿Lo reanudó otro programa? Solo si **ninguno** de los hilos que congeló NOVA sigue congelado:
/// los hilos suspendidos han vuelto a la línea base que el juego tenía antes de suspenderlo.
///
/// No basta con ver un hilo activo: Windows y algunas superposiciones (Steam, Discord, grabadores)
/// pueden crear hilos nuevos dentro de un proceso suspendido, y esos hilos nacen sin suspender
/// aunque el juego siga congelado. Tratarlo como reanudado dejaba el juego congelado y a NOVA
/// creyendo que estaba en marcha (el juego no volvía al frente al regresar a él).
pub(crate) fn externally_thawed(c: ThreadCounts, baseline: u32) -> bool {
    c.total > 0 && c.suspended <= baseline
}

/// ¿Sigue congelado lo que suspendió NOVA? Más hilos suspendidos que la línea base del juego y al
/// menos la mitad de sus hilos detenidos (un juego en marcha no tiene medio proceso suspendido).
pub(crate) fn still_frozen_by_nova(c: ThreadCounts, baseline: u32) -> bool {
    c.total > 0 && c.suspended > baseline && c.suspended * 2 >= c.total
}

/// Reanuda los procesos de la sesión que siguen congelados por NOVA (ver [`still_frozen_by_nova`]).
/// Devuelve los PID reanudados. Solo procesos vivos y con la misma identidad (PID + creación).
pub(crate) fn thaw_leftovers(p: &dyn ProcessPlatform, s: &Session) -> Vec<u32> {
    let pids = s.pids();
    let counts = p.threads(&pids);
    let mut out = Vec::new();
    for sp in &s.processes {
        let id = ProcId { pid: sp.pid, start: sp.start };
        if !p.alive(&id) {
            continue;
        }
        let Some(c) = counts.get(&sp.pid).copied() else { continue };
        if still_frozen_by_nova(c, sp.baseline_suspended) {
            match p.resume(&id) {
                Ok(()) => out.push(sp.pid),
                Err(e) => tracing::error!(pid = sp.pid, error = %e, "no se pudo reanudar un proceso que seguía congelado"),
            }
        }
    }
    out
}

/// Espera máxima a que el juego procese «ocultar ventana» antes de congelarlo.
const HIDE_TIMEOUT: Duration = Duration::from_millis(1000);

/// Ventanas del juego que se ocultarán al suspender, con su estado **antes** de que NOVA las
/// toque (se lee antes de minimizarlas). Solo ventanas sin dueño de `pids`, visibles en Alt+Tab.
pub fn plan_hide(p: &dyn ProcessPlatform, pids: &[u32], main: Option<isize>) -> Vec<HiddenWindow> {
    window::windows_to_hide(&p.candidate_windows(pids), pids)
        .into_iter()
        .map(|w| {
            let st = p.window_style(WindowRef(w.hwnd)).unwrap_or_default();
            HiddenWindow {
                hwnd: w.hwnd as i64,
                pid: w.pid,
                main: Some(w.hwnd) == main,
                was_iconic: w.iconic,
                was_maximized: st.maximized,
                style: st.style,
                ex_style: st.ex_style,
            }
        })
        .collect()
}

/// Oculta las ventanas planificadas (`ShowWindowAsync(SW_HIDE)`) y espera, con límite, a que el
/// juego lo procese. Devuelve `(ocultas, siguen_visibles)`; las que ya no existen se descartan.
pub fn hide_windows(p: &dyn ProcessPlatform, plan: Vec<HiddenWindow>) -> (Vec<HiddenWindow>, Vec<HiddenWindow>) {
    for w in &plan {
        p.hide_window_async(WindowRef(w.hwnd as isize));
    }
    let visible = |w: &HiddenWindow| p.window_info(WindowRef(w.hwnd as isize)).map(|i| i.visible);
    let until = Instant::now() + HIDE_TIMEOUT;
    while plan.iter().any(|w| visible(w) == Some(true)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(25));
    }
    let (mut hidden, mut still) = (Vec::new(), Vec::new());
    for w in plan {
        match visible(&w) {
            Some(false) => hidden.push(w),
            Some(true) => still.push(w),
            None => {}
        }
    }
    (hidden, still)
}

/// Resultado de volver a mostrar las ventanas ocultas.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnhideReport {
    pub shown: usize,
    /// Ya no existían o ya no eran del juego: no se tocan.
    pub skipped: usize,
    /// Ventanas cuyos estilos ya no coinciden con los originales (el propio juego los cambió).
    pub styles_changed: usize,
}

/// Vuelve a mostrar, sin activarlas, las ventanas que NOVA ocultó. Cada una se valida antes:
/// sigue existiendo, es del mismo proceso y ese proceso sigue vivo y es del juego (`pids`).
/// Las secundarias primero; la principal al final (minimizada: la recuperación de foco la
/// restaura y la trae al frente). Con `wait` > 0 espera, con límite, a que sean visibles.
pub fn unhide_windows(p: &dyn ProcessPlatform, saved: &[HiddenWindow], pids: &[u32], wait: Duration) -> UnhideReport {
    let mut rep = UnhideReport::default();
    let mut order: Vec<&HiddenWindow> = saved.iter().collect();
    order.sort_by_key(|w| w.main);
    let mut shown = Vec::new();
    for w in order {
        let r = WindowRef(w.hwnd as isize);
        let now = p.window_info(r);
        if !window::restorable(w.pid, now.as_ref(), pids) {
            rep.skipped += 1;
            continue;
        }
        if !now.is_some_and(|i| i.visible) {
            p.show_window_noactivate(r, window::show_minimized_on_restore(w.main, w.was_iconic, w.was_maximized));
        }
        if let Some(st) = p.window_style(r) {
            if w.style != 0 && !window::styles_preserved((w.style, w.ex_style), (st.style, st.ex_style)) {
                rep.styles_changed += 1;
            }
        }
        rep.shown += 1;
        shown.push(r);
    }
    let until = Instant::now() + wait;
    while Instant::now() < until && shown.iter().any(|r| p.window_info(*r).is_some_and(|i| !i.visible)) {
        std::thread::sleep(Duration::from_millis(25));
    }
    rep
}

/// PID de los procesos de la sesión que siguen vivos con la misma identidad (PID + creación).
fn alive_pids(p: &dyn ProcessPlatform, s: &Session) -> Vec<u32> {
    s.processes.iter().filter(|x| p.alive(&ProcId { pid: x.pid, start: x.start })).map(|x| x.pid).collect()
}

/// ¿Sigue vivo el proceso principal? Si muere estando suspendido, la sesión está perdida aunque
/// quede algún proceso auxiliar (reanudarlo solo dejaría restos del juego).
pub(crate) fn main_alive(p: &dyn ProcessPlatform, s: &Session) -> bool {
    main_proc(s).is_some_and(|id| p.alive(&id))
}

fn specific_dir(s: &Session) -> Option<String> {
    s.install_path.clone().filter(|d| tree::folder_is_specific(d))
}

/// Árbol actual del juego: procesos registrados que siguen vivos + carpeta (si es específica).
fn current_tree(p: &dyn ProcessPlatform, snap: &[ProcInfo], s: &Session, extra_root: Option<u32>) -> Vec<ProcInfo> {
    let mut roots: Vec<u32> = proc_ids(s).iter().filter(|id| p.alive(id)).map(|id| id.pid).collect();
    roots.extend(extra_root);
    tree::game_tree(snap, specific_dir(s).as_deref(), &roots)
}

fn saved_state_of(s: &Session) -> Option<SavedState> {
    s.checkpoint.as_ref().map(|c| SavedState {
        path: c.path.clone(),
        slot: c.slot,
        size: c.bytes,
        sha256: c.sha256.clone(),
        saved_at: c.saved_at,
    })
}

/// Copia verificada del estado en el almacén de checkpoints (QR-P).
pub(crate) fn commit_checkpoint(
    store: &nova_restore::checkpoint::CheckpointStore,
    saved: &SavedState,
    session_id: String,
    game_id: Option<String>,
    game_name: String,
    adapter: &str,
    environment: Option<nova_restore::environment::EnvironmentFingerprint>,
) -> Result<(), String> {
    use nova_restore::checkpoint::{has_room_for, CheckpointManifest, MANIFEST_VERSION};
    let src = std::path::Path::new(&saved.path);
    let file = src.file_name().map(|f| f.to_string_lossy().to_string()).ok_or("ruta de estado sin nombre de archivo")?;
    let _ = std::fs::create_dir_all(store.dir());
    if let Some(d) = nova_memory::sample(store.dir()).disk {
        if !has_room_for(saved.size, d.free_bytes) {
            return Err(format!("no hay espacio suficiente en disco ({} MB libres)", d.free_bytes / (1024 * 1024)));
        }
    }
    let m = CheckpointManifest {
        version: MANIFEST_VERSION,
        session_id,
        game_id,
        game_name,
        adapter: adapter.to_string(),
        slot: saved.slot,
        file,
        bytes: saved.size,
        sha256: saved.sha256.clone(),
        saved_at: saved.saved_at,
        nova_version: crate::VERSION.to_string(),
        environment,
    };
    store.commit(src, &m).map(|_| ()).map_err(|e| e.to_string())
}

fn checkpoint_present(c: &Checkpoint) -> bool {
    std::fs::metadata(&c.path).map(|m| m.len() == c.bytes).unwrap_or(false)
}

/// Resultado medido de una reanudación (QR-1).
struct ResumeOutcome {
    report: nova_restore::process::ResumeReport,
    window: WindowOutcome,
    threads_ms: u64,
    total_ms: u64,
    cpu_while: Option<u64>,
    nudged: Option<usize>,
}

/// Resultado de la recuperación de la ventana (etapa 2 de la reanudación).
#[derive(Debug, Clone, Copy)]
pub struct WindowOutcome {
    /// FOREGROUND_CONFIRMED, FOCUS_REQUESTED (la interfaz debe pedirlo) o NO_WINDOW.
    pub stage: ResumeStage,
    pub window: Option<WindowInfo>,
    /// ¿Se esperaba una ventana? (el juego tenía una al suspenderse).
    pub expected: bool,
    pub discovery_ms: Option<u64>,
    pub restored: bool,
    pub responsive: Option<bool>,
    pub responsive_ms: Option<u64>,
    pub attempt: Option<FocusAttempt>,
    pub focus_ms: Option<u64>,
    pub cancelled: bool,
}

/// Etapa 2 de la reanudación: localizar la ventana principal, restaurarla si está minimizada u
/// oculta y pedir el primer plano, comprobando el resultado real. Todos los bucles tienen límite.
///
/// El agente no tiene, por sí mismo, derecho a cambiar el primer plano (Windows solo lo concede al
/// proceso que recibió la última entrada del usuario o a quien este autorice). Por eso su
/// `SetForegroundWindow` puede no surtir efecto: entonces la etapa queda en `FOCUS_REQUESTED` y la
/// interfaz de NOVA —que sí recibió el clic o el botón del mando— activa la ventana.
///
/// `confirm` es cuánto se espera a que Windows confirme el primer plano; depende del modo de
/// ventana del juego (ver [`crate::window_mode::WindowMode::focus_confirm`]).
#[allow(clippy::too_many_arguments)]
pub fn recover_window(
    p: &dyn ProcessPlatform,
    pids: &[u32],
    main: Option<u32>,
    hint: Option<isize>,
    wait: Duration,
    confirm: Duration,
    cancel: &AtomicBool,
    on_stage: &mut dyn FnMut(ResumeStage, &str),
) -> WindowOutcome {
    let t = Instant::now();
    let ms = || t.elapsed().as_millis() as u64;
    let mut out = WindowOutcome {
        stage: ResumeStage::NoWindow,
        window: None,
        expected: hint.is_some(),
        discovery_ms: None,
        restored: false,
        responsive: None,
        responsive_ms: None,
        attempt: None,
        focus_ms: None,
        cancelled: false,
    };
    on_stage(ResumeStage::WindowDiscovery, "Buscando la ventana principal del juego");
    let deadline = t + wait;
    let mut pick;
    loop {
        pick = pick_main_window(&p.candidate_windows(pids), pids, main, hint);
        if pick.is_some_and(|w| window::showable(&w)) || Instant::now() >= deadline {
            break;
        }
        if cancel.load(Ordering::SeqCst) {
            out.cancelled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(mut w) = pick else { return out };
    out.discovery_ms = Some(ms());
    if window::needs_restore(&w) {
        on_stage(
            ResumeStage::WindowRestoring,
            &format!("Restaurando la ventana 0x{:X} ({})", w.hwnd, if w.iconic { "minimizada" } else { "oculta" }),
        );
        p.show_window_async(WindowRef(w.hwnd));
        out.restored = true;
        let until = Instant::now() + WINDOW_RESTORE_TIMEOUT;
        loop {
            match p.window_info(WindowRef(w.hwnd)) {
                Some(i) if pids.contains(&i.pid) => {
                    w = i;
                    if i.visible && !i.iconic {
                        break;
                    }
                }
                // Destruida (o el HWND ya es de otro programa): se busca de nuevo, una vez.
                _ => match pick_main_window(&p.candidate_windows(pids), pids, main, None) {
                    Some(n) => w = n,
                    None => {
                        out.window = None;
                        return out;
                    }
                },
            }
            if Instant::now() >= until || cancel.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    out.window = Some(w);
    out.responsive = p.responsive(WindowRef(w.hwnd));
    if out.responsive == Some(true) {
        out.responsive_ms = Some(ms());
    }
    on_stage(ResumeStage::FocusRequested, &format!("Pidiendo el primer plano para la ventana 0x{:X} (PID {})", w.hwnd, w.pid));
    let a = p.request_foreground(WindowRef(w.hwnd));
    out.attempt = Some(a);
    let mut confirmed = window::foreground_is_game(a.foreground_pid, pids);
    let until = Instant::now() + confirm;
    while !confirmed && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
        confirmed = window::foreground_is_game(p.foreground_pid(), pids);
    }
    if confirmed {
        out.stage = ResumeStage::ForegroundConfirmed;
        out.focus_ms = Some(ms());
    } else {
        out.stage = ResumeStage::FocusRequested;
    }
    out
}

#[cfg(test)]
pub(crate) fn activation_for_test(s: &Session, w: &WindowOutcome) -> Value {
    activation_of(s, w)
}

/// Lo que la interfaz necesita para activar la ventana desde su propio proceso: la ventana y la
/// identidad del proceso dueño (PID + creación), para que no active la de otro programa.
fn activation_of(s: &Session, w: &WindowOutcome) -> Value {
    match (w.stage, w.window) {
        (ResumeStage::FocusRequested, Some(win)) => {
            let start = s.processes.iter().find(|p| p.pid == win.pid).map(|p| p.start);
            json!({ "session_id": s.id, "hwnd": win.hwnd as i64, "pid": win.pid, "start": start })
        }
        _ => Value::Null,
    }
}

/// Resumen legible (y sin datos sensibles) del informe de activación de la interfaz.
fn ui_summary(ui: &Value) -> String {
    if ui.is_null() {
        return "La interfaz no pudo intentarlo (sin acceso a ventanas en este modo).".into();
    }
    let g = |k: &str| ui.get(k).cloned().unwrap_or(Value::Null);
    format!(
        "Interfaz: ventana válida {}, minimizada {}, SetForegroundWindow {}, error {}, intentos {}, {} ms.",
        g("valid"),
        g("was_iconic"),
        g("accepted"),
        g("error"),
        g("attempts"),
        g("ms")
    )
}

impl Engine {
    // ------------------------------------------------------------ utilidades

    /// Guarda y anuncia una etapa de la ventana sin cambiar el estado de la sesión.
    fn window_stage(&self, s: &mut Session, st: ResumeStage, note: &str) {
        s.window_stage = Some(st);
        s.window_stage_at = Some(now());
        if let Err(e) = self.store(s, Some(s.state), Some(note)) {
            tracing::warn!(session = %s.id, error = %e.message, "no se pudo guardar la etapa de la ventana");
        }
    }

    pub(crate) fn session_dir(&self, id: &SessionId) -> PathBuf {
        self.dirs.root.join("sessions").join(id.as_str())
    }

    /// Almacén de checkpoints persistentes de la sesión (`<datos>/checkpoints/<sesión>`).
    pub(crate) fn checkpoint_store(&self, id: &SessionId) -> nova_restore::checkpoint::CheckpointStore {
        nova_restore::checkpoint::CheckpointStore::at(self.dirs.checkpoints_dir().join(id.as_str()))
    }

    /// Límite manual de sesiones en memoria; `None` = automático según recursos medidos.
    pub(crate) fn max_native_suspended(&self) -> Option<usize> {
        self.with_db(|db| db.settings().get(SETTING_MAX_NATIVE))
            .ok()
            .flatten()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v > 0)
            .map(|v| v.clamp(1, preflight::AUTO_CEILING))
    }

    pub(crate) fn deep_suspend(&self) -> bool {
        !matches!(self.with_db(|db| db.settings().get(SETTING_DEEP)), Ok(Some(v)) if v == "false")
    }

    /// Mayor memoria comprometida medida de un juego (mientras corría o al suspenderlo).
    fn peak_commit(&self, game: &GameId) -> Option<u64> {
        let setting = self.with_db(|db| db.settings().get(&setting_peak(game))).ok().flatten().and_then(|v| v.parse::<u64>().ok());
        let measured = self.with_db(|db| db.sessions().peak_commit(game)).ok().flatten();
        setting.max(measured)
    }

    fn note_peak_commit(&self, game: &GameId, bytes: u64) {
        if self.peak_commit(game).is_none_or(|p| bytes > p) {
            let _ = self.with_db(|db| db.settings().set(&setting_peak(game), &bytes.to_string()));
        }
    }

    /// Margen que se deja para el juego que se abrirá después de suspender.
    fn launch_reserve(&self, next: Option<&GameId>, next_already_in_memory: bool) -> (u64, String) {
        if next_already_in_memory {
            return (0, "el juego a reanudar ya está en memoria".into());
        }
        if let Some(g) = next {
            if let Some(p) = self.peak_commit(g) {
                return (p, "medido en partidas anteriores".into());
            }
        }
        (preflight::DEFAULT_LAUNCH_RESERVE, "reserva de seguridad: aún no hay mediciones de ese juego".into())
    }

    /// Guarda una muestra de memoria comprometida del sistema (para la tendencia).
    fn push_commit_sample(&self, m: &nova_memory::SystemMetrics) {
        let Some(used) = m.enforced_commit().0 else { return };
        if let Ok(mut q) = self.commit_samples.lock() {
            let now = Instant::now();
            q.push_back((now, used));
            while q.front().is_some_and(|(t, _)| now.duration_since(*t) > TREND_WINDOW) {
                q.pop_front();
            }
        }
    }

    /// Variación del commit del sistema en bytes/minuto en los últimos minutos (si hay al menos
    /// 30 s de muestras).
    fn commit_trend_per_min(&self) -> Option<i64> {
        let q = self.commit_samples.lock().ok()?;
        let (t0, a) = *q.front()?;
        let (t1, b) = *q.back()?;
        let secs = t1.duration_since(t0).as_secs_f64();
        (secs >= 30.0).then(|| ((b as f64 - a as f64) * 60.0 / secs) as i64)
    }

    /// Sesiones suspendidas en memoria (para proponer cuál cerrar), sin `except`.
    fn suspended_loads(&self, except: Option<&SessionId>) -> Vec<SuspendedLoad> {
        self.with_db(|db| db.sessions().list_live())
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.tier == SessionTier::Qr1 && x.state == SessionState::Suspended && Some(&x.id) != except)
            .map(|x| SuspendedLoad {
                session_id: x.id.to_string(),
                game_name: x.game_name.clone(),
                commit: x.committed_bytes,
                captured_at: x.captured_at.unwrap_or(0),
            })
            .collect()
    }

    fn record(&self, m: Measurement) {
        if let Err(e) = self.with_db(|db| db.sessions().add_measurement(&m)) {
            tracing::warn!(error = %e.message, "no se pudo guardar la medición");
        }
    }

    /// Mediana de los últimos tiempos de reanudación medidos de un juego.
    fn resume_median_ms(&self, game: &GameId) -> Option<u64> {
        let mut v = self.with_db(|db| db.sessions().recent_durations(game, "RESUME", 9)).ok()?;
        if v.is_empty() {
            return None;
        }
        v.sort_unstable();
        Some(v[v.len() / 2])
    }

    pub(crate) fn load_session(&self, id: &SessionId) -> Result<Session, ApiError> {
        self.with_db(|db| db.sessions().find(id))?.ok_or_else(|| ApiError::new("NOT_FOUND", "Esa sesión de Quick Resume ya no existe."))
    }

    /// Guarda la sesión, registra la transición y avisa a la UI.
    pub(crate) fn store(&self, s: &Session, prev: Option<SessionState>, note: Option<&str>) -> Result<(), ApiError> {
        self.with_db(|db| db.sessions().save(s, prev, note, now()))?;
        if prev != Some(s.state) || note.is_some() {
            tracing::info!(session = %s.id, game = %s.game_name, from = ?prev, to = ?s.state, tier = ?s.tier, note, "sesión");
        } else {
            tracing::debug!(session = %s.id, procesos = s.processes.len(), "árbol de procesos actualizado");
        }
        self.refresh_live_count();
        self.emit(Event::SessionChanged { id: s.id.to_string() });
        if prev.map(|p| p.is_live()) != Some(s.state.is_live()) || prev != Some(s.state) {
            self.emit(Event::LibraryChanged);
        }
        if prev != Some(s.state) {
            self.save_inventory("STATE_CHANGE");
        }
        Ok(())
    }

    pub(crate) fn set_state(&self, s: &mut Session, to: SessionState, note: Option<&str>) -> Result<(), ApiError> {
        let prev = s.state;
        if !prev.can_transition_to(to) {
            tracing::error!(session = %s.id, from = ?prev, to = ?to, "transición de estado inválida rechazada");
            return Err(ApiError::new(
                "INVALID_TRANSITION",
                format!("Transición no válida de {} a {} en la sesión de {}.", prev.key(), to.key(), s.game_name),
            ));
        }
        s.state = to;
        if to != SessionState::Failed {
            s.failure = None;
        }
        // Un aviso describe el estado que se deja atrás (quien vuelva a RUNNING tras un fallo de
        // suspensión lo pone justo antes).
        if to != SessionState::Running {
            s.fault = None;
        }
        if to == SessionState::Ended {
            s.ended_at = Some(now());
        }
        self.store(s, Some(prev), note)
    }

    pub(crate) fn fail(&self, s: &mut Session, kind: FailureKind, detail: String) -> Result<(), ApiError> {
        if !s.state.can_transition_to(SessionState::Failed) {
            return Err(ApiError::new("INVALID_TRANSITION", format!("La sesión de {} ya terminó.", s.game_name)));
        }
        s.failure = Some(kind);
        s.detail = Some(detail.clone());
        let prev = s.state;
        s.state = SessionState::Failed;
        self.store(s, Some(prev), Some(&detail))
    }

    pub(crate) fn refresh_live_count(&self) {
        let n = self.with_db(|db| db.sessions().list_live()).map(|l| l.len()).unwrap_or(0);
        self.live_sessions.store(n, Ordering::SeqCst);
    }

    /// ¿Hay sesiones vivas? (el agente no debe cerrarse mientras las haya).
    pub fn has_live_sessions(&self) -> bool {
        self.live_sessions.load(Ordering::SeqCst) > 0
    }

    fn game_opt(&self, id: Option<&GameId>) -> Option<Game> {
        id.and_then(|g| self.with_db(|db| db.library().get(g)).ok())
    }

    // ------------------------------------------------------------ vistas

    pub(crate) fn session_views(&self) -> Result<Vec<SessionView>, ApiError> {
        let sessions = self.with_db(|db| db.sessions().list())?;
        let active = self.active.lock().ok().and_then(|a| a.clone());
        // Una sola lectura de contadores de GPU para todas las sesiones.
        let any_alive = sessions.iter().any(|s| matches!(s.state, SessionState::Running | SessionState::Suspended));
        let gpu = if any_alive { nova_memory::gpu::usage_by_process() } else { None };
        Ok(sessions
            .into_iter()
            .map(|s| {
                let live = self.live_of(&s, gpu.as_ref());
                let median = s.game_id.as_ref().and_then(|g| self.resume_median_ms(g));
                let mut v = self.view_of(s, active.as_ref());
                v.live = live;
                v.resume_median_ms = median;
                v
            })
            .collect())
    }

    /// Recursos que retiene ahora una sesión viva. A juegos con anticheat (QR-0) no se les abre
    /// ningún handle de lectura de memoria: solo contadores de GPU del sistema.
    fn live_of(&self, s: &Session, gpu: Option<&HashMap<u32, nova_memory::gpu::GpuProcMem>>) -> Option<LiveMem> {
        if !matches!(s.state, SessionState::Running | SessionState::Suspended | SessionState::Closing) {
            return None;
        }
        // Solo procesos que siguen siendo los mismos (PID + creación): un PID reutilizado por otro
        // programa no se mide como si fuera del juego.
        let ids: Vec<ProcId> = proc_ids(s).into_iter().filter(|i| self.platform.alive(i)).collect();
        if ids.is_empty() {
            return None;
        }
        let pids: Vec<u32> = ids.iter().map(|i| i.pid).collect();
        let mut live = LiveMem::default();
        if s.tier != SessionTier::Qr0 {
            let mem: Option<Vec<_>> = pids.iter().map(|p| self.platform.memory(*p)).collect();
            if let Some(m) = mem {
                live.working_set = Some(m.iter().map(|x| x.working_set).sum());
                live.commit = Some(m.iter().map(|x| x.private).sum());
                live.private_ws = m.iter().map(|x| x.private_ws).sum();
            }
            if s.state == SessionState::Suspended {
                let cpu: Option<u64> = ids.iter().map(|i| self.platform.cpu_time_ms(i)).sum();
                live.cpu_ms_while_suspended = cpu.zip(s.cpu_time_at_suspend_ms).map(|(n, b)| n.saturating_sub(b));
            }
        }
        if let Some(g) = gpu {
            live.vram_dedicated = Some(pids.iter().filter_map(|p| g.get(p)).map(|x| x.dedicated).sum());
            live.gpu_shared = Some(pids.iter().filter_map(|p| g.get(p)).map(|x| x.shared).sum());
        }
        Some(live)
    }

    fn view_of(&self, s: Session, active: Option<&SessionId>) -> SessionView {
        let game = if s.orphaned { None } else { self.game_opt(s.game_id.as_ref()) };
        let installed = game.as_ref().is_some_and(|g| g.install_state == InstallState::Installed);
        let emulator = s
            .emu_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<EmuProfile>(j).ok())
            .and_then(|p| emulators::adapters().into_iter().find(|a| a.id() == p.adapter).map(|a| a.label().to_string()));
        let platform = Arc::clone(&self.platform);
        let (recoverable, note) = match s.state {
            SessionState::Suspended => {
                let alive = main_alive(platform.as_ref(), &s);
                if !alive {
                    (false, Some("El proceso del juego ya no existe.".to_string()))
                } else if !installed && s.fault != Some(QrxFault::RecoveryRequired) {
                    (false, Some("El juego ya no está instalado: reanudarlo podría fallar. Se recomienda cerrarlo.".into()))
                } else {
                    (true, None)
                }
            }
            SessionState::Saved => match &s.checkpoint {
                Some(c) if checkpoint_present(c) && installed => (true, None),
                Some(c) if !checkpoint_present(c) => (false, Some("Falta el estado guardado en disco.".into())),
                _ => (false, Some("El juego ya no está instalado: no se puede restaurar el estado.".into())),
            },
            SessionState::Failed => match s.failure {
                Some(FailureKind::RestoreFailed) if s.tier == SessionTier::Qr1 => {
                    let alive = main_alive(platform.as_ref(), &s);
                    (alive, (!alive).then(|| "El proceso del juego ya no existe.".into()))
                }
                Some(FailureKind::RestoreFailed) if s.tier == SessionTier::QrE => {
                    let ok = s.checkpoint.as_ref().is_some_and(checkpoint_present) && installed;
                    (ok, (!ok).then(|| "El estado guardado ya no está disponible.".into()))
                }
                _ => (false, None),
            },
            _ => (false, None),
        };
        let close_timed_out = self.close_timeouts.lock().map(|t| t.contains(&s.id)).unwrap_or(false);
        let mut actions: Vec<&'static str> = Vec::new();
        match s.state {
            SessionState::Running => {
                actions.push("focus");
                if s.tier != SessionTier::Qr0 {
                    actions.push("suspend");
                }
                if s.tier == SessionTier::QrE {
                    actions.push("save_state");
                }
                actions.push("close");
                if close_timed_out {
                    actions.push("force_close");
                }
            }
            SessionState::Suspended => {
                if recoverable {
                    actions.push("resume");
                }
                actions.push("close");
                if main_alive(platform.as_ref(), &s) {
                    actions.push("force_close");
                }
            }
            SessionState::Closing => {
                actions.push("cancel_wait");
                actions.push("force_close");
            }
            SessionState::Saved => {
                if recoverable {
                    actions.push("resume");
                }
                actions.push("discard");
            }
            SessionState::Failed => {
                if recoverable {
                    actions.push("resume");
                }
                if s.tier == SessionTier::Qr1 && proc_ids(&s).iter().any(|id| platform.alive(id)) {
                    actions.push("close");
                    actions.push("force_close");
                }
                actions.push("discard");
            }
            _ => {}
        }
        let is_active = active == Some(&s.id) && s.state == SessionState::Running;
        let lifecycle = match s.lifecycle() {
            // Suspendida cuyos procesos ya no existen (aún sin pasar por el vigilante): huérfana.
            Lifecycle::Suspended
                if s.state == SessionState::Suspended && !recoverable && note.as_deref() == Some("El proceso del juego ya no existe.") =>
            {
                Lifecycle::Orphaned
            }
            l => l,
        };
        SessionView {
            qrx: self.qrx_view(&s),
            lifecycle,
            resume_stage: s.resume_stage(),
            recoverable,
            recover_note: note,
            game_installed: installed,
            emulator,
            active: is_active,
            actions,
            live: None,
            resume_median_ms: None,
            session: s,
        }
    }

    pub(crate) async fn quick_resume_state(self: &Arc<Self>) -> ApiResult {
        let me = Arc::clone(self);
        let root = self.dirs.root.clone();
        let (views, m) = blocking(move || (me.session_views(), nova_memory::sample(&root))).await?;
        let views = views?;
        let suspended: Vec<&SessionView> =
            views.iter().filter(|v| v.session.tier == SessionTier::Qr1 && v.session.state == SessionState::Suspended).collect();
        let native = suspended.len();
        let sum = |f: &dyn Fn(&LiveMem) -> Option<u64>| -> Option<u64> { suspended.iter().map(|v| v.live.as_ref().and_then(f)).sum() };
        let pressure = {
            let (cu, cl) = m.enforced_commit();
            preflight::pressure(cu, cl, m.ram_available_bytes, m.ram_total_bytes)
        };
        let active = views.iter().find(|v| v.active).map(|v| v.session.id.to_string());
        let headroom = {
            let (u, l) = m.enforced_commit();
            l.zip(u).map(|(l, u)| l.saturating_sub(u))
        };
        self.push_commit_sample(&m);
        // Capacidad para suspender el juego activo y abrir otro (sin conocer cuál: reserva de
        // política). El Switcher la muestra; la decisión real se repite con el juego concreto.
        let (cu, cl) = m.enforced_commit();
        let capacity = admission::assess(&AdmissionInput {
            ram_total: m.ram_total_bytes,
            ram_available: m.ram_available_bytes,
            commit_used: cu,
            commit_limit: cl,
            commit_growth: m.commit_growth(),
            launch_reserve: preflight::DEFAULT_LAUNCH_RESERVE,
            reserve_basis: "reserva de política (juego aún no elegido)".into(),
            trend_per_min: self.commit_trend_per_min(),
            suspended: self.suspended_loads(None),
            profile: self.resource_profile(),
        });
        let nova_commit: Option<u64> = {
            // Consumo propio de NOVA (agente + interfaz), solo informativo: ya está dentro del
            // commit del sistema y no se vuelve a sumar.
            let snap = self.platform.snapshot();
            snap.iter()
                .filter(|p| matches!(p.name.to_ascii_lowercase().as_str(), "nova-agent.exe" | "nova-hub.exe" | "nova-agent" | "nova-hub"))
                .map(|p| self.platform.memory(p.pid).map(|x| x.private))
                .sum()
        };
        Ok(json!({
            "sessions": views,
            "active_session_id": active,
            "native_suspended": native,
            "max_native_suspended": self.max_native_suspended(),
            "memory": m,
            "pressure": pressure,
            "platform": self.platform.name(),
            "policy": {
                "mode": if self.max_native_suspended().is_some() { "MANUAL" } else { "AUTO" },
                "ceiling": preflight::AUTO_CEILING,
                "deep": self.deep_suspend(),
                "commit_headroom_bytes": headroom,
                "safety_margin_bytes": self.resource_profile().safety_margin(),
                "profile": self.resource_profile().key(),
                "default_launch_reserve_bytes": preflight::DEFAULT_LAUNCH_RESERVE,
            },
            "suspended_totals": {
                "working_set": sum(&|l| l.working_set),
                "private_ws": sum(&|l| l.private_ws),
                "commit": sum(&|l| l.commit),
                "vram_dedicated": sum(&|l| l.vram_dedicated),
                "gpu_shared": sum(&|l| l.gpu_shared),
                "cpu_ms": sum(&|l| l.cpu_ms_while_suspended),
            },
            "capacity": capacity,
            "commit_trend_per_min": self.commit_trend_per_min(),
            "nova_commit_bytes": nova_commit,
        }))
    }

    // ------------------------------------------------------------ planificación

    /// Nivel de Quick Resume para un lanzamiento nuevo. Devuelve también el perfil de emulador.
    pub(crate) fn plan_tier(&self, g: &Game) -> (SessionTier, Option<EmuProfile>, Option<String>) {
        let blocked = self.suspend_block(g);
        let found = if blocked.is_none() { emulators::detect(&g.launch) } else { None };
        let input = qrx::StrategyInput { blocked, emulator: found.as_ref().map(|(a, p)| (a.label().to_string(), a.readiness(p))) };
        let st = qrx::select_strategy(&input);
        let profile = found.map(|(_, p)| p).filter(|_| st.tier == SessionTier::QrE);
        (st.tier, profile, st.note)
    }

    /// Motivo por el que este juego no se suspende, si lo hay.
    fn suspend_block(&self, g: &Game) -> Option<String> {
        if let Some(c) = g.compat.as_ref().filter(|c| c.level == CompatLevel::Blocked) {
            let why = c.reasons.join(", ");
            return Some(format!("No compatible con Quick Resume ({why}). Se abre de forma normal y nunca se suspende."));
        }
        if let Ok(Some(reason)) = self.with_db(|db| db.settings().get(&setting_blocked(&g.id))) {
            if !reason.starts_with(LEGACY_VERIFY_BLOCK) {
                return Some(reason);
            }
        }
        let a = qr_compat::assess(&self.compat_history(&g.id));
        a.blocks.then(|| format!("{}: {} Se abre de forma normal; pulsa «Volver a evaluar» para intentarlo de nuevo.", a.label, a.reason))
    }

    // ------------------------------------------------------------ lanzar

    /// Lanza (o recupera) un juego. Si ya tiene una sesión viva, la reutiliza.
    pub(crate) async fn launch_game(self: &Arc<Self>, id: GameId) -> ApiResult {
        let _op = self.qr_op.lock().await;
        self.launch_locked(id).await
    }

    async fn launch_locked(self: &Arc<Self>, id: GameId) -> ApiResult {
        let g = self.with_db(|db| db.library().get(&id))?;
        if let Some(s) = self.with_db(|db| db.sessions().live_for_game(&id))? {
            return match s.state {
                SessionState::Running => self.focus(&s).await,
                SessionState::Launching => Ok(json!({ "action": "launching", "session_id": s.id })),
                SessionState::Suspended => self.resume_locked(s).await,
                SessionState::Saved => self.restore_qre_locked(s).await,
                _ => Err(ApiError::new("BUSY", format!("{} está cambiando de estado; espera un momento.", s.game_name))),
            };
        }
        if !g.install_state.playable() {
            return Err(ApiError::new(
                "NOT_INSTALLED",
                match g.install_state {
                    InstallState::PathMissing => "No se encuentra la carpeta del juego. Revisa la instalación en su launcher.",
                    InstallState::Installing => "El juego se está instalando. Podrás jugar cuando termine.",
                    InstallState::Unknown => "Su launcher no da información fiable sobre la instalación. Ábrelo en su launcher.",
                    InstallState::Unavailable => "Este juego ya no aparece en la biblioteca de tu cuenta.",
                    _ => "El juego no está instalado.",
                },
            ));
        }
        let (tier, profile, note) = self.plan_tier(&g);
        let mut s = Session::new(SessionRepo::new_id(), g.id.clone(), g.name.clone(), tier, now());
        s.install_path = g.install_path.clone();
        s.boot_time = Some(self.platform.boot_time());
        s.detail = note;
        let spec = match &profile {
            Some(p) => {
                s.emu_json = serde_json::to_string(p).ok();
                let adapter = emulators::adapters().into_iter().find(|a| a.id() == p.adapter);
                match adapter {
                    Some(a) => a.launch_spec(p, &self.session_dir(&s.id), None),
                    None => g.launch.clone(),
                }
            }
            None => g.launch.clone(),
        };
        self.with_db(|db| db.sessions().insert(&s))?;
        self.refresh_live_count();
        let outcome = blocking(move || nova_launcher::launch(&spec)).await?;
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                s.detail = Some(format!("No se pudo lanzar: {e}"));
                self.set_state(&mut s, SessionState::Ended, None)?;
                return Err(ApiError::new("LAUNCH_FAILED", e.to_string()));
            }
        };
        tracing::info!(game = %id, ?outcome, tier = ?tier, "juego lanzado");
        self.with_db(|db| db.library().record_played(&id, now()))?;
        self.emit(Event::GameLaunched { id: id.to_string() });
        self.emit(Event::LibraryChanged);
        let root = match outcome {
            nova_launcher::LaunchOutcome::Spawned { pid } => Some(pid),
            nova_launcher::LaunchOutcome::Delegated => None,
        };
        let delegated = root.is_none();
        if root.is_none() && specific_dir(&s).is_none() {
            // Ni proceso propio ni carpeta fiable: no hay forma segura de identificar el juego.
            s.detail = Some("El juego se abrió, pero NOVA no puede identificar su proceso (sin carpeta de instalación propia). Esta partida no tendrá Quick Resume.".into());
            self.set_state(&mut s, SessionState::Ended, None)?;
            return Ok(json!({ "action": "launched_untracked", "session_id": s.id, "delegated": true }));
        }
        self.spawn_discovery(s.id.clone(), root);
        Ok(json!({ "action": "launched", "session_id": s.id, "tier": tier, "delegated": delegated }))
    }

    fn spawn_discovery(self: &Arc<Self>, id: SessionId, root: Option<u32>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let deadline = Instant::now() + DISCOVERY_TIMEOUT;
            loop {
                tokio::time::sleep(Duration::from_millis(700)).await;
                let _op = me.qr_op.lock().await;
                let Ok(mut s) = me.load_session(&id) else { return };
                if s.state != SessionState::Launching {
                    return;
                }
                let p = Arc::clone(&me.platform);
                let probe = s.clone();
                let found = blocking(move || {
                    let snap = p.snapshot();
                    let tree = current_tree(p.as_ref(), &snap, &probe, root);
                    let ac = nova_restore::compat::anticheat_for_game(&snap, &tree);
                    (tree, ac)
                })
                .await;
                let Ok((tree, ac)) = found else { return };
                if !tree.is_empty() {
                    let main = tree.last().map(|p| format!("{} (PID {})", p.name, p.pid)).unwrap_or_default();
                    s.processes = to_procs(&tree, &HashMap::new());
                    if s.tier != SessionTier::Qr0 && !ac.is_empty() {
                        s.tier = SessionTier::Qr0;
                        s.detail = Some(format!("Anticheat en ejecución ({}): este juego no se suspenderá.", ac.join(", ")));
                    }
                    if let Ok(mut a) = me.active.lock() {
                        *a = Some(s.id.clone());
                    }
                    let note = format!("Proceso del juego encontrado: {main}");
                    let _ = me.set_state(&mut s, SessionState::Running, Some(&note));
                    return;
                }
                if Instant::now() >= deadline {
                    s.detail = Some("NOVA no encontró el proceso del juego en 3 minutos; esta partida no tendrá Quick Resume.".into());
                    let _ = me.set_state(&mut s, SessionState::Ended, None);
                    return;
                }
            }
        });
    }

    /// Lleva al frente un juego que ya está en marcha («Ir al juego» / «Traer al frente»). Igual
    /// que al reanudar: localiza y valida la ventana, la restaura, pide el primer plano y, si el
    /// agente no tiene permiso, devuelve `activation` para que la interfaz lo pida.
    async fn focus(self: &Arc<Self>, s: &Session) -> ApiResult {
        let p = Arc::clone(&self.platform);
        let pids = s.pids();
        let hint = s.main_hwnd.map(|h| h as isize);
        let confirm = self.window_mode(s.game_id.as_ref()).focus_confirm();
        let me = Arc::clone(self);
        let mut sess = s.clone();
        let (sess, w, thawed) = blocking(move || {
            // Red de seguridad: si NOVA suspendió este juego y alguno de sus procesos sigue
            // congelado (por ejemplo, porque una lectura errónea lo dio por reanudado), se reanuda
            // antes de buscar la ventana. Un juego congelado no puede restaurar su ventana.
            let thawed = if sess.suspend_ms.is_some() { thaw_leftovers(p.as_ref(), &sess) } else { Vec::new() };
            if !thawed.is_empty() {
                tracing::warn!(session = %sess.id, pids = ?thawed, "el juego seguía congelado por NOVA: se reanuda antes de traerlo al frente");
                me.window_stage(
                    &mut sess,
                    ResumeStage::ProcessResumed,
                    &format!("El juego seguía congelado; NOVA reanudó {} proceso(s) antes de traerlo al frente", thawed.len()),
                );
            }
            // Ventanas que siguieran ocultas (p. ej., tras una reanudación externa): se muestran.
            if !sess.hidden_windows.is_empty() {
                let saved = std::mem::take(&mut sess.hidden_windows);
                let alive = alive_pids(p.as_ref(), &sess);
                let rep = unhide_windows(p.as_ref(), &saved, &alive, Duration::ZERO);
                me.window_stage(&mut sess, ResumeStage::WindowRestoring, &format!("Mostrando de nuevo {} ventana(s) que NOVA había ocultado", rep.shown));
            }
            // Recién descongelado, Windows puede tardar en volver a mostrar su ventana.
            let wait = if thawed.is_empty() || hint.is_none() { NO_WINDOW_GRACE } else { RESUME_WINDOW_TIMEOUT };
            let never = AtomicBool::new(false);
            let main = main_proc(&sess).map(|m| m.pid);
            let w = recover_window(p.as_ref(), &pids, main, hint, wait, confirm, &never, &mut |st, note| me.window_stage(&mut sess, st, note));
            (sess, w, thawed)
        })
        .await?;
        let mut s = sess;
        if !thawed.is_empty() {
            s.cpu_time_at_suspend_ms = None;
            s.resident_ram_freed_bytes = None;
            s.last_resumed_at = Some(now());
            let _ = self.store(&s, Some(s.state), Some("El juego seguía congelado tras una suspensión: NOVA lo reanudó"));
        }
        if let Some(win) = w.window {
            s.main_hwnd = Some(win.hwnd as i64);
        }
        tracing::info!(session = %s.id, hwnd = ?w.window.map(|x| x.hwnd), stage = w.stage.key(), set_foreground = ?w.attempt.map(|a| a.accepted), win_error = ?w.attempt.map(|a| a.error), "ir al juego");
        let focused = w.stage == ResumeStage::ForegroundConfirmed;
        if focused && s.detail.as_deref() == Some(BACKGROUND_MSG) {
            s.detail = None;
        }
        self.window_stage(&mut s, w.stage, if focused { "La ventana del juego está en primer plano" } else { "Primer plano solicitado" });
        if let Ok(mut a) = self.active.lock() {
            *a = Some(s.id.clone());
        }
        Ok(json!({ "action": "focused", "session_id": s.id, "focused": focused, "stage": w.stage, "activation": activation_of(&s, &w) }))
    }

    /// `session_focus`: «Traer al frente» desde la interfaz.
    pub(crate) async fn focus_session(self: &Arc<Self>, id: SessionId) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let s = self.load_session(&id)?;
        if s.state != SessionState::Running {
            return Err(ApiError::new("INVALID_STATE", format!("{} no está en marcha.", s.game_name)));
        }
        self.focus(&s).await
    }

    /// `session_focus_report`: la interfaz informa de su intento de activar la ventana. El agente
    /// **no se fía del informe**: lee el primer plano real y decide FOREGROUND_CONFIRMED o
    /// BACKGROUND_ACTIVE. El informe solo se registra para diagnóstico.
    pub(crate) async fn focus_report(self: &Arc<Self>, id: SessionId, ui: Value) -> ApiResult {
        let mut s = self.load_session(&id)?;
        if s.state != SessionState::Running {
            return to_json(self.view_of(s, None));
        }
        let p = Arc::clone(&self.platform);
        let pids = s.pids();
        // La activación puede tardar en reflejarse (más en «Activación controlada»: cambio de modo
        // de la pantalla completa exclusiva).
        let confirm = self.window_mode(s.game_id.as_ref()).focus_confirm();
        let fg = blocking(move || {
            let until = Instant::now() + confirm;
            loop {
                let fg = p.foreground_pid();
                if window::foreground_is_game(fg, &pids) || Instant::now() >= until {
                    return fg;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
        .await?;
        let confirmed = window::foreground_is_game(fg, &s.pids());
        tracing::info!(session = %s.id, game = %s.game_name, fg_pid = ?fg, confirmed, ui = %ui, "activación desde la interfaz");
        let ui_txt = ui_summary(&ui);
        if confirmed {
            if s.detail.as_deref() == Some(BACKGROUND_MSG) {
                s.detail = None;
            }
            self.window_stage(
                &mut s,
                ResumeStage::ForegroundConfirmed,
                &format!("Ventana en primer plano (confirmado por el agente). {ui_txt}"),
            );
        } else {
            s.detail = Some(BACKGROUND_MSG.into());
            self.window_stage(
                &mut s,
                ResumeStage::BackgroundActive,
                &format!(
                    "Windows no puso el juego en primer plano (primer plano: PID {}). {ui_txt}",
                    fg.map(|p| p.to_string()).unwrap_or_else(|| "ninguno".into())
                ),
            );
        }
        if let Ok(mut a) = self.active.lock() {
            *a = Some(s.id.clone());
        }
        to_json(self.view_of(s, None))
    }

    // ------------------------------------------------------------ suspender

    pub(crate) async fn suspend_session(self: &Arc<Self>, id: SessionId) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let s = self.load_session(&id)?;
        self.suspend_locked(s, None, None).await
    }

    /// `freeing`: sesión suspendida que se va a reanudar justo después (no cuenta para el límite).
    /// `next`: juego que se abrirá a continuación (para reservar su memoria comprometida medida).
    async fn suspend_locked(self: &Arc<Self>, mut s: Session, freeing: Option<&SessionId>, next: Option<&GameId>) -> ApiResult {
        if s.state != SessionState::Running {
            return Err(ApiError::new("INVALID_STATE", format!("{} no está en marcha.", s.game_name)));
        }
        match s.tier {
            SessionTier::Qr0 => {
                return Err(ApiError::new(
                    "QR0",
                    s.detail.clone().unwrap_or_else(|| format!("{} no es compatible con Quick Resume.", s.game_name)),
                ))
            }
            SessionTier::QrE => return self.save_qre_locked(s).await,
            SessionTier::Qr1 => {}
        }
        let game = self.game_opt(s.game_id.as_ref());
        let mut anticheat: Vec<String> = game
            .as_ref()
            .and_then(|g| g.compat.as_ref())
            .map(|c| c.reasons.iter().filter_map(|r| r.strip_prefix("ANTICHEAT:").map(str::to_string)).collect())
            .unwrap_or_default();
        let native_suspended = self
            .with_db(|db| db.sessions().list_live())?
            .iter()
            .filter(|x| x.tier == SessionTier::Qr1 && x.state == SessionState::Suspended && Some(&x.id) != freeing)
            .count();
        let max = self.max_native_suspended();
        let (launch_reserve, reserve_basis) = self.launch_reserve(next, freeing.is_some());
        let deep = self.deep_suspend();
        let profile = self.resource_profile();
        let user_blocked =
            s.game_id.as_ref().is_some_and(|g| matches!(self.with_db(|db| db.settings().get(&setting_never(g))), Ok(Some(_))));
        let (p, probe, root) = (Arc::clone(&self.platform), s.clone(), self.dirs.root.clone());
        let known_ac = !anticheat.is_empty();
        let suspended = self.suspended_loads(freeing);
        let trend = self.commit_trend_per_min();
        let (tree, mut input, m, low_ac, base) = blocking(move || {
            let snap = p.snapshot();
            let tree = current_tree(p.as_ref(), &snap, &probe, None);
            // Hilos ya suspendidos antes de NOVA (línea base): se guarda en la sesión antes de
            // tocar nada, para que una recuperación tras un cierre inesperado sepa qué deshacer.
            let base: HashMap<u32, u32> =
                p.threads(&tree.iter().map(|t| t.pid).collect::<Vec<_>>()).into_iter().map(|(k, v)| (k, v.suspended)).collect();
            let signals = nova_restore::compat::process_signals(&snap, &tree);
            // Solo las señales que bloquean (certeza alta o media), con su evidencia.
            let ac: Vec<String> = if nova_restore::compat::blocking_vendors(&signals).is_empty() {
                Vec::new()
            } else {
                vec![nova_restore::compat::describe(&signals.iter().filter(|x| x.certainty.blocks()).cloned().collect::<Vec<_>>())]
            };
            // Certeza baja (servicios de anticheat instalados en el sistema, multijugador competitivo
            // sin anticheat confirmado): no bloquea, pero queda registrado con su evidencia.
            let low_ac = if ac.is_empty() {
                let installed = nova_restore::compat::installed_ac_services();
                let mut low: Vec<_> = signals.iter().filter(|x| !x.certainty.blocks()).cloned().collect();
                low.extend(nova_restore::compat::service_signals(installed.iter().map(String::as_str)));
                (!low.is_empty()).then(|| nova_restore::compat::describe(&low))
            } else {
                None
            };
            // Con anticheat ni siquiera se piden permisos de suspensión sobre el juego.
            let access =
                if ac.is_empty() && !known_ac { tree.iter().map(|t| (t.pid, p.check_access(t.pid))).collect() } else { Vec::new() };
            let m = nova_memory::sample(&root);
            let input = PreflightInput {
                game_name: probe.game_name.clone(),
                anticheat: ac,
                tree_size: tree.len(),
                tree_names: tree.iter().map(|t| t.name.clone()).collect(),
                access,
                native_suspended,
                max_native_suspended: max,
                launch_reserve,
                reserve_basis,
                commit_used: m.enforced_commit().0,
                commit_limit: m.enforced_commit().1,
                ram_available: m.ram_available_bytes,
                ram_total: m.ram_total_bytes,
                commit_growth: m.commit_growth(),
                trend_per_min: trend,
                suspended,
                user_blocked,
                profile,
            };
            (tree, input, m, low_ac, base)
        })
        .await?;
        self.push_commit_sample(&m);
        anticheat.append(&mut input.anticheat);
        anticheat.sort();
        anticheat.dedup();
        input.anticheat = anticheat;
        if let Err(block) = preflight::evaluate(&input) {
            if PERMISSION_BLOCKS.contains(&block.code) {
                // Error de permisos: no se suspende en esta sesión, pero no se bloquea el juego.
                s.tier = SessionTier::Qr0;
                s.detail =
                    Some(format!("Error de permisos: {} NOVA lo volverá a comprobar la próxima vez que abras el juego.", block.message));
                if let Some(g) = &s.game_id {
                    let mut a = Attempt::new(now(), Some(s.id.as_str().to_string()), Outcome::PermissionError, block.message.clone());
                    a.kind = Some(block.code.to_string());
                    self.record_attempt(g, a);
                }
                self.store(&s, Some(s.state), Some(&format!("Sin suspender: {}", block.code)))?;
            } else if PERMANENT_BLOCKS.contains(&block.code) {
                s.tier = SessionTier::Qr0;
                s.detail = Some(block.message.clone());
                if let Some(g) = &s.game_id {
                    let _ = self.with_db(|db| db.settings().set(&setting_blocked(g), &block.message));
                }
                self.store(&s, Some(s.state), Some(&format!("Bloqueado: {}", block.code)))?;
            } else {
                self.with_db(|db| {
                    db.sessions().event(&s.id, None, None, Some(&format!("Suspensión rechazada: {}", block.message)), now())
                })?;
            }
            let err = ApiError::new(block.code, block.message);
            return Err(match block.candidate {
                Some(c) => err.with_data(json!({ "close_candidate": c })),
                None => err,
            });
        }
        // Capacidad ajustada o no medible: se permite, pero queda dicho.
        let admission_note = {
            let a = admission::assess(&input.admission_input());
            match a.capacity {
                admission::Capacity::Tight | admission::Capacity::Unknown => Some(a.reasons.join(" ")),
                _ => None,
            }
        };

        s.processes = to_procs(&tree, &base);
        self.set_state(&mut s, SessionState::Capturing, Some(&format!("Suspendiendo {} proceso(s)", tree.len())))?;

        let ctl = Arc::clone(&self.controller);
        let ids = tree::ids(&tree);
        let pids: Vec<u32> = tree.iter().map(|t| t.pid).collect();
        let mode = self.window_mode(s.game_id.as_ref());
        let others = self.others_suspended(&s.id);
        let result = blocking(move || {
            let t0 = Instant::now();
            // Antes de minimizar: Windows ya recorta algo al hacerlo.
            let ram_before = if deep { nova_memory::retained_ram() } else { None };
            let p = ctl.platform();
            // RAM residente ANTES de minimizar: Windows recorta parte del working set al minimizar
            // una ventana, así que medir después ocultaría parte de la reducción real.
            let pre: Option<Vec<_>> = pids.iter().map(|pid| p.memory(*pid)).collect();
            let ws_pre: Option<u64> = pre.as_ref().map(|v| v.iter().map(|m| m.working_set).sum());
            let pws_pre: Option<u64> = pre.as_ref().and_then(|v| v.iter().map(|m| m.private_ws).sum());
            // Memoria GPU del juego (solo informativa: suspender no la libera).
            let gpu = nova_memory::gpu::usage_of(&pids);
            let devices = p.device_fingerprint();
            let windows = p.windows_of(&pids);
            // Ventana principal antes de minimizarla: al reanudar se busca primero esa.
            let main_hwnd = pick_main_window(&p.candidate_windows(&pids), &pids, pids.last().copied(), None).map(|w| w.hwnd as i64);
            // Ventanas que se ocultarán de Alt+Tab y de la barra de tareas, con su estado original
            // (se lee ahora, antes de minimizarlas).
            // «Activación controlada»: solo se minimizan (menos cambios en la ventana del juego).
            let plan = if mode.hides_on_suspend() { plan_hide(p.as_ref(), &pids, main_hwnd.map(|h| h as isize)) } else { Vec::new() };
            for w in &windows {
                // Un juego congelado no puede soltar el «siempre encima»: se le quita antes.
                p.drop_topmost(*w);
                p.minimize(*w);
            }
            if !windows.is_empty() {
                // Deja que el juego procese la minimización antes de congelarlo.
                std::thread::sleep(Duration::from_millis(300));
            }
            // Se ocultan ANTES de congelar: un juego congelado ya no puede procesar «ocultar».
            let (hidden, not_hidden) = hide_windows(p.as_ref(), plan);
            let r = ctl
                .suspend_tree(&ids, deep)
                .map(|rc| (rc, ram_before, gpu, ws_pre, pws_pre, devices, main_hwnd, t0.elapsed().as_millis() as u64));
            if r.is_err() {
                // La suspensión falló: el juego sigue en marcha y sus ventanas vuelven a verse.
                let rep = unhide_windows(p.as_ref(), &hidden, &pids, Duration::ZERO);
                tracing::info!(shown = rep.shown, skipped = rep.skipped, "suspensión fallida: ventanas visibles de nuevo");
                for w in windows {
                    if p.restore_focus(w) {
                        break;
                    }
                }
            }
            // Evidencia del fallo (tomada antes del rollback), solo para el registro.
            let failure = if r.is_err() { ctl.take_failure_report() } else { None };
            (r.map(|x| (x, hidden, not_hidden)), failure)
        })
        .await?;
        let (result, failure) = result;

        match result {
            Ok(((rc, ram_before, gpu, ws_pre, pws_pre, devices, main_hwnd, ms), hidden, not_hidden)) => {
                s.main_hwnd = main_hwnd;
                tracing::info!(
                    session = %s.id,
                    hidden = ?hidden.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
                    not_hidden = ?not_hidden.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
                    "suspensión: ventanas ocultas de Alt+Tab y de la barra de tareas"
                );
                let hide_note = match (hidden.len(), not_hidden.len()) {
                    (0, 0) if !mode.hides_on_suspend() => {
                        " Activación controlada: ventanas minimizadas, sin ocultarlas de Alt+Tab.".to_string()
                    }
                    (0, 0) => String::new(),
                    (h, 0) => format!(" {h} ventana(s) oculta(s) de Alt+Tab y de la barra de tareas."),
                    (h, n) => format!(" {h} ventana(s) oculta(s) de Alt+Tab y de la barra de tareas; {n} no se pudo ocultar (el juego no lo procesó a tiempo)."),
                };
                s.hidden_windows = hidden;
                s.window_stage = None;
                let ws_before = ws_pre.unwrap_or(rc.working_set_before).max(rc.working_set_before);
                let trimmed = rc.working_set_after.map(|after| ws_before.saturating_sub(after));
                let pws_before = match (pws_pre, rc.private_ws_before) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                s.private_ws_before = pws_before;
                s.private_ws_after = rc.private_ws_after;
                s.cpu_time_at_suspend_ms = rc.cpu_time_ms;
                s.devices_fp = devices;
                s.vram_bytes = gpu.map(|g| g.dedicated);
                s.gpu_shared_bytes = gpu.map(|g| g.shared);
                s.processes = to_procs(&tree, &rc.baseline_suspended);
                attach_kernel_pending(&mut s.processes, &rc.pending_kernel);
                // Excepción controlada: muestras completas en el diagnóstico de la sesión; en el
                // registro, una línea.
                let kernel_note = match &rc.kernel_wait {
                    Some(kw) => {
                        let diag = self.write_diagnostic(&s.id, "kernel-wait-accepted", kw);
                        let who: Vec<String> = rc
                            .pending_kernel
                            .iter()
                            .map(|t| {
                                format!(
                                    "TID {} de {} ({}, contador {}→{})",
                                    t.tid,
                                    proc_role(&tree, t.pid),
                                    t.wait_reason_name,
                                    t.suspend_count_before,
                                    t.suspend_count
                                )
                            })
                            .collect();
                        tracing::warn!(
                            session = %s.id,
                            game = %s.game_name,
                            pending = ?rc.pending_kernel.iter().map(|t| (t.pid, t.tid)).collect::<Vec<_>>(),
                            samples = kw.samples.len(),
                            kernel_wait_ms = ?rc.timings.kernel_wait_ms,
                            diagnostic = ?diag,
                            "suspensión aceptada por la excepción controlada (suspensión pendiente en el núcleo)"
                        );
                        if who.is_empty() {
                            " Verificada en la observación adicional (todos los hilos llegaron a suspenderse).".to_string()
                        } else {
                            format!(
                                " Excepción controlada: {} con la suspensión pendiente en el núcleo (sin CPU ni cambios de contexto durante {} ms; quedarán detenidos si despiertan).",
                                who.join("; "),
                                rc.timings.kernel_wait_ms.unwrap_or(0)
                            )
                        }
                    }
                    None => String::new(),
                };
                if let Some(g) = &s.game_id {
                    let outcome = if rc.pending_kernel.is_empty() { Outcome::Suspended } else { Outcome::SuspendedKernelWait };
                    let mut a =
                        Attempt::new(now(), Some(s.id.as_str().to_string()), outcome, format!("suspendido y verificado en {ms} ms"));
                    a.threads = rc.pending_kernel.iter().map(|t| t.tid).collect();
                    if let Some(t) = rc.pending_kernel.first() {
                        let (name, role) = proc_name_role(&tree, t.pid);
                        a.process = Some(name);
                        a.process_role = Some(role.into());
                        a.pid = Some(t.pid);
                    }
                    self.record_attempt(g, a);
                }
                s.captured_at = Some(now());
                s.working_set_bytes = Some(ws_before);
                // Lo recortado no está libre todavía: la cifra llega unos segundos después.
                s.resident_ram_freed_bytes = None;
                s.committed_bytes = Some(rc.committed);
                s.suspend_ms = Some(ms);
                s.deep = deep;
                s.detail = None;
                if let Some(g) = &s.game_id {
                    self.note_peak_commit(g, rc.committed);
                }
                self.record(Measurement {
                    game_id: s.game_id.clone(),
                    session_id: s.id.clone(),
                    kind: "SUSPEND".into(),
                    at: now(),
                    duration_ms: ms,
                    deep,
                    working_set: Some(ws_before),
                    working_set_after: rc.working_set_after,
                    commit_bytes: Some(rc.committed),
                    vram_bytes: s.vram_bytes,
                    gpu_shared_bytes: s.gpu_shared_bytes,
                    responsive: None,
                    render_ms: None,
                    detail: (!rc.trim_failed.is_empty()).then(|| format!("recorte rechazado en PID {:?}", rc.trim_failed)),
                    private_ws: pws_before,
                    private_ws_after: rc.private_ws_after,
                });
                let trimmed_txt = match trimmed {
                    Some(f) => mib(f),
                    None if deep => "no medida".into(),
                    None => "no se recortó (suspensión ligera)".into(),
                };
                let private_txt = match (pws_before, rc.private_ws_after) {
                    (Some(b), Some(a)) => format!(" Privada residente {} → {}.", mib(b), mib(a)),
                    (Some(b), None) => format!(" Privada residente {} (después: no medida).", mib(b)),
                    _ => " Privada residente: no disponible.".into(),
                };
                let trim_txt = if rc.trim_failed.is_empty() {
                    String::new()
                } else {
                    format!(" Windows rechazó el recorte en {} proceso(s).", rc.trim_failed.len())
                };
                let note = format!(
                    "Suspendido en {ms} ms: {} proceso(s). RAM residente {} → recortada del juego {trimmed_txt}.{private_txt}{trim_txt} Comprometida (sin cambios): {}. VRAM dedicada (retenida): {}. GPU compartida: {}.{}",
                    rc.suspended.len(),
                    mib(ws_before),
                    mib(rc.committed),
                    s.vram_bytes.map(mib).unwrap_or_else(|| "no medida".into()),
                    s.gpu_shared_bytes.map(mib).unwrap_or_else(|| "no medida".into()),
                    admission_note.as_deref().map(|n| format!(" {n}")).unwrap_or_default()
                ) + &kernel_note
                    + &format!(
                        " Verificación: foto previa de hilos {}, llamadas {} ms, comprobación {} ms ({} lectura(s)){}.",
                        rc.timings.pre_snapshot_ms.map(|v| format!("{v} ms")).unwrap_or_else(|| "no disponible".into()),
                        rc.timings.suspend_calls_ms,
                        rc.timings.verify_ms,
                        rc.timings.verify_attempts,
                        rc.timings.kernel_wait_ms.map(|v| format!(", observación adicional {v} ms")).unwrap_or_default()
                    )
                    + &hide_note
                    + &low_ac
                    .as_deref()
                    .map(|d| format!(" Señales de anticheat de certeza baja (no bloquean; vigila si el juego se comporta mal al reanudar): {d}."))
                    .unwrap_or_default();
                if let Some(n) = &admission_note {
                    s.detail = Some(n.clone());
                }
                self.set_state(&mut s, SessionState::Suspended, Some(&note))?;
                self.measure_ram_freed(&s, ram_before, others);
                if let Ok(mut a) = self.active.lock() {
                    if a.as_ref() == Some(&s.id) {
                        *a = None;
                    }
                }
                to_json(self.view_of(s, None))
            }
            Err(e) => {
                let msg = e.to_string();
                if matches!(e, SuspendError::Gone { .. } | SuspendError::EmptyTree) {
                    s.detail = Some("El juego se cerró durante la suspensión.".into());
                    self.set_state(&mut s, SessionState::Running, None)?;
                    return Err(ApiError::new("SUSPEND_FAILED", s.detail.clone().unwrap_or(msg)));
                }
                // Diagnóstico completo (todas las muestras por hilo, excepción, rollback) en un
                // archivo de la sesión; en el registro y en el historial, un resumen.
                let diag = failure.as_ref().and_then(|rep| self.write_diagnostic(&s.id, "suspend-failure", rep));
                match &failure {
                    Some(rep) => {
                        let summary = failure_summary(rep, &tree);
                        let kw =
                            rep.kernel_wait.as_ref().and_then(|k| k.result.as_ref().err()).map(|r| format!("{}: {}", r.code, r.detail));
                        tracing::warn!(
                            session = %s.id,
                            game = %s.game_name,
                            error = %rep.error,
                            kind = rep.kind,
                            failed_pid = ?rep.failed_pid,
                            kernel_wait = ?kw,
                            rollback = ?rep.rollback.as_ref().map(rollback_text),
                            diagnostic = ?diag,
                            "suspensión no verificada"
                        );
                        let _ = self.with_db(|db| db.sessions().event(&s.id, None, None, Some(&summary), now()));
                    }
                    None => {
                        tracing::warn!(session = %s.id, error = %msg, "suspensión no verificada: la plataforma no entregó evidencia por hilo")
                    }
                }
                let attempt = attempt_from_failure(&e, failure.as_ref(), &tree, &s.id, diag);
                let sig = attempt.signature();
                let cause = attempt.cause.clone();
                let outcome = attempt.outcome;
                let assessment = s.game_id.as_ref().map(|g| self.record_attempt(g, attempt));
                let in_session = s.game_id.as_ref().map(|g| self.compat_history(g).same_in_session(s.id.as_str(), &sig)).unwrap_or(0);
                let confirmed = assessment.as_ref().is_some_and(|a| a.status == CompatStatus::ConfirmedIncompatible);

                if let SuspendError::RollbackFailed { pids } = &e {
                    // Recuperación incompleta. Solo se podrá reintentar sobre los procesos cuya
                    // reanudación FALLÓ (la llamada no restó nada). Los que se reanudaron y siguen
                    // suspendidos no se vuelven a reanudar: restaría una suspensión ajena.
                    let failed_calls: Vec<u32> = failure
                        .as_ref()
                        .and_then(|r| r.rollback.as_ref())
                        .map(|rb| rb.failed.iter().map(|f| f.0).collect())
                        .unwrap_or_else(|| pids.clone());
                    let detail = format!(
                        "Recuperación incompleta: {cause}. NOVA canceló la suspensión pero no pudo confirmar que {:?} volviera a su estado ({}). Quick Resume queda detenido para este juego hasta que lo vuelvas a evaluar.",
                        pids,
                        failure.as_ref().and_then(|r| r.rollback.as_ref()).map(rollback_text).unwrap_or_else(|| "sin datos".into())
                    );
                    s.tier = SessionTier::Qr0;
                    if failed_calls.is_empty() {
                        s.detail = Some(detail.clone());
                        self.set_state(&mut s, SessionState::Running, Some(&detail))?;
                    } else {
                        s.processes.retain(|p| failed_calls.contains(&p.pid));
                        s.tier = SessionTier::Qr1;
                        self.fail(&mut s, FailureKind::RestoreFailed, format!("{detail} Puedes reintentar la reanudación."))?;
                    }
                    return Err(ApiError::new("SUSPEND_FAILED", detail));
                }

                // Fallo con recuperación verificada: el juego sigue en marcha. Un fallo aislado no
                // lo marca como incompatible.
                let status_label = assessment.as_ref().map(|a| a.label.clone()).unwrap_or_else(|| "Suspensión fallida temporal".into());
                let detail = if confirmed {
                    s.tier = SessionTier::Qr0;
                    format!(
                        "{status_label}: {}. NOVA canceló la suspensión y reanudó el juego. No se volverá a suspender hasta que lo vuelvas a evaluar.",
                        assessment.as_ref().map(|a| a.reason.clone()).unwrap_or(cause.clone())
                    )
                } else if in_session >= qr_compat::SESSION_RETRY_LIMIT || outcome == Outcome::PermissionError {
                    s.tier = SessionTier::Qr0;
                    format!(
                        "{status_label}: {cause}. NOVA canceló la suspensión y reanudó el juego. No lo volverá a intentar en esta partida; lo intentará de nuevo la próxima vez que abras el juego."
                    )
                } else {
                    format!(
                        "{status_label}: {cause}. NOVA canceló la suspensión y reanudó el juego; sigue en marcha y puedes reintentarlo."
                    )
                };
                s.detail = Some(detail.clone());
                s.fault = Some(QrxFault::SuspendFailed);
                self.set_state(&mut s, SessionState::Running, Some(&detail))?;
                Err(ApiError::new("SUSPEND_FAILED", detail).with_data(json!({
                    "status": assessment.as_ref().map(|a| a.status),
                    "retry_possible": !confirmed,
                    "cancelled": true,
                })))
            }
        }
    }

    // ------------------------------------------------------------ reanudar (QR-1)

    pub(crate) async fn resume_session(self: &Arc<Self>, id: SessionId) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let s = self.load_session(&id)?;
        match (s.tier, s.state) {
            (SessionTier::QrE, _) => self.restore_qre_locked(s).await,
            _ => self.resume_locked(s).await,
        }
    }

    async fn resume_locked(self: &Arc<Self>, mut s: Session) -> ApiResult {
        let retry = s.state == SessionState::Failed && s.failure == Some(FailureKind::RestoreFailed);
        if s.tier != SessionTier::Qr1 || !(s.state == SessionState::Suspended || retry) {
            return Err(ApiError::new("INVALID_STATE", format!("{} no está suspendido.", s.game_name)));
        }
        let receipt = SuspendReceipt {
            suspended: proc_ids(&s),
            baseline_suspended: s.processes.iter().map(|p| (p.pid, p.baseline_suspended)).collect(),
            working_set_before: s.working_set_bytes.unwrap_or(0),
            working_set_after: None,
            committed: s.committed_bytes.unwrap_or(0),
            private_ws_before: s.private_ws_before,
            private_ws_after: s.private_ws_after,
            trim_failed: Vec::new(),
            cpu_time_ms: s.cpu_time_at_suspend_ms,
            pending_kernel: kernel_pending_of(&s),
            ..Default::default()
        };
        s.window_stage = None;
        self.set_state(&mut s, SessionState::Restoring, Some("Reanudando"))?;
        let ctl = Arc::clone(&self.controller);
        let cancel = Arc::clone(&self.cancel_wait);
        cancel.store(false, Ordering::SeqCst);
        let devices_then = s.devices_fp;
        let confirm = self.window_mode(s.game_id.as_ref()).focus_confirm();
        let me = Arc::clone(self);
        let t0 = Instant::now();
        // Etapa 1 (proceso) y etapa 2 (ventana) en un hilo de bloqueo; cada etapa se guarda y se
        // anuncia a la UI en cuanto ocurre.
        let res = blocking(move || {
            let p = ctl.platform();
            let fg_before = p.foreground_window().map(|w| w.0);
            // CPU consumida mientras estaba suspendido (debería ser 0): se mide antes de reanudar.
            let cpu_now: Option<u64> = receipt.suspended.iter().filter(|id| p.alive(id)).map(|id| p.cpu_time_ms(id)).sum();
            let cpu_while = cpu_now.zip(receipt.cpu_time_ms).map(|(n, b)| n.saturating_sub(b));
            let r = match ctl.resume(&receipt) {
                Ok(r) => r,
                Err(e) => return (s, Err(e)),
            };
            let threads_ms = t0.elapsed().as_millis() as u64;
            let pids: Vec<u32> = r.resumed.iter().map(|i| i.pid).collect();
            me.window_stage(&mut s, ResumeStage::ProcessResumed, &format!("Procesos reanudados en {threads_ms} ms ({} proceso(s))", pids.len()));
            // Si los dispositivos cambiaron mientras estaba congelado (mando desconectado y vuelto
            // a conectar), el juego se perdió el aviso: se le repite (idea de Scarlett).
            let nudged = match (devices_then, p.device_fingerprint()) {
                (Some(a), Some(b)) if a != b => Some(p.notify_devices_changed(&pids)),
                _ => None,
            };
            // Las ventanas que NOVA ocultó vuelven a Alt+Tab y a la barra de tareas (validadas:
            // mismo HWND, mismo proceso, proceso vivo y del juego).
            if !s.hidden_windows.is_empty() {
                let saved = std::mem::take(&mut s.hidden_windows);
                let rep = unhide_windows(p.as_ref(), &saved, &pids, Duration::ZERO);
                tracing::info!(session = %s.id, shown = rep.shown, skipped = rep.skipped, styles_changed = rep.styles_changed, "reanudación: ventanas visibles de nuevo");
                me.window_stage(
                    &mut s,
                    ResumeStage::WindowRestoring,
                    &format!(
                        "Mostrando de nuevo {} ventana(s) que NOVA ocultó al suspender{}",
                        rep.shown,
                        if rep.skipped > 0 { format!(" ({} ya no existía(n) y no se tocaron)", rep.skipped) } else { String::new() }
                    ),
                );
            }
            let hint = s.main_hwnd.map(|h| h as isize);
            // Si al suspender tenía ventana se espera a que vuelva (Windows la oculta mientras el juego
            // no atiende mensajes); si no la tenía, solo una búsqueda breve.
            let wait = if hint.is_some() { RESUME_WINDOW_TIMEOUT } else { NO_WINDOW_GRACE };
            let main = main_proc(&s).map(|m| m.pid);
            let w = recover_window(p.as_ref(), &pids, main, hint, wait, confirm, &cancel, &mut |st, note| me.window_stage(&mut s, st, note));
            tracing::info!(
                session = %s.id,
                game = ?s.game_id,
                pids = ?pids,
                starts = ?r.resumed.iter().map(|i| i.start).collect::<Vec<_>>(),
                hwnd = ?w.window.map(|x| x.hwnd),
                hwnd_pid = ?w.window.map(|x| x.pid),
                visible = ?w.window.map(|x| x.visible),
                iconic = ?w.window.map(|x| x.iconic),
                fg_before = ?fg_before,
                fg_after = ?w.attempt.and_then(|a| a.foreground),
                set_foreground = ?w.attempt.map(|a| a.accepted),
                win_error = ?w.attempt.map(|a| a.error),
                discovery_ms = ?w.discovery_ms,
                focus_ms = ?w.focus_ms,
                stage = w.stage.key(),
                "reanudación: ventana"
            );
            let total_ms = t0.elapsed().as_millis() as u64;
            (s, Ok(ResumeOutcome { report: r, window: w, threads_ms, total_ms, cpu_while, nudged }))
        })
        .await?;
        let (mut s, res) = res;
        match res {
            Ok(ResumeOutcome { report, window: w, threads_ms, total_ms, cpu_while, nudged }) => {
                let gone: Vec<u32> = report.gone.iter().map(|g| g.pid).collect();
                s.processes.retain(|p| !gone.contains(&p.pid));
                s.last_resumed_at = Some(now());
                s.cpu_time_at_suspend_ms = None;
                s.resident_ram_freed_bytes = None;
                s.vram_bytes = None;
                s.gpu_shared_bytes = None;
                s.resume_ms = Some(total_ms);
                if let Some(win) = w.window {
                    s.main_hwnd = Some(win.hwnd as i64);
                }
                let mut warn = Vec::new();
                if !gone.is_empty() {
                    warn.push(format!("{} proceso(s) auxiliares ya no existían", gone.len()));
                }
                if w.responsive == Some(false) {
                    warn.push("la ventana aún no responde".into());
                }
                if w.stage == ResumeStage::NoWindow && w.expected {
                    warn.push(format!("su ventana no volvió a aparecer en {} s", RESUME_WINDOW_TIMEOUT.as_secs()));
                }
                if w.cancelled {
                    warn.push("dejaste de esperar a su ventana (el juego ya está reanudado)".into());
                }
                if cpu_while.is_some_and(|c| c > 0) {
                    warn.push(format!("consumió {} ms de CPU mientras estaba suspendido", cpu_while.unwrap_or(0)));
                }
                s.detail = (!warn.is_empty()).then(|| format!("Reanudado, pero {}.", warn.join("; ")));
                let note = format!(
                    "Proceso reanudado en {threads_ms} ms ({} proceso(s)). Ventana: {}. Primer plano: {}. Responde: {}. CPU durante la suspensión: {}.{}",
                    report.resumed.len(),
                    match (w.window, w.discovery_ms) {
                        (Some(x), Some(ms)) => format!("0x{:X} (PID {}) encontrada a los {ms} ms{}", x.hwnd, x.pid, if w.restored { ", restaurada" } else { "" }),
                        (Some(x), None) => format!("0x{:X} (PID {})", x.hwnd, x.pid),
                        (None, _) => "ninguna".into(),
                    },
                    match w.stage {
                        ResumeStage::ForegroundConfirmed => format!("confirmado a los {} ms", w.focus_ms.unwrap_or(total_ms)),
                        ResumeStage::FocusRequested => format!(
                            "el agente no tiene permiso de Windows para cambiarlo (SetForegroundWindow {}, error {}): lo pide la interfaz",
                            if w.attempt.is_some_and(|a| a.accepted) { "aceptado" } else { "rechazado" },
                            w.attempt.map(|a| a.error).unwrap_or(0)
                        ),
                        ResumeStage::NoWindow => "sin ventana".into(),
                        other => other.key().to_lowercase(),
                    },
                    match (w.responsive, w.responsive_ms) {
                        (Some(true), Some(ms)) => format!("sí, a los {ms} ms"),
                        (Some(true), None) => "sí".into(),
                        (Some(false), _) => "no".into(),
                        (None, _) => "no comprobable".into(),
                    },
                    cpu_while.map(|c| format!("{c} ms")).unwrap_or_else(|| "no medida".into()),
                    nudged.map(|n| format!(" Los dispositivos cambiaron mientras estaba congelado: aviso repetido a {n} ventana(s).")).unwrap_or_default()
                );
                self.record(Measurement {
                    game_id: s.game_id.clone(),
                    session_id: s.id.clone(),
                    kind: "RESUME".into(),
                    at: now(),
                    duration_ms: total_ms,
                    deep: s.deep,
                    working_set: s.working_set_bytes,
                    working_set_after: None,
                    commit_bytes: s.committed_bytes,
                    vram_bytes: None,
                    gpu_shared_bytes: None,
                    responsive: w.responsive,
                    render_ms: None,
                    detail: Some(format!(
                        "hilos {threads_ms} ms; ventana {}; responde {}; primer plano {}",
                        w.discovery_ms.map(|m| format!("{m} ms")).unwrap_or_else(|| "—".into()),
                        w.responsive_ms.map(|m| format!("{m} ms")).unwrap_or_else(|| "—".into()),
                        w.stage.key()
                    )),
                    private_ws: s.private_ws_before,
                    private_ws_after: None,
                });
                s.window_stage = Some(w.stage);
                s.window_stage_at = Some(now());
                // Ciclo completo (suspender + reanudar verificados) para la clasificación.
                if let Some(g) = &s.game_id {
                    let mut a = Attempt::new(
                        now(),
                        Some(s.id.as_str().to_string()),
                        Outcome::Resumed,
                        format!("reanudado y verificado en {threads_ms} ms; ventana {}", w.stage.key()),
                    );
                    a.recovery_ms = Some(total_ms);
                    a.threads = s.processes.iter().flat_map(|p| p.kernel_pending.iter().map(|k| k.tid)).collect();
                    self.record_attempt(g, a);
                }
                for p in s.processes.iter_mut() {
                    p.kernel_pending.clear();
                }
                self.set_state(&mut s, SessionState::Running, Some(&note))?;
                if let Ok(mut a) = self.active.lock() {
                    *a = Some(s.id.clone());
                }
                // El renderizado se comprueba después, sin retrasar la vuelta al juego.
                self.validate_resume_later(&s, report.resumed.iter().map(|i| i.pid).collect(), t0, &w);
                let id = s.id.clone();
                let activation = activation_of(&s, &w);
                let mut v = to_json(self.view_of(s, Some(&id)))?;
                v["activation"] = activation;
                Ok(v)
            }
            Err(ResumeError::AllGone) => {
                self.s4_resume_failed(&s, "El proceso ya no existía al reanudar.");
                self.fail(
                    &mut s,
                    FailureKind::Lost,
                    "El juego se cerró mientras estaba suspendido; la sesión no se puede recuperar.".into(),
                )?;
                Err(ApiError::new("SESSION_LOST", "El juego se cerró mientras estaba suspendido; la sesión no se puede recuperar."))
            }
            Err(e) => {
                let msg = format!("Recuperación incompleta: no se pudo reanudar ({e}). Puedes reintentarlo.");
                if let Some(g) = &s.game_id {
                    let mut a = Attempt::new(now(), Some(s.id.as_str().to_string()), Outcome::RecoveryIncomplete, msg.clone());
                    a.kind = Some(match &e {
                        ResumeError::StillSuspended { .. } => "STILL_SUSPENDED".into(),
                        ResumeError::Failed { .. } => "RESUME_FAILED".into(),
                        ResumeError::AllGone => "ALL_GONE".into(),
                    });
                    if let ResumeError::StillSuspended { pid } | ResumeError::Failed { pid, .. } = &e {
                        a.pid = Some(*pid);
                        a.process = s.processes.iter().find(|p| p.pid == *pid).map(|p| p.name.clone());
                        a.process_role = Some(if s.processes.last().map(|p| p.pid) == Some(*pid) { "main" } else { "auxiliary" }.into());
                    }
                    self.record_attempt(g, a);
                }
                self.s4_resume_failed(&s, &msg);
                self.fail(&mut s, FailureKind::RestoreFailed, msg.clone())?;
                Err(ApiError::new("RESUME_FAILED", msg))
            }
        }
    }

    // ------------------------------------------------------------ QR-E

    pub(crate) fn emu_of(&self, s: &Session) -> Result<(Box<dyn emulators::EmulatorAdapter>, EmuProfile), ApiError> {
        let p: EmuProfile = s
            .emu_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .ok_or_else(|| ApiError::new("INTERNAL", "La sesión no tiene perfil de emulador."))?;
        let a = emulators::adapters()
            .into_iter()
            .find(|a| a.id() == p.adapter)
            .ok_or_else(|| ApiError::new("UNSUPPORTED", format!("No hay adaptador para {}.", p.adapter)))?;
        Ok((a, p))
    }

    async fn save_qre_locked(self: &Arc<Self>, mut s: Session) -> ApiResult {
        let (adapter, profile) = self.emu_of(&s)?;
        let label = adapter.label();
        self.set_state(&mut s, SessionState::Capturing, Some("Guardando estado del emulador"))?;
        let dir = self.session_dir(&s.id);
        let (p, ids) = (Arc::clone(&self.platform), proc_ids(&s));
        let store = self.checkpoint_store(&s.id);
        let (sid, gid, gname, adapter_id) =
            (s.id.to_string(), s.game_id.as_ref().map(|g| g.to_string()), s.game_name.clone(), adapter.id());
        let res = blocking(move || {
            let saved = adapter.save_state(&profile, &dir, QRE_SAVE_TIMEOUT)?;
            emulators::verify_state(&saved)?;
            // QR-P: copia verificada y manifiesto en el almacén de checkpoints. Si falla (p. ej.
            // sin espacio), el estado del emulador sigue siendo válido: se avisa, no se pierde.
            let env = crate::qrx::capture_environment(&profile);
            let durable = commit_checkpoint(&store, &saved, sid, gid, gname, adapter_id, env);
            if let Ok(emulators::QuitRequest::CloseWindow) = adapter.request_quit(&profile) {
                // Sin orden de salida en su canal (PCSX2): cierre ordenado de sus ventanas, solo a
                // los procesos que siguen siendo los de la sesión (identidad comprobada).
                let pids: Vec<u32> = ids.iter().filter(|id| p.alive(id)).map(|id| id.pid).collect();
                if !pids.is_empty() {
                    p.request_close(&pids);
                }
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut exited = false;
            while Instant::now() < deadline {
                if !ids.iter().any(|id| p.alive(id)) {
                    exited = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok::<_, String>((saved, exited, durable))
        })
        .await?;
        match res {
            Ok((saved, exited, durable)) => {
                s.checkpoint = Some(Checkpoint {
                    path: saved.path.clone(),
                    bytes: saved.size,
                    sha256: saved.sha256.clone(),
                    slot: saved.slot,
                    saved_at: saved.saved_at,
                });
                s.captured_at = Some(now());
                let mut warnings = Vec::new();
                if !exited {
                    warnings.push(format!("Estado guardado, pero {label} no se cerró solo: ciérralo para liberar memoria."));
                }
                if let Err(why) = &durable {
                    warnings.push(format!(
                        "No se pudo guardar la copia de seguridad del estado ({why}); el estado del emulador sigue disponible."
                    ));
                }
                s.detail = (!warnings.is_empty()).then(|| warnings.join(" "));
                if exited {
                    s.processes.clear();
                }
                let note = format!("Estado guardado y verificado ({} bytes, sha256 {}…).", saved.size, &saved.sha256[..12]);
                self.set_state(&mut s, SessionState::Saved, Some(&note))?;
                to_json(self.view_of(s, None))
            }
            Err(msg) => {
                s.detail = Some(format!("No se pudo guardar el estado: {msg}"));
                s.fault = Some(QrxFault::SuspendFailed);
                self.set_state(&mut s, SessionState::Running, None)?;
                Err(ApiError::new("QRE_SAVE_FAILED", format!("No se pudo guardar el estado: {msg}")))
            }
        }
    }

    pub(crate) async fn restore_qre_locked(self: &Arc<Self>, mut s: Session) -> ApiResult {
        let retry = s.state == SessionState::Failed && s.failure == Some(FailureKind::RestoreFailed);
        if !(s.state == SessionState::Saved || retry) {
            return Err(ApiError::new("INVALID_STATE", format!("{} no tiene un estado guardado.", s.game_name)));
        }
        let saved = saved_state_of(&s).ok_or_else(|| ApiError::new("INVALID_STATE", "La sesión no tiene estado guardado."))?;
        self.check_environment(&s).await?;
        let check = saved.clone();
        let store = self.checkpoint_store(&s.id);
        let verified = blocking(move || {
            if emulators::verify_state(&check).is_ok() {
                return Ok(false);
            }
            // QR-P: la copia de trabajo falta o está dañada → se repone desde el almacén si su
            // copia verificada coincide con el estado de esta sesión.
            match store.latest_valid() {
                Some(m) if m.sha256 == check.sha256 => store
                    .repair_working_copy(&m, std::path::Path::new(&check.path))
                    .map_err(|e| e.message())
                    .and_then(|_| emulators::verify_state(&check).map(|_| true)),
                _ => emulators::verify_state(&check).map(|_| false),
            }
        })
        .await?;
        if let Ok(true) = verified {
            tracing::warn!(session = %s.id, "estado del emulador reparado desde el almacén de checkpoints");
        }
        if let Err(e) = verified {
            self.fail(&mut s, FailureKind::Corrupt, format!("{e} No se cargará."))?;
            return Err(ApiError::new("CHECKPOINT_CORRUPT", format!("{e} No se cargará.")));
        }
        let (adapter, profile) = self.emu_of(&s)?;
        if let Err(why) = adapter.readiness(&profile) {
            return Err(ApiError::new("QRE_NOT_READY", why));
        }
        self.set_state(&mut s, SessionState::Restoring, Some("Restaurando estado guardado"))?;
        let dir = self.session_dir(&s.id);
        let spec = adapter.launch_spec(&profile, &dir, Some(&saved));
        let launched = blocking(move || nova_launcher::launch(&spec)).await?;
        let root = match launched {
            Ok(nova_launcher::LaunchOutcome::Spawned { pid }) => Some(pid),
            Ok(_) => None,
            Err(e) => {
                let msg = format!("No se pudo abrir {}: {e}. El estado guardado se conserva.", adapter.label());
                self.fail(&mut s, FailureKind::RestoreFailed, msg.clone())?;
                return Err(ApiError::new("RESTORE_FAILED", msg));
            }
        };
        let (p, probe) = (Arc::clone(&self.platform), s.clone());
        let res = blocking(move || {
            adapter.wait_running(&profile, QRE_START_TIMEOUT)?;
            adapter.load_state(&profile, &dir, &saved, QRE_LOAD_TIMEOUT)?;
            let snap = p.snapshot();
            Ok::<_, String>(current_tree(p.as_ref(), &snap, &probe, root))
        })
        .await?;
        match res {
            Ok(tree) => {
                s.processes = to_procs(&tree, &HashMap::new());
                s.last_resumed_at = Some(now());
                s.detail = None;
                self.set_state(&mut s, SessionState::Running, Some("Estado cargado y confirmado por el emulador"))?;
                if let Ok(mut a) = self.active.lock() {
                    *a = Some(s.id.clone());
                }
                let id = s.id.clone();
                to_json(self.view_of(s, Some(&id)))
            }
            Err(msg) => {
                let msg = format!("{msg} El emulador quedó abierto; el estado guardado se conserva para reintentar.");
                self.fail(&mut s, FailureKind::RestoreFailed, msg.clone())?;
                Err(ApiError::new("RESTORE_FAILED", msg))
            }
        }
    }

    // ------------------------------------------------------------ cambiar de juego

    /// Sesión en primer plano (la última que tuvo el foco), o la más reciente en marcha.
    fn active_running(&self) -> Result<Option<Session>, ApiError> {
        let live = self.with_db(|db| db.sessions().list_live())?;
        let running: Vec<Session> = live.into_iter().filter(|s| s.state == SessionState::Running).collect();
        let active = self.active.lock().ok().and_then(|a| a.clone());
        if let Some(a) = active {
            if let Some(s) = running.iter().find(|s| s.id == a) {
                return Ok(Some(s.clone()));
            }
        }
        Ok(running.into_iter().max_by_key(|s| s.last_resumed_at.or(s.launched_at).unwrap_or(0)))
    }

    /// Suspende (o guarda) el juego activo y abre/reanuda `target`.
    pub(crate) async fn switch_to(self: &Arc<Self>, target: GameId, confirm_qr0: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let mut previous = Value::Null;
        // Sesión que este cambio suspendió: si el destino no llega a abrirse, se reanuda (R1).
        let mut suspended_here: Option<SessionId> = None;
        let waiting = self.with_db(|db| db.sessions().live_for_game(&target))?;
        if let Some(t) = waiting.as_ref().filter(|t| t.state == SessionState::Saved) {
            // Antes de suspender nada: si el estado del destino no encaja, no se toca el juego actual.
            self.check_environment(t).await?;
        }
        let freeing = waiting.filter(|t| t.tier == SessionTier::Qr1 && t.state == SessionState::Suspended).map(|t| t.id);
        if let Some(cur) = self.active_running()? {
            if cur.game_id.as_ref() != Some(&target) {
                // El motivo exacto (anticheat, fallo temporal, permisos…) ya está en el mensaje o en el
                // detalle de la sesión: aquí no se afirma que sea «no compatible».
                let qr0_msg = |_detail: Option<&str>| {
                    format!(
                        "{} no se suspenderá ahora: seguirá abierto en segundo plano. Si lo cierras, tendrás que empezar de nuevo.",
                        cur.game_name
                    )
                };
                if cur.tier == SessionTier::Qr0 {
                    if !confirm_qr0 {
                        let why = cur.detail.clone().unwrap_or_else(|| format!("{} no es compatible con Quick Resume.", cur.game_name));
                        return Err(ApiError::new("CONFIRM_QR0", format!("{why} {}", qr0_msg(None))));
                    }
                    let p = Arc::clone(&self.platform);
                    let pids = cur.pids();
                    blocking(move || p.windows_of(&pids).into_iter().for_each(|w| p.minimize(w))).await?;
                    previous = json!({ "session_id": cur.id, "action": "left_running" });
                } else {
                    match self.suspend_locked(cur.clone(), freeing.as_ref(), Some(&target)).await {
                        Ok(v) => {
                            suspended_here = Some(cur.id.clone());
                            previous = json!({ "session_id": cur.id, "action": "suspended", "session": v });
                        }
                        Err(e) if PERMANENT_BLOCKS.contains(&e.code.as_str()) || e.code == "SUSPEND_FAILED" && !confirm_qr0 => {
                            // Acaba de resultar no compatible: el usuario decide si seguir.
                            return Err(ApiError::new("CONFIRM_QR0", format!("{} {}", e.message, qr0_msg(None))));
                        }
                        Err(e) if e.code == "SUSPEND_FAILED" => {
                            previous = json!({ "session_id": cur.id, "action": "left_running", "warning": e.message });
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        let launched = match self.launch_locked(target).await {
            Ok(v) => v,
            Err(e) => return Err(self.rollback_switch(e, suspended_here).await),
        };
        Ok(json!({ "previous": previous, "target": launched }))
    }

    /// R1: el juego destino no se abrió después de suspender el activo. Se reanuda el juego que
    /// este cambio suspendió (todo o nada a nivel de «cambiar de juego») y el error lo indica, para
    /// que el usuario no se quede sin ningún juego en marcha.
    async fn rollback_switch(self: &Arc<Self>, mut err: ApiError, suspended_here: Option<SessionId>) -> ApiError {
        let Some(id) = suspended_here else { return err };
        let restored = match self.load_session(&id) {
            Ok(s) if s.state == SessionState::Suspended => match self.resume_locked(s).await {
                Ok(_) => true,
                Err(re) => {
                    tracing::warn!(session = %id, code = %re.code, "cambio de juego: no se pudo reanudar el juego anterior");
                    false
                }
            },
            _ => false,
        };
        tracing::warn!(session = %id, restored, code = %err.code, "cambio de juego: el destino no se abrió");
        err.message = if restored {
            format!("{} Se reanudó el juego anterior.", err.message)
        } else {
            format!("{} El juego anterior sigue suspendido: puedes reanudarlo desde Quick Resume.", err.message)
        };
        let mut data = err.data.take().unwrap_or_else(|| json!({}));
        if let Some(o) = data.as_object_mut() {
            o.insert("previous_session".into(), json!(id));
            o.insert("previous_restored".into(), json!(restored));
        }
        err.data = Some(data);
        err
    }

    // ------------------------------------------------------------ cerrar / descartar

    pub(crate) async fn close_session(self: &Arc<Self>, id: SessionId, confirm: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let mut s = self.load_session(&id)?;
        match s.state {
            SessionState::Running | SessionState::Suspended | SessionState::Failed if !confirm => Err(ApiError::new(
                "CONFIRM_CLOSE",
                format!("Cerrar {} termina el juego: perderás el progreso que no hayas guardado dentro del juego.", s.game_name),
            )),
            SessionState::Suspended | SessionState::Failed if s.tier == SessionTier::Qr1 => {
                // Un proceso congelado no puede atender la petición de cierre: primero se
                // descongela (sin traerlo al frente) y después se le pide que se cierre.
                let ids = proc_ids(&s);
                if !ids.iter().any(|i| self.platform.alive(i)) {
                    if s.state == SessionState::Suspended {
                        self.fail(&mut s, FailureKind::Lost, "El juego ya se había cerrado mientras estaba suspendido.".into())?;
                    }
                    return Ok(json!({ "closed": true }));
                }
                let was = s.state;
                self.set_state(&mut s, SessionState::Closing, Some("Cierre solicitado: descongelando para que el juego pueda cerrarse"))?;
                if was == SessionState::Suspended {
                    let receipt = SuspendReceipt {
                        suspended: ids,
                        baseline_suspended: s.processes.iter().map(|p| (p.pid, p.baseline_suspended)).collect(),
                        working_set_before: 0,
                        working_set_after: None,
                        committed: 0,
                        private_ws_before: None,
                        private_ws_after: None,
                        trim_failed: Vec::new(),
                        cpu_time_ms: None,
                        pending_kernel: kernel_pending_of(&s),
                        ..Default::default()
                    };
                    let ctl = Arc::clone(&self.controller);
                    if let Err(e) = blocking(move || ctl.resume(&receipt)).await? {
                        if e == ResumeError::AllGone {
                            s.detail = Some("El juego se cerró mientras estaba suspendido.".into());
                            self.set_state(&mut s, SessionState::Ended, None)?;
                            return Ok(json!({ "closed": true }));
                        }
                        let msg = format!("No se pudo descongelar {} para cerrarlo: {e}. Sigue suspendido; no se cerró nada.", s.game_name);
                        // Vuelve a «suspendido» no es una transición válida desde CLOSING: queda
                        // como error recuperable (reanudar o reintentar el cierre).
                        self.fail(&mut s, FailureKind::RestoreFailed, msg.clone())?;
                        return Err(ApiError::new("CLOSE_FAILED", msg));
                    }
                }
                // Las ventanas ocultas no recibirían la petición de cierre: se muestran (sin
                // activarlas) y se espera un momento a que el juego lo procese.
                if !s.hidden_windows.is_empty() {
                    let saved = std::mem::take(&mut s.hidden_windows);
                    let p = Arc::clone(&self.platform);
                    let alive = alive_pids(p.as_ref(), &s);
                    blocking(move || unhide_windows(p.as_ref(), &saved, &alive, Duration::from_secs(1))).await?;
                }
                self.request_close(&mut s).await
            }
            SessionState::Running => {
                self.set_state(&mut s, SessionState::Closing, Some("Cierre ordenado solicitado"))?;
                self.request_close(&mut s).await
            }
            SessionState::Launching => {
                s.detail = Some("Seguimiento cancelado por el usuario.".into());
                self.set_state(&mut s, SessionState::Ended, None)?;
                Ok(json!({ "closed": true }))
            }
            SessionState::Closing => Ok(json!({ "close_requested": true, "already_closing": true })),
            _ => Err(ApiError::new("INVALID_STATE", "Esta sesión no tiene un juego abierto; usa «Descartar».")),
        }
    }

    /// Pide el cierre ordenado (WM_CLOSE / SIGTERM) y espera **en segundo plano**, con límite, a
    /// que el juego termine. No mata nada: si no termina a tiempo, la sesión vuelve a «en marcha»
    /// con el aviso y la UI ofrece «Forzar cierre» (que el usuario debe confirmar).
    async fn request_close(self: &Arc<Self>, s: &mut Session) -> ApiResult {
        let p = Arc::clone(&self.platform);
        let pids = s.pids();
        blocking(move || p.request_close(&pids)).await?;
        if let Ok(mut t) = self.close_timeouts.lock() {
            t.remove(&s.id);
        }
        let me = Arc::clone(self);
        let id = s.id.clone();
        self.cancel_wait.store(false, Ordering::SeqCst);
        tokio::spawn(async move { me.await_close(id).await });
        Ok(json!({ "close_requested": true, "timeout_s": CLOSE_TIMEOUT.as_secs() }))
    }

    async fn await_close(self: Arc<Self>, id: SessionId) {
        let t0 = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Ok(s) = self.load_session(&id) else { return };
            if s.state != SessionState::Closing {
                return; // el vigilante ya la cerró, o el usuario forzó el cierre
            }
            let ids = proc_ids(&s);
            let p = Arc::clone(&self.platform);
            let alive = blocking(move || ids.iter().any(|i| p.alive(i))).await.unwrap_or(true);
            let cancelled = self.cancel_wait.swap(false, Ordering::SeqCst);
            if alive && t0.elapsed() < CLOSE_TIMEOUT && !cancelled {
                continue;
            }
            let _op = self.qr_op.lock().await;
            let Ok(mut s) = self.load_session(&id) else { return };
            if s.state != SessionState::Closing {
                return;
            }
            let r = if !alive {
                s.detail = Some(format!("El juego se cerró en {} s.", t0.elapsed().as_secs()));
                self.set_state(&mut s, SessionState::Ended, None)
            } else {
                if let Ok(mut t) = self.close_timeouts.lock() {
                    t.insert(s.id.clone());
                }
                s.detail = Some(if cancelled {
                    "Dejaste de esperar el cierre: el juego sigue abierto. Puedes cerrarlo desde el propio juego o forzar el cierre (sin guardar).".into()
                } else {
                    format!(
                        "{} no se cerró en {} s (puede estar mostrando un diálogo de «¿Salir?» o guardando). Sigue abierto: ciérralo desde el juego o fuerza el cierre (sin guardar).",
                        s.game_name,
                        CLOSE_TIMEOUT.as_secs()
                    )
                });
                self.set_state(&mut s, SessionState::Running, None)
            };
            if let Err(e) = r {
                tracing::warn!(session = %id, error = %e.message, "espera de cierre");
            }
            return;
        }
    }

    /// Cierre forzado: termina los procesos de la sesión comprobando su identidad. Solo con
    /// confirmación explícita del usuario; el juego **no** guarda.
    pub(crate) async fn force_close_session(self: &Arc<Self>, id: SessionId, confirm: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let mut s = self.load_session(&id)?;
        let any_alive = proc_ids(&s).iter().any(|i| self.platform.alive(i));
        if !matches!(s.state, SessionState::Running | SessionState::Suspended | SessionState::Closing | SessionState::Failed) || !any_alive
        {
            return Err(ApiError::new("INVALID_STATE", "Esta sesión no tiene procesos que cerrar."));
        }
        if !confirm {
            return Err(ApiError::new(
                "CONFIRM_FORCE_CLOSE",
                format!("Forzar el cierre termina {} al instante, sin que pueda guardar. Se perderá el progreso no guardado.", s.game_name),
            ));
        }
        let ids = proc_ids(&s);
        let p = Arc::clone(&self.platform);
        let (errors, still) = blocking(move || {
            let mut errors = Vec::new();
            // Hojas primero, raíz al final (orden inverso al de suspensión no hace falta aquí:
            // ningún proceso puede volver a crear a otro mientras está terminando).
            for id in &ids {
                match p.terminate(id) {
                    Ok(()) | Err(OpError::Gone) => {}
                    Err(OpError::Failed(e)) => errors.push(format!("PID {}: {e}", id.pid)),
                }
            }
            let t0 = Instant::now();
            loop {
                let alive: Vec<u32> = ids.iter().filter(|i| p.alive(i)).map(|i| i.pid).collect();
                if alive.is_empty() || t0.elapsed() >= FORCE_CLOSE_TIMEOUT {
                    return (errors, alive);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .await?;
        if let Ok(mut t) = self.close_timeouts.lock() {
            t.remove(&s.id);
        }
        if still.is_empty() {
            s.detail = Some("Cierre forzado por el usuario.".into());
            self.set_state(&mut s, SessionState::Ended, None)?;
            Ok(json!({ "closed": true }))
        } else {
            let msg = format!("No se pudieron terminar todos los procesos de {} ({:?}). {}", s.game_name, still, errors.join("; "));
            self.with_db(|db| db.sessions().event(&s.id, None, None, Some(&msg), now()))?;
            Err(ApiError::new("FORCE_CLOSE_FAILED", msg))
        }
    }

    pub(crate) async fn discard_session(self: &Arc<Self>, id: SessionId, confirm: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let mut s = self.load_session(&id)?;
        match s.state {
            SessionState::Saved | SessionState::Failed if s.checkpoint.is_some() && !confirm => Err(ApiError::new(
                "CONFIRM_DISCARD",
                format!("Descartar borra el estado guardado de {}. No se podrá recuperar.", s.game_name),
            )),
            SessionState::Saved | SessionState::Failed => {
                if s.tier == SessionTier::Qr1 && proc_ids(&s).iter().any(|i| self.platform.alive(i)) && s.failure != Some(FailureKind::Lost)
                {
                    return Err(ApiError::new("INVALID_STATE", "El juego sigue abierto; usa «Cerrar»."));
                }
                if s.checkpoint.is_some() {
                    // Solo la carpeta propia de la sesión, y solo con confirmación explícita.
                    let dir = self.session_dir(&s.id);
                    if dir.starts_with(self.dirs.root.join("sessions")) && dir.is_dir() {
                        std::fs::remove_dir_all(&dir).map_err(|e| ApiError::new("IO", format!("No se pudo borrar el estado: {e}")))?;
                    }
                    // Y su copia verificada en el almacén de checkpoints (QR-P).
                    self.checkpoint_store(&s.id)
                        .remove()
                        .map_err(|e| ApiError::new("IO", format!("No se pudo borrar el checkpoint: {e}")))?;
                    s.checkpoint = None;
                }
                s.detail = Some("Descartada por el usuario.".into());
                self.set_state(&mut s, SessionState::Ended, None)?;
                Ok(json!({ "discarded": true }))
            }
            _ => Err(ApiError::new("INVALID_STATE", "Solo se pueden descartar sesiones guardadas o con error.")),
        }
    }

    // ------------------------------------------------------------ vigilancia

    /// Reconciliación al arrancar el agente: reinicios de Windows, procesos que ya no existen y
    /// operaciones interrumpidas.
    pub fn reconcile_sessions(&self) {
        self.migrate_legacy_blocks();
        self.recover_from_inventory();
        let boot = self.platform.boot_time();
        let live = match self.with_db(|db| db.sessions().list_live()) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e.message, "no se pudieron leer las sesiones");
                return;
            }
        };
        for mut s in live {
            let rebooted = s.boot_time.is_some_and(|b| (b - boot).abs() > REBOOT_TOLERANCE_SECS);
            let alive: Vec<ProcId> = proc_ids(&s).into_iter().filter(|i| self.platform.alive(i)).collect();
            let r = match (s.tier, s.state) {
                (SessionTier::QrE, SessionState::Saved) => match &s.checkpoint {
                    Some(c) if checkpoint_present(c) => Ok(()),
                    _ => self.fail(&mut s, FailureKind::Corrupt, "Falta el estado guardado en disco.".into()),
                },
                (SessionTier::QrE, SessionState::Capturing | SessionState::Restoring) if alive.is_empty() => {
                    if s.checkpoint.as_ref().is_some_and(checkpoint_present) {
                        self.set_state(
                            &mut s,
                            SessionState::Saved,
                            Some("NOVA se cerró durante la operación; el estado guardado sigue disponible."),
                        )
                    } else {
                        s.detail = Some("NOVA se cerró durante la operación y el emulador ya no está abierto.".into());
                        self.set_state(&mut s, SessionState::Ended, None)
                    }
                }
                // La identidad verificada (PID + hora de creación sobre el mismo handle) manda
                // sobre la heurística del arranque: un proceso vivo con la misma identidad no
                // puede venir de un arranque anterior (p. ej. tras hibernar, o si el reloj se
                // ajustó). Ver `recovery::assess_suspended`.
                (_, SessionState::Suspended) => self.apply_recovery_verdict(&mut s, crate::recovery::Scenario::AgentStart, rebooted),
                (_, SessionState::Launching) => {
                    s.detail = Some("NOVA se reinició antes de encontrar el proceso del juego.".into());
                    self.set_state(&mut s, SessionState::Ended, None)
                }
                (_, _) if rebooted || alive.is_empty() => {
                    s.detail = Some(if rebooted { "Windows se reinició." } else { "El juego se cerró." }.into());
                    self.set_state(&mut s, SessionState::Ended, None)
                }
                (SessionTier::Qr1, SessionState::Capturing | SessionState::Restoring) => {
                    // Operación interrumpida: reanudar lo que haya quedado congelado por NOVA (más
                    // hilos suspendidos que la línea base guardada antes de suspender; cubre
                    // también un árbol parcialmente suspendido), una vez y solo procesos de la
                    // sesión con su identidad (PID + creación). Nunca procesos ajenos.
                    let pids: Vec<u32> = alive.iter().map(|i| i.pid).collect();
                    let counts = self.platform.threads(&pids);
                    for id in &alive {
                        let c = counts.get(&id.pid).copied().unwrap_or_default();
                        let base = s.processes.iter().find(|p| p.pid == id.pid).map(|p| p.baseline_suspended).unwrap_or(0);
                        if c.total > 0 && c.suspended > base {
                            if let Err(e) = self.platform.resume(id) {
                                tracing::error!(pid = id.pid, error = %e, "no se pudo reanudar tras una operación interrumpida");
                            }
                        }
                    }
                    s.detail = Some("NOVA se cerró durante una operación; el juego se reanudó por seguridad.".into());
                    self.set_state(&mut s, SessionState::Running, None)
                }
                (_, SessionState::Capturing | SessionState::Restoring) => {
                    s.detail = Some("NOVA se cerró durante una operación.".into());
                    self.set_state(&mut s, SessionState::Running, None)
                }
                (_, SessionState::Closing) => {
                    // El juego sigue abierto (si no, la rama de arriba ya lo dio por terminado).
                    s.detail = Some("NOVA se reinició mientras esperaba el cierre: el juego sigue abierto.".into());
                    self.set_state(&mut s, SessionState::Running, None)
                }
                _ => Ok(()),
            };
            if let Err(e) = r {
                tracing::error!(session = %s.id, error = %e.message, "reconciliación de sesión");
            }
        }
        if let Ok(purged) = self.with_db(|db| db.sessions().purge_ended(now() - ENDED_RETENTION_SECS)) {
            for id in purged {
                // Solo se borra la carpeta si no contiene estados guardados.
                let dir = self.session_dir(&id);
                let has_states = std::fs::read_dir(&dir)
                    .map(|rd| rd.flatten().any(|e| e.path().is_dir() || e.path().to_string_lossy().contains(".state")))
                    .unwrap_or(false);
                if !has_states {
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
        }
        self.refresh_live_count();
        self.save_inventory("AGENT_STARTED");
    }

    /// Una pasada del vigilante: procesos terminados, archivos de estado y juego en primer plano.
    pub async fn watch_tick(self: &Arc<Self>) {
        // Transición del sistema en curso o salto de reloj (equipo suspendido): lo atiende el
        // coordinador de recuperación (`recovery`).
        if self.power_watch(now()) {
            return;
        }
        if !self.has_live_sessions() {
            return;
        }
        // Si hay una operación en curso, se omite esta pasada.
        let Ok(_op) = self.qr_op.try_lock() else { return };
        let Ok(live) = self.with_db(|db| db.sessions().list_live()) else { return };
        let p = Arc::clone(&self.platform);
        let probe = live.clone();
        let root = self.dirs.root.clone();
        let any_suspended = live.iter().any(|s| s.state == SessionState::Suspended);
        let Ok((trees, fg, commits, mem, thawed)) = blocking(move || {
            let snap = p.snapshot();
            let trees: Vec<(SessionId, Vec<ProcInfo>, bool)> = probe
                .iter()
                .map(|s| {
                    let any_alive = main_alive(p.as_ref(), s);
                    let t = if s.state == SessionState::Running { current_tree(p.as_ref(), &snap, s, None) } else { Vec::new() };
                    (s.id.clone(), t, any_alive)
                })
                .collect();
            // Memoria comprometida de los juegos compatibles en marcha (su pico sirve para reservar
            // margen la próxima vez que se abran). A juegos QR-0 no se les lee la memoria.
            let commits: Vec<Option<u64>> = probe
                .iter()
                .zip(&trees)
                .map(|(s, (_, t, _))| {
                    if s.state != SessionState::Running || s.tier == SessionTier::Qr0 || t.is_empty() {
                        return None;
                    }
                    t.iter().map(|x| p.memory(x.pid).map(|m| m.private)).sum()
                })
                .collect();
            // Siempre que haya sesiones vivas: alimenta la tendencia del controlador de admisión.
            let mem = Some(nova_memory::sample(&root));
            // ¿Alguna sesión «suspendida» ya no lo está? (otro programa la reanudó): su proceso
            // principal tiene hilos activos por encima de su línea base.
            let suspended_ids: Vec<(SessionId, Option<ProcId>, u32)> = probe
                .iter()
                .filter(|s| s.tier == SessionTier::Qr1 && s.state == SessionState::Suspended)
                .map(|s| (s.id.clone(), main_proc(s), s.processes.last().map(|x| x.baseline_suspended).unwrap_or(0)))
                .collect();
            let main_pids: Vec<u32> = suspended_ids.iter().filter_map(|(_, m, _)| m.map(|m| m.pid)).collect();
            let counts = if main_pids.is_empty() { HashMap::new() } else { p.threads(&main_pids) };
            let thawed: Vec<(SessionId, ThreadCounts, u32)> = suspended_ids
                .into_iter()
                .filter_map(|(id, m, base)| {
                    let m = m?;
                    if !p.alive(&m) {
                        return None;
                    }
                    let c = *counts.get(&m.pid)?;
                    externally_thawed(c, base).then_some((id, c, base))
                })
                .collect();
            (trees, p.foreground_pid(), commits, mem, thawed)
        })
        .await
        else {
            return;
        };
        // Dos pasadas seguidas antes de dar por buena una reanudación externa.
        let thawed: Vec<SessionId> = {
            let now_ids: std::collections::HashSet<SessionId> = thawed.iter().map(|(id, _, _)| id.clone()).collect();
            let mut seen = self.thaw_seen.lock().map(|g| g.clone()).unwrap_or_default();
            let confirmed: Vec<SessionId> = now_ids.iter().filter(|id| seen.contains(*id)).cloned().collect();
            for (id, c, base) in &thawed {
                tracing::warn!(session = %id, total = c.total, suspended = c.suspended, baseline = base, confirmed = seen.contains(id), "posible reanudación externa");
            }
            seen = now_ids.into_iter().filter(|id| !confirmed.contains(id)).collect();
            if let Ok(mut g) = self.thaw_seen.lock() {
                *g = seen;
            }
            confirmed
        };
        for (s, c) in live.iter().zip(&commits) {
            if let (Some(g), Some(c)) = (&s.game_id, c) {
                self.note_peak_commit(g, *c);
            }
        }
        // Presión de memoria con juegos suspendidos: se avisa (una vez por episodio) y se sugiere
        // cerrar el más antiguo. NOVA nunca cierra juegos por su cuenta.
        if let Some(m) = &mem {
            self.push_commit_sample(m);
        }
        if let Some(m) = mem.as_ref().filter(|_| any_suspended) {
            let pr = {
                let (cu, cl) = m.enforced_commit();
                preflight::pressure(cu, cl, m.ram_available_bytes, m.ram_total_bytes)
            };
            let alerted = self.pressure_alert.load(Ordering::SeqCst);
            if pr == preflight::Pressure::Critical && !alerted {
                self.pressure_alert.store(true, Ordering::SeqCst);
                let oldest = live
                    .iter()
                    .filter(|s| s.state == SessionState::Suspended)
                    .min_by_key(|s| s.captured_at.unwrap_or(i64::MAX))
                    .map(|s| s.game_name.clone())
                    .unwrap_or_default();
                let n = live.iter().filter(|s| s.state == SessionState::Suspended).count();
                let msg = format!(
                    "Memoria crítica con {n} juego(s) suspendido(s). Para evitar errores o cierres inesperados, cierra alguna sesión (la más antigua es {oldest}). NOVA no cerrará ningún juego sin tu permiso."
                );
                tracing::warn!("{msg}");
                self.emit(Event::AgentNotice { level: "error".into(), message: msg });
            } else if pr == preflight::Pressure::Normal && alerted {
                self.pressure_alert.store(false, Ordering::SeqCst);
            }
        }
        self.autosave_tick(&live);
        for (mut s, (_, tree, any_alive)) in live.into_iter().zip(trees) {
            let r = match s.state {
                SessionState::Running if tree.is_empty() => {
                    s.detail = Some("El juego se cerró.".into());
                    self.set_state(&mut s, SessionState::Ended, None)
                }
                SessionState::Running => {
                    self.clear_fault_if_healthy(&mut s);
                    let mut now_pids: Vec<u32> = tree.iter().map(|t| t.pid).collect();
                    let mut old = s.pids();
                    now_pids.sort_unstable();
                    old.sort_unstable();
                    if now_pids != old {
                        s.processes = to_procs(&tree, &HashMap::new());
                        self.store(&s, Some(s.state), None)
                    } else {
                        Ok(())
                    }
                }
                SessionState::Suspended if !any_alive => self.fail(
                    &mut s,
                    FailureKind::Lost,
                    "El juego se cerró mientras estaba suspendido; la sesión no se puede recuperar.".into(),
                ),
                SessionState::Suspended if thawed.contains(&s.id) => {
                    // No se finge una suspensión que ya no existe.
                    s.detail = Some("Otro programa reanudó el juego fuera de NOVA: ya no está suspendido.".into());
                    s.cpu_time_at_suspend_ms = None;
                    self.set_state(&mut s, SessionState::Running, None)
                }
                SessionState::Closing if !any_alive => {
                    s.detail = Some("El juego se cerró.".into());
                    self.set_state(&mut s, SessionState::Ended, None)
                }
                SessionState::Saved => match &s.checkpoint {
                    Some(c) if checkpoint_present(c) => Ok(()),
                    _ => self.fail(&mut s, FailureKind::Corrupt, "El estado guardado desapareció o cambió de tamaño.".into()),
                },
                _ => Ok(()),
            };
            if let Err(e) = r {
                tracing::warn!(session = %s.id, error = %e.message, "vigilante de sesiones");
            }
            // Etapa de la ventana tras una reanudación: se resuelve con el primer plano real.
            if s.state == SessionState::Running && s.tier == SessionTier::Qr1 {
                let game_fg = fg.is_some_and(|f| tree.iter().any(|t| t.pid == f));
                match s.window_stage {
                    Some(ResumeStage::FocusRequested | ResumeStage::BackgroundActive) if game_fg => {
                        if s.detail.as_deref() == Some(BACKGROUND_MSG) {
                            s.detail = None;
                        }
                        self.window_stage(&mut s, ResumeStage::ForegroundConfirmed, "La ventana del juego está en primer plano");
                    }
                    Some(ResumeStage::FocusRequested) if s.window_stage_at.is_some_and(|t| now() - t >= FOCUS_RESOLVE_SECS) => {
                        s.detail = Some(BACKGROUND_MSG.into());
                        self.window_stage(
                            &mut s,
                            ResumeStage::BackgroundActive,
                            "Nadie confirmó el primer plano: el juego quedó detrás de otra ventana",
                        );
                    }
                    _ => {}
                }
            }
            // Red de seguridad: ventanas ocultas de una sesión que ya no está suspendida (reanudada
            // fuera de NOVA, operación interrumpida, cierre): se vuelven a mostrar. Si sus procesos
            // ya no existen (p. ej., tras reiniciar Windows) no se toca nada.
            let keep_hidden = matches!(s.state, SessionState::Suspended | SessionState::Capturing | SessionState::Restoring)
                || (s.state == SessionState::Failed && s.failure == Some(FailureKind::RestoreFailed));
            if !s.hidden_windows.is_empty() && !keep_hidden {
                let saved = std::mem::take(&mut s.hidden_windows);
                let alive = alive_pids(self.platform.as_ref(), &s);
                let rep = if alive.is_empty() {
                    UnhideReport::default()
                } else {
                    unhide_windows(self.platform.as_ref(), &saved, &alive, Duration::ZERO)
                };
                tracing::info!(session = %s.id, state = s.state.key(), shown = rep.shown, skipped = rep.skipped, "vigilante: ventanas ocultas restauradas");
                let note = if rep.shown > 0 {
                    format!("{} ventana(s) que NOVA había ocultado vuelven a verse", rep.shown)
                } else {
                    "Ventanas ocultas descartadas: ya no existen".into()
                };
                let _ = self.store(&s, Some(s.state), Some(&note));
            }
            if let Some(fg) = fg {
                if s.state == SessionState::Running && tree.iter().any(|t| t.pid == fg) {
                    let changed = self.active.lock().map(|mut a| {
                        let c = a.as_ref() != Some(&s.id);
                        *a = Some(s.id.clone());
                        c
                    });
                    if matches!(changed, Ok(true)) {
                        self.emit(Event::SessionChanged { id: s.id.to_string() });
                    }
                }
            }
        }
    }

    /// Arranca el vigilante (cada 2 s; sin coste si no hay sesiones vivas).
    pub fn start_watchdog(self: &Arc<Self>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH_INTERVAL).await;
                me.watch_tick().await;
            }
        });
    }

    pub(crate) fn session_events(&self, id: SessionId) -> ApiResult {
        to_json(self.with_db(|db| db.sessions().events(&id))?)
    }

    /// `0` = automático (según recursos medidos); 1–8 = límite manual.
    pub(crate) fn set_max_native(&self, n: usize) -> ApiResult {
        if n > preflight::AUTO_CEILING {
            return Err(ApiError::new(
                "INVALID_INPUT",
                format!("El límite manual debe estar entre 1 y {} (0 = automático).", preflight::AUTO_CEILING),
            ));
        }
        self.with_db(|db| db.settings().set(SETTING_MAX_NATIVE, &n.to_string()))?;
        Ok(json!({ "max_native_suspended": self.max_native_suspended() }))
    }

    pub(crate) fn resource_profile(&self) -> admission::ResourceProfile {
        self.with_db(|db| db.settings().get(SETTING_PROFILE))
            .ok()
            .flatten()
            .and_then(|v| admission::ResourceProfile::from_key(&v))
            .unwrap_or_default()
    }

    pub(crate) fn set_resource_profile(&self, profile: &str) -> ApiResult {
        let p = admission::ResourceProfile::from_key(profile)
            .ok_or_else(|| ApiError::new("INVALID_INPUT", format!("Perfil de recursos desconocido: {profile}")))?;
        self.with_db(|db| db.settings().set(SETTING_PROFILE, p.key()))?;
        Ok(json!({ "profile": p.key(), "safety_margin_bytes": p.safety_margin() }))
    }

    pub(crate) fn set_deep(&self, enabled: bool) -> ApiResult {
        self.with_db(|db| db.settings().set(SETTING_DEEP, if enabled { "true" } else { "false" }))?;
        Ok(json!({ "deep": enabled }))
    }

    /// Olvida que un juego resultó no compatible (el usuario quiere volver a intentarlo).
    pub(crate) fn reset_game_compat(&self, game: GameId) -> ApiResult {
        // Se quitan los bloqueos guardados y se marca la reevaluación. El historial se conserva:
        // los intentos anteriores siguen visibles, pero dejan de contar.
        self.with_db(|db| db.settings().delete(&setting_blocked(&game)))?;
        let mut h = self.compat_history(&game);
        h.reevaluations.push(now());
        self.save_compat_history(&game, &h)?;
        tracing::info!(game = %game, "compatibilidad de Quick Resume: reevaluación pedida por el usuario");
        Ok(json!({ "reset": true, "compat": qr_compat::assess(&h) }))
    }

    // ------------------------------------------------------------ clasificación de compatibilidad

    pub(crate) fn compat_history(&self, game: &GameId) -> History {
        let raw = self.with_db(|db| db.settings().get(&qr_compat::setting_key(game.as_str()))).ok().flatten();
        History::parse(raw.as_deref())
    }

    fn save_compat_history(&self, game: &GameId, h: &History) -> Result<(), ApiError> {
        let j = serde_json::to_string(h).map_err(|e| ApiError::new("INTERNAL", e.to_string()))?;
        self.with_db(|db| db.settings().set(&qr_compat::setting_key(game.as_str()), &j))
    }

    /// Añade un intento al historial del juego y devuelve el estado resultante.
    fn record_attempt(&self, game: &GameId, a: Attempt) -> qr_compat::Assessment {
        let mut h = self.compat_history(game);
        tracing::info!(
            game = %game,
            outcome = ?a.outcome,
            kind = ?a.kind,
            process = ?a.process,
            role = ?a.process_role,
            rollback = ?a.rollback,
            "quick resume: intento registrado"
        );
        h.attempts.push(a);
        if let Err(e) = self.save_compat_history(game, &h) {
            tracing::error!(game = %game, error = %e.message, "no se pudo guardar el historial de compatibilidad");
        }
        qr_compat::assess(&h)
    }

    /// `qr_game_compat`: estado de compatibilidad y historial completo (más reciente primero).
    /// R5: preferencia del usuario «no suspender nunca este juego» (`qr.never.<juego>`). La lee
    /// `suspend_locked` (bloqueo `USER_BLOCKED` en el preflight); el juego sigue en seguimiento.
    pub(crate) fn set_never_suspend(&self, game: GameId, never: bool) -> ApiResult {
        let key = setting_never(&game);
        if never {
            self.with_db(|db| db.settings().set(&key, "1"))?;
        } else {
            self.with_db(|db| db.settings().delete(&key))?;
        }
        tracing::info!(game = %game, never, "Quick Resume: preferencia «no suspender nunca»");
        Ok(json!({ "game_id": game, "never": never }))
    }

    pub(crate) fn game_compat(&self, game: GameId) -> ApiResult {
        let h = self.compat_history(&game);
        let blocked = self.with_db(|db| db.settings().get(&setting_blocked(&game)))?;
        let never = self.with_db(|db| db.settings().get(&setting_never(&game)))?.is_some();
        let window_mode = self.window_mode(Some(&game));
        let mut attempts = h.attempts.clone();
        attempts.reverse();
        Ok(json!({
            "game_id": game,
            "compat": qr_compat::assess(&h),
            "attempts": attempts,
            "reevaluations": h.reevaluations,
            "verifier": qr_compat::VERIFIER_VERSION,
            "policy_block": blocked,
            "never": never,
            "window_mode": window_mode,
        }))
    }

    /// Migra los bloqueos permanentes que las versiones anteriores guardaban tras **un único**
    /// fallo de verificación: pasan al historial (como «heredados», sin contar) y el juego vuelve a
    /// «pendiente de pruebas». Los bloqueos por anticheat u otras reglas de seguridad se mantienen.
    pub(crate) fn migrate_legacy_blocks(&self) {
        let Ok(list) = self.with_db(|db| db.settings().list_prefix("qr.blocked.")) else { return };
        for (key, value) in list {
            if !value.starts_with(LEGACY_VERIFY_BLOCK) {
                continue;
            }
            let game = GameId(key.trim_start_matches("qr.blocked.").to_string());
            let mut h = self.compat_history(&game);
            h.attempts.push(Attempt::new(
                now(),
                None,
                Outcome::Legacy,
                format!("Bloqueo heredado de una versión anterior (no cuenta): {value}"),
            ));
            if self.save_compat_history(&game, &h).is_ok() && self.with_db(|db| db.settings().delete(&key)).is_ok() {
                tracing::info!(game = %game, "bloqueo heredado tras un único fallo: migrado al historial; el juego vuelve a evaluarse");
            }
        }
    }

    /// Diagnóstico detallado (muestras por hilo) en la carpeta de la sesión. Devuelve la ruta.
    fn write_diagnostic(&self, id: &SessionId, what: &str, value: &impl Serialize) -> Option<String> {
        let dir = self.session_dir(id).join("diag");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{what}-{}.json", now()));
        let body = serde_json::to_vec_pretty(value).ok()?;
        std::fs::write(&path, body).ok()?;
        Some(path.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod failure_log_tests {
    use super::*;
    use nova_restore::process::ProcessVerification;

    fn spiderman_tree() -> Vec<ProcInfo> {
        // Orden de suspensión de NOVA (hojas → raíz), como en la sesión real del 5 de diciembre.
        [(12584, "crs-video.exe"), (21412, "crs-handler.exe"), (12120, "MilesMorales.exe")]
            .into_iter()
            .map(|(pid, name)| ProcInfo { pid, ppid: 0, name: name.into(), image: None, start: 1 })
            .collect()
    }

    fn ev(tid: u32, pid: u32, state: u32, reason: u32, count: Result<u32, String>, after: bool) -> ThreadEvidence {
        ThreadEvidence {
            tid,
            pid,
            state,
            state_name: nova_restore::diag::state_name(state),
            wait_reason: reason,
            wait_reason_name: nova_restore::diag::wait_reason_name(reason),
            wait_time: 0,
            user_time: 0,
            kernel_time: 0,
            create_time: 0,
            created_after_suspend: after,
            suspend_count: count.as_ref().ok().copied(),
            suspend_count_error: count.err(),
            verified: state == 5 && reason == 5,
        }
    }

    #[test]
    fn names_main_executable_and_auxiliary_processes() {
        let t = spiderman_tree();
        assert_eq!(proc_role(&t, 21412), "el proceso auxiliar crs-handler.exe (#21412)");
        assert_eq!(proc_role(&t, 12120), "el ejecutable principal MilesMorales.exe (#12120)");
    }

    #[test]
    fn summary_lists_every_process_and_only_unverified_threads() {
        let t = spiderman_tree();
        let rep = SuspendFailureReport {
            error: "x".into(),
            kind: "INCOMPLETE",
            kernel_wait: None,
            rollback: Some(RollbackReport { resumed: vec![12120, 21412, 12584], verified: true, elapsed_ms: 4, ..Default::default() }),
            failed_pid: Some(21412),
            new_pid: None,
            verify_attempts: 12,
            elapsed_ms: 612,
            processes: vec![
                ProcessVerification { pid: 12584, suspended: 7, total: 7, baseline_suspended: 0, suspend_call: "ok".into() },
                ProcessVerification { pid: 21412, suspended: 13, total: 15, baseline_suspended: 0, suspend_call: "ok".into() },
                ProcessVerification { pid: 12120, suspended: 140, total: 140, baseline_suspended: 0, suspend_call: "ok".into() },
            ],
            threads: Some(vec![
                ev(1, 21412, 5, 5, Ok(1), false),
                ev(2, 21412, 5, 15, Ok(1), false),
                ev(3, 21412, 6, 0, Err("OpenThread: error de Windows 5".into()), true),
            ]),
        };
        let s = failure_summary(&rep, &t);
        assert!(s.contains("12 comprobación(es), 612 ms"), "{s}");
        assert!(s.contains("crs-handler.exe #21412 (auxiliar) 13/15 hilos"), "{s}");
        assert!(s.contains("MilesMorales.exe #12120 (principal) 140/140 hilos"), "{s}");
        assert!(s.contains("TID 2 (crs-handler.exe): Waiting/WrQueue, contador 1"), "{s}");
        assert!(s.contains("TID 3 (crs-handler.exe): Transition, contador no disponible (OpenThread: error de Windows 5), creado durante la suspensión"), "{s}");
        assert!(!s.contains("TID 1 "), "los hilos verificados no se listan: {s}");
    }

    #[test]
    fn summary_says_when_windows_gave_no_thread_detail() {
        let t = spiderman_tree();
        let rep = SuspendFailureReport {
            error: "x".into(),
            kind: "FAILED",
            kernel_wait: None,
            rollback: None,
            failed_pid: Some(12120),
            new_pid: None,
            verify_attempts: 0,
            elapsed_ms: 1,
            processes: vec![],
            threads: None,
        };
        assert!(failure_summary(&rep, &t).contains("Windows no entregó el detalle de los hilos"));
    }

    fn rep_with(kind: &'static str, rejection: Option<(&str, bool)>, rb_ok: bool) -> SuspendFailureReport {
        use nova_restore::kernel_wait::{KernelWaitCheck, Rejection};
        SuspendFailureReport {
            error: "x".into(),
            kind,
            failed_pid: Some(21412),
            new_pid: None,
            verify_attempts: 12,
            elapsed_ms: 900,
            processes: vec![],
            threads: Some(vec![ev(7, 21412, 5, 0, Ok(1), false), ev(8, 21412, 5, 5, Ok(1), false)]),
            kernel_wait: rejection.map(|(code, inconclusive)| KernelWaitCheck {
                result: Err(Rejection { code: code.into(), tid: Some(7), pid: Some(21412), detail: "detalle".into(), inconclusive }),
                samples: vec![],
                pre_threads: 10,
            }),
            rollback: Some(RollbackReport {
                resumed: vec![12120, 21412],
                verified: rb_ok,
                failed: if rb_ok { vec![] } else { vec![(21412, "acceso denegado".into())] },
                elapsed_ms: 3,
                ..Default::default()
            }),
        }
    }

    #[test]
    fn failures_are_classified_without_calling_a_temporary_failure_incompatible() {
        let t = spiderman_tree();
        let sid = SessionId("s1".into());
        let inc = SuspendError::Incomplete { pid: 21412, suspended: 9, total: 11 };
        // Hilos activos: suspensión parcial, con el proceso auxiliar como afectado (no el principal).
        let a = attempt_from_failure(&inc, Some(&rep_with("INCOMPLETE", Some(("USER_CPU", false)), true)), &t, &sid, Some("d.json".into()));
        assert_eq!(a.outcome, Outcome::PartialSuspension);
        assert_eq!(
            (a.process.as_deref(), a.process_role.as_deref(), a.kind.as_deref()),
            (Some("crs-handler.exe"), Some("auxiliary"), Some("USER_CPU"))
        );
        assert_eq!(a.threads, vec![7]);
        assert!(a.rollback.as_deref().unwrap().starts_with("verificado"));
        assert!(a.cause.contains("proceso auxiliar crs-handler.exe") && !a.cause.contains("no compatible"));
        // Datos ilegibles: inconclusa.
        let a = attempt_from_failure(&inc, Some(&rep_with("INCOMPLETE", Some(("COUNT_UNREADABLE", true)), true)), &t, &sid, None);
        assert_eq!(a.outcome, Outcome::Inconclusive);
        // Rollback sin confirmar: recuperación incompleta, conserva el motivo original.
        let rb = SuspendError::RollbackFailed { pids: vec![21412] };
        let a = attempt_from_failure(&rb, Some(&rep_with("INCOMPLETE", None, false)), &t, &sid, None);
        assert_eq!(a.outcome, Outcome::RecoveryIncomplete);
        assert!(a.rollback.as_deref().unwrap().starts_with("incompleto"));
        // Acceso denegado: error de permisos.
        let f = SuspendError::Failed { pid: 12120, detail: "OpenProcess falló (error 5)".into() };
        let a = attempt_from_failure(&f, None, &t, &sid, None);
        assert_eq!((a.outcome, a.process_role.as_deref()), (Outcome::PermissionError, Some("main")));
        // Proceso nuevo: fallo temporal.
        let n = SuspendError::NewProcess { pid: 999 };
        assert_eq!(attempt_from_failure(&n, None, &t, &sid, None).outcome, Outcome::TemporaryFailure);
    }

    #[test]
    fn summary_reports_the_exception_and_the_rollback() {
        let t = spiderman_tree();
        let s = failure_summary(&rep_with("INCOMPLETE", Some(("USER_CPU", false)), true), &t);
        assert!(s.contains("Excepción controlada: rechazada (USER_CPU"), "{s}");
        assert!(s.contains("Rollback verificado"), "{s}");
    }
}
