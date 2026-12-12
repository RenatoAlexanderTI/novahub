//! Combinación de botones del mando para abrir NOVA desde cualquier juego.
//!
//! Los bits son los de `XINPUT_GAMEPAD.wButtons`. Los gatillos son analógicos en XInput: se
//! representan con dos bits que XInput no usa (0x0400 y 0x0800) y cuentan como pulsados por encima
//! de un umbral. El botón Xbox (Guía) no está en la API pública de XInput y lo reserva Windows
//! (Game Bar): no se puede usar.

use serde::{Deserialize, Serialize};

pub const DPAD_UP: u16 = 0x0001;
pub const DPAD_DOWN: u16 = 0x0002;
pub const DPAD_LEFT: u16 = 0x0004;
pub const DPAD_RIGHT: u16 = 0x0008;
pub const MENU: u16 = 0x0010;
pub const VIEW: u16 = 0x0020;
pub const LS: u16 = 0x0040;
pub const RS: u16 = 0x0080;
pub const LB: u16 = 0x0100;
pub const RB: u16 = 0x0200;
/// Gatillo izquierdo (bit propio de NOVA).
pub const LT: u16 = 0x0400;
/// Gatillo derecho (bit propio de NOVA).
pub const RT: u16 = 0x0800;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;

/// Nombre de cada botón (como aparece impreso en un mando de Xbox o compatible XInput).
pub const BUTTONS: [(u16, &str); 16] = [
    (VIEW, "View"),
    (MENU, "Menu"),
    (LB, "LB"),
    (RB, "RB"),
    (LT, "LT"),
    (RT, "RT"),
    (LS, "LS"),
    (RS, "RS"),
    (A, "A"),
    (B, "B"),
    (X, "X"),
    (Y, "Y"),
    (DPAD_UP, "Arriba"),
    (DPAD_DOWN, "Abajo"),
    (DPAD_LEFT, "Izquierda"),
    (DPAD_RIGHT, "Derecha"),
];

/// Botones que hacen de «modificador»: sin al menos uno, la combinación se dispararía jugando.
const MODIFIERS: u16 = VIEW | MENU | LB | RB | LT | RT | LS | RS;

/// Qué abre la combinación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PadAction {
    /// La ventana principal de NOVA HUB (Inicio).
    Hub,
    /// El Switcher (como el atajo de teclado).
    Switcher,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadCombo {
    pub enabled: bool,
    /// Máscara de botones (bits de arriba).
    pub buttons: u16,
    /// Tiempo que hay que mantenerlos pulsados (ms). Evita disparos accidentales en un juego.
    pub hold_ms: u32,
    pub action: PadAction,
}

impl Default for PadCombo {
    /// View + Menu mantenidos medio segundo: los dos botones centrales, que casi ningún juego usa
    /// a la vez.
    fn default() -> Self {
        Self { enabled: true, buttons: VIEW | MENU, hold_ms: 500, action: PadAction::Hub }
    }
}

impl PadCombo {
    /// Comprueba que la combinación es usable. `Err` con el motivo para el usuario.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.buttons.count_ones();
        if n < 2 {
            return Err("Elige al menos dos botones: uno solo se pulsaría sin querer mientras juegas.".into());
        }
        if n > 4 {
            return Err("Usa como máximo cuatro botones.".into());
        }
        if self.buttons & MODIFIERS == 0 {
            return Err("Incluye al menos View, Menu, un gatillo, un botón superior (LB/RB) o un stick pulsado: con solo A/B/X/Y o la cruceta se activaría jugando.".into());
        }
        if !(150..=3000).contains(&self.hold_ms) {
            return Err("El tiempo de pulsación debe estar entre 0,15 y 3 segundos.".into());
        }
        Ok(())
    }

    /// Nombres de los botones, en el orden de [`BUTTONS`] («View + Menu»).
    pub fn label(&self) -> String {
        BUTTONS.iter().filter(|(b, _)| self.buttons & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(" + ")
    }
}

/// Detector de la combinación sobre lecturas sucesivas del mando (puro, para probarlo sin mando).
/// Se dispara una vez cuando los botones de la combinación llevan `hold_ms` pulsados, y no vuelve
/// a dispararse hasta que se sueltan.
#[derive(Debug, Default)]
pub struct ComboDetector {
    since_ms: Option<u64>,
    fired: bool,
}

impl ComboDetector {
    /// `pressed`: botones pulsados ahora (con LT/RT ya convertidos a bits). `now_ms`: reloj
    /// monótono. Devuelve `true` en el instante en que hay que abrir NOVA.
    pub fn feed(&mut self, combo: &PadCombo, pressed: u16, now_ms: u64) -> bool {
        if !combo.enabled || combo.buttons == 0 || pressed & combo.buttons != combo.buttons {
            self.since_ms = None;
            self.fired = false;
            return false;
        }
        let since = *self.since_ms.get_or_insert(now_ms);
        if !self.fired && now_ms.saturating_sub(since) >= combo.hold_ms as u64 {
            self.fired = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid_and_readable() {
        let c = PadCombo::default();
        assert!(c.validate().is_ok());
        assert_eq!(c.label(), "View + Menu");
    }

    #[test]
    fn rejects_combos_that_would_fire_while_playing() {
        let mut c = PadCombo { buttons: A, ..Default::default() };
        assert!(c.validate().is_err(), "un solo botón");
        c.buttons = A | B;
        assert!(c.validate().is_err(), "sin modificador");
        c.buttons = LB | RB | A | B | X;
        assert!(c.validate().is_err(), "demasiados");
        c.buttons = LB | RB;
        c.hold_ms = 50;
        assert!(c.validate().is_err(), "demasiado rápido");
        c.hold_ms = 400;
        assert!(c.validate().is_ok());
    }

    #[test]
    fn fires_once_after_holding_and_rearms_on_release() {
        let c = PadCombo::default();
        let mut d = ComboDetector::default();
        assert!(!d.feed(&c, VIEW | MENU, 0));
        assert!(!d.feed(&c, VIEW | MENU, 300));
        assert!(d.feed(&c, VIEW | MENU | A, 520), "otros botones pulsados no impiden la combinación");
        assert!(!d.feed(&c, VIEW | MENU, 900), "una sola vez mientras se mantiene");
        assert!(!d.feed(&c, VIEW, 950), "soltado");
        assert!(!d.feed(&c, VIEW | MENU, 1000));
        assert!(d.feed(&c, VIEW | MENU, 1600), "vuelve a dispararse tras soltar");
    }

    #[test]
    fn a_tap_does_not_fire_and_disabled_never_fires() {
        let c = PadCombo::default();
        let mut d = ComboDetector::default();
        assert!(!d.feed(&c, VIEW | MENU, 0));
        assert!(!d.feed(&c, 0, 200));
        assert!(!d.feed(&c, VIEW | MENU, 300));
        assert!(!d.feed(&c, VIEW | MENU, 700), "el tiempo se cuenta desde la nueva pulsación");
        let off = PadCombo { enabled: false, ..c };
        let mut d = ComboDetector::default();
        assert!(!d.feed(&off, VIEW | MENU, 0) && !d.feed(&off, VIEW | MENU, 5000));
    }
}
