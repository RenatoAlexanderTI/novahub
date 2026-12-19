//! Quick Resume: las sesiones que se pueden recuperar.
//!
//! Una sesión nace cuando NOVA lanza un juego y vive mientras el juego exista (en marcha,
//! suspendido en memoria o guardado en disco). Es un dominio separado de la Biblioteca (ADR-0001):
//! si el juego se desinstala o se elimina de la biblioteca, la sesión sigue visible.

use serde::{Deserialize, Serialize};

use crate::library::GameId;
use crate::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Nivel de Quick Resume (ADR-0002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionTier {
    /// Suspensión en memoria mientras el proceso vive. Se pierde al reiniciar Windows.
    Qr1,
    /// Save state de emulador, persistente en disco.
    #[serde(rename = "QRE")]
    QrE,
    /// Sin Quick Resume: NOVA sigue el juego, pero nunca lo suspende.
    Qr0,
}

impl SessionTier {
    pub fn key(self) -> &'static str {
        match self {
            Self::Qr1 => "QR1",
            Self::QrE => "QRE",
            Self::Qr0 => "QR0",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        [Self::Qr1, Self::QrE, Self::Qr0].into_iter().find(|t| t.key() == k)
    }
}

/// Estados de una sesión. Los nombres visibles los pone la UI:
/// Iniciando · Jugando · Suspendiendo · Suspendido · Reanudando · Cerrando · Sesión perdida / Error.
///
/// Correspondencia con el ciclo de vida público ([`Lifecycle`]): `Capturing` = SUSPENDING,
/// `Restoring` = RESUMING, `Ended` = CLOSED, `Failed(Lost | LostReboot)` = ORPHANED.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionState {
    /// NOVA lanzó el juego y busca su proceso.
    Launching,
    Running,
    /// Suspendiendo (QR-1) o guardando el estado (QR-E).
    Capturing,
    /// QR-1: procesos suspendidos en memoria.
    Suspended,
    /// QR-E: estado guardado en disco, emulador cerrado.
    Saved,
    /// Reanudando / restaurando.
    Restoring,
    /// Se pidió un cierre ordenado y NOVA espera (con tiempo límite) a que el juego termine.
    Closing,
    /// Ver [`FailureKind`].
    Failed,
    /// El juego terminó con normalidad o el usuario descartó la sesión. No se muestra.
    Ended,
}

pub const ALL_STATES: [SessionState; 9] = [
    SessionState::Launching,
    SessionState::Running,
    SessionState::Capturing,
    SessionState::Suspended,
    SessionState::Saved,
    SessionState::Restoring,
    SessionState::Closing,
    SessionState::Failed,
    SessionState::Ended,
];

impl SessionState {
    pub fn key(self) -> &'static str {
        match self {
            Self::Launching => "LAUNCHING",
            Self::Running => "RUNNING",
            Self::Capturing => "CAPTURING",
            Self::Suspended => "SUSPENDED",
            Self::Saved => "SAVED",
            Self::Restoring => "RESTORING",
            Self::Closing => "CLOSING",
            Self::Failed => "FAILED",
            Self::Ended => "ENDED",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        ALL_STATES.into_iter().find(|s| s.key() == key)
    }
    /// Estados que cuentan como "sesión viva" (una por juego, ADR-0001 regla 3).
    pub fn is_live(self) -> bool {
        matches!(self, Self::Launching | Self::Running | Self::Capturing | Self::Suspended | Self::Saved | Self::Restoring | Self::Closing)
    }

