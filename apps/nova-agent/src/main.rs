//! NOVA Agent (ADR-0003).
//!
//! - Instancia única: si el socket ya existe, termina sin error.
//! - Sin privilegios de administrador.
//! - Sin clientes, sin trabajo y **sin sesiones de Quick Resume vivas** durante
//!   `NOVA_AGENT_IDLE_SECS` (30 s por defecto) termina. Con sesiones vivas nunca se cierra solo:
//!   es quien vigila los procesos y atiende el atajo del Switcher.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use interprocess::local_socket::traits::tokio::Listener as _;
use nova_database::Database;
use nova_engine::Engine;
use nova_ipc::{ClientFrame, IpcError, Request, ServerConn, ServerFrame};
use nova_providers::epic::EpicProvider;
use nova_providers::steam::SteamProvider;
use nova_storage::DataDirs;
use tokio::io::AsyncWriteExt;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

#[cfg(any(windows, nova_check_windows))]
mod hotkey;
#[cfg(any(windows, nova_check_windows))]
mod padcombo;
#[cfg(any(windows, nova_check_windows))]
mod power;
#[cfg(any(windows, nova_check_windows))]
mod system;

/// Interfaces de NOVA conectadas (suscripciones con `ui: true`).
static UI_CLIENTS: AtomicUsize = AtomicUsize::new(0);
/// PID de las interfaces suscritas (los da el canal, no el cliente). Ver `hotkey::allow_foreground`.
static UI_PIDS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

#[cfg(any(windows, nova_check_windows))]
fn ui_pids() -> Vec<u32> {
    UI_PIDS.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Ruta de la interfaz para abrirla con el Switcher cuando no hay ninguna ventana de NOVA.
fn ui_path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("NOVA_UI_PATH") {
        return Some(p.into());
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let name = if cfg!(windows) { "nova-hub.exe" } else { "nova-hub" };
    Some(dir.join(name)).filter(|p| p.is_file())
}

/// Estado de la apertura de la interfaz desde el atajo.
#[derive(Default)]
struct UiSpawn {
    last: Option<Instant>,
    /// Ejecutable que no respondió como interfaz compatible (ruta + fecha): no se reintenta hasta
    /// que se recompile.
    incompatible: Option<(std::path::PathBuf, Option<std::time::SystemTime>)>,
}

fn mtime(p: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// ¿Responde el servidor de desarrollo de Vite? (IPv4 o IPv6: Node puede escuchar solo en ::1).
fn dev_server_up() -> bool {
    ["127.0.0.1:1420", "[::1]:1420"].iter().any(|a| {
        a.parse::<std::net::SocketAddr>().is_ok_and(|addr| std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok())
    })
}

fn notice(engine: &Engine, level: &str, message: String) {
    match level {
        "error" => tracing::error!("{message}"),
        _ => tracing::warn!("{message}"),
    }
    engine.emit(nova_ipc::Event::AgentNotice { level: level.into(), message });
}

/// El usuario pulsó el atajo: la interfaz muestra el Switcher; si no está abierta, se abre y se
/// comprueba que de verdad es una interfaz compatible (se suscribe como interfaz). Una compilación
/// antigua que no lo hace se cierra y no se vuelve a abrir hasta recompilarla.
async fn on_switcher_hotkey(engine: Arc<Engine>, state: Arc<tokio::sync::Mutex<UiSpawn>>) {
    on_ui_request(engine, state, false).await
}

/// Abre el Switcher (`hub = false`) o la ventana principal de NOVA HUB (`hub = true`).
async fn on_ui_request(engine: Arc<Engine>, state: Arc<tokio::sync::Mutex<UiSpawn>>, hub: bool) {
    #[cfg(any(windows, nova_check_windows))]
    hotkey::allow_foreground(&ui_pids());
    // «Activación controlada»: si el juego en primer plano no tolera que otra ventana se active
    // encima, se minimiza antes (con límite) y después aparece la capa de NOVA.
    engine.prepare_overlay().await;
    engine.emit(if hub { nova_ipc::Event::HubRequested } else { nova_ipc::Event::SwitcherRequested });
    if UI_CLIENTS.load(Ordering::SeqCst) > 0 {
        return;
    }
    // Si ya se está abriendo una interfaz, esta pulsación espera a ese intento.
    let Ok(mut st) = state.try_lock() else { return };
    let Some(path) = ui_path() else {
        notice(
            &engine,
            "warn",
            "Pediste abrir NOVA, pero no hay ninguna ventana de NOVA abierta ni se encontró nova-hub junto al agente.".into(),
        );
        return;
    };
    if let Some((p, t)) = &st.incompatible {
        if *p == path && *t == mtime(&path) {
            notice(&engine, "error", format!(
                "La interfaz {} es de una versión anterior y no muestra el Switcher. Recompílala con «npm run tauri:dev» (o «cargo build -p nova-hub»).",
                path.display()
            ));
            return;
        }
    }
    if st.last.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
        return;
    }
    // En depuración la interfaz carga su página desde Vite (devUrl): sin Vite saldría vacía.
    if cfg!(debug_assertions) && !dev_server_up() {
        notice(&engine, "error", "La interfaz de desarrollo necesita Vite en marcha (http://localhost:1420). Ejecuta «npm run dev:browser» o «npm run tauri:dev» y vuelve a pulsar el atajo.".into());
        return;
    }
    st.last = Some(Instant::now());
    let mut cmd = std::process::Command::new(&path);
    if !hub {
        cmd.arg("--switcher");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // La compilación de depuración es una app de consola: sin esto aparece una ventana negra.
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            notice(&engine, "error", format!("No se pudo abrir la interfaz {}: {e}", path.display()));
            return;
        }
    };
    tracing::info!(pid = child.id(), hub, "interfaz abierta");
    #[cfg(any(windows, nova_check_windows))]
    hotkey::allow_foreground(&[child.id()]);
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if UI_CLIENTS.load(Ordering::SeqCst) > 0 {
            st.incompatible = None;
            return;
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
    }
    let _ = child.kill();
    st.incompatible = Some((path.clone(), mtime(&path)));
    notice(&engine, "error", format!(
        "La interfaz {} no respondió como interfaz de NOVA compatible (probablemente es una compilación anterior) y se cerró. Recompílala con «npm run tauri:dev» (o «cargo build -p nova-hub»).",
        path.display()
    ));
}

