//! Diario de energía (NOVA 2.0, QR-S): transiciones del sistema que afectan a la continuidad de
//! las sesiones. Solo se añade; se conserva un número limitado de entradas.

use nova_core::Timestamp;
use rusqlite::{params, Connection, Row};
use serde::Serialize;

use crate::DbResult;

/// Entradas que se conservan (las más antiguas se borran al añadir).
const KEEP: i64 = 500;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PowerEvent {
    pub id: i64,
    pub at: Timestamp,
    /// `SYSTEM_SUSPENDING`, `SYSTEM_RESUMED`, `CLOCK_GAP`, `AGENT_STARTED`, `RECONCILED`…
    pub kind: String,
    /// Identidad de arranque (instante de arranque de Windows, s Unix) cuando se registró.
    pub boot_time: Option<i64>,
    pub detail: Option<serde_json::Value>,
}

pub struct PowerRepo<'c> {
    conn: &'c Connection,
}

impl<'c> PowerRepo<'c> {
    pub(crate) fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    pub fn record(&self, at: Timestamp, kind: &str, boot_time: Option<i64>, detail: Option<&serde_json::Value>) -> DbResult<i64> {
        let detail = detail.map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "INSERT INTO power_events (at, kind, boot_time, detail_json) VALUES (?1, ?2, ?3, ?4)",
            params![at, kind, boot_time, detail],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("DELETE FROM power_events WHERE id <= ?1", params![id - KEEP])?;
        Ok(id)
    }

    /// Las `n` entradas más recientes (la más nueva primero).
    pub fn recent(&self, n: usize) -> DbResult<Vec<PowerEvent>> {
        let mut st = self.conn.prepare("SELECT id, at, kind, boot_time, detail_json FROM power_events ORDER BY id DESC LIMIT ?1")?;
        let rows = st.query_map(params![n as i64], row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// La entrada más reciente de alguno de los tipos indicados.
    pub fn last_of(&self, kinds: &[&str]) -> DbResult<Option<PowerEvent>> {
        Ok(self.recent(KEEP as usize)?.into_iter().find(|e| kinds.contains(&e.kind.as_str())))
    }
}

fn row(r: &Row<'_>) -> rusqlite::Result<PowerEvent> {
    let detail: Option<String> = r.get(4)?;
    Ok(PowerEvent {
        id: r.get(0)?,
        at: r.get(1)?,
        kind: r.get(2)?,
        boot_time: r.get(3)?,
        detail: detail.and_then(|d| serde_json::from_str(&d).ok()),
    })
}

#[cfg(test)]
mod tests {
    use crate::Database;

    #[test]
    fn records_and_reads_power_events_newest_first() {
        let db = Database::open_in_memory().unwrap();
        let p = db.power();
        p.record(10, "AGENT_STARTED", Some(1000), None).unwrap();
        p.record(20, "SYSTEM_SUSPENDING", Some(1000), Some(&serde_json::json!({"sessions": 1}))).unwrap();
        p.record(30, "SYSTEM_RESUMED", Some(1001), None).unwrap();
        let all = p.recent(10).unwrap();
        assert_eq!(all.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["SYSTEM_RESUMED", "SYSTEM_SUSPENDING", "AGENT_STARTED"]);
        assert_eq!(all[1].detail.as_ref().unwrap()["sessions"], 1);
        assert_eq!(p.last_of(&["SYSTEM_SUSPENDING"]).unwrap().unwrap().at, 20);
        assert!(p.last_of(&["CLOCK_GAP"]).unwrap().is_none());
    }
}
