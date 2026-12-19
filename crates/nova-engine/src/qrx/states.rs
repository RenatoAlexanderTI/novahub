//! Estados guardados de emulador (QRE): con nombre, automáticos y copias de seguridad.
//!
//! El estado que se guarda al suspender pertenece a la sesión y hay uno. Estos son independientes:
//! sobreviven a la sesión, se guardan sin cerrar el juego y se pueden restaurar más tarde. Cada uno
//! vive en `<datos>/states/<id>/` con el mismo almacén verificado que los checkpoints.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nova_core::library::GameId;
use nova_core::sessions::{Checkpoint, Session, SessionId, SessionState, SessionTier};
use nova_database::qrx::SavedStateRow;
use nova_database::sessions::SessionRepo;
use nova_ipc::{ApiError, Event};
use nova_restore::checkpoint::{CheckpointManifest, CheckpointStore, MANIFEST_VERSION};
use nova_restore::emulators::{self, SavedState};
use nova_restore::environment;
use serde_json::json;

use super::env_error;
use crate::quick_resume::{blocking, commit_checkpoint};
use crate::{now, to_json, ApiResult, Engine};

/// Minutos entre guardados automáticos (`0` o ausente = desactivado).
const SETTING_AUTOSAVE: &str = "qre.autosave_minutes";
const AUTOSAVE_CHOICES: [u32; 6] = [0, 5, 10, 15, 30, 60];
const KEEP_AUTO: usize = 3;
const KEEP_BACKUP: usize = 5;
const SAVE_TIMEOUT: Duration = Duration::from_secs(15);

fn clean_name(name: &str) -> Result<String, ApiError> {
    let n: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(60).collect();
    if n.is_empty() {
        return Err(ApiError::new("INVALID_INPUT", "Escribe un nombre para el estado."));
    }
    Ok(n)
}

/// Ruta relativa sin «..» ni unidades: lo que venga de la base de datos no puede salir de la carpeta.
fn safe_relative(p: &str) -> Option<PathBuf> {
    let p = Path::new(p);
    (p.components().count() > 0 && p.components().all(|c| matches!(c, Component::Normal(_)))).then(|| p.to_path_buf())
}

fn state_row(
    id: String,
    s: &Session,
    name: String,
    kind: &str,
    adapter: &str,
    saved: &SavedState,
    root: &Path,
) -> Result<SavedStateRow, ApiError> {
    let rel = Path::new(&saved.path)
        .strip_prefix(root)
        .ok()
        .and_then(|r| r.to_str())
        .ok_or_else(|| ApiError::new("INTERNAL", "El emulador guardó el estado fuera de la carpeta de la sesión."))?;
    Ok(SavedStateRow {
        id,
        game_id: s.game_id.clone(),
        game_name: s.game_name.clone(),
        name,
        kind: kind.into(),
        adapter: adapter.into(),
        rel_path: rel.into(),
        bytes: saved.size,
        sha256: saved.sha256.clone(),
        slot: saved.slot,
        created_at: saved.saved_at,
    })
}

impl Engine {
    fn state_store(&self, id: &str) -> CheckpointStore {
        CheckpointStore::at(self.dirs.root.join("states").join(id))
    }

    fn find_state(&self, id: &str) -> Result<SavedStateRow, ApiError> {
        self.with_db(|db| db.qrx().state(id))?.ok_or_else(|| ApiError::new("NOT_FOUND", "Ese estado guardado ya no existe."))
    }

    fn states_changed(&self, game: Option<&GameId>) {
        if let Some(g) = game {
            self.emit(Event::QrxChanged { game_id: g.to_string() });
        }
    }

    /// Guarda un estado con nombre sin cerrar el juego.
    pub(crate) async fn state_save(self: &Arc<Self>, session: SessionId, name: &str) -> ApiResult {
        let name = clean_name(name)?;
        let _op = self.qr_op.lock().await;
        let s = self.load_session(&session)?;
        to_json(self.capture_state(&s, name, "NAMED").await?)
    }

