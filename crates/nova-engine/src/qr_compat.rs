//! Clasificación de compatibilidad con Quick Resume, por juego, a partir de su **historial** de
//! intentos. El historial nunca se borra: «Volver a evaluar» solo marca desde cuándo se cuentan
//! los intentos.
//!
//! Estados (ver [`CompatStatus`]):
//! - **Compatible**: al menos [`COMPATIBLE_MIN_CYCLES`] ciclos completos (suspender + reanudar,
//!   ambos verificados) con el verificador actual, y el último intento salió bien.
//! - **Compatibilidad pendiente de pruebas**: aún no hay ciclos suficientes (o ninguno).
//! - **Suspensión fallida temporal**: el último intento falló por una causa que puede no repetirse
//!   (un proceso nuevo durante la suspensión, una llamada rechazada…).
//! - **Suspensión parcial**: el último intento dejó hilos sin suspender y la excepción controlada
//!   no los aceptó.
//! - **Verificación inconclusa**: faltaban datos para verificar (contadores o detalle de hilos
//!   ilegibles). No es prueba de incompatibilidad.
//! - **Error de permisos**: Windows negó el acceso (juego elevado, proceso protegido…).
//! - **Recuperación incompleta**: tras cancelar no se pudo confirmar que todo volviera a su estado.
//!   Detiene las suspensiones automáticas de ese juego hasta que el usuario lo vuelva a evaluar.
//! - **Incompatibilidad confirmada**: la **misma firma** de fallo (tipo + proceso + motivo) se
//!   repitió [`CONFIRM_SAME_SIGNATURE`] veces en al menos [`CONFIRM_MIN_LAUNCHES`] lanzamientos
//!   distintos, sin ningún éxito entre medias, con el verificador actual.
//!
//! Por qué 3 veces en 2 lanzamientos: una causa pasajera (pantalla de carga, presión de memoria,
//! un proceso que arrancaba justo entonces) rara vez produce la misma firma en dos instancias
//! distintas del juego; dos lanzamientos descartan un estado raro de una sola instancia y la
//! tercera repetición descarta la coincidencia. En Spider-Man la firma fue idéntica en 7 de 7
//! intentos y 3 lanzamientos, así que el umbral no retrasa una conclusión real; y un único fallo
//! nunca basta. Los intentos inconclusos, los de permisos y los del verificador anterior no
//! cuentan para confirmar.

use serde::{Deserialize, Serialize};

/// Versión del verificador. 1: verificación por estados (hasta 0.6). 2: foto previa por hilo,
/// excepción controlada y rollback verificado por contador. Los intentos de otra versión se
/// conservan pero no cuentan.
pub const VERIFIER_VERSION: u32 = 2;
pub const CONFIRM_SAME_SIGNATURE: usize = 3;
pub const CONFIRM_MIN_LAUNCHES: usize = 2;
pub const COMPATIBLE_MIN_CYCLES: usize = 3;
/// Fallos con la misma firma en una sesión tras los que NOVA deja de intentarlo en esa sesión
/// (el juego sigue abierto; se vuelve a intentar en el próximo lanzamiento).
pub const SESSION_RETRY_LIMIT: usize = 2;

