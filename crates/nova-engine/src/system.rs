//! Integración con Windows (NOVA 2.0): volumen del sistema e inicio automático.
//!
//! El motor solo define el contrato y las reglas puras; la implementación con APIs de Windows
//! (Core Audio y la clave `Run` del usuario) vive en el agente (`apps/nova-agent/src/system.rs`),
//! igual que el atajo global y el combo del mando.

use std::sync::Arc;

use nova_core::sessions::{Session, SessionState};
use nova_ipc::{ApiError, Event};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{ApiResult, Engine};

/// Volumen maestro del dispositivo de salida predeterminado (el mismo que cambian las teclas de
/// volumen de Windows). NOVA no toca el volumen de otras aplicaciones.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VolumeState {
    /// 0.0 – 1.0
    pub level: f32,
    pub muted: bool,
}

/// Cómo arranca NOVA con Windows (clave `Run` del usuario: sin permisos de administrador).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StartupMode {
    /// No arranca con Windows.
    Off,
    /// Solo NOVA Agent (atajo, mando y sesiones listos; sin interfaz).
    Agent,
    /// Interfaz en la bandeja, sin abrir ventana (el agente arranca con ella).
    Tray,
    /// Abre NOVA HUB al iniciar sesión.
    Hub,
}

impl StartupMode {
    pub fn from_key(k: &str) -> Option<Self> {
        match k {
            "OFF" => Some(Self::Off),
            "AGENT" => Some(Self::Agent),
            "TRAY" => Some(Self::Tray),
            "HUB" => Some(Self::Hub),
            _ => None,
        }
    }
}

/// Servicios del sistema. Los implementa el agente en Windows.
pub trait SystemService: Send + Sync {
    fn volume(&self) -> Result<VolumeState, String>;
    fn set_volume(&self, level: Option<f32>, muted: Option<bool>) -> Result<VolumeState, String>;
    fn startup(&self) -> Result<StartupMode, String>;
    fn set_startup(&self, mode: StartupMode) -> Result<StartupMode, String>;
    /// ¿Puede Windows hibernar ahora? (activada y admitida por el equipo).
    fn hibernate_support(&self) -> HibernateSupport;
    /// Hiberna el equipo (S4). En Windows vuelve cuando el sistema se reanuda.
    fn hibernate(&self) -> Result<(), String>;
}

/// Disponibilidad de la hibernación y, si no lo está, por qué.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HibernateSupport {
    pub available: bool,
    pub reason: Option<String>,
}

/// Margen para que la interfaz reciba la respuesta y muestre «Hibernando…» antes de que Windows
/// congele el sistema.
pub const HIBERNATE_DELAY_MS: u64 = 700;

/// Sesiones a medio cambiar de estado: hibernar en ese momento dejaría la operación a medias
/// (un juego guardándose, arrancando o cerrándose), así que se espera a que termine.
pub fn hibernate_blocker(sessions: &[Session]) -> Option<String> {
    sessions.iter().find_map(|s| {
        let what = match s.state {
            SessionState::Launching => "se está abriendo",
            SessionState::Capturing => "se está suspendiendo o guardando",
            SessionState::Restoring => "se está reanudando",
            SessionState::Closing => "se está cerrando",
            _ => return None,
        };
        Some(format!("{} {what}. Espera a que termine antes de hibernar.", s.game_name))
    })
}

/// Qué conserva la hibernación, en palabras, a partir de las sesiones vivas.
pub fn hibernate_summary(sessions: &[Session]) -> (Value, String) {
    let suspended = sessions.iter().filter(|s| s.state == SessionState::Suspended).count();
    let running = sessions.iter().filter(|s| s.state == SessionState::Running).count();
    let saved = sessions.iter().filter(|s| s.state == SessionState::Saved).count();
    let mut kept = Vec::new();
    if suspended > 0 {
        kept.push(if suspended == 1 { "el juego suspendido".to_string() } else { format!("los {suspended} juegos suspendidos") });
    }
    if running > 0 {
        kept.push(if running == 1 { "el juego abierto".to_string() } else { format!("los {running} juegos abiertos") });
    }
    let message = format!(
        "Windows guardará la memoria en el disco y apagará el equipo. {} Los juegos en línea pueden perder la conexión con su servidor mientras el equipo está hibernado.",
        if kept.is_empty() {
            "Al encenderlo, todo seguirá donde estaba.".to_string()
        } else {
            let (verb, place) = if suspended + running == 1 { ("seguirá", "estaba") } else { ("seguirán", "estaban") };
            format!("Al encenderlo, {} {verb} donde {place}; NOVA comprobará que son los mismos procesos.", kept.join(" y "))
        }
    );
    (json!({ "suspended": suspended, "running": running, "saved": saved }), message)
}

