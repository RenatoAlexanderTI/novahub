//! NOVA QR-X Engine: la capa que une los tres mecanismos de Quick Resume.
//!
//! No sustituye al motor de sesiones (`quick_resume`) ni al coordinador de energía (`recovery`): los
//! usa y añade lo que les faltaba para poder afirmar, con pruebas, qué pasó con cada partida.
//!
//! | Pieza | Dónde |
//! |---|---|
//! | Estados, estrategia, persistencia y reglas puras | `nova_core::qrx` |
//! | Registro de sesiones | `quick_resume` + SQLite |
//! | Suspensión nativa (QR1) | `nova_restore::process` |
//! | Continuidad al hibernar (QR1+S4) | `recovery` + ciclos de este módulo |
//! | Estados de emulador (QRE) | `states` + `nova_restore::{checkpoint, environment}` |
//! | Inventario de seguridad | [`inventory`] |
//! | Validación tras reanudar | `Engine::validate_resume_later` |

pub mod inventory;
mod states;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nova_core::library::{Game, GameId};
use nova_core::qrx::{self, CycleStatus, Persistence, QrxFault, QrxState, ResumeHealth, ResumeSignals, S4Summary};
use nova_core::sessions::{Session, SessionId, SessionState, SessionTier};
use nova_core::Timestamp;
use nova_database::qrx::S4Cycle;
use nova_ipc::{ApiError, Event};
use nova_restore::emulators::EmuProfile;
use nova_restore::environment::{self, EnvironmentChange, EnvironmentFingerprint, Severity};
use nova_restore::platform::WindowRef;
use serde::Serialize;
use serde_json::{json, Value};

use crate::quick_resume::{blocking, main_alive, main_proc, WindowOutcome};
use crate::{now, ApiResult, Engine};

/// Tiempo máximo para comprobar que un juego reanudado vuelve a dar señales de vida.
#[cfg(not(test))]
const VALIDATE_TIMEOUT: Duration = Duration::from_secs(6);
#[cfg(test)]
const VALIDATE_TIMEOUT: Duration = Duration::from_millis(300);
/// Tiempo entre pedir la hibernación y el aviso de Windows para atribuírsela a NOVA.
const HIBERNATE_WINDOW_SECS: i64 = 120;

/// Último veredicto del validador para una sesión (en memoria: describe la ejecución actual).
#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    pub health: ResumeHealth,
    pub signals: ResumeSignals,
    pub at: Timestamp,
}

type EnvCache = HashMap<String, (u64, Vec<EnvironmentChange>)>;

#[derive(Default)]
pub(crate) struct QrxTrack {
    health: Mutex<HashMap<SessionId, HealthReport>>,
    /// Comparaciones de entorno ya hechas: huella del estado → (sello de los archivos, cambios).
    env: Mutex<EnvCache>,
    /// Cambios de entorno que el usuario aceptó: huella del estado → sello de los archivos aceptados.
    accepted: Mutex<HashMap<String, u64>>,
    /// Último guardado automático por sesión.
    autosave: Mutex<HashMap<SessionId, i64>>,
    /// Cuándo pidió NOVA la hibernación.
    hibernate_requested: Mutex<Option<i64>>,
    /// La suspensión en curso es la hibernación que pidió NOVA.
    hibernating: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvironmentView {
    /// `SAME`, `UNKNOWN` (estado anterior a las huellas), `CHANGED` (se puede aceptar) o `INCOMPATIBLE`.
    pub status: &'static str,
    pub changes: Vec<EnvironmentChange>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CycleBrief {
    pub id: i64,
    pub status: CycleStatus,
}

/// Lo que QR-X añade a cada sesión.
#[derive(Debug, Clone, Serialize)]
pub struct QrxView {
    pub state: QrxState,
    /// `QR0`, `QR1`, `QR1_S4` (esta partida ya volvió de una hibernación) o `QRE`.
    pub mechanism: &'static str,
    pub persistence: Persistence,
    /// Transiciones a las que sobrevive tal como está ahora.
    pub survives: &'static [&'static str],
    /// Segundos que lleva en pausa.
    pub paused_secs: Option<i64>,
    pub health: Option<HealthReport>,
    /// Ciclo de hibernación de esta partida pendiente de cerrar.
    pub s4_cycle: Option<CycleBrief>,
    pub s4: Option<S4Summary>,
    pub environment: Option<EnvironmentView>,
    /// Estados guardados (con nombre o automáticos) del juego.
    pub saved_states: usize,
}

fn env_status(changes: &[EnvironmentChange]) -> &'static str {
    match environment::worst(changes) {
        None | Some(Severity::Notice) => "SAME",
        Some(Severity::Confirm) => "CHANGED",
        Some(Severity::Block) => "INCOMPATIBLE",
    }
}

