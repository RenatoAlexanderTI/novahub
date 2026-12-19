//! Integración **opcional** del laboratorio de VRAM (`nova-gpulab`). Desactivada de fábrica.
//!
//! El agente nunca usa la tarjeta: abre `nova-gpu-lab` como proceso aparte, lee su progreso y lo
//! cancela. Si el agente se cierra, el laboratorio pierde su entrada estándar y suelta su memoria.
//!
//! No cambia la máquina de estados de Quick Resume: ningún camino de suspender, reanudar o cambiar
//! de juego pasa por aquí. Un experimento solo empieza porque alguien lo pide, y se cancela si se
//! abre o se reanuda un juego, o si Windows va a suspenderse.
//!
//! Permisos, de menos a más:
//!
//! | Política | Qué permite |
//! |---|---|
//! | `DISABLED` | Nada: ni siquiera se abre el proceso |
//! | `PASSIVE` | Medir |
//! | `CONTROLLED` | Además, presión con el juego de prueba del laboratorio, confirmada cada vez |
//! | `CONTROLLED` + `real_games` | Además, presión observando un juego **ya suspendido** por el usuario |

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use nova_core::sessions::{SessionId, SessionState, SessionTier};
use nova_gpulab::model::{LabInfo, Mode, Phase, Sample};
use nova_gpulab::protocol::{LabMessage, LabRequest, Target, CANCEL, LAB_EXE};
use nova_gpulab::report::{self, Report};
use nova_gpulab::safety::Limits;
use nova_gpulab::{human, GB, MB};
use nova_ipc::{ApiError, Event};
use serde_json::json;

use crate::quick_resume::blocking;
use crate::{now, ApiResult, Engine};

const SETTING_POLICY: &str = "gpu_lab.policy";
const SETTING_REAL_GAMES: &str = "gpu_lab.real_games";
const OBSERVE_MS: u64 = 10_000;
/// Los datos de la tarjeta se vuelven a pedir pasado este tiempo.
const INFO_TTL: Duration = Duration::from_secs(5);
/// Con qué frecuencia se avisa a la interfaz durante un experimento.
const NOTIFY_EVERY: Duration = Duration::from_millis(400);

/// Quién ejecuta el laboratorio: el proceso real, o uno simulado en las pruebas.
pub trait LabHost: Send + Sync {
    fn available(&self) -> bool;
    /// Datos de la tarjeta (bloqueante).
    fn info(&self) -> Result<LabInfo, String>;
    /// Ejecuta un experimento hasta el final (bloqueante). Cuando `cancel` se activa, lo detiene.
    fn run(&self, req: &LabRequest, cancel: &AtomicBool, on: &mut dyn FnMut(LabMessage)) -> Result<(), String>;
}

#[derive(Default)]
struct Run {
    phase: Option<Phase>,
    samples: Vec<Sample>,
    mode: Mode,
}

#[derive(Default)]
pub(crate) struct GpuLabTrack {
    host: Mutex<Option<Arc<dyn LabHost>>>,
    info: Mutex<Option<(Instant, Result<LabInfo, String>)>>,
    running: Mutex<Option<Run>>,
    cancel: Arc<AtomicBool>,
    last: Mutex<Option<Report>>,
    error: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn refuse(code: &str, msg: impl Into<String>) -> ApiError {
    ApiError::new(code, msg)
}

impl Engine {
    fn lab_host(&self) -> Arc<dyn LabHost> {
        let mut h = lock(&self.gpu_lab.host);
        Arc::clone(h.get_or_insert_with(|| Arc::new(ProcessHost { reports: self.dirs.root.join("gpu-lab") })))
    }

    #[cfg(test)]
    pub(crate) fn set_lab_host(&self, h: Arc<dyn LabHost>) {
        *lock(&self.gpu_lab.host) = Some(h);
    }

    fn lab_policy(&self) -> (Mode, bool) {
        let get = |k: &str| self.with_db(|db| db.settings().get(k)).ok().flatten();
        let mode = get(SETTING_POLICY).and_then(|v| Mode::from_key(&v)).unwrap_or_default();
        (mode, mode == Mode::Controlled && get(SETTING_REAL_GAMES).as_deref() == Some("1"))
    }