    async fn capture_state(self: &Arc<Self>, s: &Session, name: String, kind: &str) -> Result<SavedStateRow, ApiError> {
        if s.tier != SessionTier::QrE {
            return Err(ApiError::new(
                "UNSUPPORTED",
                format!(
                    "{} no se abre con un emulador compatible: Windows no permite guardar en disco la partida de un juego normal.",
                    s.game_name
                ),
            ));
        }
        if s.state != SessionState::Running {
            return Err(ApiError::new("INVALID_STATE", format!("Abre o reanuda {} para guardar un estado.", s.game_name)));
        }
        let (adapter, profile) = self.emu_of(s)?;
        let (dir, id) = (self.session_dir(&s.id), SessionRepo::new_id().to_string());
        let store = self.state_store(&id);
        let (sid, gid, gname, aid) = (s.id.to_string(), s.game_id.as_ref().map(|g| g.to_string()), s.game_name.clone(), adapter.id());
        let root = dir.clone();
        let saved = blocking(move || {
            let saved = adapter.save_state(&profile, &dir, SAVE_TIMEOUT)?;
            emulators::verify_state(&saved)?;
            let env = super::capture_environment(&profile);
            commit_checkpoint(&store, &saved, sid, gid, gname, aid, env)?;
            Ok::<_, String>(saved)
        })
        .await?
        .map_err(|e| ApiError::new("QRE_SAVE_FAILED", format!("No se pudo guardar el estado: {e}")))?;
        let row = state_row(id, s, name, kind, aid, &saved, &root)?;
        self.with_db(|db| db.qrx().insert_state(&row))?;
        let note = format!("Estado «{}» guardado y verificado.", row.name);
        self.with_db(|db| db.sessions().event(&s.id, None, None, Some(&note), now()))?;
        tracing::info!(session = %s.id, state = %row.id, kind, bytes = row.bytes, "estado guardado");
        self.states_changed(row.game_id.as_ref());
        Ok(row)
    }

    pub(crate) fn state_rename(&self, id: &str, name: &str) -> ApiResult {
        let name = clean_name(name)?;
        let row = self.find_state(id)?;
        self.with_db(|db| db.qrx().rename_state(id, &name))?;
        self.states_changed(row.game_id.as_ref());
        to_json(self.find_state(id)?)
    }

    pub(crate) async fn state_delete(&self, id: &str, confirm: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let row = self.find_state(id)?;
        if !confirm {
            return Err(ApiError::new(
                "CONFIRM_STATE_DELETE",
                format!("Se borrará el estado «{}» de {}. No se puede deshacer.", row.name, row.game_name),
            ));
        }
        self.drop_state(&row)?;
        self.states_changed(row.game_id.as_ref());
        Ok(json!({ "deleted": true }))
    }

    fn drop_state(&self, row: &SavedStateRow) -> Result<(), ApiError> {
        self.state_store(&row.id).remove().map_err(|e| ApiError::new("IO", format!("No se pudo borrar el estado: {e}")))?;
        self.with_db(|db| db.qrx().delete_state(&row.id))
    }

    /// Borra los más antiguos de un tipo. Nunca toca los que guardó el usuario con nombre.
    pub(super) fn prune_states(&self, game: &GameId, kind: &str, keep: usize) {
        let all = self.with_db(|db| db.qrx().states(game)).unwrap_or_default();
        for row in all.iter().filter(|r| r.kind == kind).skip(keep) {
            if let Err(e) = self.drop_state(row) {
                tracing::warn!(state = %row.id, error = %e.message, "no se pudo borrar un estado automático antiguo");
            }
        }
    }

    /// Abre el juego con un estado guardado.
    ///
    /// Orden: se comprueba todo (archivo, entorno, emulador) antes de tocar nada; si la partida tiene
    /// otro estado al que volver, se copia aparte; y solo entonces se abre el emulador.
    pub(crate) async fn state_restore(self: &Arc<Self>, id: &str, accept: bool) -> ApiResult {
        let _op = self.qr_op.lock().await;
        let row = self.find_state(id)?;
        let s = self.prepare_restore(&row, accept).await?;
        let game = s.game_id.clone();
        if accept {
            self.remember_accepted(&s);
        }
        let r = self.restore_qre_locked(s).await;
        if let (Ok(_), Some(g)) = (&r, &game) {
            self.with_db(|db| db.library().record_played(g, now()))?;
            self.prune_states(g, "BACKUP", KEEP_BACKUP);
        }
        self.states_changed(game.as_ref());
        r
    }

