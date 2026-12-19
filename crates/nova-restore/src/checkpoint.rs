//! Almacén de checkpoints persistentes (NOVA 2.0, QR-P con adaptadores).
//!
//! Un checkpoint es un **estado guardado por un adaptador que sabe restaurarlo** (hoy:
//! RetroArch). No existe un checkpoint genérico de procesos nativos en Windows: ver
//! `docs/NOVA-2-IMPLEMENTATION-PLAN.md`. Este módulo no captura memoria de procesos; guarda,
//! valida y conserva los archivos que produce el adaptador.
//!
//! Garantías:
//!
//! - **Manifiesto** (`CheckpointManifest`) con tamaño, SHA-256, adaptador, ranura y versión.
//! - **Escritura atómica**: copia a un temporal + `rename`, después manifiesto temporal + `rename`.
//! - **Nunca se borra el último checkpoint válido antes de verificar el nuevo**: el anterior pasa
//!   a `manifest.prev.json` y solo se elimina cuando hay dos posteriores verificados.
//! - **Validación antes de restaurar** (`validate`) y **reparación** de la copia de trabajo del
//!   emulador desde la copia verificada (`repair_working_copy`).
//! - **Espacio en disco**: `has_room_for` exige el doble del tamaño + un margen.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::emulators::sha256_file;
use crate::environment::EnvironmentFingerprint;

/// Versión del formato del manifiesto. La 2 añade la huella del entorno; los manifiestos de la 1
/// siguen siendo válidos (sin huella: el entorno es desconocido, no incompatible).
pub const MANIFEST_VERSION: u32 = 2;
/// Versión más antigua que se sabe leer.
pub const OLDEST_MANIFEST_VERSION: u32 = 1;
/// Margen de disco libre que se exige además del doble del tamaño del estado.
pub const DISK_MARGIN: u64 = 256 * 1024 * 1024;

const MANIFEST: &str = "manifest.json";
const MANIFEST_PREV: &str = "manifest.prev.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointManifest {
    pub version: u32,
    pub session_id: String,
    pub game_id: Option<String>,
    pub game_name: String,
    /// Adaptador que sabe restaurarlo (`retroarch`).
    pub adapter: String,
    pub slot: u32,
    /// Nombre del archivo del estado dentro del almacén (y en la carpeta del emulador).
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub saved_at: i64,
    /// Versión de NOVA que lo escribió.
    pub nova_version: String,
    /// Juego, núcleo y emulador con los que se guardó (ver [`crate::environment`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentFingerprint>,
}

/// Por qué un checkpoint no es válido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    Missing,
    UnsupportedVersion(u32),
    SizeMismatch { expected: u64, found: u64 },
    HashMismatch,
    Unreadable(String),
}

impl Invalid {
    pub fn message(&self) -> String {
        match self {
            Self::Missing => "El estado guardado ya no existe.".into(),
            Self::UnsupportedVersion(v) => format!("El checkpoint usa un formato ({v}) que esta versión de NOVA no conoce."),
            Self::SizeMismatch { expected, found } => {
                format!("El estado guardado cambió de tamaño ({found} bytes; se esperaban {expected}): está dañado.")
            }
            Self::HashMismatch => "El contenido del estado guardado no coincide con su huella SHA-256: está dañado.".into(),
            Self::Unreadable(e) => format!("No se pudo leer el estado guardado: {e}"),
        }
    }
}

/// ¿Cabe un estado de `bytes` con `free` bytes libres? (doble del tamaño + margen).
pub fn has_room_for(bytes: u64, free: u64) -> bool {
    free >= bytes.saturating_mul(2).saturating_add(DISK_MARGIN)
}

/// Almacén de una sesión: `<datos>/checkpoints/<sesión>/`.
pub struct CheckpointStore {
    dir: PathBuf,
}

impl CheckpointStore {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn state_path(&self, m: &CheckpointManifest) -> PathBuf {
        self.dir.join(&m.file)
    }

    /// Comprueba el archivo del almacén contra su manifiesto.
    pub fn validate(&self, m: &CheckpointManifest) -> Result<(), Invalid> {
        validate_file(&self.state_path(m), m)
    }

