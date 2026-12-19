//! NOVA Engine: el único componente que combina Biblioteca y Quick Resume.
//!
//! Recibe peticiones del protocolo [`nova_ipc::Request`] y devuelve JSON. Es independiente de
//! Tauri y React: lo ejecuta `nova-agent`.

use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nova_core::library::{ArtworkKind, Game, GameId, InstallState, SourceKind};
use nova_core::sessions::{SessionBadge, SessionId};
use nova_core::Timestamp;
use nova_database::library::GamePatch;
use nova_database::{Database, DbError};
use nova_ipc::{ApiError, Event, GamePatchDto, Request};
use nova_providers::custom::{self, CustomError, CustomGameInput};
use nova_providers::{GameProvider, ProviderPresence};
use nova_restore::platform::ProcessPlatform;
use nova_restore::process::ProcessController;
use nova_storage::{DataDirs, StorageError};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const SCAN_TIMEOUT: Duration = Duration::from_secs(90);

/// Estado de un proveedor tras el último escaneo.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderStatus {
    pub source: SourceKind,
    pub label: &'static str,
    pub presence: ProviderPresence,
    pub games_found: usize,
    pub last_scan_at: Option<Timestamp>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

/// Lo que la UI recibe por cada juego: el juego + la proyección de sesión (ADR-0001).
#[derive(Debug, Clone, Serialize)]
pub struct GameView {
    #[serde(flatten)]
    pub game: Game,
    pub display_source: SourceKind,
    pub display_source_label: &'static str,
    pub session: Option<SessionBadge>,
    /// Instalación pedida desde NOVA que el cliente aún no empezó (instante de la petición).
    pub install_requested_at: Option<Timestamp>,
}

impl GameView {
    fn new(game: Game, session: Option<SessionBadge>) -> Self {
        let ds = game.display_source();
        Self { display_source: ds, display_source_label: ds.label(), game, session, install_requested_at: None }
    }
}

pub struct Engine {
    db: Mutex<Database>,
    dirs: DataDirs,
    providers: Vec<Arc<dyn GameProvider>>,
    events: broadcast::Sender<Event>,
    statuses: Mutex<Vec<ProviderStatus>>,
    scanning: tokio::sync::Mutex<()>,
    // ---- Quick Resume
    platform: Arc<dyn ProcessPlatform>,
    controller: Arc<ProcessController>,
    /// Serializa las operaciones que tocan procesos.
    qr_op: tokio::sync::Mutex<()>,
    /// Última medición de RAM liberada: una suspensión nueva termina la anterior.
    ram_turn: std::sync::atomic::AtomicU64,
    /// Última sesión que tuvo el primer plano.
    active: Mutex<Option<SessionId>>,
    live_sessions: AtomicUsize,
    /// Ya se avisó de presión crítica con sesiones suspendidas (se rearma al volver a la normalidad).
    pressure_alert: std::sync::atomic::AtomicBool,
    /// Muestras recientes de memoria comprometida del sistema (instante, bytes) para la tendencia.
    commit_samples: Mutex<std::collections::VecDeque<(std::time::Instant, u64)>>,
    /// Petición del usuario de dejar de esperar una verificación (reanudar / cerrar).
    cancel_wait: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Sesiones cuyo cierre ordenado no terminó a tiempo (la UI ofrece «Forzar cierre»).
    close_timeouts: Mutex<std::collections::HashSet<SessionId>>,
    /// Sesiones suspendidas que el vigilante vio descongeladas en la pasada anterior. Solo se da por
    /// buena una reanudación externa si se ve en dos pasadas seguidas (una lectura suelta de los
    /// hilos puede pillar uno ejecutando una APC del sistema).
    thaw_seen: Mutex<std::collections::HashSet<SessionId>>,
    /// Continuidad, validación y estados guardados. Ver `qrx`.
    qrx: qrx::QrxTrack,
    /// Laboratorio de VRAM (experimental, desactivado de fábrica). Ver `gpu_lab`.
    gpu_lab: gpu_lab::GpuLabTrack,
    /// Fase de energía y diario de continuidad (QR-S). Ver `recovery`.
    power: Mutex<recovery::PowerTrack>,
    hotkey: Mutex<Option<Arc<dyn switcher::HotkeyService>>>,
    pad: Mutex<Option<Arc<dyn switcher::PadComboService>>>,
    /// Volumen e inicio con Windows (implementado por el agente). Ver `system`.
    system: Mutex<Option<Arc<dyn system::SystemService>>>,
    /// Biblioteca universal (cuentas, instalaciones pedidas, vigilancia de cambios).
    library: library::LibraryCtx,
}