    pub(crate) fn gpu_lab_set_policy(&self, mode: &str, real_games: bool) -> ApiResult {
        let m = Mode::from_key(mode).ok_or_else(|| refuse("INVALID_INPUT", "Elige DISABLED, PASSIVE o CONTROLLED."))?;
        // Los juegos reales se habilitan aparte y solo con presión: bajar la política los apaga.
        let real = real_games && m == Mode::Controlled;
        self.with_db(|db| {
            db.settings().set(SETTING_POLICY, m.key())?;
            db.settings().set(SETTING_REAL_GAMES, if real { "1" } else { "0" })
        })?;
        if lock(&self.gpu_lab.running).as_ref().is_some_and(|r| m == Mode::Disabled || (m == Mode::Passive && r.mode == Mode::Controlled)) {
            self.gpu_lab.cancel.store(true, Ordering::SeqCst);
        }
        self.emit(Event::GpuLabChanged);
        Ok(json!({ "policy": m.key(), "real_games": real }))
    }

    async fn lab_info(&self, fresh: bool) -> Result<LabInfo, String> {
        if let Some((at, r)) = lock(&self.gpu_lab.info).as_ref() {
            // Durante un experimento no se abre otro proceso que toque la tarjeta.
            if (!fresh && at.elapsed() < INFO_TTL) || lock(&self.gpu_lab.running).is_some() {
                return r.clone();
            }
        }
        let host = self.lab_host();
        let r = blocking(move || host.info()).await.map_err(|e| e.message).and_then(|r| r);
        *lock(&self.gpu_lab.info) = Some((Instant::now(), r.clone()));
        r
    }

    pub(crate) async fn gpu_lab_state(&self) -> ApiResult {
        let (policy, real_games) = self.lab_policy();
        let available = self.lab_host().available();
        let (info, mut error) = if policy == Mode::Disabled || !available {
            (None, None)
        } else {
            match self.lab_info(false).await {
                Ok(i) => (Some(i), None),
                Err(e) => (None, Some(e)),
            }
        };
        if let Some(e) = lock(&self.gpu_lab.error).clone() {
            error = Some(e);
        }
        let last = {
            let mut l = lock(&self.gpu_lab.last);
            if l.is_none() {
                *l = report::latest(&self.dirs.root.join("gpu-lab"));
            }
            l.clone()
        };
        let running = lock(&self.gpu_lab.running);
        Ok(json!({
            "policy": policy,
            "real_games": real_games,
            "available": available,
            "info": info,
            "error": error,
            "running": running.as_ref().map(|r| json!({ "mode": r.mode, "phase": r.phase, "samples": r.samples })),
            "limits": Limits::default(),
            "last": last,
            "reports_dir": self.dirs.root.join("gpu-lab").display().to_string(),
        }))
    }

    pub(crate) fn gpu_lab_cancel(&self) -> ApiResult {
        let running = lock(&self.gpu_lab.running).is_some();
        if running {
            self.gpu_lab.cancel.store(true, Ordering::SeqCst);
        }
        Ok(json!({ "cancelled": running }))
    }

