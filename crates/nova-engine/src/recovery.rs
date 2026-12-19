//! Coordinador de recuperación (NOVA 2.0, nivel QR-S).
//!
//! Responsabilidad: decidir qué pasó con cada sesión después de una transición que NOVA no
//! controla (Windows suspendió o hibernó el equipo, el reloj saltó, el agente se reinició) y
//! dejarla en un estado verdadero. Toda la lógica vive aquí, en Rust; la UI solo recibe eventos.
//!
//! Hechos en los que se basa (ver `docs/NOVA-2-IMPLEMENTATION-PLAN.md`):
//!
//! - **Suspensión (S3/S0ix) e hibernación (S4)** conservan los procesos del usuario: tras volver,
//!   son los mismos procesos (mismo PID y misma hora de creación). Un juego que NOVA dejó
//!   suspendido sigue suspendido; uno en marcha sigue en marcha. El agente también sobrevive.
//! - **Reinicio, apagado completo y apagado con Inicio rápido** terminan la sesión del usuario:
//!   los procesos dejan de existir. Con Inicio rápido el kernel se hiberna, de modo que el
//!   «instante de arranque» puede no cambiar: por eso la identidad de los procesos manda sobre
//!   la heurística del arranque, y nunca al revés.
//! - Nunca se reanuda un PID sin comprobar su hora de creación sobre el mismo handle
//!   (`ProcessPlatform::alive`), así que un PID reutilizado por otro proceso nunca se toca.
//!
//! Flujo:
//!
//! ```text
//! PBT_APMSUSPEND ─► on_power(Suspending) ─► diario SYSTEM_SUSPENDING + continuidad SYSTEM_SUSPENDED
//! PBT_APMRESUME* ─► on_power(Resumed)    ─► diario SYSTEM_RESUMED ─► recover(SystemResume)
//! salto de reloj  ─► watch_tick           ─► diario CLOCK_GAP       ─► recover(ClockGap)
//! arranque agente ─► reconcile_sessions   ─► apply_recovery_verdict(AgentStart)
//! ```

use std::sync::Arc;

use nova_core::sessions::{Continuity, FailureKind, Session, SessionState, SessionTier};
use nova_ipc::{ApiError, Event};
use serde::Serialize;
use serde_json::{json, Value};

use crate::quick_resume::{main_alive, proc_ids};
use crate::{now, ApiResult, Engine};

/// Hueco mínimo entre dos pasadas del vigilante (cada 2 s) para considerar que el equipo estuvo
/// suspendido aunque no llegara la notificación de energía.
pub const CLOCK_GAP_SECS: i64 = 45;
/// Si tras `SYSTEM_SUSPENDING` no llega la reanudación en este tiempo de reloj, se reconcilia
/// igualmente (la suspensión se canceló o la notificación se perdió).
pub const SUSPENDING_STALE_SECS: i64 = 20;

/// Escenario de recuperación detectado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Scenario {
    /// El agente arrancó (tras reinicio de Windows, cierre de sesión, actualización o fallo).
    AgentStart,
    /// Windows notificó la vuelta de suspensión/hibernación.
    SystemResume,
    /// El vigilante vio un salto de reloj sin notificación (suspensión no notificada).
    ClockGap,
}

/// Fase global de energía que ve NOVA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PowerPhase {
    Normal,
    /// Windows anunció que va a suspender/hibernar; el vigilante no actúa.
    SystemSuspending,
    /// Comprobando las sesiones tras volver.
    Reconciling,
}

/// Señal de energía que entrega la plataforma (en Windows, `PowerRegisterSuspendResumeNotification`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerSignal {
    Suspending,
    Resumed,
}

/// Estado de energía del motor.
#[derive(Debug, Default)]
pub(crate) struct PowerTrack {
    pub(crate) phase: Option<PowerPhase>,
    pub(crate) suspending_at: Option<i64>,
    pub(crate) last_tick: Option<i64>,
    pub(crate) last_recovery: Option<Value>,
}

/// Lo observado de una sesión suspendida al reconciliar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Evidence {
    /// El proceso principal existe con la misma identidad (PID + hora de creación).
    pub main_alive: bool,
    /// El instante de arranque de Windows cambió más de la tolerancia.
    pub boot_changed: bool,
    /// La sesión estaba abierta cuando Windows anunció una suspensión/hibernación.
    pub through_system_sleep: bool,
    /// Inicio rápido activado (`None` = desconocido).
    pub fast_startup: Option<bool>,
}

/// Decisión sobre una sesión suspendida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Los procesos son los mismos: la sesión sigue siendo reanudable.
    Preserved,
    /// Ya no existe: se marca como fallida con este motivo.
    Lost { kind: FailureKind, message: String },
}