/// Resultado de la comparación como error para la interfaz. `accept`: el usuario ya lo aceptó.
fn env_error(changes: &[EnvironmentChange], accept: bool) -> Result<(), ApiError> {
    let worst = environment::worst(changes);
    let blocked = worst == Some(Severity::Block);
    if !blocked && (worst != Some(Severity::Confirm) || accept) {
        return Ok(());
    }
    let why: Vec<&str> = changes.iter().filter(|c| c.severity >= Severity::Confirm).map(|c| c.message.as_str()).collect();
    let tail = if blocked { "NOVA no lo cargará; el estado se conserva." } else { "Si la carga falla, el estado se conserva." };
    Err(ApiError::new("ENVIRONMENT_MISMATCH", format!("{} {tail}", why.join(" ")))
        .with_data(json!({ "changes": changes, "can_accept": !blocked })))
}

fn profile_of(s: &Session) -> Option<EmuProfile> {
    s.emu_json.as_deref().and_then(|j| serde_json::from_str(j).ok())
}

/// Huella del entorno para guardarla con un estado. Si no se puede tomar, el estado se guarda igual
/// (su entorno quedará como desconocido).
pub(crate) fn capture_environment(p: &EmuProfile) -> Option<EnvironmentFingerprint> {
    environment::capture(p).map_err(|e| tracing::warn!(error = %e, "no se pudo tomar la huella del entorno")).ok()
}

fn failure_text(h: ResumeHealth) -> &'static str {
    match h {
        ResumeHealth::Gone => "El proceso terminó al reanudarlo.",
        ResumeHealth::NoWindow => "Su ventana no volvió a aparecer.",
        _ => "Su ventana no responde.",
    }
}

impl Engine {
    // ------------------------------------------------------------ vista

    pub(crate) fn qrx_view(&self, s: &Session) -> QrxView {
        let environment = self.session_environment(s);
        let blocked = environment.as_ref().is_some_and(|e| matches!(e.status, "CHANGED" | "INCOMPATIBLE"));
        let cycles = s.game_id.as_ref().and_then(|g| self.with_db(|db| db.qrx().cycles(g)).ok()).unwrap_or_default();
        let own = cycles.iter().find(|c| c.session_id == s.id);
        let persistence = qrx::persistence_of(s);
        let paused = matches!(s.state, SessionState::Suspended | SessionState::Saved);
        let health = if s.state == SessionState::Running { self.qrx.health.lock().ok().and_then(|h| h.get(&s.id).cloned()) } else { None };
        QrxView {
            state: qrx::state_of(s, blocked),
            mechanism: match s.tier {
                SessionTier::Qr0 => "QR0",
                SessionTier::QrE => "QRE",
                SessionTier::Qr1 if own.is_some_and(|c| c.status != CycleStatus::Failed) => "QR1_S4",
                SessionTier::Qr1 => "QR1",
            },
            persistence,
            survives: qrx::survives(persistence),
            paused_secs: s.captured_at.filter(|_| paused).map(|c| (now() - c).max(0)),
            health,
            s4_cycle: own
                .filter(|c| matches!(c.status, CycleStatus::Pending | CycleStatus::AwaitingUser))
                .map(|c| CycleBrief { id: c.id, status: c.status }),
            s4: (s.tier == SessionTier::Qr1).then(|| summary(&cycles)),
            environment,
            saved_states: match (&s.game_id, s.tier) {
                (Some(g), SessionTier::QrE) => self.with_db(|db| db.qrx().states(g)).map(|v| v.len()).unwrap_or(0),
                _ => 0,
            },
        }
    }

    /// Entorno del estado guardado de una sesión frente al actual. `None` si no hay estado.
    fn session_environment(&self, s: &Session) -> Option<EnvironmentView> {
        if !matches!(s.state, SessionState::Saved | SessionState::Failed) {
            return None;
        }
        let c = s.checkpoint.as_ref()?;
        let p = profile_of(s)?;
        let env = self.checkpoint_store(&s.id).manifest().filter(|m| m.sha256 == c.sha256).and_then(|m| m.environment);
        Some(match env {
            Some(env) => {
                let changes = self.compare_environment(&c.sha256, &env, &p);
                EnvironmentView { status: env_status(&changes), changes }
            }
            None => EnvironmentView { status: "UNKNOWN", changes: Vec::new() },
        })
    }

