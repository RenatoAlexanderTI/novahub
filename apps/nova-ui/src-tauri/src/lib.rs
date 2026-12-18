//! Interfaz de NOVA HUB (Tauri 2).
//!
//! Esta capa es un adaptador fino (ADR-0003): reenvía peticiones a NOVA Agent por IPC, publica
//! sus eventos en la WebView y sirve el arte local con el protocolo `nova-art`. No contiene
//! lógica de biblioteca ni de procesos.

use std::sync::Arc;
use std::time::Duration;

mod foreground;
mod pad;

use nova_core::library::ArtworkKind;
use nova_ipc::{AgentSupervisor, IpcClient, IpcError, Request};
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tokio::sync::Mutex;

/// Conexión con NOVA Agent. El arranque del proceso vive en `nova_ipc::agent_process`
/// (compartido con nova-devbridge).
#[derive(Default)]
struct AgentLink {
    client: Mutex<Option<Arc<IpcClient>>>,
    supervisor: AgentSupervisor,
    /// Último error de conexión, tal cual, para mostrarlo en la UI.
    last_error: std::sync::Mutex<Option<String>>,
    /// PID del agente conectado (para cederle el derecho de primer plano).
    agent_pid: std::sync::Mutex<Option<u32>>,
}

impl AgentLink {
    /// Conecta con el agente; si no está corriendo, lo inicia como proceso independiente.
    async fn client(&self) -> Result<Arc<IpcClient>, IpcError> {
        let mut guard = self.client.lock().await;
        if let Some(c) = guard.as_ref() {
            return Ok(Arc::clone(c));
        }
        match self.supervisor.connect_or_spawn().await {
            Ok(c) => {
                let c = Arc::new(c);
                *guard = Some(Arc::clone(&c));
                self.set_error(None);
                Ok(c)
            }
            Err(e) => {
                self.set_error(Some(e.to_string()));
                Err(e)
            }
        }
    }

    fn set_error(&self, e: Option<String>) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = e;
        }
    }

    fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    async fn reset(&self) {
        *self.client.lock().await = None;
        if let Ok(mut p) = self.agent_pid.lock() {
            *p = None;
        }
    }

    async fn agent_pid(&self) -> Option<u32> {
        if let Some(p) = self.agent_pid.lock().ok().and_then(|g| *g) {
            return Some(p);
        }
        let info = self.call(Request::AgentInfo).await.ok()?;
        let pid = info.get("pid").and_then(Value::as_u64).map(|p| p as u32)?;
        if let Ok(mut g) = self.agent_pid.lock() {
            *g = Some(pid);
        }
        Some(pid)
    }

    async fn call(&self, req: Request) -> Result<Value, IpcError> {
        for attempt in 0..2 {
            let client = self.client().await?;
            match client.call(req.clone()).await {
                Err(IpcError::Closed | IpcError::Unavailable(_)) if attempt == 0 => self.reset().await,
                other => return other,
            }
        }
        Err(IpcError::Unavailable("se perdió la conexión con NOVA Agent".into()))
    }
}

fn error_json(e: IpcError) -> Value {
    match e {
        IpcError::Api(api) => json!(api),
        IpcError::ProtocolMismatch { agent, client } => json!({
            "code": "PROTOCOL_MISMATCH",
            "message": format!(
                "NOVA Agent en ejecución es de otra versión (protocolo {agent}; esta interfaz usa el {client}) y tiene juegos activos. Ciérralos o reanúdalos y vuelve a abrir NOVA para actualizar el agente."
            ),
        }),
        other => json!({ "code": "AGENT_UNAVAILABLE", "message": other.to_string() }),
    }
}

#[tauri::command]
async fn nova_request(link: tauri::State<'_, AgentLink>, request: Value) -> Result<Value, Value> {
    let req: Request = serde_json::from_value(request)
        .map_err(|e| json!({ "code": "BAD_REQUEST", "message": e.to_string() }))?;
    // Peticiones que terminan con un juego en primer plano: esta interfaz acaba de recibir la
    // pulsación del usuario, así que es quien tiene el derecho de primer plano. Se lo cede al
    // agente y, si el agente aun así no lo consigue, activa ella la ventana (foreground.rs).
    let wants_foreground = matches!(
        req,
        Request::SessionResume { .. } | Request::SwitchTo { .. } | Request::GameLaunch { .. } | Request::SessionFocus { .. }
    );
    if wants_foreground {
        if let Some(pid) = link.agent_pid().await {
            foreground::allow_for(pid);
        }
    }
    let mut v = link.call(req).await.map_err(error_json)?;
    if wants_foreground {
        coordinate_focus(&link, &mut v).await;
    }
    Ok(v)
}