pub fn setting_key(game: &str) -> String {
    format!("qr.compat.{game}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatStatus {
    Compatible,
    PendingTests,
    TemporaryFailure,
    PartialSuspension,
    Inconclusive,
    PermissionError,
    RecoveryIncomplete,
    ConfirmedIncompatible,
}

impl CompatStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Compatible => "Compatible",
            Self::PendingTests => "Compatibilidad pendiente de pruebas",
            Self::TemporaryFailure => "Suspensión fallida temporal",
            Self::PartialSuspension => "Suspensión parcial",
            Self::Inconclusive => "Verificación inconclusa",
            Self::PermissionError => "Error de permisos",
            Self::RecoveryIncomplete => "Recuperación incompleta",
            Self::ConfirmedIncompatible => "Incompatibilidad confirmada",
        }
    }
    /// ¿Impide suspender automáticamente el juego en próximos lanzamientos?
    pub fn blocks(self) -> bool {
        matches!(self, Self::ConfirmedIncompatible | Self::RecoveryIncomplete)
    }
    /// ¿Se volverá a intentar (sin que el usuario haga nada)?
    pub fn retry_automatic(self) -> bool {
        !self.blocks()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    /// Suspensión verificada por el criterio normal.
    Suspended,
    /// Suspensión aceptada por la excepción controlada.
    SuspendedKernelWait,
    /// Reanudación verificada (cierra un ciclo).
    Resumed,
    PartialSuspension,
    Inconclusive,
    TemporaryFailure,
    PermissionError,
    RecoveryIncomplete,
    /// Bloqueo de una versión anterior de NOVA, migrado al historial (no cuenta).
    Legacy,
}

impl Outcome {
    fn success(self) -> bool {
        matches!(self, Self::Suspended | Self::SuspendedKernelWait | Self::Resumed)
    }
    /// Cuenta para confirmar una incompatibilidad.
    fn counts_for_confirmation(self) -> bool {
        matches!(self, Self::PartialSuspension | Self::TemporaryFailure)
    }
}

/// Un intento registrado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub at: i64,
    #[serde(default)]
    pub session: Option<String>,
    pub verifier: u32,
    pub outcome: Outcome,
    /// Causa legible.
    pub cause: String,
    /// Tipo técnico: `FAILED`, `INCOMPLETE`, `NEW_PROCESS`, código de rechazo de la excepción…
    #[serde(default)]
    pub kind: Option<String>,
    /// Proceso afectado (nombre) y su papel (`main` / `auxiliary`).
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub process_role: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    /// Hilos afectados (no verificados).
    #[serde(default)]
    pub threads: Vec<u32>,
    /// Resultado del rollback: «verificado», «incompleto: …» o `None` si no hubo rollback.
    #[serde(default)]
    pub rollback: Option<String>,
    /// Tiempo de recuperación (rollback o reanudación), ms.
    #[serde(default)]
    pub recovery_ms: Option<u64>,
    /// Diagnóstico detallado de la sesión (archivo con todas las muestras).
    #[serde(default)]
    pub diagnostic: Option<String>,
}

impl Attempt {
    pub fn new(at: i64, session: Option<String>, outcome: Outcome, cause: impl Into<String>) -> Self {
        Self {
            at,
            session,
            verifier: VERIFIER_VERSION,
            outcome,
            cause: cause.into(),
            kind: None,
            process: None,
            process_role: None,
            pid: None,
            threads: Vec::new(),
            rollback: None,
            recovery_ms: None,
            diagnostic: None,
        }
    }
    /// Firma del fallo: tipo + proceso + motivo. Los TID cambian en cada lanzamiento y no entran.
    pub fn signature(&self) -> String {
        format!("{:?}|{}|{}", self.outcome, self.process.as_deref().unwrap_or("?"), self.kind.as_deref().unwrap_or("?"))
    }
}

/// Historial de un juego (se guarda en ajustes, en JSON).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub attempts: Vec<Attempt>,
    /// Momentos en que el usuario pidió volver a evaluar (los intentos anteriores no cuentan).
    #[serde(default)]
    pub reevaluations: Vec<i64>,
}

impl History {
    pub fn parse(raw: Option<&str>) -> Self {
        raw.and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default()
    }
    fn since(&self) -> i64 {
        self.reevaluations.iter().copied().max().unwrap_or(i64::MIN)
    }
    /// Intentos que cuentan: verificador actual, posteriores a la última reevaluación.
    pub fn active(&self) -> impl Iterator<Item = &Attempt> {
        let since = self.since();
        self.attempts.iter().filter(move |a| a.verifier == VERIFIER_VERSION && a.at >= since && a.outcome != Outcome::Legacy)
    }
    /// Fallos con la firma de `a` en la misma sesión (incluido `a` si ya está registrado).
    pub fn same_in_session(&self, session: &str, signature: &str) -> usize {
        self.active().filter(|x| x.session.as_deref() == Some(session) && !x.outcome.success() && x.signature() == signature).count()
    }
}