    /// Compara con memoria: solo se vuelve a leer algo si cambió algún archivo del entorno.
    fn compare_environment(&self, key: &str, env: &EnvironmentFingerprint, p: &EmuProfile) -> Vec<EnvironmentChange> {
        let stamp = environment::stamp(p);
        if let Some((st, c)) = self.qrx.env.lock().ok().and_then(|m| m.get(key).cloned()) {
            if st == stamp {
                return c;
            }
        }
        let changes = environment::compare(env, p);
        if let Ok(mut m) = self.qrx.env.lock() {
            m.insert(key.to_string(), (stamp, changes.clone()));
        }
        changes
    }

    /// Comprueba el entorno de una sesión guardada antes de restaurarla.
    pub(crate) async fn check_environment(self: &Arc<Self>, s: &Session) -> Result<(), ApiError> {
        let (me, s) = (Arc::clone(self), s.clone());
        let (view, accepted) = blocking(move || (me.session_environment(&s), me.environment_accepted(&s))).await?;
        view.map_or(Ok(()), |v| env_error(&v.changes, accepted))
    }

    fn environment_accepted(&self, s: &Session) -> bool {
        let (Some(c), Some(p)) = (&s.checkpoint, profile_of(s)) else { return false };
        self.qrx.accepted.lock().ok().and_then(|a| a.get(&c.sha256).copied()) == Some(environment::stamp(&p))
    }

    /// El usuario acepta cargar el estado con los archivos **tal como están ahora**: si vuelven a
    /// cambiar, se le preguntará otra vez.
    fn remember_accepted(&self, s: &Session) {
        if let (Some(c), Some(p), Ok(mut a)) = (&s.checkpoint, profile_of(s), self.qrx.accepted.lock()) {
            a.insert(c.sha256.clone(), environment::stamp(&p));
        }
    }

    pub(crate) fn accept_environment(&self, id: &SessionId) -> ApiResult {
        let s = self.load_session(id)?;
        let Some(v) = self.session_environment(&s) else {
            return Err(ApiError::new("INVALID_STATE", format!("{} no tiene un estado guardado.", s.game_name)));
        };
        env_error(&v.changes, true)?;
        self.remember_accepted(&s);
        Ok(json!({ "accepted": true }))
    }

    // ------------------------------------------------------------ inventario

    fn qrx_dir(&self) -> std::path::PathBuf {
        self.dirs.root.join("qrx")
    }

    pub(crate) fn save_inventory(&self, reason: &str) {
        let Ok(sessions) = self.with_db(|db| db.sessions().list_live()) else { return };
        let inv = inventory::Inventory {
            version: inventory::VERSION,
            written_at: now(),
            reason: reason.into(),
            boot_time: self.platform.boot_time(),
            sessions,
        };
        if let Err(e) = inventory::write(&self.qrx_dir(), &inv) {
            tracing::warn!(error = %e, reason, "no se pudo escribir el inventario de sesiones");
        }
    }

    /// Al arrancar: recupera juegos que siguen congelados en memoria y que la base de datos no conoce.
    /// Solo con identidad comprobada (PID + hora de creación). Devuelve cuántos recuperó.
    pub(crate) fn recover_from_inventory(&self) -> usize {
        let inv = match inventory::load(&self.qrx_dir()) {
            inventory::Loaded::Missing => return 0,
            inventory::Loaded::Corrupt => {
                tracing::warn!("el inventario de sesiones está dañado; se usa solo la base de datos");
                self.journal("INVENTORY_CORRUPT", None);
                return 0;
            }
            inventory::Loaded::Found { inventory, previous } => {
                if previous {
                    tracing::warn!("el inventario de sesiones está dañado; se usa el anterior");
                    self.journal("INVENTORY_PREVIOUS", Some(json!({ "written_at": inventory.written_at })));
                }
                inventory
            }
        };
        let mut recovered = 0;
        for mut s in inv.sessions {
            let frozen = s.tier == SessionTier::Qr1 && s.state == SessionState::Suspended;
            let known = self.with_db(|db| db.sessions().find(&s.id)).map(|x| x.is_some()).unwrap_or(true);
            if !frozen || known || !main_alive(self.platform.as_ref(), &s) {
                continue;
            }
            s.orphaned = s.game_id.as_ref().is_none_or(|g| self.with_db(|db| db.library().get(g)).is_err());
            s.fault = Some(QrxFault::RecoveryRequired);
            s.detail = Some(format!(
                "NOVA perdió el registro de esta partida y lo recuperó de su copia de seguridad. {} sigue abierto y en pausa: reanúdalo y comprueba que funciona.",
                s.game_name
            ));
            match self.with_db(|db| db.sessions().insert(&s)) {
                Ok(()) => {
                    recovered += 1;
                    tracing::warn!(session = %s.id, game = %s.game_name, "sesión recuperada del inventario");
                    self.journal("SESSION_RECOVERED", Some(json!({ "session": s.id, "game": s.game_name })));
                }
                Err(e) => tracing::error!(session = %s.id, error = %e.message, "no se pudo recuperar la sesión del inventario"),
            }
        }
        recovered
    }