/// Regla pura (probada aparte): la identidad verificada manda; después, la causa más probable
/// para explicar la pérdida con honestidad.
pub fn assess_suspended(scenario: Scenario, e: &Evidence, game: &str) -> Verdict {
    if e.main_alive {
        return Verdict::Preserved;
    }
    if e.boot_changed {
        return Verdict::Lost {
            kind: FailureKind::LostReboot,
            message: format!(
                "Windows se reinició o se apagó: {game} estaba suspendido en memoria y las sesiones en memoria (QR-1) no sobreviven a un reinicio ni a un apagado."
            ),
        };
    }
    if e.through_system_sleep && scenario != Scenario::AgentStart {
        return Verdict::Lost {
            kind: FailureKind::Lost,
            message: format!("{game} se cerró mientras Windows estaba en suspensión o hibernación; la sesión no se puede recuperar."),
        };
    }
    if scenario == Scenario::AgentStart && e.fast_startup == Some(true) {
        return Verdict::Lost {
            kind: FailureKind::Lost,
            message: format!(
                "{game} ya no está abierto. Si apagaste Windows con «Inicio rápido» activado, el apagado cierra los juegos aunque el equipo arranque como si continuara; para conservarlos usa Hibernar."
            ),
        };
    }
    Verdict::Lost {
        kind: FailureKind::Lost,
        message: format!("{game} se cerró mientras estaba suspendido; la sesión no se puede recuperar."),
    }
}

/// ¿Hay un salto de reloj entre dos pasadas del vigilante?
pub fn clock_gap(last_tick: Option<i64>, now: i64) -> Option<i64> {
    let gap = now - last_tick?;
    (gap >= CLOCK_GAP_SECS).then_some(gap)
}

impl Engine {
    pub(crate) fn power_phase(&self) -> PowerPhase {
        self.power.lock().ok().and_then(|p| p.phase).unwrap_or(PowerPhase::Normal)
    }

    fn set_phase(&self, phase: PowerPhase) {
        if let Ok(mut p) = self.power.lock() {
            p.phase = Some(phase);
            p.suspending_at = (phase == PowerPhase::SystemSuspending).then(now);
        }
        self.emit(Event::PowerChanged { phase: phase_key(phase).into() });
    }

    pub(crate) fn journal(&self, kind: &str, detail: Option<Value>) {
        let boot = self.platform.boot_time();
        if let Err(e) = self.with_db(|db| db.power().record(now(), kind, Some(boot), detail.as_ref())) {
            tracing::error!(error = %e.message, kind, "diario de energía");
        }
    }

    /// Registra el arranque del agente en el diario (identidad de arranque incluida).
    pub fn journal_agent_start(&self) {
        self.journal("AGENT_STARTED", Some(json!({ "pid": std::process::id(), "version": crate::VERSION })));
    }

    /// Señal de energía de Windows. `Suspending` debe terminar deprisa (Windows concede unos
    /// segundos): solo escribe en la base de datos; no suspende ni toca procesos.
    pub async fn on_power(self: &Arc<Self>, signal: PowerSignal) -> Value {
        match signal {
            PowerSignal::Suspending => {
                self.note_system_suspending();
                let _op = self.qr_op.lock().await;
                let live = self.with_db(|db| db.sessions().list_live()).unwrap_or_default();
                let mut listed = Vec::new();
                for mut s in live {
                    listed.push(json!({ "id": s.id, "game": s.game_name, "state": s.state, "tier": s.tier, "pids": proc_ids(&s).iter().map(|p| p.pid).collect::<Vec<_>>() }));
                    s.continuity = Some(Continuity::SystemSuspended);
                    s.continuity_at = Some(now());
                    if let Err(e) = self.store(&s, Some(s.state), None) {
                        tracing::error!(session = %s.id, error = %e.message, "no se pudo preparar la sesión para la suspensión del sistema");
                    }
                }
                self.save_inventory("SYSTEM_SUSPENDING");
                tracing::info!(sesiones = listed.len(), "Windows va a suspender o hibernar el equipo");
                self.journal("SYSTEM_SUSPENDING", Some(json!({ "sessions": listed })));
                self.set_phase(PowerPhase::SystemSuspending);
                json!({ "phase": "SYSTEM_SUSPENDING", "sessions": listed.len() })
            }
            PowerSignal::Resumed => {
                self.journal("SYSTEM_RESUMED", None);
                tracing::info!("Windows volvió de suspensión o hibernación");
                self.recover(Scenario::SystemResume).await
            }
        }
    }