/// `activation` en la respuesta (directa o dentro de `target` para `switch_to`).
fn find_activation(v: &Value) -> Option<Value> {
    [v.get("activation"), v.get("target").and_then(|t| t.get("activation"))]
        .into_iter()
        .flatten()
        .find(|a| a.is_object())
        .cloned()
}

/// Activa desde la interfaz la ventana que el agente no pudo poner al frente e informa al agente,
/// que confirma el resultado leyendo el primer plano real. El resultado viaja en `focus`.
async fn coordinate_focus(link: &AgentLink, v: &mut Value) {
    let Some(a) = find_activation(v) else { return };
    let (Some(id), Some(hwnd), Some(pid)) = (
        a.get("session_id").and_then(Value::as_str).map(str::to_string),
        a.get("hwnd").and_then(Value::as_i64),
        a.get("pid").and_then(Value::as_u64).map(|p| p as u32),
    ) else {
        return;
    };
    let start = a.get("start").and_then(Value::as_u64);
    let ui = tauri::async_runtime::spawn_blocking(move || foreground::activate(hwnd, pid, start)).await.unwrap_or(Value::Null);
    let focus = match link.call(Request::SessionFocusReport { id, ui: ui.clone() }).await {
        Ok(view) => json!({ "stage": view.get("resume_stage").cloned().unwrap_or(Value::Null), "detail": view.get("detail").cloned().unwrap_or(Value::Null), "ui": ui }),
        Err(e) => json!({ "stage": Value::Null, "error": e.to_string(), "ui": ui }),
    };
    if let Some(o) = v.as_object_mut() {
        o.insert("focus".into(), focus);
    }
}

/// Estado actual de la conexión (la UI lo consulta al arrancar para no perder el primer error).
#[tauri::command]
async fn nova_agent_status(link: tauri::State<'_, AgentLink>) -> Result<Value, Value> {
    let connected = link.client.lock().await.is_some();
    Ok(json!({ "connected": connected, "error": link.last_error() }))
}

/// Reenvía los eventos del agente a la WebView. Si el agente no está o se cae, informa la causa
/// y reintenta con espera creciente (1 s → 15 s) para no lanzar procesos en bucle.
async fn pump_events(app: tauri::AppHandle) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let link = app.state::<AgentLink>();
        match link.client().await {
            Ok(_) => match IpcClient::subscribe(true).await {
                Ok(mut rx) => {
                    backoff = Duration::from_secs(1);
                    let _ = app.emit("nova://agent", json!({ "connected": true, "error": null }));
                    while let Some(ev) = rx.recv().await {
                        if matches!(ev, nova_ipc::Event::SwitcherRequested) {
                            show_switcher(&app);
                        }
                        if matches!(ev, nova_ipc::Event::HubRequested) {
                            // Combinación del mando: NOVA HUB en Inicio. El agente pone la ventana
                            // en primer plano (la entrada del mando no da ese derecho a la interfaz).
                            show_main(&app);
                            let _ = app.emit_to("main", "nova://navigate", "home");
                        }
                        let _ = app.emit("nova://event", ev);
                    }
                    link.reset().await;
                    let msg = "NOVA Agent cerró la conexión. Reconectando…";
                    link.set_error(Some(msg.into()));
                    let _ = app.emit("nova://agent", json!({ "connected": false, "error": msg }));
                }
                Err(e) => {
                    let _ = app.emit("nova://agent", json!({ "connected": false, "error": e.to_string() }));
                }
            },
            Err(e) => {
                let _ = app.emit("nova://agent", json!({ "connected": false, "error": e.to_string() }));
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(15));
    }
}

// ---------------------------------------------------------------- ventanas

const SWITCHER: &str = "switcher";

/// Estado del Switcher compartido entre el atajo, la ventana y React.
///
/// Causa raíz del «primer Ctrl+G no aparece» (Fase 4):
/// 1. La ventana se mostraba y se emitía `switcher://open` antes de que React registrara su
///    escucha: el evento se perdía y quedaba una ventana transparente vacía encima.
/// 2. Al recibir el foco, WebView2 lo pasa a su ventana hija y Windows informa «la ventana perdió
///    el foco»; el Switcher se ocultaba al instante.
///
/// Solución (sin retardos): la ventana solo se muestra cuando React confirma que está listo
/// (`switcher_ready`), React consulta el estado al montarse (no depende de no perderse un evento),
/// y la pérdida de foco solo cuenta si otra aplicación ocupa de verdad el primer plano.
/// Argumentos de WebView2, idénticos a `additionalBrowserArgs` de tauri.conf.json.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

#[derive(Default)]
struct SwitcherState {
    ready: std::sync::atomic::AtomicBool,
    want_open: std::sync::atomic::AtomicBool,
}