    // ------------------------------------------------------------ validación tras reanudar

    /// Comprueba en segundo plano que el juego volvió de verdad: mismo proceso, ventana, respuesta y
    /// trabajo en la GPU. No retrasa la vuelta al juego. Cierra el ciclo S4 pendiente, si lo hay.
    pub(crate) fn validate_resume_later(self: &Arc<Self>, s: &Session, pids: Vec<u32>, t0: Instant, w: &WindowOutcome) {
        let (me, s, w) = (Arc::clone(self), s.clone(), *w);
        tokio::spawn(async move {
            let (platform, probe) = (Arc::clone(&me.platform), s.clone());
            let r = blocking(move || {
                let deadline = Instant::now() + VALIDATE_TIMEOUT;
                let (rendering, render_ms) = loop {
                    match nova_memory::gpu::engine_3d_utilization(&pids, 200) {
                        Some(u) if u > 0.0 => break (Some(true), Some(t0.elapsed().as_millis() as u64)),
                        Some(_) if Instant::now() < deadline => continue,
                        Some(_) => break (Some(false), None),
                        None => break (None, None),
                    }
                };
                // Se vuelve a mirar la ventana: justo al reanudar aún puede estar el «fantasma».
                let hwnd = w.window.map(|x| WindowRef(x.hwnd));
                let window = hwnd.and_then(|h| platform.window_info(h)).is_some_and(|i| pids.contains(&i.pid));
                let signals = ResumeSignals {
                    same_process: main_alive(platform.as_ref(), &probe),
                    window_expected: w.expected,
                    window,
                    responsive: hwnd.filter(|_| window).and_then(|h| platform.responsive(h)),
                    rendering,
                };
                (signals, render_ms)
            })
            .await;
            let Ok((signals, render_ms)) = r else { return };
            let note = match (signals.rendering, render_ms) {
                (Some(true), Some(ms)) => Some(format!("Renderizado de nuevo a los {ms} ms de pulsar Reanudar.")),
                (Some(_), _) => Some(format!(
                    "No se detectó renderizado en {} s (puede estar en pausa o en un menú estático).",
                    VALIDATE_TIMEOUT.as_secs()
                )),
                _ => None,
            };
            if let Some(n) = note {
                let _ = me.with_db(|db| db.sessions().event(&s.id, None, None, Some(&n), now()));
            }
            me.apply_health(&s, signals).await;
        });
    }

    /// Guarda el veredicto, marca la sesión si algo falla y cierra el ciclo S4.
    pub(crate) async fn apply_health(self: &Arc<Self>, resumed: &Session, signals: ResumeSignals) {
        let health = qrx::assess_health(&signals);
        let _op = self.qr_op.lock().await;
        let Ok(mut s) = self.load_session(&resumed.id) else { return };
        if s.last_resumed_at != resumed.last_resumed_at || s.state != SessionState::Running {
            // Ya se volvió a suspender o se cerró. Si terminó nada más volver, el ciclo falló.
            if health == ResumeHealth::Gone {
                self.s4_resume_failed(&s, failure_text(health));
            }
            return;
        }
        if let Ok(mut h) = self.qrx.health.lock() {
            h.insert(s.id.clone(), HealthReport { health, signals, at: now() });
        }
        tracing::info!(session = %s.id, ?health, ?signals, "validación tras reanudar");
        self.s4_resumed(&s, &signals, health);
        if matches!(health, ResumeHealth::NoWindow | ResumeHealth::NotResponding) {
            s.fault = Some(QrxFault::RecoveryRequired);
            let what = if health == ResumeHealth::NoWindow { "su ventana no ha vuelto a aparecer" } else { "su ventana no responde" };
            s.detail =
                Some(format!("{} está en marcha, pero {what}. Espera unos segundos; si no vuelve, ciérralo desde aquí.", s.game_name));
            let _ = self.store(&s, Some(s.state), Some("La validación tras reanudar encontró un problema"));
        } else {
            self.emit(Event::SessionChanged { id: s.id.to_string() });
        }
    }