    /// Comprueba todas las sesiones vivas tras una transición del sistema y deja cada una en un
    /// estado verdadero. Idempotente: repetirla no cambia nada.
    pub async fn recover(self: &Arc<Self>, scenario: Scenario) -> Value {
        let _op = self.qr_op.lock().await;
        self.set_phase(PowerPhase::Reconciling);
        let live = self.with_db(|db| db.sessions().list_live()).unwrap_or_default();
        let (mut preserved, mut lost, mut checked) = (0usize, 0usize, 0usize);
        let hibernated = self.take_hibernated();
        let frozen = live.iter().filter(|s| s.state == SessionState::Suspended).count();
        for mut s in live {
            let through = s.continuity == Some(Continuity::SystemSuspended);
            if scenario == Scenario::SystemResume && !through {
                continue; // sesión creada después de la notificación: no hay nada que comprobar
            }
            checked += 1;
            let r = match (s.tier, s.state) {
                (_, SessionState::Suspended) => {
                    let r = self.apply_recovery_verdict(&mut s, scenario, false);
                    if hibernated && through {
                        self.s4_returned(&s, s.state == SessionState::Suspended, frozen);
                    }
                    r
                }
                (SessionTier::QrE, SessionState::Saved) => self.mark_continuity(&mut s, Continuity::Preserved),
                (_, SessionState::Running) if main_alive(self.platform.as_ref(), &s) => {
                    if through {
                        self.mark_continuity(&mut s, Continuity::Preserved)
                    } else {
                        Ok(())
                    }
                }
                (_, SessionState::Running) => {
                    s.continuity = Some(Continuity::Lost);
                    s.continuity_at = Some(now());
                    s.detail = Some(format!("{} se cerró mientras Windows estaba en suspensión o hibernación.", s.game_name));
                    self.set_state(&mut s, SessionState::Ended, None)
                }
                _ => Ok(()),
            };
            match s.continuity {
                Some(Continuity::Preserved) => preserved += 1,
                Some(Continuity::Lost) => lost += 1,
                _ => {}
            }
            if let Err(e) = r {
                tracing::error!(session = %s.id, error = %e.message, "recuperación de sesión");
            }
        }
        self.refresh_live_count();
        let summary = json!({ "scenario": scenario, "at": now(), "checked": checked, "preserved": preserved, "lost": lost, "hibernated": hibernated });
        tracing::info!(?scenario, checked, preserved, lost, "sesiones reconciliadas tras una transición del sistema");
        self.journal("RECONCILED", Some(summary.clone()));
        if let Ok(mut p) = self.power.lock() {
            p.last_recovery = Some(summary.clone());
        }
        self.set_phase(PowerPhase::Normal);
        summary
    }

    fn mark_continuity(&self, s: &mut Session, c: Continuity) -> Result<(), ApiError> {
        s.continuity = Some(c);
        s.continuity_at = Some(now());
        self.store(s, Some(s.state), None)
    }

    /// Aplica [`assess_suspended`] a una sesión suspendida (QR-1).
    pub(crate) fn apply_recovery_verdict(&self, s: &mut Session, scenario: Scenario, boot_changed: bool) -> Result<(), ApiError> {
        let through = s.continuity == Some(Continuity::SystemSuspended);
        let alive = main_alive(self.platform.as_ref(), s);
        let fast_startup = if alive { None } else { nova_memory::power_capabilities().fast_startup };
        let e = Evidence { main_alive: alive, boot_changed, through_system_sleep: through, fast_startup };
        match assess_suspended(scenario, &e, &s.game_name) {
            Verdict::Preserved if through => self.mark_continuity(s, Continuity::Preserved),
            Verdict::Preserved => Ok(()),
            Verdict::Lost { kind, message } => {
                s.continuity = Some(Continuity::Lost);
                s.continuity_at = Some(now());
                self.fail(s, kind, message)
            }
        }
    }

    /// Llamada al principio de cada pasada del vigilante. Devuelve `true` si la pasada debe
    /// omitirse (transición del sistema en curso o recuperación lanzada).
    pub(crate) fn power_watch(self: &Arc<Self>, now: i64) -> bool {
        let (gap, phase, suspending_at) = match self.power.lock() {
            Ok(mut p) => {
                let gap = clock_gap(p.last_tick, now);
                p.last_tick = Some(now);
                (gap, p.phase.unwrap_or(PowerPhase::Normal), p.suspending_at)
            }
            Err(_) => return false,
        };
        let stale = phase == PowerPhase::SystemSuspending && suspending_at.is_some_and(|t| now - t >= SUSPENDING_STALE_SECS);
        if phase == PowerPhase::Reconciling || (phase == PowerPhase::SystemSuspending && !stale) {
            return true;
        }
        if (gap.is_some() || stale) && self.has_live_sessions() {
            let detail = json!({ "gap_secs": gap, "stale_suspending": stale });
            tracing::info!(gap, stale, "salto de reloj: se comprueban las sesiones");
            self.journal("CLOCK_GAP", Some(detail));
            let me = Arc::clone(self);
            tokio::spawn(async move {
                me.recover(Scenario::ClockGap).await;
            });
            return true;
        }
        false
    }

