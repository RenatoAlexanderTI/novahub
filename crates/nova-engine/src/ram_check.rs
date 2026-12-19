//! Cuánta RAM quedó libre **de verdad** tras suspender un juego.
//!
//! Recortar el working set saca las páginas del juego, pero Windows no las devuelve enseguida: las
//! deja en la lista de modificadas y en unos segundos las comprime **dentro de la propia RAM**. Lo
//! que pierde el proceso no es lo que gana el equipo, así que se mide después:
//!
//! `libre = recortado − lo que crecieron la lista de modificadas y la memoria comprimida`
//!
//! No se usa la RAM disponible del sistema: al cambiar de juego, el que se abre la consume a la vez.
//! Si mientras tanto vuelve otro juego suspendido, sus páginas se descomprimen y ocultarían parte
//! del crecimiento; se descuenta en proporción a la RAM que ya recuperó.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use nova_core::sessions::{Session, SessionId, SessionState, SessionTier};
use nova_core::Timestamp;
use nova_ipc::Event;
use nova_memory::RetainedRam;

use crate::quick_resume::{blocking, mib};
use crate::{now, Engine};

/// Windows tarda unos 3 s en comprimir lo recortado (medido con 3 GB).
const FIRST_S: u32 = 3;
const LAST_S: u32 = 12;
/// Por debajo de esto, lo que queda por comprimir ya no cambia la cifra.
const SETTLED: u64 = 128 << 20;

/// Otro juego suspendido cuya memoria podría volver durante la medición.
pub(crate) struct OtherSuspended {
    pids: Vec<u32>,
    working_set: u64,
    /// Lo suyo que seguía en la RAM. `None`: no se llegó a medir.
    retained: Option<u64>,
}

impl OtherSuspended {
    fn of(s: &Session) -> Self {
        let trimmed = trimmed(s);
        Self {
            pids: s.pids(),
            working_set: s.working_set_bytes.unwrap_or(0),
            retained: trimmed.zip(s.resident_ram_freed_bytes).map(|(t, f)| t.saturating_sub(f)),
        }
    }

    /// Memoria que pudo salir de la comprimida. `working_set` es el actual (`None`: ya se cerró).
    fn gave_back(&self, working_set: Option<u64>) -> Option<u64> {
        let share = match working_set {
            Some(w) if self.working_set > 0 => (w as f64 / self.working_set as f64).min(1.0),
            Some(_) => 0.0,
            None => 1.0,
        };
        // Suspendido y quieto: conserva un resto mínimo de RAM y no descomprime nada.
        if share < 0.05 {
            return Some(0);
        }
        self.retained.map(|r| (r as f64 * share) as u64)
    }
}

/// RAM privada que salió del juego con el recorte.
fn trimmed(s: &Session) -> Option<u64> {
    s.private_ws_before.zip(s.private_ws_after).map(|(b, a)| b.saturating_sub(a))
}

/// RAM libre de verdad. `given_back`: lo que otros juegos sacaron de la memoria comprimida.
fn really_freed(trimmed: u64, before: RetainedRam, after: RetainedRam, given_back: u64) -> u64 {
    trimmed.saturating_sub((after.total() + given_back).saturating_sub(before.total()))
}

impl Engine {
    pub(crate) fn others_suspended(&self, not: &SessionId) -> Vec<OtherSuspended> {
        let live = self.with_db(|db| db.sessions().list_live()).unwrap_or_default();
        live.iter()
            .filter(|s| s.id != *not && s.tier == SessionTier::Qr1 && s.state == SessionState::Suspended && s.deep)
            .map(OtherSuspended::of)
            .collect()
    }