pub fn now() -> Timestamp {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

type ApiResult = Result<Value, ApiError>;

fn db_err(e: DbError) -> ApiError {
    match e {
        DbError::GameNotFound(id) => ApiError::new("NOT_FOUND", format!("El juego {id} no existe.")),
        other => ApiError::new("DATABASE", format!("Error de base de datos: {other}")),
    }
}

fn storage_err(e: StorageError) -> ApiError {
    ApiError::new("INVALID_INPUT", e.to_string())
}

fn custom_err(e: CustomError) -> ApiError {
    ApiError::new("INVALID_INPUT", e.to_string())
}

fn to_json<T: Serialize>(v: T) -> ApiResult {
    serde_json::to_value(v).map_err(|e| ApiError::new("INTERNAL", e.to_string()))
}

impl Engine {
    pub fn new(dirs: DataDirs, db: Database, providers: Vec<Arc<dyn GameProvider>>) -> Arc<Self> {
        Self::with_platform(dirs, db, providers, nova_restore::native_platform())
    }

    pub fn with_platform(
        dirs: DataDirs,
        db: Database,
        providers: Vec<Arc<dyn GameProvider>>,
        platform: Arc<dyn ProcessPlatform>,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        let e = Arc::new(Self {
            db: Mutex::new(db),
            dirs,
            providers,
            events,
            statuses: Mutex::new(Vec::new()),
            scanning: tokio::sync::Mutex::new(()),
            controller: Arc::new(ProcessController::new(Arc::clone(&platform))),
            platform,
            qr_op: tokio::sync::Mutex::new(()),
            ram_turn: Default::default(),
            active: Mutex::new(None),
            live_sessions: AtomicUsize::new(0),
            pressure_alert: std::sync::atomic::AtomicBool::new(false),
            commit_samples: Mutex::new(std::collections::VecDeque::new()),
            cancel_wait: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            close_timeouts: Mutex::new(std::collections::HashSet::new()),
            thaw_seen: Mutex::new(std::collections::HashSet::new()),
            qrx: qrx::QrxTrack::default(),
            gpu_lab: gpu_lab::GpuLabTrack::default(),
            power: Mutex::new(recovery::PowerTrack::default()),
            hotkey: Mutex::new(None),
            pad: Mutex::new(None),
            system: Mutex::new(None),
            library: library::LibraryCtx::default(),
        });
        e.refresh_live_count();
        e
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// ¿Se puede cerrar el agente sin perder estado? Nunca con sesiones de Quick Resume vivas.
    pub fn can_shutdown(&self) -> Result<(), ApiError> {
        let live = self.with_db(|db| db.sessions().list())?.into_iter().filter(|s| s.state.is_live()).count();
        if live > 0 {
            return Err(ApiError::new(
                "SESSIONS_ACTIVE",
                format!("Hay {live} sesión(es) de Quick Resume vivas; cerrar el agente las perdería."),
            ));
        }
        Ok(())
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.try_lock().is_err()
    }

    /// Emite un evento a todos los clientes suscritos (también lo usa el agente: atajo global).
    pub fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }

    /// Acceso exclusivo a SQLite (AR1). El cierre es síncrono, así que el candado nunca se
    /// mantiene a través de un `.await` (además, `MutexGuard` no es `Send` y el compilador lo
    /// impediría en las tareas de tokio). Las consultas son de milisegundos; lo costoso (escaneos,
    /// red, procesos) va fuera del cierre o en `spawn_blocking`.
    ///
    /// Si un cierre entró en pánico con el candado tomado, el `Mutex` queda «envenenado». La
    /// conexión sigue siendo válida (una transacción a medias se revierte al soltarse), así que se
    /// recupera en lugar de dejar al agente sin base de datos hasta reiniciarlo.
    fn with_db<T>(&self, f: impl FnOnce(&mut Database) -> Result<T, DbError>) -> Result<T, ApiError> {
        let mut db = self.db.lock().unwrap_or_else(|poisoned| {
            tracing::warn!("el acceso a la base de datos se recuperó tras un pánico anterior");
            self.db.clear_poison();
            poisoned.into_inner()
        });
        f(&mut db).map_err(db_err)
    }

    fn view(&self, id: &GameId) -> Result<GameView, ApiError> {
        let mut v = self.with_db(|db| {
            let rows = db.library().list_with_badges(true)?;
            rows.into_iter()
                .find(|(g, _)| &g.id == id)
                .map(|(g, b)| GameView::new(g, b))
                .ok_or_else(|| DbError::GameNotFound(id.to_string()))
        })?;
        v.install_requested_at = self.pending_install(&v.game.id);
        Ok(v)
    }

    // ---------------------------------------------------------------- escaneo

    /// Escanea todos los proveedores. Cada uno está aislado: si falla, los demás siguen.
    pub async fn scan(self: &Arc<Self>) -> Vec<ProviderStatus> {
        let _guard = self.scanning.lock().await;
        self.emit(Event::ScanStarted);
        let mut statuses = Vec::new();
        for p in &self.providers {
            let p = Arc::clone(p);
            let source = p.source();
            let task = tokio::task::spawn_blocking(move || {
                let presence = p.presence();
                let out = match &presence {
                    ProviderPresence::Detected { .. } => Some(p.scan()),
                    ProviderPresence::NotDetected => None,
                };
                // Compatibilidad preliminar (anticheat) fuera de la transacción.
                let compat = out.as_ref().and_then(|r| r.as_ref().ok()).map(|o| {
                    o.games
                        .iter()
                        .map(|g| {
                            let dir =
                                (g.install_state == InstallState::Installed).then(|| g.install_path.as_deref().map(Path::new)).flatten();
                            nova_restore::compat::preliminary_report(dir, now())
                        })
                        .collect::<Vec<_>>()
                });
                (presence, out, compat)
            });
            let mut status = ProviderStatus {
                source,
                label: source.label(),
                presence: ProviderPresence::NotDetected,
                games_found: 0,
                last_scan_at: Some(now()),
                warnings: vec![],
                error: None,
            };
            match tokio::time::timeout(SCAN_TIMEOUT, task).await {
                Err(_) => status.error = Some("El escaneo superó el tiempo máximo.".into()),
                Ok(Err(e)) => status.error = Some(format!("El proveedor falló: {e}")),
                Ok(Ok((presence, out, compat))) => {
                    status.presence = presence;
                    match out {
                        None => {}
                        Some(Err(e)) => status.error = Some(e.to_string()),
                        Some(Ok(out)) => {
                            status.games_found = out.games.len();
                            status.warnings = out.warnings.clone();
                            let compat = compat.unwrap_or_default();
                            let ts = now();
                            let res = self.with_db(|db| {
                                db.transaction(|db| {
                                    let lib = db.library();
                                    let mut ids = Vec::new();
                                    for (i, g) in out.games.iter().enumerate() {
                                        let (id, _) = lib.upsert_detected(g, ts)?;
                                        if let Some(c) = compat.get(i) {
                                            lib.set_compat(&id, c)?;
                                        }
                                        ids.push(g.source_id.clone());
                                    }
                                    lib.mark_absent(source, &ids, ts)?;
                                    Ok(())
                                })
                            });
                            if let Err(e) = res {
                                status.error = Some(e.message);
                            } else {
                                // Biblioteca de la cuenta leída de una fuente local (Epic).
                                self.apply_local_library(source, out.library.as_ref(), true);
                            }
                        }
                    }
                }
            }
            tracing::info!(source = source.key(), games = status.games_found, error = ?status.error, "escaneo de proveedor");
            statuses.push(status);
        }
        // A quién pertenece la licencia de cada juego (tuyo / Steam Families / sin determinar).
        self.classify_origins();
        if let Ok(mut s) = self.statuses.lock() {
            *s = statuses.clone();
        }
        self.emit(Event::ScanFinished { providers: serde_json::to_value(&statuses).unwrap_or(Value::Null) });
        self.emit(Event::LibraryChanged);
        statuses
    }

    // ---------------------------------------------------------------- peticiones

    pub async fn handle(self: &Arc<Self>, req: Request) -> ApiResult {
        match req {
            Request::AgentInfo => Ok(json!({
                "version": VERSION,
                "protocol": nova_ipc::PROTOCOL_VERSION,
                "pid": std::process::id(),
                "platform": std::env::consts::OS,
                "data_dir": self.dirs.root.display().to_string(),
                "scanning": self.is_scanning(),
            })),
            // El cierre lo ejecuta nova-agent (ver `can_shutdown`); el motor no termina procesos.
            Request::AgentShutdown => Err(ApiError::new("UNSUPPORTED", "Esta petición la atiende NOVA Agent.")),
            Request::LibraryList { include_hidden } => {
                let rows = self.with_db(|db| db.library().list_with_badges(include_hidden))?;
                to_json(
                    rows.into_iter()
                        .map(|(g, b)| {
                            let mut v = GameView::new(g, b);
                            v.install_requested_at = self.pending_install(&v.game.id);
                            v
                        })
                        .collect::<Vec<_>>(),
                )
            }
            Request::LibraryScan => {
                if self.is_scanning() {
                    return Ok(json!({ "started": false }));
                }
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.full_sync(false).await;
                });
                Ok(json!({ "started": true }))
            }
            Request::LibrarySync { force } => {
                if self.is_scanning() {
                    return Ok(json!({ "started": false }));
                }
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.full_sync(force).await;
                });
                Ok(json!({ "started": true }))
            }
            Request::LibraryAccounts => self.library_accounts(),
            Request::SteamConnect { steam_id, api_key } => self.steam_connect(steam_id, api_key).await,
            Request::SteamDisconnect => self.steam_disconnect().await,
            Request::EpicLibraryEnabled { enabled } => {
                let r = self.set_epic_enabled(enabled).await?;
                if enabled {
                    let me = Arc::clone(self);
                    tokio::spawn(async move {
                        me.scan().await;
                        me.download_missing_art().await;
                    });
                }
                Ok(r)
            }
            Request::GameInstall { id } => self.install_game(GameId(id)).await,
            Request::GameGet { id } => to_json(self.view(&GameId(id))?),
            Request::GameLaunch { id } => self.launch_game(GameId(id)).await,
            Request::GameOpenFolder { id } => {
                let g = self.with_db(|db| db.library().get(&GameId(id)))?;
                let path = g.install_path.ok_or_else(|| ApiError::new("NO_FOLDER", "Este juego no tiene carpeta de instalación."))?;
                tokio::task::spawn_blocking(move || nova_launcher::open_folder(&path))
                    .await
                    .map_err(|e| ApiError::new("INTERNAL", e.to_string()))?
                    .map_err(|e| ApiError::new("OPEN_FAILED", e.to_string()))?;
                Ok(Value::Null)
            }
            Request::GameUpdate { id, patch } => {
                let id = GameId(id);
                let p = to_patch(patch);
                self.with_db(|db| db.library().apply_patch(&id, &p, now()))?;
                self.emit(Event::LibraryChanged);
                to_json(self.view(&id)?)
            }
            Request::GameSetCover { id, path } => {
                let id = GameId(id);
                self.import_cover(&id, &path)?;
                self.emit(Event::LibraryChanged);
                to_json(self.view(&id)?)
            }
            Request::GameRemove { id } => self.remove(GameId(id)),
            Request::CustomInspect { target } => to_json(custom::inspect(&target)),
            Request::CustomAdd { input } => self.add_custom(input),
            Request::CustomUpdate { id, input } => self.update_custom(GameId(id), input),
            Request::ProvidersStatus => self.providers_status().await,
            Request::MetricsSnapshot => {
                let root = self.dirs.root.clone();
                let m = tokio::task::spawn_blocking(move || nova_memory::sample(&root))
                    .await
                    .map_err(|e| ApiError::new("INTERNAL", e.to_string()))?;
                let (cu, cl) = m.enforced_commit();
                let pressure = nova_restore::preflight::pressure(cu, cl, m.ram_available_bytes, m.ram_total_bytes);
                Ok(json!({
                    "system": m,
                    "quick_resume": {
                        "engine_available": true,
                        "platform": self.platform.name(),
                        "max_native_suspended": self.max_native_suspended(),
                        "deep": self.deep_suspend(),
                        "pressure": pressure,
                    }
                }))
            }
            Request::SessionsList => {
                let me = Arc::clone(self);
                to_json(
                    tokio::task::spawn_blocking(move || me.session_views())
                        .await
                        .map_err(|e| ApiError::new("INTERNAL", e.to_string()))??,
                )
            }
            Request::QuickResumeState => self.quick_resume_state().await,
            Request::SessionSuspend { id } => self.suspend_session(SessionId(id)).await,
            Request::SessionResume { id } => self.resume_session(SessionId(id)).await,
            Request::SessionClose { id, confirm } => self.close_session(SessionId(id), confirm).await,
            Request::SessionForceClose { id, confirm } => self.force_close_session(SessionId(id), confirm).await,
            Request::SessionFocus { id } => self.focus_session(SessionId(id)).await,
            Request::SessionFocusReport { id, ui } => self.focus_report(SessionId(id), ui).await,
            Request::QrCancel => {
                self.cancel_wait.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(json!({ "cancel_requested": true }))
            }
            Request::SessionDiscard { id, confirm } => self.discard_session(SessionId(id), confirm).await,
            Request::SessionEvents { id } => self.session_events(SessionId(id)),
            Request::SwitchTo { game_id, confirm_qr0 } => self.switch_to(GameId(game_id), confirm_qr0).await,
            Request::SwitcherShow => {
                self.prepare_overlay().await;
                self.emit(Event::SwitcherRequested);
                Ok(Value::Null)
            }
            Request::QrSetMaxSuspended { value } => self.set_max_native(value),
            Request::QrSetDeep { enabled } => self.set_deep(enabled),
            Request::QrSetResourceProfile { profile } => self.set_resource_profile(&profile),
            Request::SwitcherConfig => self.switcher_config(),
            Request::SwitcherSetHotkey { accelerator } => self.set_switcher_hotkey(&accelerator),
            Request::PadComboConfig => self.pad_combo_config(),
            Request::PadComboSet { combo } => self.set_pad_combo(combo),
            Request::QrResetGameCompat { game_id } => self.reset_game_compat(GameId(game_id)),
            Request::QrGameCompat { game_id } => self.game_compat(GameId(game_id)),
            Request::QrSetNever { game_id, never } => self.set_never_suspend(GameId(game_id), never),
            Request::QrSetWindowMode { game_id, mode } => self.set_window_mode(GameId(game_id), &mode),
            Request::PowerState => self.power_state(),
            Request::VolumeGet => self.volume_get().await,
            Request::VolumeSet { level, delta, muted } => self.volume_set(level, delta, muted).await,
            Request::StartupConfig => self.startup_get().await,
            Request::StartupSet { mode } => self.startup_set(&mode).await,
            Request::SystemHibernate { confirm } => self.hibernate_system(confirm).await,
            Request::QrxGame { game_id } => self.qrx_game(GameId(game_id)).await,
            Request::S4Confirm { cycle_id, image, audio, input, note } => self.s4_confirm(cycle_id, image, audio, input, note),
            Request::SessionAcceptEnvironment { id } => self.accept_environment(&SessionId(id)),
            Request::StateSave { session_id, name } => self.state_save(SessionId(session_id), &name).await,
            Request::StateRestore { id, accept_environment } => self.state_restore(&id, accept_environment).await,
            Request::StateRename { id, name } => self.state_rename(&id, &name),
            Request::StateDelete { id, confirm } => self.state_delete(&id, confirm).await,
            Request::QreSetAutosave { minutes } => self.set_autosave(minutes),
            Request::GpuLabState => self.gpu_lab_state().await,
            Request::GpuLabSetPolicy { mode, real_games } => self.gpu_lab_set_policy(&mode, real_games),
            Request::GpuLabRun { mode, session_id, full_vram, confirm } => self.gpu_lab_run(&mode, session_id, full_vram, confirm).await,
            Request::GpuLabCancel => self.gpu_lab_cancel(),
            Request::ArtworkPath { id, kind } => {
                let p = self.with_db(|db| db.library().artwork_path(&GameId(id), kind))?;
                Ok(json!(p.filter(|p| Path::new(p).is_file())))
            }
        }
    }

    fn remove(&self, id: GameId) -> ApiResult {
        let g = self.with_db(|db| db.library().get(&id))?;
        if g.source == SourceKind::Custom {
            self.with_db(|db| {
                db.transaction(|db| {
                    db.sessions().orphan_game(&id)?;
                    db.library().delete(&id)
                })
            })?;
            self.dirs.remove_artwork(id.as_str()).map_err(storage_err)?;
            self.emit(Event::LibraryChanged);
            Ok(json!({ "removed": true, "hidden": false }))
        } else {
            let p = GamePatch { hidden: Some(true), ..Default::default() };
            self.with_db(|db| db.library().apply_patch(&id, &p, now()))?;
            self.emit(Event::LibraryChanged);
            Ok(json!({ "removed": false, "hidden": true }))
        }
    }

    fn import_cover(&self, id: &GameId, path: &str) -> Result<(), ApiError> {
        self.with_db(|db| db.library().get(id))?;
        let dst = self.dirs.import_artwork(id.as_str(), "cover", Path::new(path)).map_err(storage_err)?;
        self.with_db(|db| db.library().set_user_artwork(id, ArtworkKind::Cover, &dst.display().to_string()))
    }

    fn add_custom(&self, input: CustomGameInput) -> ApiResult {
        let v = custom::validate(&input).map_err(custom_err)?;
        if let Some(c) = input.cover_path.as_deref().filter(|c| !c.trim().is_empty()) {
            nova_storage::sniff_image(Path::new(c)).map_err(storage_err)?;
        }
        let ts = now();
        let id = self.with_db(|db| {
            db.library().insert_custom(&v.name, &v.launch, v.install_path.as_deref(), v.needs_launcher, input.source_override, ts)
        })?;
        if let Some(c) = input.cover_path.as_deref().filter(|c| !c.trim().is_empty()) {
            if let Err(e) = self.import_cover(&id, c) {
                // El juego ya existe; se informa el problema de portada sin perder el juego.
                tracing::warn!(game = %id, error = %e.message, "no se pudo importar la portada");
            }
        }
        let report = nova_restore::compat::preliminary_report(v.install_path.as_deref().map(Path::new), ts);
        self.with_db(|db| db.library().set_compat(&id, &report))?;
        self.emit(Event::LibraryChanged);
        to_json(self.view(&id)?)
    }

    fn update_custom(&self, id: GameId, input: CustomGameInput) -> ApiResult {
        let g = self.with_db(|db| db.library().get(&id))?;
        if g.source != SourceKind::Custom {
            return Err(ApiError::new("INVALID_INPUT", "Solo los juegos personalizados permiten cambiar el método de lanzamiento."));
        }
        let v = custom::validate(&input).map_err(custom_err)?;
        let ts = now();
        self.with_db(|db| {
            db.transaction(|db| {
                let lib = db.library();
                lib.update_custom_launch(&id, &v.name, &v.launch, v.install_path.as_deref(), v.needs_launcher, ts)?;
                lib.apply_patch(
                    &id,
                    &GamePatch { custom_name: Some(None), source_override: Some(input.source_override), ..Default::default() },
                    ts,
                )
            })
        })?;
        if let Some(c) = input.cover_path.as_deref().filter(|c| !c.trim().is_empty()) {
            self.import_cover(&id, c)?;
        }
        let report = nova_restore::compat::preliminary_report(v.install_path.as_deref().map(Path::new), ts);
        self.with_db(|db| db.library().set_compat(&id, &report))?;
        self.emit(Event::LibraryChanged);
        to_json(self.view(&id)?)
    }

    async fn providers_status(&self) -> ApiResult {
        let cached = self.statuses.lock().map(|s| s.clone()).unwrap_or_default();
        if !cached.is_empty() {
            return to_json(cached);
        }
        // Sin escaneo previo: solo presencia (rápido).
        let mut out = Vec::new();
        for p in &self.providers {
            let p = Arc::clone(p);
            let source = p.source();
            let presence = tokio::task::spawn_blocking(move || p.presence()).await.unwrap_or(ProviderPresence::NotDetected);
            out.push(ProviderStatus {
                source,
                label: source.label(),
                presence,
                games_found: 0,
                last_scan_at: None,
                warnings: vec![],
                error: None,
            });
        }
        to_json(out)
    }
}

fn to_patch(p: GamePatchDto) -> GamePatch {
    GamePatch {
        custom_name: if p.reset_name { Some(None) } else { p.name.map(Some) },
        source_override: if p.reset_source { Some(None) } else { p.source_override.map(Some) },
        favorite: p.favorite,
        hidden: p.hidden,
    }
}

pub mod gpu_lab;
mod library;
mod qr_compat;
pub mod qrx;
mod quick_resume;
mod ram_check;
pub mod recovery;
pub mod secrets;
mod switcher;
pub mod system;
pub mod window_mode;
pub use quick_resume::{hide_windows, plan_hide, recover_window, unhide_windows, SessionView, UnhideReport, WindowOutcome, BACKGROUND_MSG};
pub use switcher::{HotkeyService, HotkeyStatus, PadComboService, PadStatus, SETTING_HOTKEY, SETTING_PAD_COMBO};

#[cfg(test)]
mod gpu_lab_tests;
#[cfg(test)]
mod library_tests;
#[cfg(all(test, unix))]
mod qr_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window_tests;