    /// Deja una sesión `SAVED` lista para restaurarse con este estado. No abre nada.
    pub(super) async fn prepare_restore(self: &Arc<Self>, row: &SavedStateRow, accept: bool) -> Result<Session, ApiError> {
        let g = match &row.game_id {
            Some(g) => self.with_db(|db| db.library().get(g))?,
            None => return Err(ApiError::new("NOT_FOUND", "El juego de este estado ya no está en la biblioteca.")),
        };
        let live = self.with_db(|db| db.sessions().live_for_game(&g.id))?;
        if live.as_ref().is_some_and(|s| s.state != SessionState::Saved) {
            return Err(ApiError::new("INVALID_STATE", format!("{} está abierto. Ciérralo antes de cargar otro estado.", g.name)));
        }
        let (adapter, profile) = emulators::detect(&g.launch)
            .filter(|(a, _)| a.id() == row.adapter)
            .ok_or_else(|| ApiError::new("UNSUPPORTED", format!("{} ya no se abre con el emulador de este estado.", g.name)))?;
        adapter.readiness(&profile).map_err(|e| ApiError::new("QRE_NOT_READY", e))?;

        let (store, sha, p) = (self.state_store(&row.id), row.sha256.clone(), profile.clone());
        let (manifest, changes) = blocking(move || {
            let m = store.latest_valid().filter(|m| m.sha256 == sha)?;
            let c = m.environment.as_ref().map(|e| environment::compare(e, &p)).unwrap_or_default();
            Some((m, c))
        })
        .await?
        .ok_or_else(|| ApiError::new("CHECKPOINT_CORRUPT", format!("El estado «{}» está dañado o incompleto. No se cargará.", row.name)))?;
        env_error(&changes, accept)?;
        let rel = safe_relative(&row.rel_path).ok_or_else(|| ApiError::new("INTERNAL", "La ruta del estado no es válida."))?;

        let reuse = live.is_some();
        let mut s = match live {
            Some(s) => {
                self.backup_session_checkpoint(&s).await?;
                s
            }
            None => {
                let mut s = Session::new(SessionRepo::new_id(), g.id.clone(), g.name.clone(), SessionTier::QrE, now());
                s.state = SessionState::Saved;
                s
            }
        };
        let path = self.session_dir(&s.id).join(rel);
        s.install_path = g.install_path.clone();
        s.boot_time = Some(self.platform.boot_time());
        s.emu_json = serde_json::to_string(&profile).ok();
        s.captured_at = Some(row.created_at);
        s.detail = None;
        s.checkpoint = Some(Checkpoint {
            path: path.display().to_string(),
            bytes: row.bytes,
            sha256: row.sha256.clone(),
            slot: row.slot,
            saved_at: row.created_at,
        });
        let (from, to) = (self.state_store(&row.id), self.checkpoint_store(&s.id));
        let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let own = CheckpointManifest { version: MANIFEST_VERSION, session_id: s.id.to_string(), file, ..manifest.clone() };
        blocking(move || {
            from.repair_working_copy(&manifest, &path).map_err(|e| e.message())?;
            to.commit(&path, &own).map_err(|e| e.to_string())
        })
        .await?
        .map_err(|e| ApiError::new("IO", format!("No se pudo preparar el estado: {e}")))?;
        if reuse {
            self.store(&s, Some(s.state), Some(&format!("Estado «{}» elegido para continuar", row.name)))?;
        } else {
            self.with_db(|db| db.sessions().insert(&s))?;
            self.refresh_live_count();
        }
        Ok(s)
    }

