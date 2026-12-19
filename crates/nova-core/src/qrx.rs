//! NOVA QR-X: modelo puro de la capa de orquestación de Quick Resume (sin E/S ni Windows).
//!
//! QR-X no captura procesos ni sustituye al motor de sesiones: coordina los tres mecanismos que sí
//! existen en Windows y describe con precisión qué garantiza cada uno.
//!
//! | Mecanismo | Qué conserva | Sobrevive a |
//! |---|---|---|
//! | `QR1` | El proceso, congelado en memoria | cambiar de juego, suspensión del equipo |
//! | `QR1` + hibernación (S4) | El mismo proceso, dentro de la imagen de **todo Windows** | además, apagar el equipo *hibernando* |
//! | `QRE` | Un estado guardado por el emulador, en disco | además, apagar y reiniciar Windows |
//!
//! [`QrxState`] es la máquina de estados pública. Se **deriva** de [`Session`] (la única fuente de
//! verdad, con sus propias transiciones en `SessionState::can_transition_to`), de modo que no puede
//! contradecirla.

use serde::{Deserialize, Serialize};

use crate::sessions::{FailureKind, Session, SessionState, SessionTier};

/// Ciclos seguidos (hibernar → volver → reanudar → confirmar) para dar un juego por validado en S4.
pub const S4_REQUIRED_CYCLES: u32 = 5;

/// Estado público de una sesión en QR-X.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QrxState {
    /// NOVA abrió el juego y está identificando su proceso.
    Discovered,
    Running,
    Suspending,
    /// Congelado en memoria (QR1) o guardado en disco (QRE); ver [`Persistence`].
    Suspended,
    /// QR1: reanudando el mismo proceso.
    Resuming,
    /// QRE: abriendo el emulador y cargando el estado.
    Restoring,
    Closing,
    Closed,
    /// En marcha, pero NOVA no lo suspende (anticheat, permisos, preferencia del usuario).
    Incompatible,
    /// La última suspensión falló y se deshizo: el juego sigue en marcha.
    SuspendFailed,
    ResumeFailed,
    /// El proceso terminó por otro motivo mientras estaba suspendido.
    Lost,
    LostReboot,
    CheckpointCorrupted,
    /// El estado guardado está intacto, pero el juego, el núcleo o el emulador cambiaron.
    EnvironmentMismatch,
    /// El juego sobrevivió a una transición del sistema, pero algo no cuadra: hay que revisarlo.
    RecoveryRequired,
}

pub const ALL_QRX_STATES: [QrxState; 16] = [
    QrxState::Discovered,
    QrxState::Running,
    QrxState::Suspending,
    QrxState::Suspended,
    QrxState::Resuming,
    QrxState::Restoring,
    QrxState::Closing,
    QrxState::Closed,
    QrxState::Incompatible,
    QrxState::SuspendFailed,
    QrxState::ResumeFailed,
    QrxState::Lost,
    QrxState::LostReboot,
    QrxState::CheckpointCorrupted,
    QrxState::EnvironmentMismatch,
    QrxState::RecoveryRequired,
];

