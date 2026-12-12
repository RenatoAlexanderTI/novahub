//! Repositorio de la Biblioteca.

use std::collections::{BTreeMap, HashMap};

use nova_core::library::{
    Artwork, ArtworkKind, ArtworkOrigin, CompatLevel, CompatReport, DetectedGame, Game, GameId,
    InstallState, LaunchSpec, LauncherRequirement, Origin, OwnershipSource, SourceKind,
};
use nova_core::sessions::{SessionBadge, SessionId, SessionState, SessionTier};
use nova_core::Timestamp;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::{DbError, DbResult};

pub struct LibraryRepo<'c> {
    conn: &'c Connection,
}

/// Cambios que el usuario puede aplicar a cualquier juego.
#[derive(Debug, Clone, Default)]
pub struct GamePatch {
    /// `Some(None)` borra el nombre personalizado.
    pub custom_name: Option<Option<String>>,
    /// `Some(None)` vuelve al origen detectado.
    pub source_override: Option<Option<SourceKind>>,
    pub favorite: Option<bool>,
    pub hidden: Option<bool>,
}

/// Resultado de aplicar un escaneo.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UpsertStats {
    pub inserted: usize,
    pub updated: usize,
}

const GAME_COLUMNS: &str = "g.id, g.name, g.custom_name, g.source, g.source_override, g.source_id,
     g.install_path, g.install_state, g.favorite, g.hidden, g.last_played_at, g.added_at,
     g.size_on_disk, l.kind, l.target, l.args_json, l.working_dir, l.needs_launcher,
     c.level, c.reasons_json, c.checked_at, g.owned_via, g.progress, g.meta_json, g.synced_at,
     g.origin, g.origin_owner, g.loan_ended_at";

/// Peso de cada prueba de propiedad (SQL): una prueba más fuerte nunca se sustituye por una más débil.
fn owned_rank(col: &str) -> String {
    format!(
        "(CASE {col} WHEN 'ACCOUNT_API' THEN 3 WHEN 'FAMILY_API' THEN 2 WHEN 'LAUNCHER_CACHE' THEN 1 WHEN 'LOCAL_INSTALL' THEN 0 ELSE -1 END)"
    )
}

/// Estados «en este PC» (los que gestiona el escaneo de instalados).
const ON_PC_STATES: &str = "('INSTALLED','PATH_MISSING','INSTALLING','UPDATING','UNKNOWN')";

const GAME_FROM: &str = "FROM games g
     JOIN game_launch l ON l.game_id = g.id
     LEFT JOIN game_compat c ON c.game_id = g.id";

impl<'c> LibraryRepo<'c> {
    pub(crate) fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    pub fn new_id() -> GameId {
        GameId(uuid::Uuid::new_v4().to_string())
    }

    // ---------- Escritura desde proveedores ----------