    fn read_manifest(&self, name: &str) -> Option<CheckpointManifest> {
        let raw = fs::read_to_string(self.dir.join(name)).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Manifiesto actual **sin** comprobar el archivo (para mostrar información; antes de restaurar
    /// se usa [`Self::latest_valid`]).
    pub fn manifest(&self) -> Option<CheckpointManifest> {
        self.read_manifest(MANIFEST)
    }

    /// El checkpoint válido más reciente: el actual o, si está dañado, el anterior.
    pub fn latest_valid(&self) -> Option<CheckpointManifest> {
        [MANIFEST, MANIFEST_PREV].into_iter().filter_map(|n| self.read_manifest(n)).find(|m| self.validate(m).is_ok())
    }

    /// Guarda una copia verificada de `source` (el archivo que escribió el adaptador).
    /// `m.bytes`/`m.sha256` deben describir `source`; si no coinciden, no se guarda nada.
    pub fn commit(&self, source: &Path, m: &CheckpointManifest) -> io::Result<CheckpointManifest> {
        if m.version != MANIFEST_VERSION {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "versión de manifiesto no soportada"));
        }
        validate_file(source, m).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.message()))?;
        fs::create_dir_all(&self.dir)?;
        // 1. Copia del estado: temporal + rename (atómico en el mismo volumen).
        let final_path = self.state_path(m);
        let tmp = self.dir.join(format!(".{}.tmp", m.file));
        fs::copy(source, &tmp)?;
        // En disco de verdad antes de publicarlo: un corte de luz no debe dejar un manifiesto que
        // apunte a datos que solo estaban en la caché de Windows.
        fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        if let Err(e) = validate_file(&tmp, m) {
            let _ = fs::remove_file(&tmp);
            return Err(io::Error::new(io::ErrorKind::InvalidData, e.message()));
        }
        // Un archivo con el mismo nombre de un checkpoint anterior se conserva aparte hasta que el
        // nuevo manifiesto esté escrito.
        let previous = self.read_manifest(MANIFEST);
        if final_path.exists() && previous.as_ref().is_some_and(|p| p.file == m.file && p.sha256 != m.sha256) {
            // Mismo nombre, contenido distinto: el anterior se renombra para no perderlo.
            let kept = format!("{}.{}", m.file, previous.as_ref().map(|p| p.saved_at).unwrap_or_default());
            fs::rename(&final_path, self.dir.join(&kept))?;
            if let Some(mut p) = previous.clone() {
                p.file = kept;
                write_atomic(&self.dir.join(MANIFEST), &p)?;
            }
        }
        fs::rename(&tmp, &final_path)?;
        // 2. Manifiestos: el actual pasa a anterior; el nuevo se escribe de forma atómica.
        let previous = self.read_manifest(MANIFEST);
        let older = self.read_manifest(MANIFEST_PREV);
        if let Some(p) = &previous {
            if self.validate(p).is_ok() && p.sha256 != m.sha256 {
                write_atomic(&self.dir.join(MANIFEST_PREV), p)?;
            }
        }
        write_atomic(&self.dir.join(MANIFEST), m)?;
        // 3. Solo ahora, con el nuevo verificado y el anterior conservado, se borra el más antiguo.
        if let Some(o) = older {
            let keep: Vec<String> = [Some(m.file.clone()), previous.map(|p| p.file)].into_iter().flatten().collect();
            if !keep.contains(&o.file) {
                let _ = fs::remove_file(self.dir.join(&o.file));
            }
        }
        Ok(m.clone())
    }

    /// Si la copia de trabajo del emulador falta o está dañada, la repone desde el almacén.
    /// Devuelve `true` si hubo que repararla.
    pub fn repair_working_copy(&self, m: &CheckpointManifest, working: &Path) -> Result<bool, Invalid> {
        if validate_file(working, m).is_ok() {
            return Ok(false);
        }
        self.validate(m)?;
        if let Some(parent) = working.parent() {
            fs::create_dir_all(parent).map_err(|e| Invalid::Unreadable(e.to_string()))?;
        }
        let tmp = working.with_extension("nova-repair.tmp");
        fs::copy(self.state_path(m), &tmp).map_err(|e| Invalid::Unreadable(e.to_string()))?;
        fs::rename(&tmp, working).map_err(|e| Invalid::Unreadable(e.to_string()))?;
        validate_file(working, m)?;
        Ok(true)
    }

    /// Borra el almacén de la sesión (al descartarla).
    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn validate_file(path: &Path, m: &CheckpointManifest) -> Result<(), Invalid> {
    if !(OLDEST_MANIFEST_VERSION..=MANIFEST_VERSION).contains(&m.version) {
        return Err(Invalid::UnsupportedVersion(m.version));
    }
    let meta = fs::metadata(path).map_err(|_| Invalid::Missing)?;
    if meta.len() != m.bytes {
        return Err(Invalid::SizeMismatch { expected: m.bytes, found: meta.len() });
    }
    let h = sha256_file(path).map_err(|e| Invalid::Unreadable(e.to_string()))?;
    if h != m.sha256 {
        return Err(Invalid::HashMismatch);
    }
    Ok(())
}