    /// Estado de continuidad para la UI (`power_state`).
    pub(crate) fn power_state(&self) -> ApiResult {
        let events = self.with_db(|db| db.power().recent(12))?;
        let live = self.with_db(|db| db.sessions().list_live())?;
        let in_memory = live.iter().filter(|s| s.tier == SessionTier::Qr1 && s.state == SessionState::Suspended).count();
        let checkpoints = live.iter().filter(|s| s.tier == SessionTier::QrE && s.state == SessionState::Saved).count();
        let last = self.power.lock().ok().and_then(|p| p.last_recovery.clone());
        Ok(json!({
            "phase": phase_key(self.power_phase()),
            "capabilities": nova_memory::power_capabilities(),
            "boot_time": self.platform.boot_time(),
            "suspended_in_memory": in_memory,
            "checkpoints": checkpoints,
            "last_recovery": last,
            "events": events,
            "tiers": tiers(),
            "hibernate": self.hibernate_info(),
        }))
    }
}

fn phase_key(p: PowerPhase) -> &'static str {
    match p {
        PowerPhase::Normal => "NORMAL",
        PowerPhase::SystemSuspending => "SYSTEM_SUSPENDING",
        PowerPhase::Reconciling => "RECONCILING",
    }
}

/// Niveles de continuidad y lo que garantiza cada uno (la UI los muestra tal cual; no son
/// equivalentes y no se presentan como tales).
pub fn tiers() -> Value {
    json!([
        { "tier": "QR0", "label": "Seguimiento", "survives": [], "note": "NOVA sigue el juego pero no lo suspende (anticheat, incompatibilidad o preferencia)." },
        { "tier": "QR1", "label": "En memoria", "survives": ["SWITCH", "SLEEP", "HIBERNATE"], "note": "Suspensión nativa: sobrevive a cambiar de juego, a la suspensión y a la hibernación de Windows. No sobrevive a reiniciar ni a apagar (tampoco con Inicio rápido)." },
        { "tier": "QRE", "label": "Estado guardado", "survives": ["SWITCH", "SLEEP", "HIBERNATE", "SHUTDOWN"], "note": "Emuladores con estados guardados verificados (RetroArch y PCSX2): sobrevive también al apagado." },
        { "tier": "QRS", "label": "Hibernación", "survives": ["HIBERNATE"], "note": "Las sesiones QR1 que Windows conserva al hibernar se comprueban y se recuperan al volver." },
        { "tier": "QRP", "label": "Checkpoint de proceso", "survives": [], "note": "No disponible para juegos nativos: Windows no permite restaurar un proceso tras apagar (ver plan técnico)." }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(main_alive: bool, boot_changed: bool, through: bool, fast: Option<bool>) -> Evidence {
        Evidence { main_alive, boot_changed, through_system_sleep: through, fast_startup: fast }
    }

    #[test]
    fn verified_identity_wins_over_boot_heuristic() {
        // Tras hibernar el reloj puede reajustarse: si el proceso es el mismo, se conserva.
        for sc in [Scenario::AgentStart, Scenario::SystemResume, Scenario::ClockGap] {
            assert_eq!(assess_suspended(sc, &ev(true, true, true, Some(true)), "G"), Verdict::Preserved);
        }
    }

    #[test]
    fn lost_sessions_get_the_most_likely_cause() {
        let v = assess_suspended(Scenario::AgentStart, &ev(false, true, false, None), "G");
        assert!(matches!(v, Verdict::Lost { kind: FailureKind::LostReboot, .. }));
        let Verdict::Lost { kind, message } = assess_suspended(Scenario::SystemResume, &ev(false, false, true, None), "G") else {
            panic!()
        };
        assert_eq!(kind, FailureKind::Lost);
        assert!(message.contains("suspensión o hibernación"));
        let Verdict::Lost { message, .. } = assess_suspended(Scenario::AgentStart, &ev(false, false, false, Some(true)), "G") else {
            panic!()
        };
        assert!(message.contains("Inicio rápido"), "{message}");
        let Verdict::Lost { message, .. } = assess_suspended(Scenario::AgentStart, &ev(false, false, false, Some(false)), "G") else {
            panic!()
        };
        assert!(message.contains("se cerró mientras estaba suspendido"));
    }

    #[test]
    fn clock_gaps_are_detected_only_beyond_the_threshold() {
        assert_eq!(clock_gap(None, 100), None);
        assert_eq!(clock_gap(Some(100), 102), None);
        assert_eq!(clock_gap(Some(100), 100 + CLOCK_GAP_SECS - 1), None);
        assert_eq!(clock_gap(Some(100), 100 + CLOCK_GAP_SECS), Some(CLOCK_GAP_SECS));
    }
}