/// Crea la ventana del Switcher (oculta) al iniciar NOVA para que su página ya esté cargada cuando
/// se pulse el atajo. Es una capa transparente a pantalla completa, siempre encima y fuera de la
/// barra de tareas; el contenido lo dibuja React (`?view=switcher`).
fn create_switcher(app: &tauri::AppHandle) -> tauri::Result<()> {
    if app.get_webview_window(SWITCHER).is_some() {
        return Ok(());
    }
    let w = WebviewWindowBuilder::new(app, SWITCHER, WebviewUrl::App("index.html?view=switcher".into()))
        // Los mismos argumentos que la ventana principal (tauri.conf.json): WebView2 exige que
        // coincidan en todas las ventanas del proceso. La política de reproducción permite los
        // sonidos de NOVA con el mando, que el navegador no cuenta como gesto del usuario.
        .additional_browser_args(BROWSER_ARGS)
        .title("NOVA Switcher")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible(false)
        .focused(false)
        .build()?;
    let handle = app.clone();
    let win = w.clone();
    w.on_window_event(move |e| {
        // Al perder el foco frente a otra aplicación (clic fuera, Alt+Tab) el Switcher se oculta.
        // Si el foco pasó a la vista web de esta misma ventana, no es una pérdida real.
        if let WindowEvent::Focused(false) = e {
            if !foreground_is(&win) {
                hide_switcher(&handle);
            }
        }
    });
    Ok(())
}

/// ¿El primer plano pertenece a esta ventana (o a una ventana hija suya, como la de WebView2)?
#[cfg(windows)]
fn foreground_is(w: &tauri::WebviewWindow) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    }
    const GA_ROOT: u32 = 2;
    let Ok(own) = w.hwnd() else { return false };
    // SAFETY: consultas de solo lectura sobre identificadores de ventana.
    unsafe {
        let fg = GetForegroundWindow();
        fg != 0 && (fg == own.0 as isize || GetAncestor(fg, GA_ROOT) == own.0 as isize)
    }
}

#[cfg(not(windows))]
fn foreground_is(w: &tauri::WebviewWindow) -> bool {
    w.is_focused().unwrap_or(false)
}

fn present_switcher(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window(SWITCHER) else { return };
    // Cubre el monitor donde está el cursor (o el principal).
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let _ = w.set_position(*m.position());
        let _ = w.set_size(*m.size());
    }
    // Primero el contenido (React ya escucha), luego la ventana: nunca una capa vacía.
    let _ = app.emit_to(SWITCHER, "switcher://open", ());
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
}

fn show_switcher(app: &tauri::AppHandle) {
    if create_switcher(app).is_err() {
        return;
    }
    let st = app.state::<SwitcherState>();
    st.want_open.store(true, std::sync::atomic::Ordering::SeqCst);
    if st.ready.load(std::sync::atomic::Ordering::SeqCst) {
        present_switcher(app);
    }
    // Si la página aún carga, `switcher_ready` la mostrará en cuanto React esté listo.
}

fn hide_switcher(app: &tauri::AppHandle) {
    app.state::<SwitcherState>().want_open.store(false, std::sync::atomic::Ordering::SeqCst);
    if let Some(w) = app.get_webview_window(SWITCHER) {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
            let _ = app.emit_to(SWITCHER, "switcher://closed", ());
        }
    }
}

/// React del Switcher montado y escuchando. Devuelve si debe abrirse ya.
#[tauri::command]
fn switcher_ready(app: tauri::AppHandle) -> bool {
    let st = app.state::<SwitcherState>();
    st.ready.store(true, std::sync::atomic::Ordering::SeqCst);
    let open = st.want_open.load(std::sync::atomic::Ordering::SeqCst);
    if open {
        present_switcher(&app);
    }
    open
}

// ───────────────────────────────────────────── pantalla completa de la ventana principal

/// Preferencias de la interfaz que se necesitan antes de cargar la página (archivo propio en la
/// carpeta de configuración de la app; el resto de preferencias vive en la WebView).
fn ui_prefs_path(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("ui.json"))
}

/// ¿Abrir NOVA HUB en pantalla completa? Por defecto, sí.
fn start_fullscreen(app: &tauri::AppHandle) -> bool {
    ui_prefs_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["start_fullscreen"].as_bool())
        .unwrap_or(true)
}

/// Pantalla completa sin bordes en el monitor de la ventana (no cambia la resolución). El
/// Switcher no se toca: sigue siendo su propia ventana superpuesta.
fn set_main_fullscreen(app: &tauri::AppHandle, on: bool) -> bool {
    let Some(w) = app.get_webview_window("main") else { return false };
    let _ = w.set_fullscreen(on);
    let now = w.is_fullscreen().unwrap_or(on);
    let _ = app.emit_to("main", "nova://fullscreen", now);
    now
}

