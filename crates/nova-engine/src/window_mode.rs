//! Modo de compatibilidad de foco y overlay, por juego (directiva §5.3: «un modo de compatibilidad
//! para juegos que no toleren la activación de ventanas externas»).
//!
//! - **Estándar** (por defecto): el Switcher y NOVA HUB aparecen encima del juego. Al suspender,
//!   NOVA minimiza sus ventanas y las oculta de Alt+Tab; al volver, confirma el primer plano en 0,4 s.
//! - **Activación controlada**: para juegos que fallan cuando otra ventana se activa encima de
//!   ellos (pantalla completa exclusiva que pierde el dispositivo, pantalla negra, cuelgues):
//!   1. antes de mostrar el Switcher o NOVA HUB sobre el juego, NOVA le pide que se minimice y
//!      espera (con límite) a que lo haga: el juego hace él mismo el cambio a escritorio y solo
//!      después aparece la capa de NOVA;
//!   2. al suspender, sus ventanas solo se minimizan: no se ocultan de Alt+Tab (menos cambios en
//!      la ventana del juego);
//!   3. al volver, NOVA espera hasta 3 s a confirmar el primer plano: el cambio de modo de la
//!      pantalla completa exclusiva tarda más de 0,4 s.
//!
//! En ningún modo se inyecta código ni se usan ganchos de DirectX: solo mensajes de ventana
//! estándar de Windows (`ShowWindowAsync`, `SetForegroundWindow`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use nova_core::library::GameId;
use nova_core::sessions::SessionState;
use nova_ipc::ApiError;
use nova_restore::platform::{ProcId, ProcessPlatform, WindowRef};
use nova_restore::window;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::quick_resume::blocking;
use crate::{ApiResult, Engine};

/// Espera máxima a que el juego procese «minimizar» antes de mostrar la capa de NOVA.
pub const OVERLAY_MINIMIZE_TIMEOUT: Duration = Duration::from_millis(1500);
const FOCUS_CONFIRM_STANDARD: Duration = Duration::from_millis(400);
const FOCUS_CONFIRM_CONTROLLED: Duration = Duration::from_secs(3);

pub fn setting_key(game: &GameId) -> String {
    format!("qr.window.{game}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WindowMode {
    #[default]
    Standard,
    Controlled,
}

impl WindowMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "STANDARD" => Some(Self::Standard),
            "CONTROLLED" => Some(Self::Controlled),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::Controlled => "CONTROLLED",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Estándar",
            Self::Controlled => "Activación controlada",
        }
    }

    /// ¿Se minimiza el juego antes de mostrar el Switcher o NOVA HUB encima?
    pub fn minimizes_before_overlay(self) -> bool {
        self == Self::Controlled
    }

    /// ¿Se ocultan sus ventanas de Alt+Tab al suspender?
    pub fn hides_on_suspend(self) -> bool {
        self == Self::Standard
    }

    /// Tiempo para confirmar que el juego tiene el primer plano tras pedirlo.
    pub fn focus_confirm(self) -> Duration {
        match self {
            Self::Standard => FOCUS_CONFIRM_STANDARD,
            Self::Controlled => FOCUS_CONFIRM_CONTROLLED,
        }
    }
}

/// Resultado de minimizar el juego antes de mostrar la capa de NOVA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OverlayPrep {
    /// Ventanas del juego visibles y sin minimizar que había que minimizar.
    pub windows: usize,
    /// Las que el juego minimizó (o cerró) dentro del plazo.
    pub minimized: usize,
    pub ms: u64,
}

/// Pide a las ventanas visibles del juego (sin dueño, en Alt+Tab, de `pids`) que se minimicen y
/// espera, con límite, a que el juego lo procese. Nunca toca ventanas de otros procesos.
pub fn minimize_for_overlay(p: &dyn ProcessPlatform, pids: &[u32], timeout: Duration) -> OverlayPrep {
    let t = Instant::now();
    let targets: Vec<isize> =
        window::windows_to_hide(&p.candidate_windows(pids), pids).into_iter().filter(|w| !w.iconic).map(|w| w.hwnd).collect();
    for h in &targets {
        p.minimize_async(WindowRef(*h));
    }
    // Minimizada, oculta o destruida: ya no se verá debajo de la capa de NOVA.
    let done = |h: &isize| p.window_info(WindowRef(*h)).is_none_or(|i| i.iconic || !i.visible || !pids.contains(&i.pid));
    let until = t + timeout;
    while !targets.iter().all(done) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(25));
    }
    OverlayPrep { windows: targets.len(), minimized: targets.iter().filter(|h| done(h)).count(), ms: t.elapsed().as_millis() as u64 }
}