fn idle_limit() -> Option<Duration> {
    if std::env::args().any(|a| a == "--stay") {
        return None;
    }
    let secs = std::env::var("NOVA_AGENT_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    Some(Duration::from_secs(secs))
}

#[tokio::main]
async fn main() {
    let dirs = match DataDirs::resolve() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("NOVA Agent: {e}");
            std::process::exit(1);
        }
    };
    let file = tracing_appender::rolling::daily(dirs.logs_dir(), "agent.log");
    let (file, _guard) = tracing_appender::non_blocking(file);
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_env("NOVA_LOG").unwrap_or_else(|_| EnvFilter::new("info")))
        .with(fmt::layer().json().with_writer(file))
        .with(fmt::layer().with_writer(std::io::stderr))
        .init();

    let listener = match nova_ipc::bind() {
        Ok(l) => l,
        Err(IpcError::AlreadyRunning) => {
            tracing::info!("ya hay un NOVA Agent en ejecución; se cierra esta instancia");
            return;
        }
        Err(e) => {
            tracing::error!(error = %e, "no se pudo crear el socket del agente");
            std::process::exit(1);
        }
    };

    let db = match Database::open(&dirs.db_path()) {
        Ok(db) => db,
        Err(e) => {
            tracing::error!(error = %e, "no se pudo abrir la base de datos");
            std::process::exit(1);
        }
    };
    tracing::info!(version = nova_engine::VERSION, data_dir = %dirs.root.display(), "NOVA Agent iniciado");
    let engine = Engine::new(dirs, db, vec![Arc::new(SteamProvider::new()), Arc::new(EpicProvider::new())]);
    // Sesiones de una ejecución anterior: reinicios de Windows, procesos cerrados, operaciones
    // interrumpidas. Antes de aceptar clientes.
    engine.journal_agent_start();
    engine.reconcile_sessions();
    engine.start_watchdog();
    // Suspensión/hibernación de Windows → coordinador de recuperación (QR-S).
    #[cfg(any(windows, nova_check_windows))]
    power::start(Arc::clone(&engine));
    // Volumen (Core Audio) e inicio con Windows (clave Run del usuario).
    #[cfg(any(windows, nova_check_windows))]
    engine.set_system_service(system::WinSystem::new(ui_path()));

    // Atajo global del Switcher (D5).
    #[cfg(any(windows, nova_check_windows))]
    {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let svc = hotkey::WinHotkey::start(engine.configured_hotkey(), move || {
            let _ = tx.send(());
        });
        engine.set_hotkey_service(svc);
        let e = Arc::clone(&engine);
        tokio::spawn(async move {
            let state = Arc::new(tokio::sync::Mutex::new(UiSpawn::default()));
            while rx.recv().await.is_some() {
                tokio::spawn(on_switcher_hotkey(Arc::clone(&e), Arc::clone(&state)));
            }
        });
    }
    // Combinación del mando para abrir NOVA (o el Switcher) desde cualquier juego.
    #[cfg(any(windows, nova_check_windows))]
    {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<nova_core::padcombo::PadAction>();
        let svc = padcombo::WinPad::start(engine.configured_pad_combo(), move |a| {
            let _ = tx.send(a);
        });
        engine.set_pad_service(svc);
        let e = Arc::clone(&engine);
        tokio::spawn(async move {
            let state = Arc::new(tokio::sync::Mutex::new(UiSpawn::default()));
            while let Some(action) = rx.recv().await {
                let hub = action == nova_core::padcombo::PadAction::Hub;
                let (e2, st) = (Arc::clone(&e), Arc::clone(&state));
                tokio::spawn(async move {
                    on_ui_request(e2, st, hub).await;
                    let title = if hub { "NOVA HUB" } else { "NOVA Switcher" };
                    let _ = tokio::task::spawn_blocking(move || padcombo::bring_nova_to_front(title, Duration::from_secs(4))).await;
                });
            }
        });
    }
    #[cfg(not(any(windows, nova_check_windows)))]
    let _ = (on_switcher_hotkey, on_ui_request);
    let _ = notice;
    let _ = dev_server_up;

    // Sincronización inicial en segundo plano: instalados, biblioteca de las cuentas (respeta su
    // caché) y portadas; después, vigilancia de cambios en las bibliotecas locales.
    {
        let e = Arc::clone(&engine);
        tokio::spawn(async move {
            e.full_sync(false).await;
            e.start_library_watch();
        });
    }

    let clients = Arc::new(AtomicUsize::new(0));
    if let Some(limit) = idle_limit() {
        let (clients, engine) = (Arc::clone(&clients), Arc::clone(&engine));
        tokio::spawn(async move {
            let mut idle_since = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if clients.load(Ordering::SeqCst) > 0 || engine.is_scanning() || engine.has_live_sessions() {
                    idle_since = Instant::now();
                } else if idle_since.elapsed() >= limit {
                    tracing::info!("sin clientes ni trabajo pendiente: NOVA Agent se cierra");
                    std::process::exit(0);
                }
            }
        });
    }

    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(stream) => {
                    let (engine, clients) = (Arc::clone(&engine), Arc::clone(&clients));
                    clients.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Err(e) = serve(engine, ServerConn::new(stream)).await {
                            tracing::debug!(error = %e, "conexión terminada");
                        }
                        clients.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(e) => tracing::warn!(error = %e, "error aceptando conexión"),
            },
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("NOVA Agent detenido");
                break;
            }
        }
    }
}