    /// ¿Es válida la transición `self → to`? Las transiciones no listadas son errores de lógica:
    /// el motor las rechaza en lugar de dejar una sesión en un estado incoherente.
    pub fn can_transition_to(self, to: SessionState) -> bool {
        use SessionState::*;
        if self == to {
            return !matches!(self, Ended);
        }
        match self {
            Launching => matches!(to, Running | Ended | Failed),
            Running => matches!(to, Capturing | Closing | Ended | Failed),
            // Capturing → Running: la suspensión se canceló (rollback) o el juego se cerró.
            Capturing => matches!(to, Suspended | Saved | Running | Failed | Ended),
            // Suspended → Running: alguien reanudó el juego fuera de NOVA.
            Suspended => matches!(to, Restoring | Closing | Running | Failed | Ended),
            Saved => matches!(to, Restoring | Failed | Ended),
            // Restoring → Saved: la restauración de un emulador falló y el estado guardado sigue.
            Restoring => matches!(to, Running | Saved | Failed | Ended),
            // Closing → Running: el juego no terminó a tiempo (sigue abierto y se informa).
            Closing => matches!(to, Ended | Running | Failed),
            Failed => matches!(to, Restoring | Closing | Running | Ended),
            Ended => false,
        }
    }
    /// Lista SQL de estados vivos: `'LAUNCHING','RUNNING',…`.
    pub fn live_sql_list() -> String {
        ALL_STATES.into_iter().filter(|s| s.is_live()).map(|s| format!("'{}'", s.key())).collect::<Vec<_>>().join(",")
    }
}

/// Ciclo de vida público de una sesión (el que ven la UI y la documentación). Se deriva del
/// estado interno, que conserva más detalle (QR-E, fallos concretos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Lifecycle {
    /// Buscando el proceso o jugando.
    Running,
    Suspending,
    /// Suspendido en memoria (QR-1) o guardado en disco (QR-E).
    Suspended,
    Resuming,
    Closing,
    Closed,
    /// Error recuperable o no (ver [`FailureKind`]).
    Failed,
    /// Sus procesos ya no existen (terminó estando suspendido, Windows se reinició o el juego se
    /// eliminó de la biblioteca): **no recuperable**; solo se puede limpiar el registro.
    Orphaned,
}

/// Etapas de la reanudación de un juego en memoria (QR-1). Reanudar el **proceso** y recuperar su
/// **ventana** son dos etapas distintas: que `NtResumeProcess` funcione no significa que el juego
/// vuelva a verse. Solo [`ResumeStage::ForegroundConfirmed`] (o [`ResumeStage::NoWindow`], si el
/// juego no tiene ventana) cuenta como recuperación completa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResumeStage {
    /// Proceso suspendido.
    Suspended,
    /// Reanudando sus procesos.
    Resuming,
    /// Windows reanudó todos sus hilos.
    ProcessResumed,
    /// Localizando la ventana principal.
    WindowDiscovery,
    /// La ventana está minimizada u oculta y se está restaurando.
    WindowRestoring,
    /// Se pidió el primer plano; falta confirmarlo.
    FocusRequested,
    /// `GetForegroundWindow` devuelve una ventana del juego.
    ForegroundConfirmed,
    /// El juego se reanudó pero quedó detrás de otra ventana (Windows no concedió el primer plano).
    BackgroundActive,
    /// El juego no tiene ventana (o no volvió a mostrarla): el proceso está reanudado.
    NoWindow,
    /// La reanudación no se completó.
    ResumeFailed,
}

/// Continuidad de una sesión ante transiciones del sistema (NOVA 2.0, QR-S). La escribe el
/// coordinador de recuperación (`nova_engine::recovery`); `None` = no ha habido ninguna.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Continuity {
    /// Windows entró en suspensión/hibernación con la sesión abierta; pendiente de comprobar.
    SystemSuspended,
    /// Tras volver de suspensión/hibernación los procesos son los mismos (PID + hora de
    /// creación verificados): la sesión se conservó.
    Preserved,
    /// Los procesos ya no existen tras la transición (reinicio, apagado, Inicio rápido o cierre).
    Lost,
    /// Quedan procesos pero la identidad o el estado no se pudieron confirmar.
    RecoveryFailed,
}

impl Continuity {
    pub const ALL: [Continuity; 4] = [Self::SystemSuspended, Self::Preserved, Self::Lost, Self::RecoveryFailed];
    pub fn key(self) -> &'static str {
        match self {
            Self::SystemSuspended => "SYSTEM_SUSPENDED",
            Self::Preserved => "PRESERVED",
            Self::Lost => "LOST",
            Self::RecoveryFailed => "RECOVERY_FAILED",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }
}

