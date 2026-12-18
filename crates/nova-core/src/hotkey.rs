//! Atajo global del Switcher (D5: `Ctrl+Alt+Espacio` por defecto, configurable).
//!
//! Solo describe y valida la combinación. Registrarla en Windows (`RegisterHotKey`) es tarea del
//! agente, que es quien informa si otra aplicación ya la usa.

use serde::{Deserialize, Serialize};

pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+Space";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Tecla principal normalizada: `Space`, `A`…`Z`, `0`…`9`, `F1`…`F24`, `Insert`, `Home`,
    /// `End`, `PageUp`, `PageDown`, `Pause`.
    pub key: String,
}

const NAMED: &[&str] = &["Space", "Insert", "Home", "End", "PageUp", "PageDown", "Pause"];

/// Combinaciones reservadas por Windows, la Xbox Game Bar o de uso universal.
const RESERVED: &[&str] = &[
    "Alt+Tab",
    "Alt+F4",
    "Ctrl+Alt+Delete",
    "Ctrl+Shift+Escape",
    "Win+L",
    "Win+D",
    "Win+G",
    "Win+Tab",
    "Win+Alt+R",
    "Win+Alt+G",
    "Win+Alt+PrintScreen",
    "Shift+Tab",
    "Ctrl+Alt+Insert",
];

fn normalize_key(k: &str) -> Option<String> {
    let t = k.trim();
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "space" | "espacio" | "spacebar" => return Some("Space".into()),
        "pgup" | "pageup" => return Some("PageUp".into()),
        "pgdn" | "pagedown" => return Some("PageDown".into()),
        "ins" | "insert" => return Some("Insert".into()),
        _ => {}
    }
    if let Some(n) = NAMED.iter().find(|n| n.eq_ignore_ascii_case(t)) {
        return Some((*n).to_string());
    }
    if t.len() == 1 {
        let c = t.chars().next()?.to_ascii_uppercase();
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c.to_string());
        }
    }
    if let Some(num) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=24).contains(&num) {
            return Some(format!("F{num}"));
        }
    }
    None
}

impl Hotkey {
    /// Interpreta `Ctrl+Alt+Space` (acepta `Control`, `Mayús`, `Shift`, `Win`, `Espacio`…).
    pub fn parse(s: &str) -> Result<Self, String> {
        let mut hk = Hotkey { ctrl: false, alt: false, shift: false, win: false, key: String::new() };
        let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return Err("Escribe una combinación, por ejemplo Ctrl+Alt+Espacio.".into());
        }
        for (i, p) in parts.iter().enumerate() {
            let l = p.to_ascii_lowercase();
            match l.as_str() {
                "ctrl" | "control" => hk.ctrl = true,
                "alt" => hk.alt = true,
                "shift" | "mayús" | "mayus" => hk.shift = true,
                "win" | "super" | "meta" => hk.win = true,
                _ if i == parts.len() - 1 => {
                    hk.key = normalize_key(p).ok_or_else(|| format!("La tecla «{p}» no se admite para el atajo."))?;
                }
                _ => return Err(format!("«{p}» no es un modificador (usa Ctrl, Alt, Shift o Win).")),
            }
        }
        if hk.key.is_empty() {
            return Err("Falta la tecla principal (por ejemplo Espacio).".into());
        }
        let mods = [hk.ctrl, hk.alt, hk.shift, hk.win].iter().filter(|m| **m).count();
        let high_f = hk.key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n >= 13);
        if mods == 0 && !high_f {
            return Err("El atajo necesita al menos un modificador (Ctrl, Alt, Shift o Win) para no interferir con los juegos.".into());
        }
        if mods == 1 && hk.shift && !high_f {
            return Err("Shift solo no basta: los juegos usan Shift + tecla constantemente.".into());
        }
        let canon = hk.to_string();
        if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(&canon)) {
            return Err(format!("{canon} está reservado por Windows u otra función del sistema."));
        }
        Ok(hk)
    }
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        parts.push(&self.key);
        f.write_str(&parts.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes() {
        let h = Hotkey::parse("control + alt + espacio").unwrap();
        assert_eq!(h.to_string(), "Ctrl+Alt+Space");
        assert_eq!(Hotkey::parse(DEFAULT_HOTKEY).unwrap(), h);
        assert_eq!(Hotkey::parse("Win+Shift+f13").unwrap().to_string(), "Shift+Win+F13");
        assert_eq!(Hotkey::parse("F20").unwrap().key, "F20");
    }

    #[test]
    fn rejects_unsafe_combinations() {
        assert!(Hotkey::parse("Space").is_err());
        assert!(Hotkey::parse("Shift+A").is_err());
        assert!(Hotkey::parse("Alt+Tab").is_err());
        assert!(Hotkey::parse("Win+G").unwrap_err().contains("reservado"));
        assert!(Hotkey::parse("Ctrl+Alt+Ñ").is_err());
        assert!(Hotkey::parse("Ctrl+Foo+A").is_err());
    }
}