impl Engine {
    /// Modo del juego (Estándar si no hay preferencia guardada o no es válida).
    pub(crate) fn window_mode(&self, game: Option<&GameId>) -> WindowMode {
        game.and_then(|g| self.with_db(|db| db.settings().get(&setting_key(g))).ok().flatten())
            .and_then(|v| WindowMode::parse(&v))
            .unwrap_or_default()
    }

    /// `qr_set_window_mode`: guarda el modo de foco y overlay de un juego.
    pub(crate) fn set_window_mode(&self, game: GameId, mode: &str) -> ApiResult {
        let m = WindowMode::parse(mode)
            .ok_or_else(|| ApiError::new("INVALID_ARGUMENT", format!("Modo de ventana desconocido: {mode}. Usa STANDARD o CONTROLLED.")))?;
        let key = setting_key(&game);
        match m {
            WindowMode::Standard => self.with_db(|db| db.settings().delete(&key))?,
            WindowMode::Controlled => self.with_db(|db| db.settings().set(&key, m.key()))?,
        }
        tracing::info!(game = %game, mode = m.key(), "modo de foco y overlay");
        Ok(json!({ "game_id": game, "window_mode": m, "label": m.label() }))
    }

    /// Antes de mostrar el Switcher o NOVA HUB: si el juego en primer plano está en «Activación
    /// controlada», se minimiza primero. Devuelve lo que hizo (para el registro); nunca falla: si
    /// no puede prepararlo, la capa se muestra igual.
    pub async fn prepare_overlay(self: &Arc<Self>) -> Value {
        // Si hay una operación de procesos en curso (cambiar de juego, suspender), no se espera:
        // la capa de NOVA debe aparecer al momento.
        let Ok(_op) = self.qr_op.try_lock() else {
            return json!({ "action": "none", "reason": "operación en curso" });
        };
        let p = Arc::clone(&self.platform);
        let fg = {
            let p = Arc::clone(&p);
            match blocking(move || p.foreground_pid()).await {
                Ok(Some(pid)) => pid,
                _ => return json!({ "action": "none", "reason": "sin primer plano" }),
            }
        };
        let live = self.with_db(|db| db.sessions().list_live()).unwrap_or_default();
        let Some(s) = live.into_iter().find(|s| s.state == SessionState::Running && s.pids().contains(&fg)) else {
            return json!({ "action": "none", "reason": "el primer plano no es un juego de NOVA" });
        };
        let mode = self.window_mode(s.game_id.as_ref());
        if !mode.minimizes_before_overlay() {
            return json!({ "action": "none", "session_id": s.id, "window_mode": mode });
        }
        // Solo los procesos que siguen siendo los de la sesión (identidad comprobada).
        let ids: Vec<ProcId> = s.processes.iter().map(|x| ProcId { pid: x.pid, start: x.start }).collect();
        let prep = match blocking(move || {
            let pids: Vec<u32> = ids.iter().filter(|id| p.alive(id)).map(|id| id.pid).collect();
            minimize_for_overlay(p.as_ref(), &pids, OVERLAY_MINIMIZE_TIMEOUT)
        })
        .await
        {
            Ok(prep) => prep,
            Err(_) => return json!({ "action": "none", "reason": "error interno" }),
        };
        tracing::info!(
            session = %s.id,
            game = %s.game_name,
            windows = prep.windows,
            minimized = prep.minimized,
            ms = prep.ms,
            "activación controlada: juego minimizado antes de mostrar la capa de NOVA"
        );
        json!({ "action": "minimized", "session_id": s.id, "window_mode": mode, "prep": prep })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_parse_and_behave() {
        assert_eq!(WindowMode::parse("CONTROLLED"), Some(WindowMode::Controlled));
        assert_eq!(WindowMode::parse("STANDARD"), Some(WindowMode::Standard));
        assert_eq!(WindowMode::parse("controlled"), None);
        assert_eq!(WindowMode::default(), WindowMode::Standard);
        assert!(WindowMode::Standard.hides_on_suspend() && !WindowMode::Standard.minimizes_before_overlay());
        assert!(!WindowMode::Controlled.hides_on_suspend() && WindowMode::Controlled.minimizes_before_overlay());
        assert!(WindowMode::Controlled.focus_confirm() > WindowMode::Standard.focus_confirm());
        assert_eq!(serde_json::to_value(WindowMode::Controlled).unwrap(), "CONTROLLED");
    }
}