/// Paso de volumen: se limita a 0–1 y se redondea a centésimas (sin acumular error de coma
/// flotante al pulsar muchas veces).
pub fn step_volume(current: f32, delta: f32) -> f32 {
    (((current + delta).clamp(0.0, 1.0)) * 100.0).round() / 100.0
}

/// Línea de órdenes de la entrada `Run` para cada modo (`None` = sin entrada).
pub fn run_command(mode: StartupMode, agent_exe: &str, ui_exe: Option<&str>) -> Option<String> {
    match mode {
        StartupMode::Off => None,
        StartupMode::Agent => Some(format!("\"{agent_exe}\" --stay")),
        StartupMode::Tray => ui_exe.map(|u| format!("\"{u}\" --tray")),
        StartupMode::Hub => ui_exe.map(|u| format!("\"{u}\"")),
    }
}

/// Modo correspondiente a una entrada `Run` existente.
pub fn parse_run_command(cmd: Option<&str>) -> StartupMode {
    let Some(c) = cmd.map(str::trim).filter(|c| !c.is_empty()) else { return StartupMode::Off };
    let lower = c.to_ascii_lowercase();
    if lower.contains("nova-agent") {
        StartupMode::Agent
    } else if lower.ends_with("--tray") {
        StartupMode::Tray
    } else {
        StartupMode::Hub
    }
}

impl Engine {
    pub fn set_system_service(&self, svc: Arc<dyn SystemService>) {
        if let Ok(mut g) = self.system.lock() {
            *g = Some(svc);
        }
    }

    fn system_service(&self) -> Result<Arc<dyn SystemService>, ApiError> {
        self.system
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| ApiError::new("UNSUPPORTED", "Esta función solo está disponible en Windows con NOVA Agent."))
    }

    pub(crate) async fn volume_get(&self) -> ApiResult {
        let svc = self.system_service()?;
        let v = crate::quick_resume::blocking(move || svc.volume()).await?.map_err(|e| ApiError::new("AUDIO", e))?;
        Ok(json!(v))
    }

    /// `level` absoluto o `delta` relativo; `muted` opcional. Emite `volume_changed`.
    pub(crate) async fn volume_set(&self, level: Option<f32>, delta: Option<f32>, muted: Option<bool>) -> ApiResult {
        if level.is_some_and(|l| !(0.0..=1.0).contains(&l) || l.is_nan()) || delta.is_some_and(|d| d.is_nan() || d.abs() > 1.0) {
            return Err(ApiError::new("INVALID_INPUT", "El volumen debe estar entre 0 y 1."));
        }
        let svc = self.system_service()?;
        let v = crate::quick_resume::blocking(move || {
            let target = match (level, delta) {
                (Some(l), _) => Some(l),
                (None, Some(d)) => Some(step_volume(svc.volume()?.level, d)),
                (None, None) => None,
            };
            svc.set_volume(target, muted)
        })
        .await?
        .map_err(|e| ApiError::new("AUDIO", e))?;
        self.emit(Event::VolumeChanged { level: v.level, muted: v.muted });
        Ok(json!(v))
    }

    pub(crate) async fn startup_get(&self) -> ApiResult {
        let svc = self.system_service()?;
        let m = crate::quick_resume::blocking(move || svc.startup()).await?.map_err(|e| ApiError::new("STARTUP", e))?;
        Ok(startup_json(m))
    }

    pub(crate) async fn startup_set(&self, mode: &str) -> ApiResult {
        let mode =
            StartupMode::from_key(mode).ok_or_else(|| ApiError::new("INVALID_INPUT", format!("Modo de inicio desconocido: {mode}")))?;
        let svc = self.system_service()?;
        let m = crate::quick_resume::blocking(move || svc.set_startup(mode)).await?.map_err(|e| ApiError::new("STARTUP", e))?;
        tracing::info!(?m, "inicio con Windows");
        Ok(startup_json(m))
    }
}