    /// Empieza un experimento y vuelve enseguida; el progreso llega con `gpu_lab_changed`.
    pub(crate) async fn gpu_lab_run(self: &Arc<Self>, mode: &str, session: Option<String>, full_vram: bool, confirm: bool) -> ApiResult {
        let mode =
            Mode::from_key(mode).filter(|m| *m != Mode::Disabled).ok_or_else(|| refuse("INVALID_INPUT", "Elige PASSIVE o CONTROLLED."))?;
        let (policy, real_games) = self.lab_policy();
        if policy == Mode::Disabled || (mode == Mode::Controlled && policy != Mode::Controlled) {
            return Err(refuse(
                "GPU_LAB_DISABLED",
                "El laboratorio de VRAM no tiene permiso para esto. Cámbialo en Ajustes, Laboratorio de VRAM.",
            ));
        }
        if !self.lab_host().available() {
            return Err(refuse(
                "GPU_LAB_MISSING",
                format!("No se encontró {LAB_EXE} junto a NOVA Agent. Compílalo con «cargo build -p nova-qr-lab»."),
            ));
        }
        let target = self.lab_target(mode, session.as_deref(), real_games)?;
        if mode == Mode::Controlled {
            self.lab_preconditions()?;
            if !confirm {
                return Err(refuse(
                    "CONFIRM_REQUIRED",
                    "La prueba de presión reserva memoria de la tarjeta durante unos segundos. Confírmala para empezar.",
                ));
            }
        }
        let info = self.lab_info(true).await.map_err(|e| refuse("GPU_LAB_ERROR", e))?;
        let adapter = info.adapter().ok_or_else(|| refuse("UNSUPPORTED", "No hay ninguna tarjeta con VRAM dedicada."))?;
        let limits = if full_vram { Limits::full(adapter) } else { Limits::default() };
        let target = match target {
            Target::TestGame { .. } => {
                let free = info.memory.map_or(0, |m| adapter.dedicated_video_memory.saturating_sub(m.dedicated));
                Target::TestGame { bytes: if free >= 5 * GB { 2 * GB } else { 512 * MB } }
            }
            t => t,
        };
        let req = LabRequest { mode, target, limits, observe_ms: OBSERVE_MS };
        {
            let mut r = lock(&self.gpu_lab.running);
            if r.is_some() {
                return Err(refuse("GPU_LAB_BUSY", "Ya hay un experimento en marcha."));
            }
            *r = Some(Run { mode, ..Default::default() });
        }
        self.gpu_lab.cancel.store(false, Ordering::SeqCst);
        *lock(&self.gpu_lab.error) = None;
        self.emit(Event::GpuLabChanged);
        let watcher = tokio::spawn(Arc::clone(self).lab_watch(mode));
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let (e, host) = (Arc::clone(&me), me.lab_host());
            let r = blocking(move || {
                let cancel = Arc::clone(&e.gpu_lab.cancel);
                let mut notified = Instant::now();
                host.run(&req, &cancel, &mut |m| e.lab_message(m, &mut notified))
            })
            .await
            .map_err(|e| e.message)
            .and_then(|r| r);
            watcher.abort();
            me.lab_finished(session.map(SessionId), r);
        });
        Ok(json!({ "started": true }))
    }

    /// Qué se observa, y si se permite.
    fn lab_target(&self, mode: Mode, session: Option<&str>, real_games: bool) -> Result<Target, ApiError> {
        let Some(id) = session else {
            return Ok(if mode == Mode::Controlled { Target::TestGame { bytes: 0 } } else { Target::None });
        };
        let s = self.load_session(&SessionId(id.into()))?;
        if mode == Mode::Controlled {
            if !real_games {
                return Err(refuse(
                    "GPU_LAB_DISABLED",
                    "La presión con juegos reales está desactivada. La prueba usa el juego de prueba del laboratorio.",
                ));
            }
            if s.tier != SessionTier::Qr1 || s.state != SessionState::Suspended {
                return Err(refuse("INVALID_STATE", format!("{} tiene que estar suspendido en memoria.", s.game_name)));
            }
        }
        let pids = s.pids();
        if pids.is_empty() {
            return Err(refuse("INVALID_STATE", format!("{} no tiene procesos en marcha.", s.game_name)));
        }
        Ok(Target::External { pids, label: s.game_name })
    }

    /// La presión no empieza con un juego en marcha ni con una operación de Quick Resume a medias.
    fn lab_preconditions(&self) -> Result<(), ApiError> {
        if self.qr_op.try_lock().is_err() {
            return Err(refuse("BUSY", "Quick Resume está trabajando. Espera a que termine."));
        }
        if self.game_active() {
            return Err(refuse("GAME_RUNNING", "Hay un juego en marcha. Suspéndelo o ciérralo antes de la prueba."));
        }
        Ok(())
    }

    fn game_active(&self) -> bool {
        use SessionState::*;
        let live = self.with_db(|db| db.sessions().list_live()).unwrap_or_default();
        live.iter().any(|s| matches!(s.state, Launching | Running | Capturing | Restoring))
    }

    /// Cancela la presión en cuanto un juego o Windows necesitan el equipo.
    async fn lab_watch(self: Arc<Self>, mode: Mode) {
        use tokio::sync::broadcast::error::RecvError;
        let mut rx = self.subscribe();
        loop {
            let stop = match rx.recv().await {
                Ok(Event::PowerChanged { phase }) => phase != "NORMAL",
                Ok(Event::GameLaunched { .. }) => mode == Mode::Controlled,
                Ok(Event::SessionChanged { .. }) | Err(RecvError::Lagged(_)) => mode == Mode::Controlled && self.game_active(),
                Ok(_) => false,
                Err(RecvError::Closed) => return,
            };
            if stop {
                tracing::info!("laboratorio de VRAM: cancelado porque el equipo hace falta para otra cosa");
                self.gpu_lab.cancel.store(true, Ordering::SeqCst);
                return;
            }
        }
    }

    fn lab_message(&self, m: LabMessage, notified: &mut Instant) {
        let mut now_ = false;
        match m {
            LabMessage::Phase { phase } => {
                if let Some(r) = lock(&self.gpu_lab.running).as_mut() {
                    r.phase = Some(phase);
                }
                now_ = true;
            }
            LabMessage::Sample { sample } => {
                if let Some(r) = lock(&self.gpu_lab.running).as_mut() {
                    r.samples.push(sample);
                }
            }
            LabMessage::Op { op } => {
                tracing::info!(t_ms = op.t_ms, bytes = op.bytes, error = op.error.as_deref(), "laboratorio de VRAM: {}", op.what)
            }
            LabMessage::Finished { report } => *lock(&self.gpu_lab.last) = Some(*report),
            LabMessage::Failed { message } => *lock(&self.gpu_lab.error) = Some(message),
        }
        if now_ || notified.elapsed() >= NOTIFY_EVERY {
            *notified = Instant::now();
            self.emit(Event::GpuLabChanged);
        }
    }

    fn lab_finished(&self, session: Option<SessionId>, r: Result<(), String>) {
        match r {
            Err(e) => {
                tracing::warn!(error = %e, "laboratorio de VRAM");
                lock(&self.gpu_lab.error).get_or_insert(e);
            }
            // El resultado queda en el historial de la sesión observada (no necesita migración).
            Ok(()) => {
                if let (Some(id), Some(r)) = (session, lock(&self.gpu_lab.last).clone()) {
                    let note = lab_note(&r);
                    if let Err(e) = self.with_db(|db| db.sessions().event(&id, None, None, Some(&note), now())) {
                        tracing::warn!(error = %e.message, "no se pudo anotar el experimento en la sesión");
                    }
                }
            }
        }
        *lock(&self.gpu_lab.running) = None;
        self.gpu_lab.cancel.store(false, Ordering::SeqCst);
        self.emit(Event::GpuLabChanged);
    }
}

