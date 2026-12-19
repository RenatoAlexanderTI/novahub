//! Migraciones versionadas con `PRAGMA user_version`.

use rusqlite::Connection;

use crate::{DbError, DbResult};

const MIGRATIONS: &[&str] = &[
    // v1 — Biblioteca y Quick Resume (tablas separadas, ADR-0001).
    r#"
    CREATE TABLE games (
        id              TEXT PRIMARY KEY,
        name            TEXT NOT NULL,
        custom_name     TEXT,
        source          TEXT NOT NULL,
        source_override TEXT,
        source_id       TEXT,
        install_path    TEXT,
        install_state   TEXT NOT NULL,
        favorite        INTEGER NOT NULL DEFAULT 0,
        hidden          INTEGER NOT NULL DEFAULT 0,
        last_played_at  INTEGER,
        added_at        INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL,
        size_on_disk    INTEGER,
        UNIQUE (source, source_id)
    );
    CREATE TABLE game_launch (
        game_id        TEXT PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
        kind           TEXT NOT NULL,
        target         TEXT NOT NULL,
        args_json      TEXT NOT NULL DEFAULT '[]',
        working_dir    TEXT,
        needs_launcher TEXT NOT NULL DEFAULT 'UNKNOWN'
    );
    CREATE TABLE game_artwork (
        game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
        kind    TEXT NOT NULL,
        path    TEXT NOT NULL,
        origin  TEXT NOT NULL,
        PRIMARY KEY (game_id, kind)
    );
    CREATE TABLE game_compat (
        game_id      TEXT PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
        level        TEXT NOT NULL,
        reasons_json TEXT NOT NULL DEFAULT '[]',
        checked_at   INTEGER NOT NULL
    );

    -- Quick Resume. Sin FK en cascada hacia games: una sesión sobrevive como huérfana.
    CREATE TABLE sessions (
        id                    TEXT PRIMARY KEY,
        game_id               TEXT,
        tier                  TEXT NOT NULL,
        state                 TEXT NOT NULL,
        pids_json             TEXT,
        captured_at           INTEGER,
        checkpoint_path       TEXT,
        checkpoint_bytes      INTEGER,
        checkpoint_hash       TEXT,
        resident_freed_bytes  INTEGER,
        committed_bytes       INTEGER,
        integrity_state       TEXT,
        priority              INTEGER NOT NULL DEFAULT 0,
        pinned                INTEGER NOT NULL DEFAULT 0,
        last_restore_result   TEXT,
        orphaned              INTEGER NOT NULL DEFAULT 0
    );
    CREATE UNIQUE INDEX one_live_session_per_game ON sessions(game_id)
        WHERE state IN ('RUNNING','CAPTURING','SUSPENDED','SAVED','RESTORING') AND game_id IS NOT NULL;
    CREATE TABLE session_events (
        id         INTEGER PRIMARY KEY,
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        at         INTEGER NOT NULL,
        from_state TEXT,
        to_state   TEXT,
        detail     TEXT
    );

    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // v2 — Motor de sesiones (Fase 3): estados LAUNCHING/ENDED, fallos, historial y QR-E.
    r#"
    DROP INDEX one_live_session_per_game;
    ALTER TABLE sessions ADD COLUMN game_name TEXT NOT NULL DEFAULT '';
    ALTER TABLE sessions ADD COLUMN install_path TEXT;
    ALTER TABLE sessions ADD COLUMN failure_kind TEXT;
    ALTER TABLE sessions ADD COLUMN detail TEXT;
    ALTER TABLE sessions ADD COLUMN launched_at INTEGER;
    ALTER TABLE sessions ADD COLUMN last_resumed_at INTEGER;
    ALTER TABLE sessions ADD COLUMN ended_at INTEGER;
    ALTER TABLE sessions ADD COLUMN boot_time INTEGER;
    ALTER TABLE sessions ADD COLUMN working_set_bytes INTEGER;
    ALTER TABLE sessions ADD COLUMN checkpoint_slot INTEGER;
    ALTER TABLE sessions ADD COLUMN checkpoint_saved_at INTEGER;
    ALTER TABLE sessions ADD COLUMN emu_json TEXT;
    ALTER TABLE sessions ADD COLUMN vram_bytes INTEGER;
    CREATE UNIQUE INDEX one_live_session_per_game ON sessions(game_id)
        WHERE state IN ('LAUNCHING','RUNNING','CAPTURING','SUSPENDED','SAVED','RESTORING')
          AND game_id IS NOT NULL AND orphaned = 0;
    CREATE INDEX session_events_by_session ON session_events(session_id, at);
    "#,
    // v3 — Switcher 2.0: tiempos medidos, memoria GPU compartida y mediciones históricas por juego.
    r#"
    ALTER TABLE sessions ADD COLUMN suspend_ms INTEGER;
    ALTER TABLE sessions ADD COLUMN resume_ms INTEGER;
    ALTER TABLE sessions ADD COLUMN gpu_shared_bytes INTEGER;
    ALTER TABLE sessions ADD COLUMN deep INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE qr_measurements (
        id               INTEGER PRIMARY KEY,
        game_id          TEXT,
        session_id       TEXT,
        kind             TEXT NOT NULL,
        at               INTEGER NOT NULL,
        duration_ms      INTEGER NOT NULL,
        deep             INTEGER NOT NULL DEFAULT 0,
        working_set      INTEGER,
        working_set_after INTEGER,
        commit_bytes     INTEGER,
        vram_bytes       INTEGER,
        gpu_shared_bytes INTEGER,
        responsive       INTEGER,
        render_ms        INTEGER,
        detail           TEXT
    );
    CREATE INDEX qr_measurements_by_game ON qr_measurements(game_id, kind, at);
    "#,
    // v4 — Quick Resume avanzado: estado CLOSING, working set privado, CPU durante la suspensión,
    // huella de dispositivos y working set privado en las mediciones.
    r#"
    DROP INDEX one_live_session_per_game;
    ALTER TABLE sessions ADD COLUMN private_ws_before INTEGER;
    ALTER TABLE sessions ADD COLUMN private_ws_after INTEGER;
    ALTER TABLE sessions ADD COLUMN cpu_time_at_suspend_ms INTEGER;
    ALTER TABLE sessions ADD COLUMN devices_fp INTEGER;
    ALTER TABLE qr_measurements ADD COLUMN private_ws INTEGER;
    ALTER TABLE qr_measurements ADD COLUMN private_ws_after INTEGER;
    CREATE UNIQUE INDEX one_live_session_per_game ON sessions(game_id)
        WHERE state IN ('LAUNCHING','RUNNING','CAPTURING','SUSPENDED','SAVED','RESTORING','CLOSING')
          AND game_id IS NOT NULL AND orphaned = 0;
    "#,
    // v5 — Recuperación de la ventana al reanudar: ventana principal elegida al suspender y etapa
    // de la ventana (proceso reanudado ≠ ventana en primer plano).
    r#"
    ALTER TABLE sessions ADD COLUMN main_hwnd INTEGER;
    ALTER TABLE sessions ADD COLUMN window_stage TEXT;
    ALTER TABLE sessions ADD COLUMN window_stage_at INTEGER;
    "#,
    // v6 — Ventanas ocultas mientras el juego está suspendido (fuera de Alt+Tab y de la barra de
    // tareas), con su estado original para restaurarlas.
    r#"
    ALTER TABLE sessions ADD COLUMN hidden_windows_json TEXT;
    "#,
    // v7 — Biblioteca universal: juegos de la cuenta aunque no estén instalados. Solo añade
    // columnas (los datos existentes se conservan): de dónde sale que el juego es tuyo, progreso
    // de instalación, metadatos del proveedor y última confirmación del proveedor.
    r#"
    ALTER TABLE games ADD COLUMN owned_via TEXT;
    ALTER TABLE games ADD COLUMN progress REAL;
    ALTER TABLE games ADD COLUMN meta_json TEXT;
    ALTER TABLE games ADD COLUMN synced_at INTEGER;
    CREATE INDEX IF NOT EXISTS games_by_source_state ON games(source, install_state);
    "#,
    // v8 — Steam Families: a quién pertenece la licencia (tuyo / préstamo de la familia / sin
    // determinar), el dueño de la licencia y cuándo dejó de estar disponible un préstamo que
    // sigue instalado. Solo añade columnas; los juegos confirmados por la cuenta (Steam Web API)
    // o por el launcher de Epic se marcan como tuyos, el resto se clasifica en el próximo escaneo.
    r#"
    ALTER TABLE games ADD COLUMN origin TEXT;
    ALTER TABLE games ADD COLUMN origin_owner TEXT;
    ALTER TABLE games ADD COLUMN loan_ended_at INTEGER;
    UPDATE games SET origin = 'OWNED' WHERE owned_via IN ('ACCOUNT_API', 'LAUNCHER_CACHE');
    UPDATE games SET origin = 'OWNED' WHERE source = 'EPIC' AND origin IS NULL;
    UPDATE games SET origin = 'UNKNOWN' WHERE source = 'STEAM' AND origin IS NULL
    "#,
    // v9 — NOVA 2.0, continuidad ante transiciones del sistema (QR-S): resultado por sesión y
    // diario de energía (suspensión/hibernación, reanudación, saltos de reloj, arranques del
    // agente) con la identidad de arranque. Solo añade; no toca datos existentes.
    r#"
    ALTER TABLE sessions ADD COLUMN continuity TEXT;
    ALTER TABLE sessions ADD COLUMN continuity_at INTEGER;
    CREATE TABLE power_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        boot_time INTEGER,
        detail_json TEXT
    );
    CREATE INDEX power_events_by_time ON power_events(at)
    "#,
    // v10 — NOVA QR-X: aviso por sesión, ciclos de validación de hibernación y estados guardados
    // con nombre. Solo añade; no toca datos existentes.
    r#"
    ALTER TABLE sessions ADD COLUMN qrx_fault TEXT;
    CREATE TABLE s4_cycles (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        game_id TEXT NOT NULL,
        session_id TEXT NOT NULL,
        at INTEGER NOT NULL,
        status TEXT NOT NULL,
        data_json TEXT NOT NULL
    );
    CREATE INDEX s4_cycles_by_game ON s4_cycles(game_id, id);
    CREATE TABLE saved_states (
        id TEXT PRIMARY KEY,
        game_id TEXT,
        game_name TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        adapter TEXT NOT NULL,
        rel_path TEXT NOT NULL,
        bytes INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        slot INTEGER NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX saved_states_by_game ON saved_states(game_id, created_at)
    "#,
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn run(conn: &Connection) -> DbResult<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(DbError::TooNew { found: current, supported: SCHEMA_VERSION });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = i as i64 + 1;
        conn.execute_batch(&format!("BEGIN; {sql}; PRAGMA user_version = {version}; COMMIT;"))?;
    }
    Ok(())
}