impl Engine {
    /// Disponibilidad de «Hibernar» para `power_state` (sin servicio: no disponible, con motivo).
    pub(crate) fn hibernate_info(&self) -> HibernateSupport {
        match self.system.lock().ok().and_then(|g| g.clone()) {
            Some(svc) => svc.hibernate_support(),
            None => HibernateSupport { available: false, reason: Some("Solo disponible en Windows con NOVA Agent.".into()) },
        }
    }

    /// Hibernar el equipo conservando las sesiones (S4: los procesos sobreviven).
    ///
    /// Sin `confirm` devuelve `CONFIRM_HIBERNATE` con lo que se conserva, para que la interfaz lo
    /// pregunte con las palabras del agente. Con `confirm` responde enseguida y hiberna tras
    /// `HIBERNATE_DELAY_MS`; la suspensión y la vuelta las registra el coordinador de recuperación
    /// como cualquier otra (aviso de energía de Windows → comprobación por identidad).
    pub(crate) async fn hibernate_system(self: &Arc<Self>, confirm: bool) -> ApiResult {
        let svc = self.system_service()?;
        let probe = Arc::clone(&svc);
        let support = crate::quick_resume::blocking(move || probe.hibernate_support()).await?;
        if !support.available {
            return Err(ApiError::new(
                "HIBERNATE_UNAVAILABLE",
                support.reason.unwrap_or_else(|| "Windows no permite hibernar este equipo.".into()),
            ));
        }
        if self.power_phase() != crate::recovery::PowerPhase::Normal {
            return Err(ApiError::new("BUSY", "Windows ya se está suspendiendo o NOVA está comprobando las sesiones."));
        }
        // Con el candado de procesos: ninguna suspensión, reanudación o cambio a medias.
        let guard = self.qr_op.lock().await;
        let live = self.with_db(|db| db.sessions().list_live())?;
        if let Some(msg) = hibernate_blocker(&live) {
            return Err(ApiError::new("BUSY", msg));
        }
        let (summary, message) = hibernate_summary(&live);
        if !confirm {
            return Err(ApiError::new("CONFIRM_HIBERNATE", message).with_data(json!({ "summary": summary })));
        }
        self.journal("HIBERNATE_REQUESTED", Some(summary.clone()));
        self.save_inventory("HIBERNATE_REQUESTED");
        self.note_hibernate_requested(true);
        drop(guard);
        tracing::info!(%summary, "hibernación pedida desde NOVA");
        let me = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(HIBERNATE_DELAY_MS)).await;
            let r = crate::quick_resume::blocking(move || svc.hibernate()).await.and_then(|r| r.map_err(|e| ApiError::new("HIBERNATE", e)));
            if let Err(e) = r {
                tracing::warn!(error = %e.message, "Windows no hibernó");
                me.note_hibernate_requested(false);
                me.journal("HIBERNATE_FAILED", Some(json!({ "error": e.message })));
                me.emit(Event::AgentNotice { level: "error".into(), message: format!("Windows no hibernó: {}", e.message) });
            }
        });
        Ok(json!({ "scheduled": true, "delay_ms": HIBERNATE_DELAY_MS, "summary": summary, "message": message }))
    }
}