    /// El vigilante retira el aviso cuando la ventana vuelve a responder.
    pub(crate) fn clear_fault_if_healthy(&self, s: &mut Session) {
        if s.state != SessionState::Running || s.fault != Some(QrxFault::RecoveryRequired) {
            return;
        }
        let pids = s.pids();
        let win = nova_restore::window::pick_main_window(
            &self.platform.candidate_windows(&pids),
            &pids,
            main_proc(s).map(|m| m.pid),
            s.main_hwnd.map(|h| h as isize),
        );
        let Some(w) = win.filter(|w| self.platform.responsive(WindowRef(w.hwnd)) == Some(true)) else { return };
        s.fault = None;
        s.detail = None;
        s.main_hwnd = Some(w.hwnd as i64);
        if let Ok(mut h) = self.qrx.health.lock() {
            h.remove(&s.id);
        }
        let _ = self.store(s, Some(s.state), Some("La ventana del juego vuelve a responder"));
    }

    // ------------------------------------------------------------ ciclos S4

    pub(crate) fn note_hibernate_requested(&self, requested: bool) {
        if let Ok(mut h) = self.qrx.hibernate_requested.lock() {
            *h = requested.then(now);
        }
    }

    /// Windows avisa de que se va a suspender. Solo se atribuye a una hibernación si la pidió NOVA:
    /// Windows no dice a los programas si va a suspender (S3/S0ix) o a hibernar (S4).
    pub(crate) fn note_system_suspending(&self) {
        let asked = self.qrx.hibernate_requested.lock().ok().and_then(|mut h| h.take());
        self.qrx.hibernating.store(asked.is_some_and(|t| now() - t <= HIBERNATE_WINDOW_SECS), Ordering::SeqCst);
    }

    /// ¿La transición que acaba de terminar era la hibernación pedida por NOVA? (se consume).
    pub(crate) fn take_hibernated(&self) -> bool {
        self.qrx.hibernating.swap(false, Ordering::SeqCst)
    }

    /// Un juego suspendido volvió (o no) con el equipo.
    pub(crate) fn s4_returned(&self, s: &Session, survived: bool, concurrent: usize) {
        let Some(g) = &s.game_id else { return };
        let pending = self.pending_cycle(s);
        let mut data = pending.as_ref().map(|c| c.data.clone()).unwrap_or_else(|| {
            json!({
                "pid_before": main_proc(s).map(|m| m.pid),
                "process": s.processes.last().map(|p| p.name.clone()),
                "concurrent": concurrent,
                "ram_before": s.working_set_bytes,
                "commit_before": s.committed_bytes,
                "vram_before": s.vram_bytes,
                "hibernations": 0,
            })
        });
        data["hibernations"] = json!(data["hibernations"].as_u64().unwrap_or(0) + 1);
        data["survived"] = json!(survived);
        let status = if survived { CycleStatus::Pending } else { CycleStatus::Failed };
        if !survived {
            data["failure"] = json!("El proceso del juego no sobrevivió a la hibernación.");
        }
        match pending {
            Some(c) => self.close_cycle(c, status, data),
            None => {
                if let Err(e) = self.with_db(|db| db.qrx().add_cycle(g, &s.id, now(), status, &data)) {
                    tracing::error!(session = %s.id, error = %e.message, "no se pudo registrar el ciclo de hibernación");
                }
                self.emit(Event::QrxChanged { game_id: g.to_string() });
            }
        }
    }

    fn pending_cycle(&self, s: &Session) -> Option<S4Cycle> {
        let g = s.game_id.as_ref()?;
        self.with_db(|db| db.qrx().cycles(g)).ok()?.into_iter().find(|c| c.session_id == s.id && c.status == CycleStatus::Pending)
    }

    fn close_cycle(&self, c: S4Cycle, status: CycleStatus, data: Value) {
        if let Err(e) = self.with_db(|db| db.qrx().update_cycle(c.id, status, &data)) {
            tracing::error!(cycle = c.id, error = %e.message, "no se pudo actualizar el ciclo de hibernación");
        }
        self.emit(Event::QrxChanged { game_id: c.game_id.to_string() });
    }

