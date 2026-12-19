//! Inventario persistente de sesiones: la copia de seguridad de lo que NOVA tiene entre manos.
//!
//! La base de datos es la fuente de verdad. El inventario cubre el caso en que falta o no conoce una
//! sesión: un juego congelado del que nadie se acuerda quedaría suspendido para siempre. Se reescribe
//! en cada cambio de estado y justo antes de que Windows hiberne.
//!
//! Formato: `{ sha256, body }`, donde `body` es el JSON del inventario. Si la huella no coincide se usa
//! el anterior; si ninguno vale, se ignora (nunca se interpreta a ciegas).

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use nova_core::sessions::Session;
use nova_core::Timestamp;
use serde::{Deserialize, Serialize};

use nova_restore::emulators::sha256_bytes;

pub const VERSION: u32 = 1;
const FILE: &str = "session-inventory.json";
const PREVIOUS: &str = "session-inventory.prev.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inventory {
    pub version: u32,
    pub written_at: Timestamp,
    /// `STATE_CHANGE`, `HIBERNATE_REQUESTED` o `SYSTEM_SUSPENDING`.
    pub reason: String,
    pub boot_time: i64,
    pub sessions: Vec<Session>,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    sha256: String,
    body: String,
}

#[derive(Debug)]
pub enum Loaded {
    /// Nunca se escribió.
    Missing,
    /// El actual (`previous: false`) o, si está dañado, el anterior.
    Found {
        inventory: Box<Inventory>,
        previous: bool,
    },
    Corrupt,
}

fn read(path: &Path) -> Option<Box<Inventory>> {
    let e: Envelope = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    if sha256_bytes(e.body.as_bytes()) != e.sha256 {
        return None;
    }
    serde_json::from_str::<Inventory>(&e.body).ok().filter(|i| i.version == VERSION).map(Box::new)
}

/// Escribe el inventario: temporal, volcado a disco y renombrado. El anterior válido se conserva.
pub fn write(dir: &Path, inv: &Inventory) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let body = serde_json::to_string(inv).map_err(io::Error::other)?;
    let raw = serde_json::to_vec(&Envelope { sha256: sha256_bytes(body.as_bytes()), body }).map_err(io::Error::other)?;
    let (cur, tmp) = (dir.join(FILE), dir.join("session-inventory.tmp"));
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&raw)?;
    f.sync_all()?;
    drop(f);
    if read(&cur).is_some() {
        fs::rename(&cur, dir.join(PREVIOUS))?;
    }
    fs::rename(&tmp, &cur)
}

pub fn load(dir: &Path) -> Loaded {
    let (cur, prev) = (dir.join(FILE), dir.join(PREVIOUS));
    if !cur.exists() && !prev.exists() {
        return Loaded::Missing;
    }
    if let Some(inventory) = read(&cur) {
        return Loaded::Found { inventory, previous: false };
    }
    match read(&prev) {
        Some(inventory) => Loaded::Found { inventory, previous: true },
        None => Loaded::Corrupt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_core::library::GameId;
    use nova_core::sessions::{SessionId, SessionTier};

    fn inv(at: i64) -> Inventory {
        let s = Session::new(SessionId(format!("s{at}")), GameId("g".into()), "Juego".into(), SessionTier::Qr1, at);
        Inventory { version: VERSION, written_at: at, reason: "STATE_CHANGE".into(), boot_time: 9, sessions: vec![s] }
    }

    #[test]
    fn a_damaged_inventory_falls_back_to_the_previous_one() {
        let t = tempfile::tempdir().unwrap();
        assert!(matches!(load(t.path()), Loaded::Missing));
        write(t.path(), &inv(1)).unwrap();
        write(t.path(), &inv(2)).unwrap();
        let Loaded::Found { inventory, previous: false } = load(t.path()) else { panic!() };
        assert_eq!((inventory.written_at, inventory.sessions[0].id.as_str()), (2, "s2"));

        // Un solo carácter cambiado dentro del cuerpo: la huella no coincide.
        let cur = t.path().join(FILE);
        let raw = fs::read_to_string(&cur).unwrap().replace("Juego", "Juegu");
        fs::write(&cur, raw).unwrap();
        let Loaded::Found { inventory, previous: true } = load(t.path()) else { panic!() };
        assert_eq!(inventory.written_at, 1);
        // Al volver a escribir, el dañado no sustituye al anterior válido.
        write(t.path(), &inv(3)).unwrap();
        fs::write(&cur, "{").unwrap();
        let Loaded::Found { inventory, previous: true } = load(t.path()) else { panic!() };
        assert_eq!(inventory.written_at, 1);
        fs::write(t.path().join(PREVIOUS), "basura").unwrap();
        assert!(matches!(load(t.path()), Loaded::Corrupt));
    }

    #[test]
    fn a_future_format_is_not_interpreted() {
        let t = tempfile::tempdir().unwrap();
        write(t.path(), &Inventory { version: VERSION + 1, ..inv(1) }).unwrap();
        assert!(matches!(load(t.path()), Loaded::Corrupt));
    }
}