impl QrxState {
    /// Sin vuelta atrás: solo queda limpiar el registro.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Closed | Self::Lost | Self::LostReboot | Self::CheckpointCorrupted)
    }

    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::SuspendFailed
                | Self::ResumeFailed
                | Self::Lost
                | Self::LostReboot
                | Self::CheckpointCorrupted
                | Self::EnvironmentMismatch
                | Self::RecoveryRequired
        )
    }

    /// ¿Es válida la transición pública `self → to`?
    pub fn can_transition_to(self, to: QrxState) -> bool {
        use QrxState::*;
        if self == to {
            return !self.is_terminal();
        }
        match self {
            Discovered => matches!(to, Running | Incompatible | Closed),
            Running => matches!(to, Suspending | Closing | Closed | Incompatible),
            // → Running: rollback limpio (p. ej. sin memoria). → SuspendFailed: rollback tras un fallo.
            Suspending => matches!(to, Suspended | Running | SuspendFailed | Incompatible | Closed),
            Suspended => {
                matches!(
                    to,
                    Resuming
                        | Restoring
                        | Running
                        | Closing
                        | Closed
                        | Lost
                        | LostReboot
                        | CheckpointCorrupted
                        | EnvironmentMismatch
                        | RecoveryRequired
                )
            }
            Resuming => matches!(to, Running | ResumeFailed | Lost | Closed | RecoveryRequired),
            // → Suspended: la carga no se confirmó y el estado guardado se conserva.
            Restoring => matches!(to, Running | Suspended | ResumeFailed | Closed),
            Closing => matches!(to, Closed | Running | Incompatible),
            Incompatible => matches!(to, Closing | Closed | Running),
            SuspendFailed => matches!(to, Suspending | Running | Incompatible | Closing | Closed),
            ResumeFailed => matches!(to, Resuming | Restoring | Running | Closing | Closed | Lost),
            // El usuario acepta el entorno nuevo, o vuelve a poner el original.
            EnvironmentMismatch => matches!(to, Restoring | Suspended | CheckpointCorrupted | Closed),
            RecoveryRequired => matches!(to, Resuming | Running | Closing | Closed | Lost),
            Lost | LostReboot | CheckpointCorrupted => matches!(to, Closed),
            Closed => false,
        }
    }
}

/// Aviso que acompaña a una sesión viva sin cambiar su estado interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QrxFault {
    SuspendFailed,
    RecoveryRequired,
}

impl QrxFault {
    pub fn key(self) -> &'static str {
        match self {
            Self::SuspendFailed => "SUSPEND_FAILED",
            Self::RecoveryRequired => "RECOVERY_REQUIRED",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        [Self::SuspendFailed, Self::RecoveryRequired].into_iter().find(|f| f.key() == k)
    }
}

/// Dónde está lo que permite volver a la partida.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Persistence {
    None,
    /// En la RAM del proceso (QR1). Hibernar la conserva porque Windows guarda **toda** la memoria.
    Memory,
    /// En un archivo verificado (QRE).
    Disk,
}

/// Transiciones a las que sobrevive una sesión pausada.
pub fn survives(p: Persistence) -> &'static [&'static str] {
    match p {
        Persistence::None => &[],
        Persistence::Memory => &["SWITCH", "SLEEP", "HIBERNATE"],
        Persistence::Disk => &["SWITCH", "SLEEP", "HIBERNATE", "SHUTDOWN", "REBOOT"],
    }
}

pub fn persistence_of(s: &Session) -> Persistence {
    match (s.tier, s.state) {
        (SessionTier::Qr1, SessionState::Suspended) => Persistence::Memory,
        (SessionTier::QrE, SessionState::Saved) => Persistence::Disk,
        // Un fallo al restaurar no borra el estado guardado.
        (SessionTier::QrE, SessionState::Failed) if s.failure == Some(FailureKind::RestoreFailed) && s.checkpoint.is_some() => {
            Persistence::Disk
        }
        _ => Persistence::None,
    }
}

/// Estado público de una sesión. `env_blocked`: su estado guardado no encaja con el entorno actual.
pub fn state_of(s: &Session, env_blocked: bool) -> QrxState {
    match s.state {
        SessionState::Launching => QrxState::Discovered,
        SessionState::Running => match (s.tier, s.fault) {
            (_, Some(QrxFault::RecoveryRequired)) => QrxState::RecoveryRequired,
            (SessionTier::Qr0, _) => QrxState::Incompatible,
            (_, Some(QrxFault::SuspendFailed)) => QrxState::SuspendFailed,
            _ => QrxState::Running,
        },
        SessionState::Capturing => QrxState::Suspending,
        SessionState::Suspended if s.fault == Some(QrxFault::RecoveryRequired) => QrxState::RecoveryRequired,
        SessionState::Saved if env_blocked => QrxState::EnvironmentMismatch,
        SessionState::Suspended | SessionState::Saved => QrxState::Suspended,
        SessionState::Restoring if s.tier == SessionTier::QrE => QrxState::Restoring,
        SessionState::Restoring => QrxState::Resuming,
        SessionState::Closing => QrxState::Closing,
        SessionState::Ended => QrxState::Closed,
        SessionState::Failed => match s.failure {
            Some(FailureKind::LostReboot) => QrxState::LostReboot,
            Some(FailureKind::Corrupt) => QrxState::CheckpointCorrupted,
            Some(FailureKind::RestoreFailed) => QrxState::ResumeFailed,
            Some(FailureKind::Lost) | None => QrxState::Lost,
        },
    }
}