impl ResumeStage {
    pub const ALL: [ResumeStage; 10] = [
        Self::Suspended,
        Self::Resuming,
        Self::ProcessResumed,
        Self::WindowDiscovery,
        Self::WindowRestoring,
        Self::FocusRequested,
        Self::ForegroundConfirmed,
        Self::BackgroundActive,
        Self::NoWindow,
        Self::ResumeFailed,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Suspended => "SUSPENDED",
            Self::Resuming => "RESUMING",
            Self::ProcessResumed => "PROCESS_RESUMED",
            Self::WindowDiscovery => "WINDOW_DISCOVERY",
            Self::WindowRestoring => "WINDOW_RESTORING",
            Self::FocusRequested => "FOCUS_REQUESTED",
            Self::ForegroundConfirmed => "FOREGROUND_CONFIRMED",
            Self::BackgroundActive => "BACKGROUND_ACTIVE",
            Self::NoWindow => "NO_WINDOW",
            Self::ResumeFailed => "RESUME_FAILED",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }
    /// Etapas de la ventana que el agente guarda mientras el juego está en marcha.
    pub fn is_window_stage(self) -> bool {
        matches!(
            self,
            Self::ProcessResumed
                | Self::WindowDiscovery
                | Self::WindowRestoring
                | Self::FocusRequested
                | Self::ForegroundConfirmed
                | Self::BackgroundActive
                | Self::NoWindow
        )
    }
    /// ¿Recuperación completa (el usuario ya está viendo el juego o no hay ventana que ver)?
    pub fn is_complete(self) -> bool {
        matches!(self, Self::ForegroundConfirmed | Self::NoWindow)
    }
}

/// Por qué una sesión está en [`SessionState::Failed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FailureKind {
    /// El proceso terminó mientras estaba suspendido (o desapareció).
    Lost,
    /// Windows se reinició: una sesión en memoria no sobrevive a eso.
    LostReboot,
    /// La reanudación o restauración no se pudo completar.
    RestoreFailed,
    /// El estado guardado falta o no coincide con su huella.
    Corrupt,
}

impl FailureKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Lost => "LOST",
            Self::LostReboot => "LOST_REBOOT",
            Self::RestoreFailed => "RESTORE_FAILED",
            Self::Corrupt => "CORRUPT",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        [Self::Lost, Self::LostReboot, Self::RestoreFailed, Self::Corrupt].into_iter().find(|f| f.key() == k)
    }
}

/// Hilo aceptado por la excepción controlada de Quick Resume (suspensión pendiente en el núcleo):
/// al reanudar se comprueba que su contador vuelve a `count_before`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelPendingThread {
    pub tid: u32,
    pub count_before: u32,
}

/// Proceso del juego registrado en la sesión.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProc {
    pub pid: u32,
    /// Marca de creación: junto al PID identifica al proceso aunque Windows reutilice el PID.
    pub start: u64,
    pub name: String,
    /// Hilos que ya estaban suspendidos antes de que NOVA suspendiera (línea base).
    #[serde(default)]
    pub baseline_suspended: u32,
    /// Hilos de este proceso con la suspensión pendiente en el núcleo (excepción controlada).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kernel_pending: Vec<KernelPendingThread>,
}

/// Ventana de un juego que NOVA ocultó al suspenderlo, con su estado **antes** de que NOVA la
/// tocara. NOVA no cambia estilos, dueños ni relaciones entre ventanas: solo la oculta
/// (`SW_HIDE`) y la vuelve a mostrar. Los estilos se guardan para comprobarlo al restaurar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenWindow {
    pub hwnd: i64,
    /// Proceso dueño: al restaurar, la ventana debe seguir siendo de ese proceso.
    pub pid: u32,
    /// ¿Era la ventana principal del juego?
    #[serde(default)]
    pub main: bool,
    /// Estado original: minimizada / maximizada (si no, normal).
    #[serde(default)]
    pub was_iconic: bool,
    #[serde(default)]
    pub was_maximized: bool,
    /// Estilos originales (GWL_STYLE / GWL_EXSTYLE), solo para verificación.
    #[serde(default)]
    pub style: i64,
    #[serde(default)]
    pub ex_style: i64,
}

/// Estado guardado de un emulador (QR-E).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub slot: u32,
    pub saved_at: Timestamp,
}