fn lab_note(r: &Report) -> String {
    let moved = r.verdict.displaced_bytes.map(|b| format!(", {} desplazados", human(b))).unwrap_or_default();
    let result = serde_json::to_value(r.verdict.outcome).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    format!("Laboratorio de VRAM ({}): {result}{moved}. Informe {}.", r.mode.key(), r.id)
}

// ---------------------------------------------------------------- el proceso real

struct ProcessHost {
    reports: PathBuf,
}

/// Tras pedir la cancelación, lo que se espera antes de terminar el proceso. Windows libera
/// entonces su memoria (y el juego de prueba, que depende de él, termina también).
const CANCEL_GRACE: Duration = Duration::from_secs(12);
/// Margen sobre el tiempo máximo del experimento: abrir el juego de prueba, medir y comprobar.
const OVERHEAD: Duration = Duration::from_secs(90);

impl ProcessHost {
    fn exe() -> Option<PathBuf> {
        let name = if cfg!(windows) { format!("{LAB_EXE}.exe") } else { LAB_EXE.to_string() };
        Some(std::env::current_exe().ok()?.parent()?.join(name)).filter(|p| p.is_file())
    }

    fn command() -> Result<Command, String> {
        let mut c = Command::new(Self::exe().ok_or_else(|| format!("No se encontró {LAB_EXE} junto a NOVA Agent."))?);
        c.stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        Ok(c)
    }
}

impl LabHost for ProcessHost {
    fn available(&self) -> bool {
        cfg!(windows) && Self::exe().is_some()
    }

    fn info(&self) -> Result<LabInfo, String> {
        let out = Self::command()?.args(["info", "--json"]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        serde_json::from_slice(&out.stdout).map_err(|_| "El laboratorio no pudo leer la tarjeta gráfica.".into())
    }

    fn run(&self, req: &LabRequest, cancel: &AtomicBool, on: &mut dyn FnMut(LabMessage)) -> Result<(), String> {
        use std::io::{BufRead, Write};
        let mut child = Self::command()?
            .arg("agent")
            .arg("--out")
            .arg(&self.reports)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("No se pudo abrir el laboratorio: {e}"))?;
        let mut input = child.stdin.take();
        let sent = input.as_mut().is_some_and(|i| serde_json::to_string(req).is_ok_and(|r| writeln!(i, "{r}").is_ok()));
        let (tx, rx) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                    if serde_json::from_str::<LabMessage>(&l).is_ok_and(|m| tx.send(m).is_err()) {
                        break;
                    }
                }
            });
        }
        let limit = Instant::now() + Duration::from_millis(req.limits.timeout_ms.max(req.observe_ms)) + OVERHEAD;
        let mut kill_at: Option<Instant> = (!sent).then(Instant::now);
        let mut done = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(m) => {
                    done |= matches!(m, LabMessage::Finished { .. } | LabMessage::Failed { .. });
                    on(m);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if kill_at.is_none() && (cancel.load(Ordering::SeqCst) || Instant::now() > limit) {
                if let Some(i) = input.as_mut() {
                    let _ = writeln!(i, "{CANCEL}");
                }
                kill_at = Some(Instant::now() + CANCEL_GRACE);
            }
            if kill_at.is_some_and(|t| Instant::now() > t) {
                let _ = child.kill();
            }
        }
        drop(input);
        let _ = child.wait();
        if done {
            Ok(())
        } else {
            Err("El laboratorio terminó sin dar un resultado. Windows ya liberó su memoria.".into())
        }
    }
}