// -------------------------------------------------------------------- estrategia

/// Lo que se sabe de un juego antes de abrirlo.
#[derive(Debug, Clone, Default)]
pub struct StrategyInput {
    /// Motivo por el que nunca se suspende (anticheat, preferencia, incompatibilidad confirmada).
    pub blocked: Option<String>,
    /// Emulador con adaptador: su nombre y si está listo (`Err` = qué falta).
    pub emulator: Option<(String, Result<(), String>)>,
}

/// Mecanismo elegido y por qué.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Strategy {
    pub tier: SessionTier,
    /// Explicación para el usuario; `None` si es el camino normal.
    pub note: Option<String>,
}

/// Regla única de selección: el bloqueo manda; después, la persistencia más fuerte que esté lista.
pub fn select_strategy(i: &StrategyInput) -> Strategy {
    if let Some(why) = &i.blocked {
        return Strategy { tier: SessionTier::Qr0, note: Some(why.clone()) };
    }
    match &i.emulator {
        Some((_, Ok(()))) => Strategy { tier: SessionTier::QrE, note: None },
        Some((label, Err(why))) => Strategy {
            tier: SessionTier::Qr1,
            note: Some(format!("{label} no está listo para guardar estados ({why}). Se usará la suspensión en memoria.")),
        },
        None => Strategy { tier: SessionTier::Qr1, note: None },
    }
}

// -------------------------------------------------------------------- salud tras reanudar

/// Señales observadas desde fuera del juego después de reanudarlo. `None` = no se pudo medir.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeSignals {
    /// Mismo PID y misma hora de creación.
    pub same_process: bool,
    /// ¿Se esperaba una ventana? (la tenía al suspenderse).
    pub window_expected: bool,
    pub window: bool,
    /// La ventana atiende mensajes.
    pub responsive: Option<bool>,
    /// La GPU volvió a recibir trabajo 3D del juego.
    pub rendering: Option<bool>,
}

/// Veredicto del validador. Que el proceso exista **no** basta para dar un juego por recuperado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResumeHealth {
    /// Proceso, ventana, respuesta y dibujo comprobados.
    Healthy,
    /// Nada falla, pero falta alguna señal (p. ej. un menú estático no dibuja).
    Unconfirmed,
    NotResponding,
    NoWindow,
    Gone,
}

impl ResumeHealth {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::NotResponding | Self::NoWindow | Self::Gone)
    }
}

pub fn assess_health(s: &ResumeSignals) -> ResumeHealth {
    if !s.same_process {
        return ResumeHealth::Gone;
    }
    if s.window_expected && !s.window {
        return ResumeHealth::NoWindow;
    }
    if s.responsive == Some(false) {
        return ResumeHealth::NotResponding;
    }
    if s.window && s.responsive == Some(true) && s.rendering == Some(true) {
        return ResumeHealth::Healthy;
    }
    ResumeHealth::Unconfirmed
}

// -------------------------------------------------------------------- validación S4

/// Resultado de un ciclo de hibernación para un juego.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CycleStatus {
    /// El juego volvió con el equipo; falta reanudarlo.
    Pending,
    /// Las comprobaciones automáticas pasaron; falta que el usuario confirme imagen, sonido y mando.
    AwaitingUser,
    /// Comprobado y confirmado.
    Passed,
    Failed,
}