/// Límite inicial aprobado de sesiones nativas suspendidas (ADR-0002, condición 4).
pub const MAX_NATIVE_SUSPENDED_SESSIONS: usize = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    /// Juego de la biblioteca. Se conserva aunque el juego se elimine (`orphaned`).
    pub game_id: Option<GameId>,
    /// Nombre del juego al crear la sesión (para mostrarla aunque el juego ya no exista).
    pub game_name: String,
    pub install_path: Option<String>,
    pub tier: SessionTier,
    pub state: SessionState,
    pub failure: Option<FailureKind>,
    /// Última explicación para el usuario (motivo de QR-0, aviso, error).
    pub detail: Option<String>,
    pub launched_at: Option<Timestamp>,
    /// Momento de la última suspensión / guardado.
    pub captured_at: Option<Timestamp>,
    pub last_resumed_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    /// Arranque de Windows en el que vive la sesión (detecta reinicios).
    pub boot_time: Option<Timestamp>,
    pub processes: Vec<SessionProc>,
    /// RAM residente del juego antes de suspender (medida).
    pub working_set_bytes: Option<u64>,
    /// RAM que quedó libre en el equipo, medida unos segundos después de suspender: lo recortado
    /// menos lo que Windows conservó comprimido en la propia RAM. `None` hasta entonces.
    pub resident_ram_freed_bytes: Option<u64>,
    /// Memoria comprometida del juego al suspender. QR-1 no la reduce.
    pub committed_bytes: Option<u64>,
    /// VRAM dedicada del juego al suspender (medida con PDH). QR-1 no la libera.
    pub vram_bytes: Option<u64>,
    /// Memoria GPU compartida (RAM usada por la GPU) al suspender, medida.
    pub gpu_shared_bytes: Option<u64>,
    /// Duración medida de la última suspensión / reanudación (ms).
    pub suspend_ms: Option<u64>,
    pub resume_ms: Option<u64>,
    /// Suspensión profunda: se recortó el working set tras congelar.
    pub deep: bool,
    /// Working set **privado** (páginas residentes no compartidas) antes y después del recorte.
    /// `None` si Windows no lo expone (necesita `PROCESS_MEMORY_COUNTERS_EX2`).
    #[serde(default)]
    pub private_ws_before: Option<u64>,
    #[serde(default)]
    pub private_ws_after: Option<u64>,
    /// Tiempo de CPU acumulado por el árbol al terminar de suspender (ms). Sirve para medir si
    /// consume CPU mientras está suspendido.
    #[serde(default)]
    pub cpu_time_at_suspend_ms: Option<u64>,
    /// Huella de los dispositivos de entrada al suspender: si cambia (mando desconectado y vuelto a
    /// conectar), al reanudar se repite el aviso de cambio de dispositivos al juego.
    #[serde(default)]
    pub devices_fp: Option<u64>,
    /// Ventana principal del juego (HWND) elegida al suspender. Ayuda a reencontrarla al reanudar;
    /// siempre se vuelve a validar (sigue existiendo y pertenece a un proceso de la sesión).
    #[serde(default)]
    pub main_hwnd: Option<i64>,
    /// Etapa de la ventana tras la última reanudación (ver [`ResumeStage`]).
    #[serde(default)]
    pub window_stage: Option<ResumeStage>,
    #[serde(default)]
    pub window_stage_at: Option<Timestamp>,
    /// Ventanas del juego que NOVA ocultó al suspenderlo (fuera de Alt+Tab y de la barra de
    /// tareas) y su estado original. Se vacía al volver a mostrarlas.
    #[serde(default)]
    pub hidden_windows: Vec<HiddenWindow>,
    /// Resultado de la última transición del sistema (suspensión/hibernación) para esta sesión.
    #[serde(default)]
    pub continuity: Option<Continuity>,
    #[serde(default)]
    pub continuity_at: Option<Timestamp>,
    /// Aviso de QR-X sobre una sesión viva (última suspensión fallida, recuperación por revisar).
    #[serde(default)]
    pub fault: Option<crate::qrx::QrxFault>,
    pub checkpoint: Option<Checkpoint>,
    /// Perfil del emulador (QR-E), JSON propio del adaptador.
    #[serde(skip)]
    pub emu_json: Option<String>,
    pub pinned: bool,
    pub priority: i32,
    pub orphaned: bool,
}