    /// Copia aparte el estado de una partida guardada antes de sustituirlo por otro.
    async fn backup_session_checkpoint(self: &Arc<Self>, s: &Session) -> Result<(), ApiError> {
        let Some(c) = &s.checkpoint else { return Ok(()) };
        let saved = SavedState { path: c.path.clone(), slot: c.slot, size: c.bytes, sha256: c.sha256.clone(), saved_at: c.saved_at };
        let id = SessionRepo::new_id().to_string();
        let aid = self.emu_of(s)?.0.id();
        let row = state_row(id.clone(), s, "Partida anterior".into(), "BACKUP", aid, &saved, &self.session_dir(&s.id))?;
        let (own, store) = (self.checkpoint_store(&s.id), self.state_store(&id));
        let (sid, gid, gname) = (s.id.to_string(), s.game_id.as_ref().map(|g| g.to_string()), s.game_name.clone());
        blocking(move || {
            let m = own.latest_valid().filter(|m| m.sha256 == saved.sha256);
            if let Some(m) = &m {
                let _ = own.repair_working_copy(m, Path::new(&saved.path));
            }
            commit_checkpoint(&store, &saved, sid, gid, gname, aid, m.and_then(|m| m.environment))
        })
        .await?
        .map_err(|e| ApiError::new("IO", format!("No se pudo hacer una copia de la partida actual ({e}). No se ha cambiado nada.")))?;
        self.with_db(|db| db.qrx().insert_state(&row))
    }

    // ------------------------------------------------------------ guardado automático

    pub(crate) fn autosave_minutes(&self) -> u32 {
        self.with_db(|db| db.settings().get(SETTING_AUTOSAVE)).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub(crate) fn set_autosave(&self, minutes: u32) -> ApiResult {
        if !AUTOSAVE_CHOICES.contains(&minutes) {
            return Err(ApiError::new("INVALID_INPUT", "Elige 5, 10, 15, 30 o 60 minutos, o desactívalo."));
        }
        self.with_db(|db| db.settings().set(SETTING_AUTOSAVE, &minutes.to_string()))?;
        Ok(json!({ "autosave_minutes": minutes }))
    }

    /// Desde el vigilante: guarda los juegos de emulador en marcha a los que les toca.
    pub(crate) fn autosave_tick(self: &Arc<Self>, live: &[Session]) {
        let emulated: Vec<&Session> = live.iter().filter(|s| s.tier == SessionTier::QrE && s.state == SessionState::Running).collect();
        let minutes = if emulated.is_empty() { 0 } else { self.autosave_minutes() };
        let due: Vec<SessionId> = {
            let Ok(mut last) = self.qrx.autosave.lock() else { return };
            last.retain(|id, _| minutes > 0 && emulated.iter().any(|s| &s.id == id));
            if minutes == 0 {
                return;
            }
            emulated
                .iter()
                .filter(|s| {
                    // La cuenta empieza cuando se ve el juego en marcha por primera vez.
                    let t = last.entry(s.id.clone()).or_insert_with(now);
                    let hit = now() - *t >= i64::from(minutes) * 60;
                    if hit {
                        *t = now();
                    }
                    hit
                })
                .map(|s| s.id.clone())
                .collect()
        };
        for id in due {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let _op = me.qr_op.lock().await;
                let Ok(s) = me.load_session(&id) else { return };
                if s.state != SessionState::Running {
                    return;
                }
                match me.capture_state(&s, "Guardado automático".into(), "AUTO").await {
                    Ok(_) => {
                        if let Some(g) = &s.game_id {
                            me.prune_states(g, "AUTO", KEEP_AUTO);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(session = %id, error = %e.message, "guardado automático");
                        let note = format!("Guardado automático: {}", e.message);
                        let _ = me.with_db(|db| db.sessions().event(&id, None, None, Some(&note), now()));
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn names_and_paths_are_sanitized() {
        assert_eq!(clean_name("  Antes\n del jefe ").unwrap(), "Antes del jefe");
        assert!(clean_name(" \t ").is_err());
        assert_eq!(clean_name(&"x".repeat(200)).unwrap().len(), 60);
        assert!(safe_relative("nestopia/juego.state1").is_some());
        for bad in ["../fuera", "a/../../b", "/raiz", ""] {
            assert!(safe_relative(bad).is_none(), "{bad}");
        }
    }
}
