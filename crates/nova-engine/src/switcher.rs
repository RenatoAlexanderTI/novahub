//! Configuración del Switcher. El registro real del atajo lo hace el agente (`HotkeyService`).

use std::sync::Arc;

use nova_core::hotkey::{Hotkey, DEFAULT_HOTKEY};
use nova_core::padcombo::{PadCombo, BUTTONS};
use nova_ipc::ApiError;
use serde::Serialize;
use serde_json::json;

use crate::{to_json, ApiResult, Engine};

pub const SETTING_HOTKEY: &str = "switcher.hotkey";
pub const SETTING_PAD_COMBO: &str = "pad.combo";

/// Estado del lector de mandos del agente.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PadStatus {
    /// ¿Está leyendo los mandos (XInput)?
    pub active: bool,
    /// Mandos XInput conectados ahora.
    pub controllers: u32,
    pub error: Option<String>,
}

/// Lector de la combinación del mando. Lo implementa el agente (Windows: XInput).
pub trait PadComboService: Send + Sync {
    fn apply(&self, combo: &PadCombo);
    fn status(&self) -> PadStatus;
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HotkeyStatus {
    pub accelerator: String,
    pub registered: bool,
    /// Motivo si no está registrado (conflicto con otra aplicación, plataforma sin soporte…).
    pub error: Option<String>,
}

/// Registro del atajo global. Lo implementa el agente (Windows: `RegisterHotKey`).
pub trait HotkeyService: Send + Sync {
    /// Sustituye el atajo. `Err` con el motivo si Windows no lo permite (p. ej. ya está en uso);
    /// en ese caso el atajo anterior sigue activo.
    fn apply(&self, hk: &Hotkey) -> Result<(), String>;
    fn status(&self) -> HotkeyStatus;
}

impl Engine {
    pub fn set_hotkey_service(&self, svc: Arc<dyn HotkeyService>) {
        if let Ok(mut g) = self.hotkey.lock() {
            *g = Some(svc);
        }
    }

    /// Atajo guardado (o el de fábrica si el guardado ya no es válido).
    pub fn configured_hotkey(&self) -> Hotkey {
        self.with_db(|db| db.settings().get(SETTING_HOTKEY))
            .ok()
            .flatten()
            .and_then(|s| Hotkey::parse(&s).ok())
            .unwrap_or_else(|| Hotkey::parse(DEFAULT_HOTKEY).expect("atajo por defecto válido"))
    }

    fn hotkey_service(&self) -> Option<Arc<dyn HotkeyService>> {
        self.hotkey.lock().ok().and_then(|g| g.clone())
    }

    pub(crate) fn switcher_config(&self) -> ApiResult {
        let status = match self.hotkey_service() {
            Some(s) => s.status(),
            None => HotkeyStatus {
                accelerator: self.configured_hotkey().to_string(),
                registered: false,
                error: Some("El atajo global solo está disponible en Windows con NOVA Agent.".into()),
            },
        };
        Ok(json!({ "hotkey": status, "default": DEFAULT_HOTKEY }))
    }

    pub(crate) fn set_switcher_hotkey(&self, accelerator: &str) -> ApiResult {
        let hk = Hotkey::parse(accelerator).map_err(|e| ApiError::new("INVALID_INPUT", e))?;
        let svc = self
            .hotkey_service()
            .ok_or_else(|| ApiError::new("UNSUPPORTED", "El atajo global solo está disponible en Windows con NOVA Agent."))?;
        svc.apply(&hk).map_err(|e| ApiError::new("HOTKEY_CONFLICT", e))?;
        self.with_db(|db| db.settings().set(SETTING_HOTKEY, &hk.to_string()))?;
        tracing::info!(hotkey = %hk, "atajo del Switcher cambiado");
        to_json(svc.status())
    }

    pub fn set_pad_service(&self, svc: Arc<dyn PadComboService>) {
        if let Ok(mut g) = self.pad.lock() {
            *g = Some(svc);
        }
    }

    /// Combinación guardada (o la de fábrica si no hay ninguna válida).
    pub fn configured_pad_combo(&self) -> PadCombo {
        self.with_db(|db| db.settings().get(SETTING_PAD_COMBO))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<PadCombo>(&s).ok())
            .filter(|c| c.validate().is_ok())
            .unwrap_or_default()
    }

    fn pad_service(&self) -> Option<Arc<dyn PadComboService>> {
        self.pad.lock().ok().and_then(|g| g.clone())
    }

    pub(crate) fn pad_combo_config(&self) -> ApiResult {
        let combo = self.configured_pad_combo();
        let status = match self.pad_service() {
            Some(s) => s.status(),
            None => PadStatus {
                active: false,
                controllers: 0,
                error: Some("La combinación del mando solo está disponible en Windows con NOVA Agent.".into()),
            },
        };
        let buttons: Vec<_> = BUTTONS.iter().map(|(bit, name)| json!({ "bit": bit, "name": name })).collect();
        Ok(json!({ "combo": combo, "label": combo.label(), "default": PadCombo::default(), "status": status, "buttons": buttons }))
    }

    pub(crate) fn set_pad_combo(&self, combo: PadCombo) -> ApiResult {
        if combo.enabled {
            combo.validate().map_err(|e| ApiError::new("INVALID_INPUT", e))?;
        }
        let raw = serde_json::to_string(&combo).map_err(|e| ApiError::new("INTERNAL", e.to_string()))?;
        self.with_db(|db| db.settings().set(SETTING_PAD_COMBO, &raw))?;
        if let Some(s) = self.pad_service() {
            s.apply(&combo);
        }
        tracing::info!(combo = %combo.label(), enabled = combo.enabled, hold_ms = combo.hold_ms, action = ?combo.action, "combinación del mando cambiada");
        self.pad_combo_config()
    }
}