async fn serve(engine: Arc<Engine>, mut conn: ServerConn) -> Result<(), IpcError> {
    while let Some(frame) = conn.next().await? {
        match frame {
            ClientFrame::Request { id, request: Request::AgentShutdown } => {
                let res = engine.can_shutdown();
                let ok = res.is_ok();
                let frame = match res {
                    Ok(()) => ServerFrame::Response { id, ok: Some(serde_json::json!({ "shutting_down": true })), error: None },
                    Err(e) => ServerFrame::Response { id, ok: None, error: Some(e) },
                };
                conn.send(&frame).await?;
                if ok {
                    tracing::info!("cierre solicitado por un cliente");
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    std::process::exit(0);
                }
            }
            ClientFrame::Request { id, request } => {
                let res = engine.handle(request).await;
                let frame = match res {
                    Ok(v) => ServerFrame::Response { id, ok: Some(v), error: None },
                    Err(e) => ServerFrame::Response { id, ok: None, error: Some(e) },
                };
                conn.send(&frame).await?;
            }
            ClientFrame::Subscribe { ui } => {
                let pid = conn.peer_pid();
                if ui {
                    UI_CLIENTS.fetch_add(1, Ordering::SeqCst);
                    if let Some(p) = pid {
                        UI_PIDS.lock().unwrap_or_else(|e| e.into_inner()).push(p);
                    }
                }
                let r = forward_events(engine, conn).await;
                if ui {
                    UI_CLIENTS.fetch_sub(1, Ordering::SeqCst);
                    if let Some(p) = pid {
                        let mut v = UI_PIDS.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(i) = v.iter().position(|x| *x == p) {
                            v.remove(i);
                        }
                    }
                }
                return r;
            }
        }
    }
    Ok(())
}

/// Reenvía eventos hasta que el cliente cierre la conexión.
async fn forward_events(engine: Arc<Engine>, conn: ServerConn) -> Result<(), IpcError> {
    let mut rx = engine.subscribe();
    let (mut lines, mut send) = conn.into_parts();
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(event) => {
                    let mut s = serde_json::to_string(&ServerFrame::Event { event })
                        .map_err(|e| IpcError::BadFrame(e.to_string()))?;
                    s.push('\n');
                    send.write_all(s.as_bytes()).await.map_err(|_| IpcError::Closed)?;
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return Ok(()),
            },
            line = lines.next_line() => match line {
                Ok(Some(_)) => continue,
                _ => return Ok(()),
            },
        }
    }
}