    /// Mide en segundo plano y guarda la cifra en la sesión. La suspensión no espera.
    pub(crate) fn measure_ram_freed(self: &Arc<Self>, s: &Session, before: Option<RetainedRam>, others: Vec<OtherSuspended>) {
        let turn = self.ram_turn.fetch_add(1, Ordering::SeqCst) + 1;
        let (Some(trimmed), Some(before), Some(at)) = (trimmed(s), before, s.captured_at) else { return };
        let (me, id) = (Arc::clone(self), s.id.clone());
        tokio::spawn(async move {
            let mut found = None;
            for sec in 1..=LAST_S {
                tokio::time::sleep(Duration::from_secs(1)).await;
                // Otra suspensión mezclaría sus páginas con estas: vale lo último que se midió.
                if me.ram_turn.load(Ordering::SeqCst) != turn || !me.still_suspended(&id, at) {
                    break;
                }
                if sec < FIRST_S {
                    continue;
                }
                let p = Arc::clone(&me.platform);
                let used: Vec<Vec<u32>> = others.iter().map(|o| o.pids.clone()).collect();
                let read = blocking(move || {
                    let ws = |pids: &Vec<u32>| pids.iter().map(|x| p.memory(*x).map(|m| m.working_set)).sum::<Option<u64>>();
                    (nova_memory::retained_ram(), used.iter().map(ws).collect::<Vec<_>>())
                })
                .await;
                let Ok((Some(after), ws)) = read else { break };
                // Sin saber cuánto devolvió otro juego no hay cifra fiable.
                let given: Option<u64> = others.iter().zip(ws).map(|(o, w)| o.gave_back(w)).sum();
                found = given.map(|g| (really_freed(trimmed, before, after, g), sec));
                if after.modified <= before.modified + SETTLED {
                    break;
                }
            }
            me.save_ram_freed(&id, at, trimmed, found);
        });
    }

    fn still_suspended(&self, id: &SessionId, at: Timestamp) -> bool {
        self.with_db(|db| db.sessions().find(id))
            .ok()
            .flatten()
            .is_some_and(|s| s.state == SessionState::Suspended && s.captured_at == Some(at))
    }

    fn save_ram_freed(&self, id: &SessionId, at: Timestamp, trimmed: u64, found: Option<(u64, u32)>) {
        if let Some((freed, sec)) = found {
            match self.with_db(|db| db.sessions().set_ram_freed(id, at, freed)) {
                Ok(true) => {
                    let note = format!(
                        "RAM a los {sec} s: {} libres de {} recortados; {} siguen en la RAM, comprimidos o pendientes de escribir.",
                        mib(freed),
                        mib(trimmed),
                        mib(trimmed - freed)
                    );
                    tracing::info!(session = %id, "{note}");
                    let _ = self.with_db(|db| db.sessions().event(id, None, None, Some(&note), now()));
                }
                // Se reanudó o se cerró antes de guardar: la cifra ya no describe nada.
                Ok(false) => {}
                Err(e) => tracing::warn!(session = %id, error = %e.message, "no se pudo guardar la RAM liberada"),
            }
        }
        // También sin cifra: la interfaz deja de mostrar «Midiendo».
        self.emit(Event::SessionChanged { id: id.to_string() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn ram(modified: u64, compressed: u64) -> RetainedRam {
        RetainedRam { modified: modified * MB, compressed: compressed * MB }
    }

    #[test]
    fn compressed_and_modified_pages_are_not_free() {
        // Medición real con 3 GB: recién recortado no hay nada libre; después, algo menos de la mitad.
        assert_eq!(really_freed(3105 * MB, ram(7, 215), ram(3112, 215), 0), 0);
        assert_eq!(really_freed(3105 * MB, ram(7, 215), ram(99, 1760), 0), 1468 * MB);
        // Nunca más de lo recortado, aunque la memoria comprimida baje por otra causa.
        assert_eq!(really_freed(100 * MB, ram(50, 900), ram(0, 300), 0), 100 * MB);
    }

    #[test]
    fn a_game_coming_back_does_not_inflate_the_figure() {
        let other = OtherSuspended { pids: vec![1], working_set: 1000 * MB, retained: Some(600 * MB) };
        assert_eq!(other.gave_back(Some(0)), Some(0), "sigue suspendido");
        assert_eq!(other.gave_back(Some(500 * MB)), Some(300 * MB), "volvió a medias");
        assert_eq!(other.gave_back(Some(4000 * MB)), Some(600 * MB), "nunca más de lo que tenía");
        assert_eq!(other.gave_back(None), Some(600 * MB), "se cerró");
        let unknown = OtherSuspended { retained: None, ..other };
        assert_eq!(unknown.gave_back(Some(0)), Some(0));
        assert_eq!(unknown.gave_back(Some(500 * MB)), None, "sin dato no se inventa");
        // Entran 500 comprimidos de este juego y salen 300 del otro: la comprimida solo crece 200.
        assert_eq!(really_freed(1000 * MB, ram(0, 600), ram(0, 800), 300 * MB), 500 * MB);
    }
}