    /// Inserta o actualiza un juego detectado. Conserva lo que decidió el usuario (favorito,
    /// oculto, nombre y origen manuales, arte propio).
    pub fn upsert_detected(&self, d: &DetectedGame, now: Timestamp) -> DbResult<(GameId, bool)> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM games WHERE source = ?1 AND source_id = ?2",
                params![d.source.key(), d.source_id],
                |r| r.get(0),
            )
            .optional()?;
        let (id, inserted) = match existing {
            Some(id) => {
                // La prueba de propiedad no baja de nivel: un juego confirmado por la cuenta sigue
                // confirmado aunque ahora lo encuentre el escaneo local.
                self.conn.execute(
                    "UPDATE games SET name = CASE WHEN ?11 THEN name ELSE ?2 END, install_path = ?3, install_state = ?4,
                        size_on_disk = ?5, updated_at = ?6,
                        last_played_at = MAX(COALESCE(last_played_at, 0), COALESCE(?7, 0)),
                        owned_via = CASE WHEN ?8 = 'LOCAL_INSTALL' AND owned_via IS NOT NULL AND owned_via != 'LOCAL_INSTALL'
                                         THEN owned_via ELSE ?8 END,
                        progress = ?9, meta_json = ?10, synced_at = ?6
                     WHERE id = ?1",
                    params![
                        id,
                        d.name,
                        d.install_path,
                        d.install_state.key(),
                        d.size_on_disk.map(|v| v as i64),
                        now,
                        d.last_played_at,
                        d.owned_via.key(),
                        d.progress.map(f64::from),
                        meta_json(&d.meta)?,
                        d.meta.contains_key("name_placeholder")
                    ],
                )?;
                // Normaliza 0 → NULL (nunca jugado).
                self.conn.execute(
                    "UPDATE games SET last_played_at = NULL WHERE id = ?1 AND last_played_at = 0",
                    [&id],
                )?;
                (GameId(id), false)
            }
            None => {
                let id = Self::new_id();
                self.conn.execute(
                    "INSERT INTO games (id, name, source, source_id, install_path, install_state,
                        last_played_at, added_at, updated_at, size_on_disk, owned_via, progress,
                        meta_json, synced_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9, ?10, ?11, ?12, ?8)",
                    params![
                        id.as_str(),
                        d.name,
                        d.source.key(),
                        d.source_id,
                        d.install_path,
                        d.install_state.key(),
                        d.last_played_at,
                        now,
                        d.size_on_disk.map(|v| v as i64),
                        d.owned_via.key(),
                        d.progress.map(f64::from),
                        meta_json(&d.meta)?
                    ],
                )?;
                (id, true)
            }
        };
        self.write_launch(&id, &d.launch, d.needs_launcher)?;
        // El arte de la caché se reemplaza; el elegido por el usuario se conserva.
        self.conn.execute(
            "DELETE FROM game_artwork WHERE game_id = ?1 AND origin = 'LOCAL_CACHE'",
            [id.as_str()],
        )?;
        for a in &d.artwork {
            self.conn.execute(
                "INSERT OR IGNORE INTO game_artwork (game_id, kind, path, origin) VALUES (?1, ?2, ?3, ?4)",
                params![id.as_str(), a.kind.key(), a.path, a.origin.key()],
            )?;
        }
        Ok((id, inserted))
    }

    /// Marca como no instalados los juegos de `source` que el escaneo ya no encontró.
    pub fn mark_absent(&self, source: SourceKind, present_ids: &[String], now: Timestamp) -> DbResult<usize> {
        let mut st = self.conn.prepare(
            &format!("SELECT id, source_id FROM games WHERE source = ?1 AND install_state IN {ON_PC_STATES}"),
        )?;
        let rows: Vec<(String, Option<String>)> = st
            .query_map([source.key()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut n = 0;
        for (id, sid) in rows {
            if sid.is_some_and(|s| !present_ids.contains(&s)) {
                n += self.conn.execute(
                    "UPDATE games SET install_state = 'NOT_INSTALLED', progress = NULL, updated_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
        }
        Ok(n)
    }

    // ---------- Biblioteca de la cuenta (juegos tuyos, instalados o no) ----------

    /// Registra un juego de la biblioteca de la cuenta. Si ya existe, **no** toca su instalación
    /// (estado, carpeta, lanzamiento): solo sube la prueba de propiedad, refresca el nombre si no
    /// está instalado, devuelve a «no instalado» un juego que estaba «no disponible» y añade arte
    /// si no tenía. Si no existe, lo crea como no instalado.
    pub fn upsert_owned(&self, d: &DetectedGame, now: Timestamp) -> DbResult<(GameId, bool)> {
        let existing: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT id, install_state FROM games WHERE source = ?1 AND source_id = ?2",
                params![d.source.key(), d.source_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (id, inserted) = match existing {
            Some((id, state)) => {
                let on_pc = InstallState::from_key(&state).is_some_and(InstallState::on_this_pc);
                // La prueba de propiedad no baja de nivel: cuenta > familia > caché del launcher > local.
                self.conn.execute(
                    &format!(
                        "UPDATE games SET owned_via = CASE WHEN {} > {} THEN owned_via ELSE ?2 END,
                            synced_at = ?3, loan_ended_at = NULL,
                            last_played_at = CASE WHEN COALESCE(?4, 0) > COALESCE(last_played_at, 0) THEN ?4 ELSE last_played_at END
                         WHERE id = ?1",
                        owned_rank("owned_via"),
                        owned_rank("?2")
                    ),
                    params![id, d.owned_via.key(), now, d.last_played_at],
                )?;
                if !on_pc {
                    self.conn.execute(
                        "UPDATE games SET name = ?2, install_state = 'NOT_INSTALLED', progress = NULL, meta_json = ?3, updated_at = ?4
                         WHERE id = ?1",
                        params![id, d.name, meta_json(&d.meta)?, now],
                    )?;
                    self.write_launch(&GameId(id.clone()), &d.launch, d.needs_launcher)?;
                }
                (GameId(id), false)
            }
            None => {
                let mut row = d.clone();
                row.install_state = InstallState::NotInstalled;
                row.install_path = None;
                row.progress = None;
                return self.upsert_detected(&row, now).map(|(id, _)| (id, true));
            }
        };
        // Arte: solo si no tiene ninguno de ese tipo (el de la caché local o el del usuario manda).
        for a in &d.artwork {
            self.conn.execute(
                "INSERT OR IGNORE INTO game_artwork (game_id, kind, path, origin) VALUES (?1, ?2, ?3, ?4)",
                params![id.as_str(), a.kind.key(), a.path, a.origin.key()],
            )?;
        }
        Ok((id, inserted))
    }

    /// Tras una sincronización **correcta** de la cuenta: los juegos que tenían esa prueba de
    /// propiedad, no están en este PC y ya no aparecen pasan a «no disponible» (no se borran).
    pub fn mark_unowned(&self, source: SourceKind, via: OwnershipSource, present_ids: &[String], now: Timestamp) -> DbResult<usize> {
        let mut st = self.conn.prepare(&format!(
            "SELECT id, source_id FROM games WHERE source = ?1 AND owned_via = ?2 AND install_state NOT IN {ON_PC_STATES}
               AND install_state != 'UNAVAILABLE'"
        ))?;
        let rows: Vec<(String, Option<String>)> =
            st.query_map(params![source.key(), via.key()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut n = 0;
        for (id, sid) in rows {
            if sid.is_some_and(|s| !present_ids.contains(&s)) {
                n += self.conn.execute(
                    "UPDATE games SET install_state = 'UNAVAILABLE', updated_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
        }
        Ok(n)
    }

    /// Al desconectar una cuenta: quita los juegos que solo estaban por esa cuenta (no en este
    /// PC) y que el usuario no personalizó (favorito, oculto, nombre o arte propios). Los demás se
    /// conservan, pero dejan de figurar como confirmados por la cuenta.
    pub fn forget_account_library(&self, source: SourceKind, via: OwnershipSource) -> DbResult<usize> {
        let removed = self.conn.execute(
            &format!(
                "DELETE FROM games WHERE source = ?1 AND owned_via = ?2 AND install_state NOT IN {ON_PC_STATES}
                   AND favorite = 0 AND hidden = 0 AND custom_name IS NULL
                   AND NOT EXISTS (SELECT 1 FROM game_artwork a WHERE a.game_id = games.id AND a.origin = 'USER')
                   AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.game_id = games.id)"
            ),
            params![source.key(), via.key()],
        )?;
        self.conn.execute(
            "UPDATE games SET owned_via = CASE WHEN install_state IN ('INSTALLED','UPDATING','INSTALLING','PATH_MISSING') THEN 'LOCAL_INSTALL' ELSE NULL END
             WHERE source = ?1 AND owned_via = ?2",
            params![source.key(), via.key()],
        )?;
        Ok(removed)
    }

    // ---------- Origen de la licencia (Steam Families) ----------

    /// Recalcula a quién pertenece la licencia de cada juego de `source`.
    ///
    /// - Confirmado por la API de tu cuenta o por la caché del launcher de Epic → tuyo.
    /// - `last_owner` del manifiesto de Steam (dato no documentado por Valve, pero el que usa el
    ///   propio cliente): igual a tu SteamID → tuyo; distinto → préstamo de la familia.
    /// - Listado por la biblioteca de Steam Families → préstamo de la familia.
    /// - Sin ninguna de esas pruebas (o sin saber cuál es tu cuenta) → sin determinar.
    ///
    /// Devuelve cuántas filas cambiaron.
    pub fn classify_origins(&self, source: SourceKind, user_steam_id: Option<&str>) -> DbResult<usize> {
        let mut st = self.conn.prepare("SELECT id, owned_via, meta_json, origin, origin_owner FROM games WHERE source = ?1")?;
        type Row5 = (String, Option<String>, Option<String>, Option<String>, Option<String>);
        let rows: Vec<Row5> = st
            .query_map([source.key()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<_, _>>()?;
        let mut n = 0;
        for (id, via, meta, old, old_owner) in rows {
            let meta: BTreeMap<String, String> = meta.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
            let last_owner = meta.get("last_owner").filter(|v| is_steam_id64(v)).cloned();
            let (origin, owner) = classify(source, via.as_deref(), last_owner.as_deref(), user_steam_id, old_owner.as_deref());
            if old.as_deref() != Some(origin.key()) || old_owner != owner {
                n += self.conn.execute(
                    "UPDATE games SET origin = ?2, origin_owner = ?3 WHERE id = ?1",
                    params![id, origin.key(), owner],
                )?;
            }
        }
        Ok(n)
    }

    /// Préstamo de Steam Families: lo registra (o lo refresca) como el resto de la biblioteca de
    /// la cuenta y guarda el dueño de la licencia. Nunca rebaja un juego confirmado como tuyo.
    pub fn upsert_family(&self, d: &DetectedGame, owner: Option<&str>, now: Timestamp) -> DbResult<(GameId, bool)> {
        let r = self.upsert_owned(d, now)?;
        if let Some(o) = owner.filter(|o| is_steam_id64(o)) {
            self.conn.execute(
                "UPDATE games SET origin_owner = ?2 WHERE id = ?1 AND COALESCE(origin, '') != 'OWNED'",
                params![r.0.as_str(), o],
            )?;
        }
        Ok(r)
    }

    /// Tras una sincronización **correcta** de la biblioteca familiar: los préstamos que ya no
    /// aparecen y no están en este PC pasan a «no disponible» (se conservan con su historial);
    /// los que siguen instalados quedan marcados con la fecha en que dejó de estar el préstamo.
    pub fn end_family_loans(&self, present_ids: &[String], now: Timestamp) -> DbResult<usize> {
        let mut n = self.mark_unowned(SourceKind::Steam, OwnershipSource::FamilyApi, present_ids, now)?;
        let mut st = self.conn.prepare(&format!(
            "SELECT id, source_id FROM games WHERE source = 'STEAM' AND owned_via = 'FAMILY_API'
               AND install_state IN {ON_PC_STATES} AND loan_ended_at IS NULL"
        ))?;
        let rows: Vec<(String, Option<String>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (id, sid) in rows {
            if sid.is_some_and(|s| !present_ids.contains(&s)) {
                n += self.conn.execute("UPDATE games SET loan_ended_at = ?2 WHERE id = ?1", params![id, now])?;
            }
        }
        Ok(n)
    }

    /// Juegos de un proveedor sin portada (para descargar arte en segundo plano).
    pub fn missing_cover(&self, source: SourceKind) -> DbResult<Vec<(GameId, String)>> {
        let mut st = self.conn.prepare(
            "SELECT g.id, g.source_id FROM games g WHERE g.source = ?1 AND g.source_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM game_artwork a WHERE a.game_id = g.id AND a.kind = 'COVER')",
        )?;
        let rows = st.query_map([source.key()], |r| Ok((GameId(r.get(0)?), r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Guarda arte descargado de un servicio (no pisa el del usuario ni el de la caché local).
    pub fn set_service_artwork(&self, id: &GameId, kind: ArtworkKind, path: &str) -> DbResult<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO game_artwork (game_id, kind, path, origin) VALUES (?1, ?2, ?3, 'SERVICE')",
            params![id.as_str(), kind.key(), path],
        )?;
        Ok(())
    }

    // ---------- Juegos personalizados ----------

    pub fn insert_custom(
        &self,
        name: &str,
        launch: &LaunchSpec,
        install_path: Option<&str>,
        needs_launcher: LauncherRequirement,
        source_override: Option<SourceKind>,
        now: Timestamp,
    ) -> DbResult<GameId> {
        let id = Self::new_id();
        self.conn.execute(
            "INSERT INTO games (id, name, source, source_override, install_path, install_state,
                added_at, updated_at)
             VALUES (?1, ?2, 'CUSTOM', ?3, ?4, 'INSTALLED', ?5, ?5)",
            params![id.as_str(), name, source_override.map(SourceKind::key), install_path, now],
        )?;
        self.write_launch(&id, launch, needs_launcher)?;
        Ok(id)
    }

    /// Reemplaza el método de lanzamiento de un juego personalizado.
    pub fn update_custom_launch(
        &self,
        id: &GameId,
        name: &str,
        launch: &LaunchSpec,
        install_path: Option<&str>,
        needs_launcher: LauncherRequirement,
        now: Timestamp,
    ) -> DbResult<()> {
        let n = self.conn.execute(
            "UPDATE games SET name = ?2, install_path = ?3, updated_at = ?4
             WHERE id = ?1 AND source = 'CUSTOM'",
            params![id.as_str(), name, install_path, now],
        )?;
        if n == 0 {
            return Err(DbError::GameNotFound(id.to_string()));
        }
        self.write_launch(id, launch, needs_launcher)
    }

    fn write_launch(&self, id: &GameId, launch: &LaunchSpec, needs: LauncherRequirement) -> DbResult<()> {
        let (target, args, wd): (&str, &[String], Option<&str>) = match launch {
            LaunchSpec::Uri { uri } => (uri, &[], None),
            LaunchSpec::Shortcut { path } => (path, &[], None),
            LaunchSpec::Executable { path, args, working_dir }
            | LaunchSpec::Script { path, args, working_dir } => (path, args, working_dir.as_deref()),
        };
        self.conn.execute(
            "INSERT INTO game_launch (game_id, kind, target, args_json, working_dir, needs_launcher)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(game_id) DO UPDATE SET kind = excluded.kind, target = excluded.target,
                args_json = excluded.args_json, working_dir = excluded.working_dir,
                needs_launcher = excluded.needs_launcher",
            params![id.as_str(), launch.kind_key(), target, serde_json::to_string(args)?, wd, needs.key()],
        )?;
        Ok(())
    }

    // ---------- Cambios del usuario ----------

    pub fn apply_patch(&self, id: &GameId, p: &GamePatch, now: Timestamp) -> DbResult<()> {
        self.require(id)?;
        if let Some(name) = &p.custom_name {
            let name = name.as_deref().map(str::trim).filter(|s| !s.is_empty());
            self.conn.execute(
                "UPDATE games SET custom_name = ?2, updated_at = ?3 WHERE id = ?1",
                params![id.as_str(), name, now],
            )?;
        }
        if let Some(src) = &p.source_override {
            self.conn.execute(
                "UPDATE games SET source_override = ?2, updated_at = ?3 WHERE id = ?1",
                params![id.as_str(), src.map(SourceKind::key), now],
            )?;
        }
        if let Some(f) = p.favorite {
            self.conn.execute("UPDATE games SET favorite = ?2 WHERE id = ?1", params![id.as_str(), f])?;
        }
        if let Some(h) = p.hidden {
            self.conn.execute("UPDATE games SET hidden = ?2 WHERE id = ?1", params![id.as_str(), h])?;
        }
        Ok(())
    }

    pub fn set_user_artwork(&self, id: &GameId, kind: ArtworkKind, path: &str) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO game_artwork (game_id, kind, path, origin) VALUES (?1, ?2, ?3, 'USER')
             ON CONFLICT(game_id, kind) DO UPDATE SET path = excluded.path, origin = 'USER'",
            params![id.as_str(), kind.key(), path],
        )?;
        Ok(())
    }

    pub fn set_compat(&self, id: &GameId, r: &CompatReport) -> DbResult<()> {
        let level = match r.level {
            CompatLevel::NotEvaluated => "NOT_EVALUATED",
            CompatLevel::Blocked => "BLOCKED",
        };
        self.conn.execute(
            "INSERT INTO game_compat (game_id, level, reasons_json, checked_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(game_id) DO UPDATE SET level = excluded.level,
                reasons_json = excluded.reasons_json, checked_at = excluded.checked_at",
            params![id.as_str(), level, serde_json::to_string(&r.reasons)?, r.checked_at],
        )?;
        Ok(())
    }

    pub fn record_played(&self, id: &GameId, now: Timestamp) -> DbResult<()> {
        self.require(id)?;
        self.conn.execute("UPDATE games SET last_played_at = ?2 WHERE id = ?1", params![id.as_str(), now])?;
        Ok(())
    }

    /// Elimina un juego de la biblioteca. Las sesiones no se tocan aquí (las orfana el motor).
    pub fn delete(&self, id: &GameId) -> DbResult<()> {
        let n = self.conn.execute("DELETE FROM games WHERE id = ?1", [id.as_str()])?;
        if n == 0 {
            return Err(DbError::GameNotFound(id.to_string()));
        }
        Ok(())
    }

    // ---------- Lectura ----------

    pub fn get(&self, id: &GameId) -> DbResult<Game> {
        let sql = format!("SELECT {GAME_COLUMNS} {GAME_FROM} WHERE g.id = ?1");
        let game = self
            .conn
            .query_row(&sql, [id.as_str()], row_to_game)
            .optional()?
            .ok_or_else(|| DbError::GameNotFound(id.to_string()))??;
        let mut art = self.artwork_map(Some(id))?;
        Ok(Game { artwork: art.remove(id.as_str()).unwrap_or_default(), ..game })
    }

    pub fn list(&self, include_hidden: bool) -> DbResult<Vec<Game>> {
        let sql = format!(
            "SELECT {GAME_COLUMNS} {GAME_FROM} {} ORDER BY COALESCE(g.custom_name, g.name) COLLATE NOCASE",
            if include_hidden { "" } else { "WHERE g.hidden = 0" }
        );
        let mut st = self.conn.prepare(&sql)?;
        let games: Vec<Game> = st
            .query_map([], row_to_game)?
            .map(|r| r.map_err(DbError::from).and_then(|r| r))
            .collect::<DbResult<_>>()?;
        let mut art = self.artwork_map(None)?;
        Ok(games
            .into_iter()
            .map(|g| {
                let a = art.remove(g.id.as_str()).unwrap_or_default();
                Game { artwork: a, ..g }
            })
            .collect())
    }

    /// Proyección para las tarjetas: juego + indicador de sesión viva (si existe).
    pub fn list_with_badges(&self, include_hidden: bool) -> DbResult<Vec<(Game, Option<SessionBadge>)>> {
        let games = self.list(include_hidden)?;
        let sql = format!(
            "SELECT game_id, id, tier, state FROM sessions
             WHERE game_id IS NOT NULL AND orphaned = 0 AND state IN ({})",
            SessionState::live_sql_list()
        );
        let mut st = self.conn.prepare(&sql)?;
        let mut badges: HashMap<String, SessionBadge> = HashMap::new();
        for row in st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
        })? {
            let (gid, sid, tier, state) = row?;
            let tier = SessionTier::from_key(&tier).unwrap_or(SessionTier::Qr0);
            if let Some(state) = SessionState::from_key(&state) {
                badges.insert(gid, SessionBadge { session_id: SessionId(sid), tier, state });
            }
        }
        Ok(games
            .into_iter()
            .map(|g| {
                let b = badges.remove(g.id.as_str());
                (g, b)
            })
            .collect())
    }

    pub fn artwork_path(&self, id: &GameId, kind: ArtworkKind) -> DbResult<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT path FROM game_artwork WHERE game_id = ?1 AND kind = ?2",
                params![id.as_str(), kind.key()],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn require(&self, id: &GameId) -> DbResult<()> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id = ?1)",
            [id.as_str()],
            |r| r.get(0),
        )?;
        if exists {
            Ok(())
        } else {
            Err(DbError::GameNotFound(id.to_string()))
        }
    }

    fn artwork_map(&self, only: Option<&GameId>) -> DbResult<HashMap<String, Vec<Artwork>>> {
        let mut st = self.conn.prepare(
            "SELECT game_id, kind, path, origin FROM game_artwork WHERE ?1 IS NULL OR game_id = ?1",
        )?;
        let mut map: HashMap<String, Vec<Artwork>> = HashMap::new();
        for row in st.query_map([only.map(GameId::as_str)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
        })? {
            let (gid, kind, path, origin) = row?;
            if let Some(kind) = ArtworkKind::from_key(&kind) {
                map.entry(gid).or_default().push(Artwork {
                    kind,
                    path,
                    origin: ArtworkOrigin::from_key(&origin),
                });
            }
        }
        Ok(map)
    }
}

fn row_to_game(r: &Row<'_>) -> rusqlite::Result<DbResult<Game>> {
    let source_key: String = r.get(3)?;
    let Some(source) = SourceKind::from_key(&source_key) else {
        return Ok(Err(DbError::Corrupt(format!("source {source_key}"))));
    };
    let override_key: Option<String> = r.get(4)?;
    let state_key: String = r.get(7)?;
    let Some(install_state) = InstallState::from_key(&state_key) else {
        return Ok(Err(DbError::Corrupt(format!("install_state {state_key}"))));
    };
    let kind: String = r.get(13)?;
    let target: String = r.get(14)?;
    let args_json: String = r.get(15)?;
    let working_dir: Option<String> = r.get(16)?;
    let args: Vec<String> = match serde_json::from_str(&args_json) {
        Ok(a) => a,
        Err(e) => return Ok(Err(e.into())),
    };
    let launch = match kind.as_str() {
        "URI" => LaunchSpec::Uri { uri: target },
        "SHORTCUT" => LaunchSpec::Shortcut { path: target },
        "EXECUTABLE" => LaunchSpec::Executable { path: target, args, working_dir },
        "SCRIPT" => LaunchSpec::Script { path: target, args, working_dir },
        other => return Ok(Err(DbError::Corrupt(format!("launch kind {other}")))),
    };
    let compat = match r.get::<_, Option<String>>(18)? {
        None => None,
        Some(level) => {
            let reasons_json: String = r.get(19)?;
            Some(CompatReport {
                level: if level == "BLOCKED" { CompatLevel::Blocked } else { CompatLevel::NotEvaluated },
                reasons: serde_json::from_str(&reasons_json).unwrap_or_default(),
                checked_at: r.get(20)?,
            })
        }
    };
    let name: String = r.get(1)?;
    let custom_name: Option<String> = r.get(2)?;
    Ok(Ok(Game {
        id: GameId(r.get(0)?),
        name: custom_name.clone().unwrap_or_else(|| name.clone()),
        detected_name: (source != SourceKind::Custom).then_some(name),
        source,
        source_override: override_key.as_deref().and_then(SourceKind::from_key),
        source_id: r.get(5)?,
        install_path: r.get(6)?,
        install_state,
        launch,
        needs_launcher: LauncherRequirement::from_key(&r.get::<_, String>(17)?),
        favorite: r.get::<_, i64>(8)? != 0,
        hidden: r.get::<_, i64>(9)? != 0,
        last_played_at: r.get(10)?,
        added_at: r.get(11)?,
        size_on_disk: r.get::<_, Option<i64>>(12)?.map(|v| v as u64),
        artwork: vec![],
        compat,
        owned_via: r.get::<_, Option<String>>(21)?.as_deref().and_then(OwnershipSource::from_key),
        progress: r.get::<_, Option<f64>>(22)?.map(|v| v.clamp(0.0, 100.0) as u8),
        meta: r.get::<_, Option<String>>(23)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
        synced_at: r.get(24)?,
        origin: r.get::<_, Option<String>>(25)?.as_deref().and_then(Origin::from_key),
        origin_owner: r.get(26)?,
        loan_ended_at: r.get(27)?,
    }))
}

/// SteamID64 de una cuenta individual (universo público, tipo individual).
fn is_steam_id64(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656119") && s.bytes().all(|b| b.is_ascii_digit())
}

/// Regla de origen (pura, probada aparte). Devuelve el origen y el dueño de la licencia si es un préstamo.
fn classify(
    source: SourceKind,
    via: Option<&str>,
    last_owner: Option<&str>,
    user: Option<&str>,
    known_owner: Option<&str>,
) -> (Origin, Option<String>) {
    let user = user.filter(|u| is_steam_id64(u));
    match source {
        // Epic no presta juegos: lo que instala o lista su launcher es de tu cuenta.
        SourceKind::Epic => (Origin::Owned, None),
        SourceKind::Steam => {
            if via == Some("ACCOUNT_API") {
                return (Origin::Owned, None);
            }
            if let (Some(lo), Some(u)) = (last_owner, user) {
                if lo == u {
                    return (Origin::Owned, None);
                }
                if via != Some("FAMILY_API") {
                    return (Origin::FamilyShared, Some(lo.to_string()));
                }
            }
            if via == Some("FAMILY_API") {
                return (Origin::FamilyShared, known_owner.map(str::to_string).or_else(|| last_owner.map(str::to_string)));
            }
            (Origin::Unknown, None)
        }
        // Otros proveedores: solo lo instalado, sin información de licencia.
        _ => (Origin::Unknown, None),
    }
}

fn meta_json(m: &BTreeMap<String, String>) -> DbResult<Option<String>> {
    Ok(if m.is_empty() { None } else { Some(serde_json::to_string(m)?) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn detected(appid: &str, name: &str) -> DetectedGame {
        DetectedGame {
            source: SourceKind::Steam,
            source_id: appid.into(),
            name: name.into(),
            install_path: Some(format!("/steam/common/{name}")),
            install_state: InstallState::Installed,
            launch: LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
            needs_launcher: LauncherRequirement::Required,
            last_played_at: Some(100),
            size_on_disk: Some(10),
            artwork: vec![Artwork {
                kind: ArtworkKind::Cover,
                path: format!("/cache/{appid}.jpg"),
                origin: ArtworkOrigin::LocalCache,
            }],
            owned_via: OwnershipSource::LocalInstall,
            progress: None,
            meta: BTreeMap::new(),
        }
    }

    #[test]
    fn placeholder_names_do_not_overwrite_known_names() {
        let db = Database::open_in_memory().unwrap();
        let l = db.library();
        l.upsert_detected(&detected("2344520", "Diablo IV"), 1).unwrap();
        let mut unknown = detected("2344520", "App de Steam 2344520");
        unknown.install_state = InstallState::Unknown;
        unknown.meta.insert("name_placeholder".into(), "1".into());
        l.upsert_detected(&unknown, 2).unwrap();
        let g = &l.list(true).unwrap()[0];
        assert_eq!((g.name.as_str(), g.install_state), ("Diablo IV", InstallState::Unknown));
    }

    #[test]
    fn upsert_is_idempotent_and_keeps_user_choices() {
        let db = Database::open_in_memory().unwrap();
        let lib = db.library();
        let (id, inserted) = lib.upsert_detected(&detected("10", "Counter-Strike"), 1).unwrap();
        assert!(inserted);
        lib.apply_patch(
            &id,
            &GamePatch { favorite: Some(true), custom_name: Some(Some("CS 1.6".into())), ..Default::default() },
            2,
        )
        .unwrap();
        lib.set_user_artwork(&id, ArtworkKind::Hero, "/mine/hero.png").unwrap();

        let (id2, inserted2) = lib.upsert_detected(&detected("10", "Counter-Strike"), 3).unwrap();
        assert_eq!(id, id2);
        assert!(!inserted2);
        let g = lib.get(&id).unwrap();
        assert!(g.favorite);
        assert_eq!(g.name, "CS 1.6");
        assert_eq!(g.detected_name.as_deref(), Some("Counter-Strike"));
        assert_eq!(g.artwork.len(), 2, "conserva arte del usuario y refresca el de caché");
        assert_eq!(lib.list(false).unwrap().len(), 1);
    }

    const ME: &str = "76561198441672327";
    const SIS: &str = "76561198000000042";

    #[test]
    fn origin_rules() {
        use SourceKind::*;
        // Tuyo según la API de la cuenta, aunque lo instalara otro miembro.
        assert_eq!(classify(Steam, Some("ACCOUNT_API"), Some(SIS), Some(ME), None).0, Origin::Owned);
        // Manifiesto: dueño = tú → tuyo; otro → préstamo, con su SteamID.
        assert_eq!(classify(Steam, Some("LOCAL_INSTALL"), Some(ME), Some(ME), None).0, Origin::Owned);
        assert_eq!(classify(Steam, Some("LOCAL_INSTALL"), Some(SIS), Some(ME), None), (Origin::FamilyShared, Some(SIS.into())));
        // Sin saber cuál es tu cuenta, o sin dueño en el manifiesto: sin determinar (nunca «tuyo»).
        assert_eq!(classify(Steam, Some("LOCAL_INSTALL"), Some(SIS), None, None).0, Origin::Unknown);
        assert_eq!(classify(Steam, Some("LOCAL_INSTALL"), None, Some(ME), None).0, Origin::Unknown);
        // Biblioteca familiar.
        assert_eq!(classify(Steam, Some("FAMILY_API"), None, Some(ME), Some(SIS)), (Origin::FamilyShared, Some(SIS.into())));
        assert_eq!(classify(Steam, Some("FAMILY_API"), Some(ME), Some(ME), Some(SIS)).0, Origin::Owned);
        // Epic no presta juegos.
        assert_eq!(classify(Epic, Some("LOCAL_INSTALL"), None, None, None).0, Origin::Owned);
        assert!(is_steam_id64(ME) && !is_steam_id64("0") && !is_steam_id64("7656119844167232x"));
    }

    #[test]
    fn family_loans_dedupe_and_end_without_losing_history() {
        let db = Database::open_in_memory().unwrap();
        let lib = db.library();
        // Instalado por un préstamo (LastOwner = hermana).
        let mut inst = detected("10", "Prestado instalado");
        inst.meta.insert("last_owner".into(), SIS.into());
        let (a, _) = lib.upsert_detected(&inst, 1).unwrap();
        // La biblioteca familiar lista el mismo AppID y otro no instalado: una sola fila por AppID.
        let mut fam = detected("10", "Prestado instalado");
        fam.owned_via = OwnershipSource::FamilyApi;
        lib.upsert_family(&fam, Some(SIS), 2).unwrap();
        let mut other = detected("11", "Prestado no instalado");
        other.owned_via = OwnershipSource::FamilyApi;
        let (b, inserted) = lib.upsert_family(&other, Some(SIS), 2).unwrap();
        assert!(inserted);
        lib.classify_origins(SourceKind::Steam, Some(ME)).unwrap();
        let ga = lib.get(&a).unwrap();
        assert_eq!((ga.origin, ga.install_state, ga.origin_owner.as_deref()), (Some(Origin::FamilyShared), InstallState::Installed, Some(SIS)));
        let gb = lib.get(&b).unwrap();
        assert_eq!((gb.origin, gb.install_state), (Some(Origin::FamilyShared), InstallState::NotInstalled));
        assert_eq!(lib.list(true).unwrap().len(), 2);

        // El préstamo termina: el no instalado pasa a «no disponible» (no se borra) y el
        // instalado queda marcado.
        assert_eq!(lib.end_family_loans(&[], 3).unwrap(), 2);
        let gb = lib.get(&b).unwrap();
        assert_eq!((gb.install_state, gb.origin), (InstallState::Unavailable, Some(Origin::FamilyShared)));
        assert_eq!(lib.get(&a).unwrap().loan_ended_at, Some(3));

        // Vuelve a estar disponible: se recupera.
        lib.upsert_family(&other, Some(SIS), 4).unwrap();
        lib.upsert_family(&fam, Some(SIS), 4).unwrap();
        assert_eq!(lib.get(&b).unwrap().install_state, InstallState::NotInstalled);
        assert_eq!(lib.get(&a).unwrap().loan_ended_at, None);

        // Lo compras: la cuenta manda y el préstamo no lo rebaja.
        let mut bought = detected("11", "Prestado no instalado");
        bought.owned_via = OwnershipSource::AccountApi;
        lib.upsert_owned(&bought, 5).unwrap();
        lib.upsert_family(&other, Some(SIS), 6).unwrap();
        lib.classify_origins(SourceKind::Steam, Some(ME)).unwrap();
        let gb = lib.get(&b).unwrap();
        assert_eq!((gb.owned_via, gb.origin, gb.origin_owner), (Some(OwnershipSource::AccountApi), Some(Origin::Owned), None));
    }

    #[test]
    fn mark_absent_and_hidden_filter() {
        let db = Database::open_in_memory().unwrap();
        let lib = db.library();
        let (a, _) = lib.upsert_detected(&detected("1", "A"), 1).unwrap();
        let (b, _) = lib.upsert_detected(&detected("2", "B"), 1).unwrap();
        assert_eq!(lib.mark_absent(SourceKind::Steam, &["1".into()], 2).unwrap(), 1);
        assert_eq!(lib.get(&b).unwrap().install_state, InstallState::NotInstalled);
        assert_eq!(lib.get(&a).unwrap().install_state, InstallState::Installed);
        lib.apply_patch(&a, &GamePatch { hidden: Some(true), ..Default::default() }, 3).unwrap();
        assert_eq!(lib.list(false).unwrap().len(), 1);
        assert_eq!(lib.list(true).unwrap().len(), 2);
    }

    #[test]
    fn custom_game_roundtrip_and_delete() {
        let db = Database::open_in_memory().unwrap();
        let lib = db.library();
        let launch = LaunchSpec::Executable {
            path: "C:/Games/x.exe".into(),
            args: vec!["-w".into(), "a b".into()],
            working_dir: None,
        };
        let id = lib
            .insert_custom("Minecraft", &launch, Some("C:/Games"), LauncherRequirement::NotRequired, Some(SourceKind::Riot), 5)
            .unwrap();
        let g = lib.get(&id).unwrap();
        assert_eq!(g.launch, launch);
        assert_eq!(g.source, SourceKind::Custom);
        assert_eq!(g.display_source(), SourceKind::Riot);
        assert!(g.detected_name.is_none());
        lib.delete(&id).unwrap();
        assert!(matches!(lib.get(&id), Err(DbError::GameNotFound(_))));
    }

    #[test]
    fn badges_projection_is_empty_without_sessions() {
        let db = Database::open_in_memory().unwrap();
        db.library().upsert_detected(&detected("1", "A"), 1).unwrap();
        let rows = db.library().list_with_badges(false).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].1.is_none());
        assert!(db.sessions().list().unwrap().is_empty());
    }

    #[test]
    fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nova.db");
        let id = {
            let db = Database::open(&path).unwrap();
            let (id, _) = db.library().upsert_detected(&detected("7", "Persistente"), 1).unwrap();
            db.library().record_played(&id, 999).unwrap();
            db.settings().set("ui.view", "grid").unwrap();
            id
        };
        let db = Database::open(&path).unwrap();
        let g = db.library().get(&id).unwrap();
        assert_eq!(g.name, "Persistente");
        assert_eq!(g.last_played_at, Some(999));
        assert_eq!(db.settings().get("ui.view").unwrap().as_deref(), Some("grid"));
    }

    #[test]
    fn transaction_rolls_back() {
        let mut db = Database::open_in_memory().unwrap();
        let r: DbResult<()> = db.transaction(|db| {
            db.library().upsert_detected(&detected("1", "A"), 1)?;
            Err(DbError::Corrupt("forzado".into()))
        });
        assert!(r.is_err());
        assert!(db.library().list(true).unwrap().is_empty());
    }
}