impl Session {
    pub fn new(id: SessionId, game_id: GameId, game_name: String, tier: SessionTier, now: Timestamp) -> Self {
        Self {
            id,
            game_id: Some(game_id),
            game_name,
            install_path: None,
            tier,
            state: SessionState::Launching,
            failure: None,
            detail: None,
            launched_at: Some(now),
            captured_at: None,
            last_resumed_at: None,
            ended_at: None,
            boot_time: None,
            processes: Vec::new(),
            working_set_bytes: None,
            resident_ram_freed_bytes: None,
            committed_bytes: None,
            vram_bytes: None,
            gpu_shared_bytes: None,
            suspend_ms: None,
            resume_ms: None,
            deep: false,
            private_ws_before: None,
            private_ws_after: None,
            cpu_time_at_suspend_ms: None,
            devices_fp: None,
            main_hwnd: None,
            window_stage: None,
            window_stage_at: None,
            hidden_windows: Vec::new(),
            continuity: None,
            continuity_at: None,
            fault: None,
            checkpoint: None,
            emu_json: None,
            pinned: false,
            priority: 0,
            orphaned: false,
        }
    }

    pub fn pids(&self) -> Vec<u32> {
        self.processes.iter().map(|p| p.pid).collect()
    }

    /// Ciclo de vida público (ver [`Lifecycle`]).
    pub fn lifecycle(&self) -> Lifecycle {
        match self.state {
            SessionState::Launching | SessionState::Running => Lifecycle::Running,
            SessionState::Capturing => Lifecycle::Suspending,
            SessionState::Suspended | SessionState::Saved => Lifecycle::Suspended,
            SessionState::Restoring => Lifecycle::Resuming,
            SessionState::Closing => Lifecycle::Closing,
            SessionState::Ended => Lifecycle::Closed,
            SessionState::Failed => match self.failure {
                Some(FailureKind::Lost | FailureKind::LostReboot) => Lifecycle::Orphaned,
                _ => Lifecycle::Failed,
            },
        }
    }

    /// Etapa pública de la reanudación (ver [`ResumeStage`]). `None` si la sesión nunca se
    /// suspendió ni reanudó (o no es QR-1).
    pub fn resume_stage(&self) -> Option<ResumeStage> {
        if self.tier != SessionTier::Qr1 {
            return None;
        }
        match self.state {
            SessionState::Suspended => Some(ResumeStage::Suspended),
            SessionState::Restoring => Some(self.window_stage.filter(|w| w.is_window_stage()).unwrap_or(ResumeStage::Resuming)),
            SessionState::Failed if self.failure == Some(FailureKind::RestoreFailed) => Some(ResumeStage::ResumeFailed),
            SessionState::Running => self.window_stage.filter(|w| w.is_window_stage()),
            _ => None,
        }
    }
}

/// Proyección que la biblioteca usa para pintar el indicador de una tarjeta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBadge {
    pub session_id: SessionId,
    pub tier: SessionTier,
    pub state: SessionState,
}

/// Medición real de una operación (suspender, reanudar), para estadísticas por juego.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measurement {
    pub game_id: Option<GameId>,
    pub session_id: SessionId,
    /// `SUSPEND`, `RESUME`, `SAVE`, `RESTORE`.
    pub kind: String,
    pub at: Timestamp,
    pub duration_ms: u64,
    pub deep: bool,
    pub working_set: Option<u64>,
    pub working_set_after: Option<u64>,
    pub commit_bytes: Option<u64>,
    pub vram_bytes: Option<u64>,
    pub gpu_shared_bytes: Option<u64>,
    /// La ventana respondió tras reanudar (`None`: no comprobable).
    pub responsive: Option<bool>,
    /// Tiempo hasta detectar renderizado en la GPU tras reanudar (`None`: no detectado / no medible).
    pub render_ms: Option<u64>,
    pub detail: Option<String>,
    /// Working set privado antes/después (si Windows lo expone).
    #[serde(default)]
    pub private_ws: Option<u64>,
    #[serde(default)]
    pub private_ws_after: Option<u64>,
}

