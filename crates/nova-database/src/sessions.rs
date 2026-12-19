//! Repositorio de Quick Resume. Solo toca las tablas `session*` (ADR-0001).

use nova_core::library::GameId;
use nova_core::sessions::{
    Checkpoint, Continuity, FailureKind, Measurement, ResumeStage, Session, SessionEvent, SessionId, SessionProc, SessionState, SessionTier,
};
use nova_core::Timestamp;
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::{DbError, DbResult};

pub struct SessionRepo<'c> {
    conn: &'c Connection,
}

const COLUMNS: &str = "id, game_id, game_name, install_path, tier, state, failure_kind, detail,
    launched_at, captured_at, last_resumed_at, ended_at, boot_time, pids_json, working_set_bytes,
    resident_freed_bytes, committed_bytes, checkpoint_path, checkpoint_bytes, checkpoint_hash,
    checkpoint_slot, checkpoint_saved_at, emu_json, pinned, priority, orphaned, vram_bytes,
    gpu_shared_bytes, suspend_ms, resume_ms, deep, private_ws_before, private_ws_after,
    cpu_time_at_suspend_ms, devices_fp, main_hwnd, window_stage, window_stage_at, hidden_windows_json,
    continuity, continuity_at, qrx_fault";

impl<'c> SessionRepo<'c> {
    pub(crate) fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    pub fn new_id() -> SessionId {
        // Único sin dependencias: tiempo en ns + contador de proceso.
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        SessionId(format!("s{ns:x}{:x}{:04x}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed) & 0xffff))
    }

    /// Todas las sesiones salvo las terminadas, más recientes primero.
    pub fn list(&self) -> DbResult<Vec<Session>> {
        self.query(
            &format!(
                "SELECT {COLUMNS} FROM sessions WHERE state <> 'ENDED'
             ORDER BY COALESCE(last_resumed_at, captured_at, launched_at, 0) DESC"
            ),
            [],
        )
    }

    pub fn list_live(&self) -> DbResult<Vec<Session>> {
        self.query(&format!("SELECT {COLUMNS} FROM sessions WHERE state IN ({}) ORDER BY launched_at", SessionState::live_sql_list()), [])
    }

    pub fn get(&self, id: &SessionId) -> DbResult<Session> {
        self.query(&format!("SELECT {COLUMNS} FROM sessions WHERE id = ?1"), [id.as_str()])?
            .pop()
            .ok_or_else(|| DbError::Corrupt(format!("no existe la sesión {id}")))
    }

    pub fn find(&self, id: &SessionId) -> DbResult<Option<Session>> {
        Ok(self.query(&format!("SELECT {COLUMNS} FROM sessions WHERE id = ?1"), [id.as_str()])?.pop())
    }

    /// Sesión viva de un juego (como mucho hay una, por índice único).
    pub fn live_for_game(&self, game: &GameId) -> DbResult<Option<Session>> {
        Ok(self
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM sessions WHERE game_id = ?1 AND orphaned = 0 AND state IN ({})",
                    SessionState::live_sql_list()
                ),
                [game.as_str()],
            )?
            .pop())
    }

    fn query<P: rusqlite::Params>(&self, sql: &str, p: P) -> DbResult<Vec<Session>> {
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map(p, row_to_session)?;
        rows.map(|r| r.map_err(DbError::from).and_then(|r| r)).collect()
    }

    pub fn insert(&self, s: &Session) -> DbResult<()> {
        self.conn.execute(
            &format!("INSERT INTO sessions ({COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39,?40,?41,?42)"),
            params_of(s)?,
        )?;
        self.event(&s.id, None, Some(s.state), s.detail.as_deref(), s.launched_at.unwrap_or_default())?;
        Ok(())
    }

