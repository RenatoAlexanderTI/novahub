//! Icono de la bandeja: accesos rápidos y estado (agente, juegos suspendidos, continuidad).
//!
//! «Salir de la interfaz» cierra solo la ventana de NOVA: el agente y los juegos suspendidos
//! siguen (las sesiones viven en NOVA Agent, no en la interfaz).

use std::time::Duration;

use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, Wry};

use crate::AgentLink;

/// Elementos de estado (deshabilitados: solo informan).
struct TrayStatus {
    agent: MenuItem<Wry>,
    suspended: MenuItem<Wry>,
    persistence: MenuItem<Wry>,
}

/// Textos de estado a partir de `power_state` (o `None` sin agente).
fn status_lines(power: Option<&Value>) -> [String; 3] {
    let Some(p) = power else {
        return ["NOVA Agent: sin conexión".into(), "Juegos suspendidos: —".into(), "Continuidad: —".into()];
    };
    let n = p["suspended_in_memory"].as_u64().unwrap_or(0) + p["checkpoints"].as_u64().unwrap_or(0);
    let agent = match p["phase"].as_str() {
        Some("SYSTEM_SUSPENDING") => "NOVA Agent: Windows se está suspendiendo",
        Some("RECONCILING") => "NOVA Agent: comprobando sesiones",
        _ => "NOVA Agent: activo",
    };
    let caps = &p["capabilities"];
    let persistence = match (caps["hibernate_enabled"].as_bool(), caps["fast_startup"].as_bool()) {
        (Some(true), Some(true)) => "Continuidad: hibernación sí · Inicio rápido activo (apagar cierra los juegos)",
        (Some(true), _) => "Continuidad: suspensión e hibernación",
        (Some(false), _) => "Continuidad: solo suspensión (hibernación desactivada)",
        _ => "Continuidad: suspensión",
    };
    [agent.into(), format!("Juegos suspendidos: {n}"), persistence.into()]
}

pub fn build(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir NOVA", true, None::<&str>)?;
    let switcher = MenuItem::with_id(app, "switcher", "Mostrar Switcher", true, None::<&str>)?;
    let qr = MenuItem::with_id(app, "quick-resume", "Juegos suspendidos…", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Ajustes", true, None::<&str>)?;
    let [a, s, p] = status_lines(None);
    let agent = MenuItem::with_id(app, "st-agent", a, false, None::<&str>)?;
    let suspended = MenuItem::with_id(app, "st-suspended", s, false, None::<&str>)?;
    let persistence = MenuItem::with_id(app, "st-persistence", p, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Salir de la interfaz (los juegos siguen)", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &switcher, &qr, &settings, &sep1, &agent, &suspended, &persistence, &sep2, &quit])?;
    app.manage(TrayStatus { agent, suspended, persistence });

    let mut tray = TrayIconBuilder::with_id("nova")
        .tooltip("NOVA HUB")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => crate::show_main(app),
            "switcher" => crate::show_switcher(app),
            id @ ("quick-resume" | "settings") => {
                crate::show_main(app);
                let _ = app.emit_to("main", "nova://navigate", id);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                crate::show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    tauri::async_runtime::spawn(refresh_loop(app.handle().clone()));
    Ok(())
}

/// Actualiza el estado cada pocos segundos (una petición barata al agente).
async fn refresh_loop(app: tauri::AppHandle) {
    loop {
        refresh(&app).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

pub async fn refresh(app: &tauri::AppHandle) {
    let link = app.state::<AgentLink>();
    // Solo si ya hay conexión: la bandeja no debe lanzar el agente por su cuenta.
    let power = if link.is_connected().await { link.call(nova_ipc::Request::PowerState).await.ok() } else { None };
    let lines = status_lines(power.as_ref());
    let st = app.state::<TrayStatus>();
    let _ = st.agent.set_text(&lines[0]);
    let _ = st.suspended.set_text(&lines[1]);
    let _ = st.persistence.set_text(&lines[2]);
    if let Some(tray) = app.tray_by_id("nova") {
        let _ = tray.set_tooltip(Some(format!("NOVA HUB — {}", lines[1])));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_lines_reflect_power_state() {
        assert_eq!(status_lines(None)[0], "NOVA Agent: sin conexión");
        let p = json!({ "phase": "NORMAL", "suspended_in_memory": 2, "checkpoints": 1,
            "capabilities": { "hibernate_enabled": true, "fast_startup": true } });
        let l = status_lines(Some(&p));
        assert_eq!(l[0], "NOVA Agent: activo");
        assert_eq!(l[1], "Juegos suspendidos: 3");
        assert!(l[2].contains("Inicio rápido"));
    }
}