    /// La reanudación posterior a la hibernación terminó: se anotan las medidas.
    fn s4_resumed(&self, s: &Session, signals: &ResumeSignals, health: ResumeHealth) {
        let Some(c) = self.pending_cycle(s) else { return };
        let mut data = c.data.clone();
        let pids = s.pids();
        let ram: Option<u64> = pids.iter().map(|p| self.platform.memory(*p).map(|m| m.working_set)).sum();
        data["resumed_at"] = json!(now());
        data["pid_after"] = json!(main_proc(s).map(|m| m.pid));
        data["signals"] = json!(signals);
        data["health"] = json!(health);
        data["resume_ms"] = json!(s.resume_ms);
        data["ram_after"] = json!(ram);
        data["vram_after"] = json!(nova_memory::gpu::usage_of(&pids).map(|g| g.dedicated));
        let status = if health.is_failure() {
            data["failure"] = json!(failure_text(health));
            CycleStatus::Failed
        } else {
            CycleStatus::AwaitingUser
        };
        self.close_cycle(c, status, data);
    }

    /// La reanudación falló antes de poder validarla.
    pub(crate) fn s4_resume_failed(&self, s: &Session, why: &str) {
        let Some(c) = self.pending_cycle(s) else { return };
        let mut data = c.data.clone();
        data["failure"] = json!(why);
        self.close_cycle(c, CycleStatus::Failed, data);
    }

    /// El usuario confirma lo que NOVA no puede comprobar desde fuera: imagen, sonido y mando.
    pub(crate) fn s4_confirm(&self, id: i64, image: bool, audio: bool, input: bool, note: Option<String>) -> ApiResult {
        let c =
            self.with_db(|db| db.qrx().cycle(id))?.ok_or_else(|| ApiError::new("NOT_FOUND", "Esa prueba de hibernación ya no existe."))?;
        if c.status != CycleStatus::AwaitingUser {
            return Err(ApiError::new("INVALID_STATE", "Esa prueba no está esperando tu confirmación."));
        }
        let mut data = c.data.clone();
        let note = note.map(|n| n.trim().chars().take(280).collect::<String>()).filter(|n| !n.is_empty());
        data["user"] = json!({ "image": image, "audio": audio, "input": input, "note": note, "at": now() });
        let ok = image && audio && input;
        if !ok {
            let bad: Vec<&str> = [(image, "la imagen"), (audio, "el sonido"), (input, "el mando o el teclado")]
                .iter()
                .filter(|x| !x.0)
                .map(|x| x.1)
                .collect();
            data["failure"] = json!(format!("Según tu revisión, falló {}.", bad.join(", ")));
        }
        let game = c.game_id.clone();
        let session = c.session_id.clone();
        self.close_cycle(c, if ok { CycleStatus::Passed } else { CycleStatus::Failed }, data);
        self.emit(Event::SessionChanged { id: session.to_string() });
        Ok(json!({ "s4": summary(&self.with_db(|db| db.qrx().cycles(&game))?) }))
    }

    // ------------------------------------------------------------ ficha del juego

    /// Todo lo que QR-X sabe de un juego, tenga o no una partida abierta.
    pub(crate) async fn qrx_game(self: &Arc<Self>, id: GameId) -> ApiResult {
        let g: Game = self.with_db(|db| db.library().get(&id))?;
        let me = Arc::clone(self);
        let (tier, profile, note) = blocking(move || me.plan_tier(&g)).await?;
        let cycles = self.with_db(|db| db.qrx().cycles(&id))?;
        let persistence = match tier {
            SessionTier::Qr0 => Persistence::None,
            SessionTier::Qr1 => Persistence::Memory,
            SessionTier::QrE => Persistence::Disk,
        };
        Ok(json!({
            "game_id": id,
            "tier": tier,
            "note": note,
            "emulator": profile.as_ref().map(|p| p.adapter.clone()),
            "persistence": persistence,
            "survives": qrx::survives(persistence),
            "s4": summary(&cycles),
            "cycles": cycles,
            "states": self.with_db(|db| db.qrx().states(&id))?,
            "autosave_minutes": self.autosave_minutes(),
        }))
    }
}

fn summary(cycles: &[S4Cycle]) -> S4Summary {
    qrx::s4_summary(&cycles.iter().map(|c| c.status).collect::<Vec<_>>())
}