impl CycleStatus {
    pub const ALL: [CycleStatus; 4] = [Self::Pending, Self::AwaitingUser, Self::Passed, Self::Failed];
    pub fn key(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::AwaitingUser => "AWAITING_USER",
            Self::Passed => "PASSED",
            Self::Failed => "FAILED",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// Clasificación de un juego frente a la hibernación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum S4Level {
    Untested,
    /// Con ciclos correctos, pero menos de los exigidos.
    InProgress,
    Validated,
    /// El último ciclo terminado falló.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct S4Summary {
    pub level: S4Level,
    /// Ciclos correctos seguidos, desde el más reciente.
    pub streak: u32,
    pub required: u32,
    pub passed: u32,
    pub failed: u32,
}

/// Resume los ciclos de un juego, **del más reciente al más antiguo**. Los que siguen a medias no
/// suman ni rompen la racha.
pub fn s4_summary(newest_first: &[CycleStatus]) -> S4Summary {
    let done: Vec<CycleStatus> = newest_first.iter().copied().filter(|s| matches!(s, CycleStatus::Passed | CycleStatus::Failed)).collect();
    let streak = done.iter().take_while(|s| **s == CycleStatus::Passed).count() as u32;
    let passed = done.iter().filter(|s| **s == CycleStatus::Passed).count() as u32;
    let level = match done.first() {
        None => S4Level::Untested,
        Some(CycleStatus::Failed) => S4Level::Failed,
        _ if streak >= S4_REQUIRED_CYCLES => S4Level::Validated,
        _ => S4Level::InProgress,
    };
    S4Summary { level, streak, required: S4_REQUIRED_CYCLES, passed, failed: done.len() as u32 - passed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::GameId;
    use crate::sessions::{Checkpoint, SessionId, ALL_STATES};

    fn session(tier: SessionTier, state: SessionState) -> Session {
        let mut s = Session::new(SessionId("s".into()), GameId("g".into()), "G".into(), tier, 0);
        s.state = state;
        s
    }

    #[test]
    fn every_internal_transition_is_also_valid_in_public_state() {
        // La vista pública no puede prohibir algo que el motor hace, ni al revés.
        for tier in [SessionTier::Qr1, SessionTier::QrE] {
            for a in ALL_STATES {
                for b in ALL_STATES {
                    let reachable = match tier {
                        SessionTier::Qr1 => a != SessionState::Saved && b != SessionState::Saved,
                        _ => a != SessionState::Suspended && b != SessionState::Suspended,
                    };
                    // Los fallos llevan motivo: se prueban aparte.
                    if !reachable || a == b || [a, b].contains(&SessionState::Failed) || !a.can_transition_to(b) {
                        continue;
                    }
                    let (pa, pb) = (state_of(&session(tier, a), false), state_of(&session(tier, b), false));
                    assert!(pa.can_transition_to(pb), "{tier:?}: {a:?}→{b:?} = {pa:?}→{pb:?}");
                }
            }
        }
    }

    #[test]
    fn arbitrary_transitions_are_rejected() {
        use QrxState::*;
        for (a, b) in [
            (Running, Suspended),
            (Suspended, Suspending),
            (LostReboot, Running),
            (LostReboot, Resuming),
            (CheckpointCorrupted, Restoring),
            (Closed, Running),
            (Incompatible, Suspending),
            (EnvironmentMismatch, Running),
        ] {
            assert!(!a.can_transition_to(b), "{a:?}→{b:?}");
        }
        for s in ALL_QRX_STATES.into_iter().filter(|s| s.is_terminal()) {
            assert!(ALL_QRX_STATES.into_iter().all(|t| t == Closed || !s.can_transition_to(t)), "{s:?} no tiene vuelta atrás");
        }
    }

    #[test]
    fn failures_and_faults_have_their_own_state() {
        let mut s = session(SessionTier::Qr1, SessionState::Failed);
        for (f, want) in [
            (FailureKind::Lost, QrxState::Lost),
            (FailureKind::LostReboot, QrxState::LostReboot),
            (FailureKind::RestoreFailed, QrxState::ResumeFailed),
            (FailureKind::Corrupt, QrxState::CheckpointCorrupted),
        ] {
            s.failure = Some(f);
            assert_eq!(state_of(&s, false), want);
            assert!(want.is_error());
        }
        let mut r = session(SessionTier::Qr1, SessionState::Running);
        r.fault = Some(QrxFault::SuspendFailed);
        assert_eq!(state_of(&r, false), QrxState::SuspendFailed);
        assert!(QrxState::SuspendFailed.can_transition_to(QrxState::Suspending), "se puede reintentar");
        assert_eq!(state_of(&session(SessionTier::Qr0, SessionState::Running), false), QrxState::Incompatible);
        assert_eq!(state_of(&session(SessionTier::QrE, SessionState::Saved), true), QrxState::EnvironmentMismatch);
    }

    #[test]
    fn memory_is_never_presented_as_persistent() {
        let mem = session(SessionTier::Qr1, SessionState::Suspended);
        assert_eq!(persistence_of(&mem), Persistence::Memory);
        assert!(!survives(Persistence::Memory).contains(&"REBOOT") && !survives(Persistence::Memory).contains(&"SHUTDOWN"));
        assert!(survives(Persistence::Memory).contains(&"HIBERNATE"));
        let mut disk = session(SessionTier::QrE, SessionState::Saved);
        assert_eq!(persistence_of(&disk), Persistence::Disk);
        disk.state = SessionState::Failed;
        disk.failure = Some(FailureKind::RestoreFailed);
        assert_eq!(persistence_of(&disk), Persistence::None, "sin checkpoint no hay nada en disco");
        disk.checkpoint = Some(Checkpoint { path: "p".into(), bytes: 1, sha256: "x".into(), slot: 0, saved_at: 0 });
        assert_eq!(persistence_of(&disk), Persistence::Disk);
    }

    #[test]
    fn strategy_prefers_the_strongest_ready_mechanism_and_blocks_first() {
        let emu = |r: Result<(), String>| Some(("RetroArch".to_string(), r));
        assert_eq!(select_strategy(&StrategyInput::default()).tier, SessionTier::Qr1);
        assert_eq!(select_strategy(&StrategyInput { emulator: emu(Ok(())), ..Default::default() }).tier, SessionTier::QrE);
        let not_ready = select_strategy(&StrategyInput { emulator: emu(Err("comandos de red".into())), ..Default::default() });
        assert_eq!(not_ready.tier, SessionTier::Qr1);
        assert!(not_ready.note.unwrap().contains("comandos de red"));
        let blocked = select_strategy(&StrategyInput { blocked: Some("ANTICHEAT".into()), emulator: emu(Ok(())) });
        assert_eq!(blocked.tier, SessionTier::Qr0, "el bloqueo manda aunque el emulador esté listo");
    }

    #[test]
    fn an_existing_process_is_not_enough_to_be_healthy() {
        let ok = ResumeSignals { same_process: true, window_expected: true, window: true, responsive: Some(true), rendering: Some(true) };
        assert_eq!(assess_health(&ok), ResumeHealth::Healthy);
        let only_alive = ResumeSignals { same_process: true, ..Default::default() };
        assert_eq!(assess_health(&only_alive), ResumeHealth::Unconfirmed);
        assert_eq!(assess_health(&ResumeSignals { rendering: None, ..ok }), ResumeHealth::Unconfirmed);
        assert_eq!(assess_health(&ResumeSignals { window: false, ..ok }), ResumeHealth::NoWindow);
        assert_eq!(assess_health(&ResumeSignals { responsive: Some(false), ..ok }), ResumeHealth::NotResponding);
        assert_eq!(assess_health(&ResumeSignals { same_process: false, ..ok }), ResumeHealth::Gone);
    }

    #[test]
    fn s4_needs_five_passes_in_a_row() {
        use CycleStatus::*;
        assert_eq!(s4_summary(&[]).level, S4Level::Untested);
        assert_eq!(s4_summary(&[Pending, AwaitingUser]).level, S4Level::Untested);
        assert_eq!(s4_summary(&[Passed; 4]).level, S4Level::InProgress);
        assert_eq!(s4_summary(&[Passed; 5]).level, S4Level::Validated);
        // Un fallo en medio reinicia la cuenta; uno reciente la invalida.
        let mixed = s4_summary(&[Passed, Passed, Failed, Passed, Passed, Passed, Passed, Passed]);
        assert_eq!((mixed.level, mixed.streak, mixed.passed, mixed.failed), (S4Level::InProgress, 2, 7, 1));
        assert_eq!(s4_summary(&[Failed, Passed, Passed, Passed, Passed, Passed]).level, S4Level::Failed);
        // Un ciclo a medias no rompe una racha ya completa.
        assert_eq!(s4_summary(&[Pending, Passed, Passed, Passed, Passed, Passed]).level, S4Level::Validated);
    }
}