/// Una transición registrada en el historial de la sesión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEvent {
    pub at: Timestamp,
    pub from_state: Option<SessionState>,
    pub to_state: Option<SessionState>,
    pub detail: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_roundtrip() {
        for s in ALL_STATES {
            assert_eq!(SessionState::from_key(s.key()), Some(s));
        }
        assert_eq!(SessionTier::from_key("QR0"), Some(SessionTier::Qr0));
        for t in [SessionTier::Qr1, SessionTier::QrE, SessionTier::Qr0] {
            assert_eq!(serde_json::to_value(t).unwrap(), t.key(), "JSON = clave de la base de datos");
        }
        assert_eq!(FailureKind::from_key("LOST_REBOOT"), Some(FailureKind::LostReboot));
        assert!(!SessionState::Failed.is_live());
        assert!(SessionState::Launching.is_live());
        assert!(SessionState::live_sql_list().starts_with("'LAUNCHING'"));
        assert!(SessionState::Closing.is_live());
    }

    #[test]
    fn resume_stage_separates_process_and_window() {
        let mut s = Session::new(SessionId("r".into()), GameId("g".into()), "G".into(), SessionTier::Qr1, 0);
        s.state = SessionState::Suspended;
        assert_eq!(s.resume_stage(), Some(ResumeStage::Suspended));
        s.state = SessionState::Restoring;
        assert_eq!(s.resume_stage(), Some(ResumeStage::Resuming));
        s.window_stage = Some(ResumeStage::WindowDiscovery);
        assert_eq!(s.resume_stage(), Some(ResumeStage::WindowDiscovery));
        // Proceso reanudado pero detrás de otra ventana: no es «recuperado del todo».
        s.state = SessionState::Running;
        s.window_stage = Some(ResumeStage::BackgroundActive);
        assert_eq!(s.resume_stage(), Some(ResumeStage::BackgroundActive));
        assert!(!ResumeStage::BackgroundActive.is_complete());
        assert!(ResumeStage::ForegroundConfirmed.is_complete());
        // Un fallo de reanudación se expone como RESUME_FAILED.
        s.state = SessionState::Failed;
        s.failure = Some(FailureKind::RestoreFailed);
        assert_eq!(s.resume_stage(), Some(ResumeStage::ResumeFailed));
        for st in ResumeStage::ALL {
            assert_eq!(ResumeStage::from_key(st.key()), Some(st));
            assert_eq!(serde_json::to_value(st).unwrap(), st.key());
        }
        // QR-0 nunca tiene etapas de Quick Resume.
        s.tier = SessionTier::Qr0;
        assert_eq!(s.resume_stage(), None);
    }

    #[test]
    fn transitions_are_explicit() {
        use SessionState::*;
        // Flujo normal de Quick Resume.
        for (a, b) in [(Launching, Running), (Running, Capturing), (Capturing, Suspended), (Suspended, Restoring), (Restoring, Running)] {
            assert!(a.can_transition_to(b), "{a:?} → {b:?}");
        }
        // Cierre ordenado y tiempo agotado.
        assert!(Suspended.can_transition_to(Closing));
        assert!(Closing.can_transition_to(Ended));
        assert!(Closing.can_transition_to(Running));
        // Inválidas.
        assert!(!Ended.can_transition_to(Running));
        assert!(!Saved.can_transition_to(Suspended));
        assert!(!Launching.can_transition_to(Suspended));
        assert!(!Closing.can_transition_to(Suspended));
        assert!(!Ended.can_transition_to(Ended));
    }

    #[test]
    fn lifecycle_marks_orphans_as_not_recoverable() {
        let mut s = Session::new(SessionId("x".into()), GameId("g".into()), "G".into(), SessionTier::Qr1, 1);
        assert_eq!(s.lifecycle(), Lifecycle::Running);
        s.state = SessionState::Capturing;
        assert_eq!(s.lifecycle(), Lifecycle::Suspending);
        s.state = SessionState::Failed;
        s.failure = Some(FailureKind::LostReboot);
        assert_eq!(s.lifecycle(), Lifecycle::Orphaned);
        s.failure = Some(FailureKind::RestoreFailed);
        assert_eq!(s.lifecycle(), Lifecycle::Failed);
        s.state = SessionState::Ended;
        assert_eq!(s.lifecycle(), Lifecycle::Closed);
    }
}