fn write_atomic(path: &Path, m: &CheckpointManifest) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(m).map_err(io::Error::other)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_for(path: &Path, file: &str, at: i64) -> CheckpointManifest {
        CheckpointManifest {
            version: MANIFEST_VERSION,
            session_id: "s1".into(),
            game_id: Some("g1".into()),
            game_name: "Juego".into(),
            adapter: "retroarch".into(),
            slot: 0,
            file: file.into(),
            bytes: fs::metadata(path).unwrap().len(),
            sha256: sha256_file(path).unwrap(),
            saved_at: at,
            nova_version: "test".into(),
            environment: None,
        }
    }

    #[test]
    fn manifests_from_previous_versions_stay_valid() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("a.state"), b"hola").unwrap();
        let sha = sha256_file(&store.dir().join("a.state")).unwrap();
        // Tal como lo escribía la versión 1: sin «environment».
        let v1 = format!(
            r#"{{"version":1,"session_id":"s","game_id":null,"game_name":"J","adapter":"retroarch","slot":0,"file":"a.state","bytes":4,"sha256":"{sha}","saved_at":1,"nova_version":"2.0"}}"#
        );
        fs::write(store.dir().join(MANIFEST), v1).unwrap();
        let m = store.latest_valid().expect("el formato anterior se sigue leyendo");
        assert!(m.environment.is_none());
        // Un formato futuro no se interpreta a ciegas.
        let future = fs::read_to_string(store.dir().join(MANIFEST)).unwrap().replace("\"version\":1", "\"version\":99");
        fs::write(store.dir().join(MANIFEST), future).unwrap();
        assert!(store.latest_valid().is_none());
        assert_eq!(store.validate(&store.manifest().unwrap()), Err(Invalid::UnsupportedVersion(99)));
    }

    #[test]
    fn commit_validates_and_keeps_the_previous_checkpoint() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        let src = t.path().join("game.state0");
        fs::write(&src, b"estado-1").unwrap();
        let m1 = store.commit(&src, &manifest_for(&src, "game.state0", 1)).unwrap();
        assert_eq!(store.latest_valid().unwrap(), m1);

        fs::write(&src, b"estado-2 mas largo").unwrap();
        let m2 = store.commit(&src, &manifest_for(&src, "game.state0", 2)).unwrap();
        assert_eq!(store.latest_valid().unwrap(), m2);
        // El anterior sigue disponible y válido (renombrado porque compartía nombre).
        let prev: CheckpointManifest = serde_json::from_str(&fs::read_to_string(store.dir().join(MANIFEST_PREV)).unwrap()).unwrap();
        assert!(store.validate(&prev).is_ok());
        assert_eq!(prev.saved_at, 1);
    }

    #[test]
    fn corrupt_latest_falls_back_to_previous_valid() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        let (a, b) = (t.path().join("a.state"), t.path().join("b.state"));
        fs::write(&a, b"AAAA").unwrap();
        fs::write(&b, b"BBBBBB").unwrap();
        store.commit(&a, &manifest_for(&a, "a.state", 1)).unwrap();
        let mb = store.commit(&b, &manifest_for(&b, "b.state", 2)).unwrap();
        // Se daña el más reciente.
        fs::write(store.dir().join(&mb.file), b"BBBBBX").unwrap();
        assert_eq!(store.validate(&mb), Err(Invalid::HashMismatch));
        assert_eq!(store.latest_valid().unwrap().file, "a.state");
    }

    #[test]
    fn refuses_to_commit_a_source_that_does_not_match_its_manifest() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        let src = t.path().join("x.state");
        fs::write(&src, b"hola").unwrap();
        let mut m = manifest_for(&src, "x.state", 1);
        m.sha256 = "0".repeat(64);
        assert!(store.commit(&src, &m).is_err());
        assert!(store.latest_valid().is_none(), "no queda nada a medias");
    }

    #[test]
    fn oldest_is_deleted_only_after_two_newer_verified_checkpoints() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        let mut files = Vec::new();
        for i in 1..=3 {
            let src = t.path().join(format!("s{i}.state"));
            fs::write(&src, format!("estado {i}")).unwrap();
            store.commit(&src, &manifest_for(&src, &format!("s{i}.state"), i)).unwrap();
            files.push(store.dir().join(format!("s{i}.state")));
            if i == 2 {
                assert!(files[0].exists(), "con dos checkpoints se conservan ambos");
            }
        }
        assert!(!files[0].exists(), "el más antiguo se borra tras verificar el tercero");
        assert!(files[1].exists() && files[2].exists());
    }

    #[test]
    fn repairs_a_damaged_working_copy_from_the_store() {
        let t = tempfile::tempdir().unwrap();
        let store = CheckpointStore::at(t.path().join("store"));
        let working = t.path().join("emu").join("game.state0");
        fs::create_dir_all(working.parent().unwrap()).unwrap();
        fs::write(&working, b"estado bueno").unwrap();
        let m = store.commit(&working, &manifest_for(&working, "game.state0", 1)).unwrap();
        assert_eq!(store.repair_working_copy(&m, &working), Ok(false));
        fs::write(&working, b"basura").unwrap();
        assert_eq!(store.repair_working_copy(&m, &working), Ok(true));
        assert_eq!(fs::read(&working).unwrap(), b"estado bueno");
        fs::remove_file(&working).unwrap();
        assert_eq!(store.repair_working_copy(&m, &working), Ok(true));
    }

    #[test]
    fn disk_space_rule() {
        assert!(has_room_for(100, 200 + DISK_MARGIN));
        assert!(!has_room_for(100, 199 + DISK_MARGIN));
    }
}