/// Estado del juego, listo para la interfaz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assessment {
    pub status: CompatStatus,
    pub label: String,
    /// Explicación de por qué está en ese estado.
    pub reason: String,
    pub blocks: bool,
    pub retry_automatic: bool,
    pub process: Option<String>,
    pub process_role: Option<String>,
    pub successful_cycles: usize,
    pub counted_attempts: usize,
    pub total_attempts: usize,
    pub confirmed_signature: Option<String>,
    pub last: Option<Attempt>,
}

/// Evalúa el historial.
pub fn assess(h: &History) -> Assessment {
    let active: Vec<&Attempt> = h.active().collect();
    let cycles = active.iter().filter(|a| a.outcome == Outcome::Resumed).count();
    let last = active.last().copied().cloned();
    let mut status = CompatStatus::PendingTests;
    let mut reason = "Aún no hay suspensiones verificadas con esta versión de NOVA.".to_string();
    let mut confirmed = None;

    // Incompatibilidad confirmada: misma firma, suficientes veces y lanzamientos, sin éxitos entre medias.
    let mut by_sig: std::collections::BTreeMap<String, Vec<&Attempt>> = Default::default();
    for a in active.iter().filter(|a| a.outcome.counts_for_confirmation()) {
        by_sig.entry(a.signature()).or_default().push(a);
    }
    for (sig, list) in by_sig {
        let first = list[0].at;
        let succeeded_after =
            active.iter().any(|a| a.at >= first && matches!(a.outcome, Outcome::Suspended | Outcome::SuspendedKernelWait));
        let launches: std::collections::HashSet<_> = list.iter().map(|a| a.session.clone()).collect();
        if !succeeded_after && list.len() >= CONFIRM_SAME_SIGNATURE && launches.len() >= CONFIRM_MIN_LAUNCHES {
            confirmed = Some((sig, list.len(), launches.len(), list[list.len() - 1].cause.clone()));
        }
    }
    if let Some(l) = &last {
        status = match l.outcome {
            Outcome::Suspended | Outcome::SuspendedKernelWait | Outcome::Resumed => {
                if cycles >= COMPATIBLE_MIN_CYCLES {
                    CompatStatus::Compatible
                } else {
                    CompatStatus::PendingTests
                }
            }
            Outcome::PartialSuspension => CompatStatus::PartialSuspension,
            Outcome::Inconclusive => CompatStatus::Inconclusive,
            Outcome::TemporaryFailure => CompatStatus::TemporaryFailure,
            Outcome::PermissionError => CompatStatus::PermissionError,
            Outcome::RecoveryIncomplete => CompatStatus::RecoveryIncomplete,
            Outcome::Legacy => CompatStatus::PendingTests,
        };
        reason = match status {
            CompatStatus::Compatible => format!("{cycles} ciclos completos verificados (suspender y reanudar)."),
            CompatStatus::PendingTests => {
                format!("{cycles} de {COMPATIBLE_MIN_CYCLES} ciclos completos verificados con esta versión de NOVA.")
            }
            _ => l.cause.clone(),
        };
    }
    // La recuperación incompleta manda (es un problema de seguridad); después, la confirmada.
    if status != CompatStatus::RecoveryIncomplete {
        if let Some((sig, n, launches, cause)) = &confirmed {
            status = CompatStatus::ConfirmedIncompatible;
            reason = format!("El mismo fallo se repitió {n} veces en {launches} lanzamientos distintos: {cause}");
            confirmed = Some((sig.clone(), *n, *launches, cause.clone()));
        }
    }
    Assessment {
        status,
        label: status.label().into(),
        reason,
        blocks: status.blocks(),
        retry_automatic: status.retry_automatic(),
        process: last.as_ref().and_then(|l| l.process.clone()),
        process_role: last.as_ref().and_then(|l| l.process_role.clone()),
        successful_cycles: cycles,
        counted_attempts: active.len(),
        total_attempts: h.attempts.len(),
        confirmed_signature: confirmed.map(|c| c.0),
        last,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fail(at: i64, session: &str, outcome: Outcome, process: &str, kind: &str) -> Attempt {
        let mut a = Attempt::new(at, Some(session.into()), outcome, format!("fallo {kind} en {process}"));
        a.process = Some(process.into());
        a.kind = Some(kind.into());
        a
    }
    fn ok(at: i64, session: &str, outcome: Outcome) -> Attempt {
        Attempt::new(at, Some(session.into()), outcome, "ok")
    }
    fn h(a: Vec<Attempt>) -> History {
        History { attempts: a, reevaluations: vec![] }
    }

    #[test]
    fn no_history_is_pending_and_never_blocks() {
        let a = assess(&History::default());
        assert_eq!(a.status, CompatStatus::PendingTests);
        assert!(!a.blocks && a.retry_automatic);
    }

    #[test]
    fn a_single_failure_is_temporary_never_permanent() {
        for (o, s) in [
            (Outcome::PartialSuspension, CompatStatus::PartialSuspension),
            (Outcome::TemporaryFailure, CompatStatus::TemporaryFailure),
            (Outcome::Inconclusive, CompatStatus::Inconclusive),
            (Outcome::PermissionError, CompatStatus::PermissionError),
        ] {
            let a = assess(&h(vec![fail(1, "s1", o, "crs-handler.exe", "USER_CPU")]));
            assert_eq!(a.status, s);
            assert!(!a.blocks, "{s:?} no bloquea");
            assert_eq!(a.process.as_deref(), Some("crs-handler.exe"));
        }
    }

    #[test]
    fn repeated_failures_in_one_launch_do_not_confirm() {
        let v = (0..6).map(|i| fail(i, "s1", Outcome::PartialSuspension, "crs-handler.exe", "USER_CPU")).collect();
        assert_eq!(assess(&h(v)).status, CompatStatus::PartialSuspension);
    }

    #[test]
    fn same_signature_three_times_in_two_launches_confirms() {
        let v = vec![
            fail(1, "s1", Outcome::PartialSuspension, "crs-handler.exe", "USER_CPU"),
            fail(2, "s1", Outcome::PartialSuspension, "crs-handler.exe", "USER_CPU"),
            fail(3, "s2", Outcome::PartialSuspension, "crs-handler.exe", "USER_CPU"),
        ];
        let a = assess(&h(v));
        assert_eq!(a.status, CompatStatus::ConfirmedIncompatible);
        assert!(a.blocks && !a.retry_automatic);
        assert!(a.reason.contains("3 veces en 2 lanzamientos"));
    }

    #[test]
    fn different_signatures_or_a_success_in_between_do_not_confirm() {
        let v = vec![
            fail(1, "s1", Outcome::PartialSuspension, "crs-handler.exe", "USER_CPU"),
            fail(2, "s2", Outcome::PartialSuspension, "crs-video.exe", "USER_CPU"),
            fail(3, "s3", Outcome::TemporaryFailure, "crs-handler.exe", "NEW_PROCESS"),
        ];
        assert_ne!(assess(&h(v)).status, CompatStatus::ConfirmedIncompatible);
        let v = vec![
            fail(1, "s1", Outcome::PartialSuspension, "x.exe", "K"),
            ok(2, "s1", Outcome::SuspendedKernelWait),
            fail(3, "s2", Outcome::PartialSuspension, "x.exe", "K"),
            fail(4, "s3", Outcome::PartialSuspension, "x.exe", "K"),
        ];
        assert_ne!(assess(&h(v)).status, CompatStatus::ConfirmedIncompatible);
    }

    #[test]
    fn inconclusive_and_permission_errors_never_confirm() {
        let v = (0..5).map(|i| fail(i, &format!("s{i}"), Outcome::Inconclusive, "a.exe", "COUNT_UNREADABLE")).collect();
        assert_eq!(assess(&h(v)).status, CompatStatus::Inconclusive);
        let v = (0..5).map(|i| fail(i, &format!("s{i}"), Outcome::PermissionError, "a.exe", "ACCESS")).collect();
        assert_eq!(assess(&h(v)).status, CompatStatus::PermissionError);
    }

    #[test]
    fn compatible_needs_complete_cycles() {
        let mut v = vec![];
        for i in 0..2 {
            v.push(ok(i * 2, "s1", Outcome::Suspended));
            v.push(ok(i * 2 + 1, "s1", Outcome::Resumed));
        }
        let a = assess(&h(v.clone()));
        assert_eq!(a.status, CompatStatus::PendingTests);
        assert!(a.reason.contains("2 de 3"));
        v.push(ok(10, "s2", Outcome::SuspendedKernelWait));
        v.push(ok(11, "s2", Outcome::Resumed));
        assert_eq!(assess(&h(v)).status, CompatStatus::Compatible);
    }

    #[test]
    fn recovery_incomplete_holds_until_reevaluated() {
        let mut hist = h(vec![fail(5, "s1", Outcome::RecoveryIncomplete, "crs-handler.exe", "ROLLBACK")]);
        let a = assess(&hist);
        assert_eq!(a.status, CompatStatus::RecoveryIncomplete);
        assert!(a.blocks);
        hist.reevaluations.push(6);
        let a = assess(&hist);
        assert_eq!(a.status, CompatStatus::PendingTests);
        assert_eq!(a.total_attempts, 1, "el historial se conserva");
    }

    #[test]
    fn reevaluation_resets_the_count_but_keeps_history() {
        let mut hist = h(vec![
            fail(1, "s1", Outcome::PartialSuspension, "c.exe", "K"),
            fail(2, "s1", Outcome::PartialSuspension, "c.exe", "K"),
            fail(3, "s2", Outcome::PartialSuspension, "c.exe", "K"),
        ]);
        assert!(assess(&hist).blocks);
        hist.reevaluations.push(4);
        let a = assess(&hist);
        assert_eq!((a.status, a.counted_attempts, a.total_attempts), (CompatStatus::PendingTests, 0, 3));
    }

    #[test]
    fn legacy_blocks_and_older_verifiers_do_not_count() {
        let mut old = fail(1, "s1", Outcome::PartialSuspension, "c.exe", "K");
        old.verifier = 1;
        let legacy = Attempt::new(0, None, Outcome::Legacy, "La suspensión no fue segura (…)");
        let hist = h(vec![legacy, old.clone(), old.clone(), old]);
        let a = assess(&hist);
        assert_eq!((a.status, a.counted_attempts, a.total_attempts), (CompatStatus::PendingTests, 0, 4));
    }

    #[test]
    fn session_retry_counting() {
        let hist = h(vec![
            fail(1, "s1", Outcome::PartialSuspension, "c.exe", "K"),
            fail(2, "s1", Outcome::PartialSuspension, "c.exe", "K"),
            fail(3, "s2", Outcome::PartialSuspension, "c.exe", "K"),
        ]);
        let sig = hist.attempts[0].signature();
        assert_eq!(hist.same_in_session("s1", &sig), 2);
        assert_eq!(hist.same_in_session("s2", &sig), 1);
    }

    #[test]
    fn history_roundtrips_and_tolerates_garbage() {
        let hist = h(vec![fail(1, "s1", Outcome::TemporaryFailure, "c.exe", "NEW_PROCESS")]);
        let j = serde_json::to_string(&hist).unwrap();
        assert_eq!(History::parse(Some(&j)), hist);
        assert_eq!(History::parse(Some("no es json")), History::default());
    }
}