fn startup_json(m: StartupMode) -> Value {
    json!({ "mode": m, "modes": ["OFF", "AGENT", "TRAY", "HUB"] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Servicio de sistema en memoria (en Linux no hay Core Audio ni clave Run).
    struct FakeSystem {
        vol: Mutex<VolumeState>,
        startup: Mutex<StartupMode>,
        hibernate_ok: bool,
        hibernations: std::sync::atomic::AtomicUsize,
    }

    fn fake(hibernate_ok: bool) -> Arc<FakeSystem> {
        Arc::new(FakeSystem {
            vol: Mutex::new(VolumeState { level: 0.5, muted: false }),
            startup: Mutex::new(StartupMode::Off),
            hibernate_ok,
            hibernations: Default::default(),
        })
    }

    impl SystemService for FakeSystem {
        fn volume(&self) -> Result<VolumeState, String> {
            Ok(*self.vol.lock().unwrap())
        }
        fn set_volume(&self, level: Option<f32>, muted: Option<bool>) -> Result<VolumeState, String> {
            let mut v = self.vol.lock().unwrap();
            if let Some(l) = level {
                v.level = l;
            }
            if let Some(m) = muted {
                v.muted = m;
            }
            Ok(*v)
        }
        fn startup(&self) -> Result<StartupMode, String> {
            Ok(*self.startup.lock().unwrap())
        }
        fn set_startup(&self, mode: StartupMode) -> Result<StartupMode, String> {
            *self.startup.lock().unwrap() = mode;
            Ok(mode)
        }
        fn hibernate_support(&self) -> HibernateSupport {
            HibernateSupport { available: true, reason: None }
        }
        fn hibernate(&self) -> Result<(), String> {
            self.hibernations.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.hibernate_ok {
                Ok(())
            } else {
                Err("acceso denegado (prueba)".into())
            }
        }
    }

    fn engine(data: &std::path::Path) -> Arc<Engine> {
        let dirs = nova_storage::DataDirs::at(data.to_path_buf()).unwrap();
        let db = nova_database::Database::open(&dirs.db_path()).unwrap();
        Engine::new(dirs, db, vec![])
    }

    #[test]
    fn database_access_survives_a_panic_while_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let e2 = Arc::clone(&e);
        let r = std::thread::spawn(move || {
            let _: Result<(), _> = e2.with_db(|_| panic!("fallo simulado dentro de una consulta"));
        })
        .join();
        assert!(r.is_err(), "el pánico ocurrió con el candado tomado");
        assert!(e.with_db(|db| db.settings().get("x")).is_ok(), "la base de datos sigue disponible");
    }

    #[tokio::test]
    async fn volume_and_startup_go_through_the_service() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let err = e.handle(nova_ipc::Request::VolumeGet).await.unwrap_err();
        assert_eq!(err.code, "UNSUPPORTED", "sin servicio (Linux) se informa, no se simula");

        e.set_system_service(fake(true));
        let mut events = e.subscribe();
        let v = e.handle(nova_ipc::Request::VolumeSet { level: None, delta: Some(0.05), muted: None }).await.unwrap();
        assert_eq!(v["level"].as_f64().unwrap() as f32, 0.55);
        match events.try_recv().unwrap() {
            Event::VolumeChanged { level, muted } => assert!((level - 0.55).abs() < 1e-6 && !muted),
            other => panic!("evento inesperado: {other:?}"),
        }
        let v = e.handle(nova_ipc::Request::VolumeSet { level: None, delta: None, muted: Some(true) }).await.unwrap();
        assert_eq!(v["muted"], true);
        let bad = e.handle(nova_ipc::Request::VolumeSet { level: Some(1.5), delta: None, muted: None }).await.unwrap_err();
        assert_eq!(bad.code, "INVALID_INPUT");

        let s = e.handle(nova_ipc::Request::StartupSet { mode: "TRAY".into() }).await.unwrap();
        assert_eq!(s["mode"], "TRAY");
        assert_eq!(e.handle(nova_ipc::Request::StartupConfig).await.unwrap()["mode"], "TRAY");
        assert_eq!(e.handle(nova_ipc::Request::StartupSet { mode: "NOPE".into() }).await.unwrap_err().code, "INVALID_INPUT");
    }

    #[test]
    fn volume_steps_are_clamped_and_rounded() {
        assert_eq!(step_volume(0.5, 0.05), 0.55);
        assert_eq!(step_volume(0.98, 0.05), 1.0);
        assert_eq!(step_volume(0.02, -0.05), 0.0);
        let mut v = 0.0;
        for _ in 0..20 {
            v = step_volume(v, 0.05);
        }
        assert_eq!(v, 1.0, "sin error acumulado");
    }

    #[test]
    fn startup_commands_round_trip() {
        let (agent, ui) = ("C:\\NOVA\\nova-agent.exe", Some("C:\\NOVA\\nova-hub.exe"));
        for m in [StartupMode::Agent, StartupMode::Tray, StartupMode::Hub] {
            let cmd = run_command(m, agent, ui).unwrap();
            assert_eq!(parse_run_command(Some(&cmd)), m, "{cmd}");
        }
        assert_eq!(run_command(StartupMode::Off, agent, ui), None);
        assert_eq!(parse_run_command(None), StartupMode::Off);
        assert_eq!(run_command(StartupMode::Tray, agent, None), None, "sin interfaz instalada no hay modo bandeja");
        assert_eq!(run_command(StartupMode::Agent, agent, ui).unwrap(), "\"C:\\NOVA\\nova-agent.exe\" --stay");
    }

    #[tokio::test]
    async fn hibernate_asks_first_then_hibernates_and_reports_failures() {
        use std::sync::atomic::Ordering;
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        assert_eq!(e.handle(nova_ipc::Request::SystemHibernate { confirm: true }).await.unwrap_err().code, "UNSUPPORTED");
        let ps = e.handle(nova_ipc::Request::PowerState).await.unwrap();
        assert_eq!(ps["hibernate"]["available"], false);

        let svc = fake(true);
        e.set_system_service(svc.clone());
        let ask = e.handle(nova_ipc::Request::SystemHibernate { confirm: false }).await.unwrap_err();
        assert_eq!(ask.code, "CONFIRM_HIBERNATE");
        assert!(ask.message.contains("apagará el equipo"), "{}", ask.message);
        tokio::time::sleep(std::time::Duration::from_millis(HIBERNATE_DELAY_MS + 300)).await;
        assert_eq!(svc.hibernations.load(Ordering::SeqCst), 0, "sin confirmación no se hiberna");

        let ok = e.handle(nova_ipc::Request::SystemHibernate { confirm: true }).await.unwrap();
        assert_eq!(ok["scheduled"], true);
        assert_eq!(svc.hibernations.load(Ordering::SeqCst), 0, "responde antes de hibernar");
        tokio::time::sleep(std::time::Duration::from_millis(HIBERNATE_DELAY_MS + 500)).await;
        assert_eq!(svc.hibernations.load(Ordering::SeqCst), 1);
        let journal = e.handle(nova_ipc::Request::PowerState).await.unwrap();
        assert!(journal["events"].as_array().unwrap().iter().any(|ev| ev["kind"] == "HIBERNATE_REQUESTED"));
        assert_eq!(journal["hibernate"]["available"], true);

        // Si Windows se niega, se dice (aviso + diario), no se finge.
        let failing = fake(false);
        e.set_system_service(failing.clone());
        let mut events = e.subscribe();
        e.handle(nova_ipc::Request::SystemHibernate { confirm: true }).await.unwrap();
        let notice = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Ok(Event::AgentNotice { message, .. }) = events.recv().await {
                    return message;
                }
            }
        })
        .await
        .unwrap();
        assert!(notice.contains("Windows no hibernó"), "{notice}");
    }

    #[test]
    fn hibernation_waits_for_sessions_in_transition() {
        let mut s = Session::new(
            nova_core::sessions::SessionId("s1".into()),
            nova_core::library::GameId("g1".into()),
            "Alpha".into(),
            nova_core::sessions::SessionTier::Qr1,
            0,
        );
        s.state = SessionState::Suspended;
        assert_eq!(hibernate_blocker(std::slice::from_ref(&s)), None);
        let (summary, msg) = hibernate_summary(std::slice::from_ref(&s));
        assert_eq!(summary["suspended"], 1);
        assert!(msg.contains("el juego suspendido seguirá donde estaba"), "{msg}");
        s.state = SessionState::Capturing;
        assert!(hibernate_blocker(&[s]).unwrap().contains("Alpha se está suspendiendo"));
    }
}