    /// Guarda la sesión completa y, si cambió de estado, lo registra en el historial.
    pub fn save(&self, s: &Session, prev: Option<SessionState>, note: Option<&str>, now: Timestamp) -> DbResult<()> {
        let n = self.conn.execute(
            "UPDATE sessions SET game_id=?2, game_name=?3, install_path=?4, tier=?5, state=?6, failure_kind=?7,
                detail=?8, launched_at=?9, captured_at=?10, last_resumed_at=?11, ended_at=?12, boot_time=?13,
                pids_json=?14, working_set_bytes=?15, resident_freed_bytes=?16, committed_bytes=?17,
                checkpoint_path=?18, checkpoint_bytes=?19, checkpoint_hash=?20, checkpoint_slot=?21,
                checkpoint_saved_at=?22, emu_json=?23, pinned=?24, priority=?25, orphaned=?26, vram_bytes=?27,
                gpu_shared_bytes=?28, suspend_ms=?29, resume_ms=?30, deep=?31, private_ws_before=?32,
                private_ws_after=?33, cpu_time_at_suspend_ms=?34, devices_fp=?35, main_hwnd=?36,
                window_stage=?37, window_stage_at=?38, hidden_windows_json=?39, continuity=?40,
                continuity_at=?41, qrx_fault=?42
             WHERE id=?1",
            params_of(s)?,
        )?;
        if n == 0 {
            return Err(DbError::Corrupt(format!("no existe la sesión {}", s.id)));
        }
        if prev != Some(s.state) || note.is_some() {
            self.event(&s.id, prev, Some(s.state), note.or(s.detail.as_deref()), now)?;
        }
        Ok(())
    }

    /// RAM liberada, medida después de suspender. Solo si sigue en **esa** suspensión: no pisa una
    /// sesión reanudada, cerrada o suspendida otra vez. Devuelve si se guardó.
    pub fn set_ram_freed(&self, id: &SessionId, captured_at: Timestamp, bytes: u64) -> DbResult<bool> {
        let n = self.conn.execute(
            "UPDATE sessions SET resident_freed_bytes = ?3 WHERE id = ?1 AND captured_at = ?2 AND state = ?4",
            params![id.as_str(), captured_at, bytes as i64, SessionState::Suspended.key()],
        )?;
        Ok(n == 1)
    }

