//! Base de datos SQLite de NOVA.
//!
//! Los dominios están separados (ADR-0001): [`library`] solo toca tablas `game*`,
//! [`sessions`] solo toca tablas `session*`. La única unión entre ambos es la proyección de
//! lectura [`library::LibraryRepo::list_with_badges`].

pub mod library;
pub mod migrations;
pub mod power;
pub mod qrx;
pub mod sessions;
pub mod settings;

use std::path::Path;

use rusqlite::Connection;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no existe el juego {0}")]
    GameNotFound(String),
    #[error("dato inválido en la base de datos: {0}")]
    Corrupt(String),
    #[error("la base de datos es de una versión más nueva ({found}) que esta app ({supported})")]
    TooNew { found: i64, supported: i64 },
}

pub type DbResult<T> = Result<T, DbError>;

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> DbResult<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> DbResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> DbResult<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrations::run(&conn)?;
        Ok(Self { conn })
    }

    pub fn library(&self) -> library::LibraryRepo<'_> {
        library::LibraryRepo::new(&self.conn)
    }

    pub fn power(&self) -> power::PowerRepo<'_> {
        power::PowerRepo::new(&self.conn)
    }

    pub fn qrx(&self) -> qrx::QrxRepo<'_> {
        qrx::QrxRepo::new(&self.conn)
    }

    pub fn sessions(&self) -> sessions::SessionRepo<'_> {
        sessions::SessionRepo::new(&self.conn)
    }

    pub fn settings(&self) -> settings::SettingsRepo<'_> {
        settings::SettingsRepo::new(&self.conn)
    }

    /// Ejecuta `f` dentro de una transacción.
    pub fn transaction<T>(&mut self, f: impl FnOnce(&Database) -> DbResult<T>) -> DbResult<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}