/// Cambia (o alterna, sin `on`) la pantalla completa de la ventana principal. Devuelve el estado.
#[tauri::command]
fn main_fullscreen(app: tauri::AppHandle, on: Option<bool>) -> bool {
    let cur = app.get_webview_window("main").and_then(|w| w.is_fullscreen().ok()).unwrap_or(false);
    set_main_fullscreen(&app, on.unwrap_or(!cur))
}

/// Preferencia «abrir en pantalla completa»: `None` la lee; `Some` la guarda.
#[tauri::command]
fn ui_start_fullscreen(app: tauri::AppHandle, on: Option<bool>) -> Result<bool, String> {
    if let Some(v) = on {
        let p = ui_prefs_path(&app).ok_or("carpeta de configuración no disponible")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, json!({ "start_fullscreen": v }).to_string()).map_err(|e| e.to_string())?;
    }
    Ok(start_fullscreen(&app))
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn switcher_hide(app: tauri::AppHandle) {
    hide_switcher(&app);
}

#[tauri::command]
fn switcher_show(app: tauri::AppHandle) {
    show_switcher(&app);
}

#[tauri::command]
fn main_show(app: tauri::AppHandle, route: Option<String>) {
    hide_switcher(&app);
    show_main(&app);
    if let Some(r) = route {
        let _ = app.emit_to("main", "nova://navigate", r);
    }
}

fn content_type(path: &str) -> &'static str {
    let p = path.to_ascii_lowercase();
    if p.ends_with(".png") {
        "image/png"
    } else if p.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Una sola interfaz: abrir NOVA de nuevo trae la ventana existente.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if args.iter().any(|a| a == "--switcher") {
                show_switcher(app);
            } else {
                show_main(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AgentLink::default())
        .manage(SwitcherState::default())
        // Si la página del Switcher se recarga, deja de estar lista hasta que React lo confirme.
        .on_page_load(|webview, payload| {
            if webview.label() == SWITCHER && matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                webview.app_handle().state::<SwitcherState>().ready.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        })
        .invoke_handler(tauri::generate_handler![
            nova_request,
            nova_agent_status,
            switcher_hide,
            switcher_show,
            switcher_ready,
            main_show,
            main_fullscreen,
            ui_start_fullscreen,
            pad::pad_status,
            pad::pad_rumble
        ])
        .on_window_event(|w, e| {
            // Cerrar la ventana principal la oculta: NOVA sigue en la bandeja y el agente mantiene
            // las sesiones. «Salir» en la bandeja cierra la interfaz.
            if let WindowEvent::CloseRequested { api, .. } = e {
                if w.label() == "main" {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        // nova-art://localhost/<game_id>/<kind> → imagen local del juego.
        .register_asynchronous_uri_scheme_protocol("nova-art", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().trim_start_matches('/').to_string();
            tauri::async_runtime::spawn(async move {
                let not_found = || {
                    tauri::http::Response::builder().status(404).body(Vec::new()).expect("respuesta")
                };
                let mut parts = path.splitn(2, '/');
                let (Some(id), Some(kind)) = (parts.next(), parts.next()) else {
                    return responder.respond(not_found());
                };
                let Some(kind) = ArtworkKind::from_key(&kind.to_ascii_uppercase()) else {
                    return responder.respond(not_found());
                };
                let link = app.state::<AgentLink>();
                let Ok(Value::String(file)) = link.call(Request::ArtworkPath { id: id.to_string(), kind }).await else {
                    return responder.respond(not_found());
                };
                match tokio::fs::read(&file).await {
                    Ok(bytes) => responder.respond(
                        tauri::http::Response::builder()
                            .header("Content-Type", content_type(&file))
                            .header("Cache-Control", "max-age=3600")
                            .body(bytes)
                            .expect("respuesta"),
                    ),
                    Err(_) => responder.respond(not_found()),
                }
            });
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let switcher_only = std::env::args().any(|a| a == "--switcher");
            create_switcher(&handle)?;
            // NOVA HUB abre en pantalla completa (sin bordes) salvo que se desactive en Ajustes;
            // se aplica antes de mostrarla para que no parpadee en ventana.
            if start_fullscreen(&handle) {
                set_main_fullscreen(&handle, true);
            }
            if switcher_only {
                show_switcher(&handle);
            } else {
                show_main(&handle);
            }

            let open = MenuItem::with_id(app, "open", "Abrir NOVA", true, None::<&str>)?;
            let switcher = MenuItem::with_id(app, "switcher", "Mostrar Switcher", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Salir de la interfaz", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &switcher, &quit])?;
            let mut tray = TrayIconBuilder::with_id("nova")
                .tooltip("NOVA HUB")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "open" => show_main(app),
                    "switcher" => show_switcher(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            // Mando en la interfaz: XInput nativo (la API Gamepad de WebView2 no es fiable).
            pad::start(handle.clone());
            tauri::async_runtime::spawn(pump_events(handle));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error al iniciar NOVA HUB");
}