    pub fn event(
        &self,
        id: &SessionId,
        from: Option<SessionState>,
        to: Option<SessionState>,
        detail: Option<&str>,
        at: Timestamp,
    ) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO session_events(session_id, at, from_state, to_state, detail) VALUES (?1,?2,?3,?4,?5)",
            params![id.as_str(), at, from.map(|s| s.key()), to.map(|s| s.key()), detail],
        )?;
        Ok(())
    }

    pub fn events(&self, id: &SessionId) -> DbResult<Vec<SessionEvent>> {
        let mut st =
            self.conn.prepare("SELECT at, from_state, to_state, detail FROM session_events WHERE session_id = ?1 ORDER BY at, id")?;
        let rows = st.query_map([id.as_str()], |r| {
            Ok(SessionEvent {
                at: r.get(0)?,
                from_state: r.get::<_, Option<String>>(1)?.and_then(|k| SessionState::from_key(&k)),
                to_state: r.get::<_, Option<String>>(2)?.and_then(|k| SessionState::from_key(&k)),
                detail: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Marca como huérfanas las sesiones de un juego eliminado de la biblioteca.
    pub fn orphan_game(&self, game_id: &GameId) -> DbResult<usize> {
        Ok(self.conn.execute("UPDATE sessions SET orphaned = 1 WHERE game_id = ?1", [game_id.as_str()])?)
    }

    /// Borra sesiones terminadas antes de `before` (con su historial). Devuelve los ids borrados.
    pub fn purge_ended(&self, before: Timestamp) -> DbResult<Vec<SessionId>> {
        let ids: Vec<SessionId> = {
            let mut st = self.conn.prepare("SELECT id FROM sessions WHERE state = 'ENDED' AND COALESCE(ended_at, 0) < ?1")?;
            let rows = st.query_map([before], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?.into_iter().map(SessionId).collect()
        };
        for id in &ids {
            self.conn.execute("DELETE FROM sessions WHERE id = ?1", [id.as_str()])?;
        }
        Ok(ids)
    }

    pub fn add_measurement(&self, m: &Measurement) -> DbResult<()> {
        let u = |v: Option<u64>| v.map(|x| x as i64);
        self.conn.execute(
            "INSERT INTO qr_measurements(game_id, session_id, kind, at, duration_ms, deep, working_set,
                working_set_after, commit_bytes, vram_bytes, gpu_shared_bytes, responsive, render_ms, detail,
                private_ws, private_ws_after)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                m.game_id.as_ref().map(|g| g.0.clone()),
                m.session_id.as_str(),
                m.kind,
                m.at,
                m.duration_ms as i64,
                m.deep as i64,
                u(m.working_set),
                u(m.working_set_after),
                u(m.commit_bytes),
                u(m.vram_bytes),
                u(m.gpu_shared_bytes),
                m.responsive.map(|b| b as i64),
                u(m.render_ms),
                m.detail,
                u(m.private_ws),
                u(m.private_ws_after),
            ],
        )?;
        Ok(())
    }

    /// Duraciones medidas (ms) de las últimas `n` operaciones `kind` de un juego, más recientes primero.
    pub fn recent_durations(&self, game: &GameId, kind: &str, n: usize) -> DbResult<Vec<u64>> {
        let mut st = self
            .conn
            .prepare("SELECT duration_ms FROM qr_measurements WHERE game_id = ?1 AND kind = ?2 ORDER BY at DESC, id DESC LIMIT ?3")?;
        let rows = st.query_map(params![game.as_str(), kind, n as i64], |r| r.get::<_, i64>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?.into_iter().map(|v| v as u64).collect())
    }

    /// Mayor memoria comprometida medida de un juego (para reservar margen antes de abrirlo).
    pub fn peak_commit(&self, game: &GameId) -> DbResult<Option<u64>> {
        Ok(self
            .conn
            .query_row("SELECT MAX(commit_bytes) FROM qr_measurements WHERE game_id = ?1", [game.as_str()], |r| r.get::<_, Option<i64>>(0))?
            .map(|v| v as u64))
    }

    pub fn count_events(&self, id: &SessionId) -> DbResult<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM session_events WHERE session_id = ?1", [id.as_str()], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    }
}

fn params_of(s: &Session) -> DbResult<rusqlite::ParamsFromIter<Vec<Value>>> {
    let cp = s.checkpoint.as_ref();
    let t = |v: Option<String>| v.map(Value::Text).unwrap_or(Value::Null);
    let i = |v: Option<i64>| v.map(Value::Integer).unwrap_or(Value::Null);
    let u = |v: Option<u64>| i(v.map(|x| x as i64));
    let vals = vec![
        Value::Text(s.id.0.clone()),
        t(s.game_id.as_ref().map(|g| g.0.clone())),
        Value::Text(s.game_name.clone()),
        t(s.install_path.clone()),
        Value::Text(s.tier.key().into()),
        Value::Text(s.state.key().into()),
        t(s.failure.map(|f| f.key().to_string())),
        t(s.detail.clone()),
        i(s.launched_at),
        i(s.captured_at),
        i(s.last_resumed_at),
        i(s.ended_at),
        i(s.boot_time),
        Value::Text(serde_json::to_string(&s.processes)?),
        u(s.working_set_bytes),
        u(s.resident_ram_freed_bytes),
        u(s.committed_bytes),
        t(cp.map(|c| c.path.clone())),
        u(cp.map(|c| c.bytes)),
        t(cp.map(|c| c.sha256.clone())),
        i(cp.map(|c| c.slot as i64)),
        i(cp.map(|c| c.saved_at)),
        t(s.emu_json.clone()),
        Value::Integer(s.pinned as i64),
        Value::Integer(s.priority as i64),
        Value::Integer(s.orphaned as i64),
        u(s.vram_bytes),
        u(s.gpu_shared_bytes),
        u(s.suspend_ms),
        u(s.resume_ms),
        Value::Integer(s.deep as i64),
        u(s.private_ws_before),
        u(s.private_ws_after),
        u(s.cpu_time_at_suspend_ms),
        // La huella es un hash de 64 bits: se guarda con sus bits tal cual.
        i(s.devices_fp.map(|v| v as i64)),
        i(s.main_hwnd),
        t(s.window_stage.map(|w| w.key().to_string())),
        i(s.window_stage_at),
        t((!s.hidden_windows.is_empty()).then(|| serde_json::to_string(&s.hidden_windows)).transpose()?),
        t(s.continuity.map(|c| c.key().to_string())),
        i(s.continuity_at),
        t(s.fault.map(|f| f.key().to_string())),
    ];
    Ok(rusqlite::params_from_iter(vals))
}

fn row_to_session(r: &Row<'_>) -> rusqlite::Result<DbResult<Session>> {
    let tier: String = r.get(4)?;
    let state: String = r.get(5)?;
    let Some(tier) = SessionTier::from_key(&tier) else {
        return Ok(Err(DbError::Corrupt(format!("tier {tier}"))));
    };
    let Some(state) = SessionState::from_key(&state) else {
        return Ok(Err(DbError::Corrupt(format!("state {state}"))));
    };
    let processes: Vec<SessionProc> = match r.get::<_, Option<String>>(13)? {
        Some(j) if !j.is_empty() => match serde_json::from_str(&j) {
            Ok(v) => v,
            Err(e) => return Ok(Err(DbError::Json(e))),
        },
        _ => Vec::new(),
    };
    let checkpoint = match (r.get::<_, Option<String>>(17)?, r.get::<_, Option<String>>(19)?) {
        (Some(path), Some(sha256)) => Some(Checkpoint {
            path,
            bytes: r.get::<_, Option<i64>>(18)?.unwrap_or(0) as u64,
            sha256,
            slot: r.get::<_, Option<i64>>(20)?.unwrap_or(0) as u32,
            saved_at: r.get::<_, Option<i64>>(21)?.unwrap_or(0),
        }),
        _ => None,
    };
    let u = |i: usize| -> rusqlite::Result<Option<u64>> { Ok(r.get::<_, Option<i64>>(i)?.map(|v| v as u64)) };
    Ok(Ok(Session {
        id: SessionId(r.get(0)?),
        game_id: r.get::<_, Option<String>>(1)?.map(GameId),
        game_name: r.get(2)?,
        install_path: r.get(3)?,
        tier,
        state,
        failure: r.get::<_, Option<String>>(6)?.and_then(|k| FailureKind::from_key(&k)),
        detail: r.get(7)?,
        launched_at: r.get(8)?,
        captured_at: r.get(9)?,
        last_resumed_at: r.get(10)?,
        ended_at: r.get(11)?,
        boot_time: r.get(12)?,
        processes,
        working_set_bytes: u(14)?,
        resident_ram_freed_bytes: u(15)?,
        committed_bytes: u(16)?,
        checkpoint,
        emu_json: r.get(22)?,
        pinned: r.get::<_, i64>(23)? != 0,
        priority: r.get(24)?,
        orphaned: r.get::<_, i64>(25)? != 0,
        vram_bytes: u(26)?,
        gpu_shared_bytes: u(27)?,
        suspend_ms: u(28)?,
        resume_ms: u(29)?,
        deep: r.get::<_, i64>(30)? != 0,
        private_ws_before: u(31)?,
        private_ws_after: u(32)?,
        cpu_time_at_suspend_ms: u(33)?,
        devices_fp: r.get::<_, Option<i64>>(34)?.map(|v| v as u64),
        main_hwnd: r.get(35)?,
        window_stage: r.get::<_, Option<String>>(36)?.and_then(|k| ResumeStage::from_key(&k)),
        window_stage_at: r.get(37)?,
        hidden_windows: match r.get::<_, Option<String>>(38)? {
            Some(j) if !j.is_empty() => match serde_json::from_str(&j) {
                Ok(v) => v,
                Err(e) => return Ok(Err(DbError::Json(e))),
            },
            _ => Vec::new(),
        },
        continuity: r.get::<_, Option<String>>(39)?.and_then(|k| Continuity::from_key(&k)),
        continuity_at: r.get(40)?,
        fault: r.get::<_, Option<String>>(41)?.and_then(|k| nova_core::qrx::QrxFault::from_key(&k)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn session(game: &str) -> Session {
        Session::new(SessionRepo::new_id(), GameId(game.into()), "Juego".into(), SessionTier::Qr1, 100)
    }

    #[test]
    fn ram_freed_only_reaches_the_same_suspension() {
        let db = Database::open_in_memory().unwrap();
        let repo = db.sessions();
        let mut s = session("g1");
        s.state = SessionState::Suspended;
        s.captured_at = Some(200);
        repo.insert(&s).unwrap();
        assert!(!repo.set_ram_freed(&s.id, 199, 7).unwrap(), "otra suspensión");
        assert!(repo.set_ram_freed(&s.id, 200, 7).unwrap());
        assert_eq!(repo.get(&s.id).unwrap().resident_ram_freed_bytes, Some(7));
        s.state = SessionState::Running;
        repo.save(&s, None, None, 300).unwrap();
        assert!(!repo.set_ram_freed(&s.id, 200, 9).unwrap(), "ya se reanudó");
        assert_eq!(repo.get(&s.id).unwrap().resident_ram_freed_bytes, None);
    }

    #[test]
    fn roundtrip_events_and_unique_live_session() {
        let db = Database::open_in_memory().unwrap();
        let repo = db.sessions();
        let mut s = session("g1");
        repo.insert(&s).unwrap();
        // Una segunda sesión viva para el mismo juego viola el índice único.
        assert!(repo.insert(&session("g1")).is_err());

        s.state = SessionState::Running;
        s.processes = vec![SessionProc { pid: 42, start: 7, name: "game.exe".into(), baseline_suspended: 1, ..Default::default() }];
        s.checkpoint = Some(Checkpoint { path: "/x.state1".into(), bytes: 9, sha256: "ab".into(), slot: 1, saved_at: 5 });
        s.private_ws_before = Some(300);
        s.private_ws_after = Some(20);
        s.cpu_time_at_suspend_ms = Some(1234);
        s.devices_fp = Some(u64::MAX - 5); // hash con el bit alto: debe sobrevivir al ida y vuelta
        s.main_hwnd = Some(0x0004_02A8);
        s.window_stage = Some(ResumeStage::BackgroundActive);
        s.window_stage_at = Some(101);
        s.hidden_windows = vec![nova_core::sessions::HiddenWindow {
            hwnd: 0x0003_229D,
            pid: 42,
            main: true,
            was_iconic: false,
            was_maximized: true,
            style: 0x16CF_0000,
            ex_style: 0x0000_0100,
        }];
        repo.save(&s, Some(SessionState::Launching), Some("proceso encontrado"), 101).unwrap();
        let back = repo.get(&s.id).unwrap();
        assert_eq!(back, s);
        assert_eq!(repo.live_for_game(&GameId("g1".into())).unwrap().unwrap().id, s.id);
        let ev = repo.events(&s.id).unwrap();
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[1].to_state, Some(SessionState::Running));

        s.state = SessionState::Ended;
        s.ended_at = Some(200);
        repo.save(&s, Some(SessionState::Running), None, 200).unwrap();
        assert!(repo.list().unwrap().is_empty());
        // Terminada: el juego puede tener otra sesión viva.
        repo.insert(&session("g1")).unwrap();
        assert_eq!(repo.purge_ended(300).unwrap(), vec![s.id.clone()]);
        assert_eq!(repo.count_events(&s.id).unwrap(), 0);
    }

    #[test]
    fn orphaned_sessions_stay_listed() {
        let db = Database::open_in_memory().unwrap();
        let repo = db.sessions();
        let mut s = session("g2");
        s.state = SessionState::Suspended;
        repo.insert(&s).unwrap();
        repo.orphan_game(&GameId("g2".into())).unwrap();
        let l = repo.list().unwrap();
        assert_eq!(l.len(), 1);
        assert!(l[0].orphaned);
        assert_eq!(l[0].game_name, "Juego");
    }

    #[test]
    fn closing_counts_as_live_and_blocks_a_second_session() {
        let db = Database::open_in_memory().unwrap();
        let repo = db.sessions();
        let mut s = session("g3");
        s.state = SessionState::Closing;
        repo.insert(&s).unwrap();
        assert_eq!(repo.list_live().unwrap().len(), 1);
        assert!(repo.insert(&session("g3")).is_err(), "una sola sesión viva por juego, también al cerrar");
    }
}
