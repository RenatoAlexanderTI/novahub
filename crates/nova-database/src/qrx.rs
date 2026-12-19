//! Persistencia de QR-X: ciclos de validación de hibernación (S4) y estados guardados con nombre.

use nova_core::library::GameId;
use nova_core::qrx::CycleStatus;
use nova_core::sessions::SessionId;
use nova_core::Timestamp;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::DbResult;

/// Ciclos que se conservan por juego (los más antiguos se borran al añadir).
const KEEP_CYCLES: i64 = 50;

/// Un ciclo hibernar → volver → reanudar de un juego suspendido.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct S4Cycle {
    pub id: i64,
    pub game_id: GameId,
    pub session_id: SessionId,
    /// Cuándo volvió el equipo de la hibernación.
    pub at: Timestamp,
    pub status: CycleStatus,
    /// Mediciones y respuestas del usuario (ver `nova_engine::qrx`).
    pub data: serde_json::Value,
}

/// Estado de un emulador guardado aparte de la sesión.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavedStateRow {
    pub id: String,
    pub game_id: Option<GameId>,
    pub game_name: String,
    pub name: String,
    /// `NAMED` (lo guardó el usuario) o `AUTO` (guardado automático o copia de seguridad).
    pub kind: String,
    pub adapter: String,
    /// Ruta del archivo relativa a la carpeta de estados de la sesión (RetroArch puede usar subcarpetas).
    pub rel_path: String,
    pub bytes: u64,
    pub sha256: String,
    pub slot: u32,
    pub created_at: Timestamp,
}

pub struct QrxRepo<'c> {
    conn: &'c Connection,
}

impl<'c> QrxRepo<'c> {
    pub(crate) fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    // ---------------------------------------------------------------- ciclos S4

    pub fn add_cycle(
        &self,
        game: &GameId,
        session: &SessionId,
        at: Timestamp,
        status: CycleStatus,
        data: &serde_json::Value,
    ) -> DbResult<i64> {
        self.conn.execute(
            "INSERT INTO s4_cycles (game_id, session_id, at, status, data_json) VALUES (?1,?2,?3,?4,?5)",
            params![game.as_str(), session.as_str(), at, status.key(), serde_json::to_string(data)?],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute(
            "DELETE FROM s4_cycles WHERE game_id=?1 AND id NOT IN (SELECT id FROM s4_cycles WHERE game_id=?1 ORDER BY id DESC LIMIT ?2)",
            params![game.as_str(), KEEP_CYCLES],
        )?;
        Ok(id)
    }

    pub fn update_cycle(&self, id: i64, status: CycleStatus, data: &serde_json::Value) -> DbResult<()> {
        self.conn
            .execute("UPDATE s4_cycles SET status=?2, data_json=?3 WHERE id=?1", params![id, status.key(), serde_json::to_string(data)?])?;
        Ok(())
    }

    pub fn cycle(&self, id: i64) -> DbResult<Option<S4Cycle>> {
        Ok(self.conn.query_row(&format!("{CYCLE_SELECT} WHERE id=?1"), params![id], cycle_row).optional()?)
    }

    /// Ciclos de un juego, del más reciente al más antiguo.
    pub fn cycles(&self, game: &GameId) -> DbResult<Vec<S4Cycle>> {
        let mut st = self.conn.prepare(&format!("{CYCLE_SELECT} WHERE game_id=?1 ORDER BY id DESC"))?;
        let rows = st.query_map(params![game.as_str()], cycle_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---------------------------------------------------------------- estados guardados

    pub fn insert_state(&self, s: &SavedStateRow) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO saved_states (id, game_id, game_name, name, kind, adapter, rel_path, bytes, sha256, slot, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                s.id,
                s.game_id.as_ref().map(|g| g.as_str().to_string()),
                s.game_name,
                s.name,
                s.kind,
                s.adapter,
                s.rel_path,
                s.bytes as i64,
                s.sha256,
                s.slot,
                s.created_at
            ],
        )?;
        Ok(())
    }

    pub fn state(&self, id: &str) -> DbResult<Option<SavedStateRow>> {
        Ok(self.conn.query_row(&format!("{STATE_SELECT} WHERE id=?1"), params![id], state_row).optional()?)
    }

    /// Estados de un juego, del más reciente al más antiguo.
    pub fn states(&self, game: &GameId) -> DbResult<Vec<SavedStateRow>> {
        let mut st = self.conn.prepare(&format!("{STATE_SELECT} WHERE game_id=?1 ORDER BY created_at DESC, rowid DESC"))?;
        let rows = st.query_map(params![game.as_str()], state_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn rename_state(&self, id: &str, name: &str) -> DbResult<()> {
        self.conn.execute("UPDATE saved_states SET name=?2 WHERE id=?1", params![id, name])?;
        Ok(())
    }

    pub fn delete_state(&self, id: &str) -> DbResult<()> {
        self.conn.execute("DELETE FROM saved_states WHERE id=?1", params![id])?;
        Ok(())
    }
}

const CYCLE_SELECT: &str = "SELECT id, game_id, session_id, at, status, data_json FROM s4_cycles";
const STATE_SELECT: &str =
    "SELECT id, game_id, game_name, name, kind, adapter, rel_path, bytes, sha256, slot, created_at FROM saved_states";

fn cycle_row(r: &Row<'_>) -> rusqlite::Result<S4Cycle> {
    let status: String = r.get(4)?;
    let data: String = r.get(5)?;
    Ok(S4Cycle {
        id: r.get(0)?,
        game_id: GameId(r.get(1)?),
        session_id: SessionId(r.get(2)?),
        at: r.get(3)?,
        // Un valor desconocido nunca cuenta como ciclo superado.
        status: CycleStatus::from_key(&status).unwrap_or(CycleStatus::Failed),
        data: serde_json::from_str(&data).unwrap_or(serde_json::Value::Null),
    })
}

fn state_row(r: &Row<'_>) -> rusqlite::Result<SavedStateRow> {
    Ok(SavedStateRow {
        id: r.get(0)?,
        game_id: r.get::<_, Option<String>>(1)?.map(GameId),
        game_name: r.get(2)?,
        name: r.get(3)?,
        kind: r.get(4)?,
        adapter: r.get(5)?,
        rel_path: r.get(6)?,
        bytes: r.get::<_, i64>(7)? as u64,
        sha256: r.get(8)?,
        slot: r.get(9)?,
        created_at: r.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use serde_json::json;

    #[test]
    fn cycles_are_ordered_updated_and_pruned() {
        let db = Database::open_in_memory().unwrap();
        let (g, s) = (GameId("g".into()), SessionId("s".into()));
        let first = db.qrx().add_cycle(&g, &s, 1, CycleStatus::Pending, &json!({})).unwrap();
        db.qrx().update_cycle(first, CycleStatus::AwaitingUser, &json!({ "resume_ms": 900 })).unwrap();
        let c = db.qrx().cycle(first).unwrap().unwrap();
        assert_eq!((c.status, c.data["resume_ms"].as_u64()), (CycleStatus::AwaitingUser, Some(900)));
        for i in 0..KEEP_CYCLES + 5 {
            db.qrx().add_cycle(&g, &s, 10 + i, CycleStatus::Passed, &json!({})).unwrap();
        }
        let all = db.qrx().cycles(&g).unwrap();
        assert_eq!(all.len() as i64, KEEP_CYCLES);
        assert!(all[0].id > all[1].id, "el más reciente primero");
        assert!(db.qrx().cycles(&GameId("otro".into())).unwrap().is_empty());
    }

    #[test]
    fn saved_states_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let row = SavedStateRow {
            id: "e1".into(),
            game_id: Some(GameId("g".into())),
            game_name: "Juego".into(),
            name: "Antes del jefe".into(),
            kind: "NAMED".into(),
            adapter: "retroarch".into(),
            rel_path: "nestopia/juego.state1".into(),
            bytes: 10,
            sha256: "aa".into(),
            slot: 1,
            created_at: 5,
        };
        db.qrx().insert_state(&row).unwrap();
        assert_eq!(db.qrx().state("e1").unwrap().unwrap(), row);
        db.qrx().rename_state("e1", "Jefe final").unwrap();
        assert_eq!(db.qrx().states(&GameId("g".into())).unwrap()[0].name, "Jefe final");
        db.qrx().delete_state("e1").unwrap();
        assert!(db.qrx().state("e1").unwrap().is_none());
    }
}
