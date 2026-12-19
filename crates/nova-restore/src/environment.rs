//! Huella del entorno de un estado guardado (QRE).
//!
//! Un estado guardado solo tiene sentido con el mismo juego y con un emulador que entienda su
//! formato. Que el archivo esté íntegro (SHA-256) no lo garantiza: el usuario pudo actualizar el
//! núcleo, cambiar el ejecutable o sustituir el juego por otra revisión. La huella se guarda junto
//! al estado y se compara **antes** de cargarlo.
//!
//! | Qué cambió | Consecuencia |
//! |---|---|
//! | El juego | No se carga: el estado pertenece a otro contenido |
//! | El núcleo (RetroArch) o PCSX2 | Se pide confirmación: el formato depende de su versión |
//! | RetroArch o ajustes relevantes | Se avisa |

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::emulators::{pcsx2, retroarch, sha256_file, EmuProfile};

/// Hasta este tamaño se calcula la huella del archivo completo. Las imágenes de disco (varios GB)
/// se muestrean: leerlas enteras retrasaría el guardado muchos segundos.
pub const FULL_HASH_LIMIT: u64 = 64 * 1024 * 1024;
const SAMPLE: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub path: String,
    pub bytes: u64,
    /// Fecha de modificación (ms Unix): solo sirve para no recalcular la huella si nada cambió.
    pub modified_ms: i64,
    pub sha256: String,
    /// `true`: la huella cubre el principio, el centro y el final del archivo, no todo.
    #[serde(default)]
    pub sampled: bool,
    /// Versión declarada en el ejecutable (Windows), solo para explicarla.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentFingerprint {
    pub adapter: String,
    pub emulator: FileIdentity,
    #[serde(default)]
    pub core: Option<FileIdentity>,
    #[serde(default)]
    pub content: Option<FileIdentity>,
    /// Ajustes del emulador que pueden afectar a la carga (no toda su configuración).
    #[serde(default)]
    pub config: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Severity {
    Notice,
    /// Se puede cargar si el usuario lo acepta.
    Confirm,
    /// No se carga.
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentChange {
    /// `CONTENT`, `CORE`, `EMULATOR` o `CONFIG`.
    pub what: String,
    pub severity: Severity,
    pub message: String,
}

fn modified_ms(m: &fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Huella de un archivo: completa hasta [`FULL_HASH_LIMIT`]; por muestras si es mayor.
pub fn hash_content(path: &Path, bytes: u64) -> std::io::Result<(String, bool)> {
    if bytes <= FULL_HASH_LIMIT {
        return sha256_file(path).map(|h| (h, false));
    }
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    h.update(bytes.to_le_bytes());
    for at in [0, bytes / 2 - SAMPLE / 2, bytes - SAMPLE] {
        f.seek(SeekFrom::Start(at))?;
        let mut buf = Vec::with_capacity(SAMPLE as usize);
        (&mut f).take(SAMPLE).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), true))
}

pub fn identify(path: &Path) -> std::io::Result<FileIdentity> {
    let m = fs::metadata(path)?;
    let (sha256, sampled) = hash_content(path, m.len())?;
    Ok(FileIdentity {
        path: path.display().to_string(),
        bytes: m.len(),
        modified_ms: modified_ms(&m),
        sha256,
        sampled,
        version: file_version(path),
    })
}

#[cfg(windows)]
fn file_version(path: &Path) -> Option<String> {
    crate::win::file_version(path)
}

#[cfg(not(windows))]
fn file_version(_path: &Path) -> Option<String> {
    None
}

/// Archivos y ajustes que componen el entorno de un perfil.
struct Parts {
    emulator: PathBuf,
    core: Option<PathBuf>,
    content: Option<PathBuf>,
    config: BTreeMap<String, String>,
}

fn parts(p: &EmuProfile) -> Parts {
    let cfg = p.config_path.as_ref().and_then(|c| fs::read_to_string(c).ok()).unwrap_or_default();
    let mut config = BTreeMap::new();
    let mut core = None;
    if p.adapter == "retroarch" {
        core = retroarch::core_path(p);
        // Carpeta de BIOS y modo «hardcore» de logros (RetroArch no carga estados con él activo).
        for k in ["system_directory", "cheevos_enable", "cheevos_hardcore_mode_enable"] {
            if let Some(v) = retroarch::cfg_value(&cfg, k) {
                config.insert(k.to_string(), v);
            }
        }
    } else if p.adapter == "pcsx2" {
        for (section, k) in [("Filenames", "BIOS"), ("Achievements", "Enabled"), ("Achievements", "ChallengeMode")] {
            if let Some(v) = pcsx2::ini_value(&cfg, section, k) {
                config.insert(format!("{section}/{k}"), v);
            }
        }
    }
    Parts { emulator: PathBuf::from(&p.exe), core, content: p.content.as_ref().map(PathBuf::from), config }
}

/// Sello barato del entorno (tamaño y fecha de cada archivo): si no cambia, tampoco el resultado de
/// [`compare`]. No sustituye a la huella.
pub fn stamp(p: &EmuProfile) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let files = [
        Some(PathBuf::from(&p.exe)),
        retroarch::core_path(p),
        p.content.as_ref().map(PathBuf::from),
        p.config_path.as_ref().map(PathBuf::from),
    ];
    for f in files.into_iter().flatten() {
        let m = fs::metadata(&f).ok();
        (f, m.as_ref().map(|m| m.len()), m.as_ref().map(modified_ms)).hash(&mut h);
    }
    h.finish()
}

/// Toma la huella del entorno actual.
pub fn capture(p: &EmuProfile) -> Result<EnvironmentFingerprint, String> {
    let x = parts(p);
    let id = |f: &Path| identify(f).map_err(|e| format!("no se pudo leer {}: {e}", f.display()));
    Ok(EnvironmentFingerprint {
        adapter: p.adapter.clone(),
        emulator: id(&x.emulator)?,
        core: x.core.as_deref().map(id).transpose()?,
        content: x.content.as_deref().map(id).transpose()?,
        config: x.config,
    })
}

/// ¿Es el mismo archivo? Con igual tamaño y fecha no se vuelve a calcular la huella.
fn same_file(then: &FileIdentity, now: &Path) -> Result<bool, String> {
    let m = fs::metadata(now).map_err(|_| format!("No se encuentra {}.", now.display()))?;
    if m.len() != then.bytes {
        return Ok(false);
    }
    if modified_ms(&m) == then.modified_ms && now == Path::new(&then.path) {
        return Ok(true);
    }
    hash_content(now, m.len()).map(|(h, _)| h == then.sha256).map_err(|e| format!("No se pudo leer {}: {e}", now.display()))
}

/// Compara la huella guardada con el entorno actual. Vacío = nada relevante cambió.
pub fn compare(then: &EnvironmentFingerprint, p: &EmuProfile) -> Vec<EnvironmentChange> {
    let x = parts(p);
    let mut out = Vec::new();
    let mut push = |what: &str, severity, message: String| out.push(EnvironmentChange { what: what.into(), severity, message });
    match (&then.content, &x.content) {
        (Some(a), Some(b)) => match same_file(a, b) {
            Ok(true) => {}
            Ok(false) => {
                push("CONTENT", Severity::Block, "El archivo del juego ya no es el mismo con el que se guardó este estado.".into())
            }
            Err(e) => push("CONTENT", Severity::Block, e),
        },
        (Some(_), None) => push("CONTENT", Severity::Block, "El acceso ya no indica qué juego cargar.".into()),
        _ => {}
    }
    match (&then.core, &x.core) {
        (Some(a), Some(b)) => {
            let other = Path::new(&a.path).file_name() != b.file_name();
            match same_file(a, b) {
                Ok(true) => {}
                _ if other => push("CORE", Severity::Block, "El juego se abre ahora con otro núcleo: no puede leer este estado.".into()),
                Ok(false) => push(
                    "CORE",
                    Severity::Confirm,
                    "El núcleo del emulador cambió (¿se actualizó?). Puede que no entienda este estado.".into(),
                ),
                Err(e) => push("CORE", Severity::Block, e),
            }
        }
        (Some(_), None) => push("CORE", Severity::Block, "No se encuentra el núcleo con el que se guardó este estado.".into()),
        _ => {}
    }
    match same_file(&then.emulator, &x.emulator) {
        Ok(true) => {}
        Ok(false) => {
            let now = file_version(&x.emulator);
            let versions = match (&then.emulator.version, &now) {
                (Some(a), Some(b)) if a != b => format!(" ({a} → {b})"),
                _ => String::new(),
            };
            // En PCSX2 el formato del estado lo decide el propio programa; en RetroArch, el núcleo.
            if then.adapter == "pcsx2" {
                push("EMULATOR", Severity::Confirm, format!("PCSX2 cambió desde que se guardó{versions}. Puede que rechace este estado."));
            } else {
                push("EMULATOR", Severity::Notice, format!("El emulador cambió desde que se guardó{versions}."));
            }
        }
        Err(e) => push("EMULATOR", Severity::Block, e),
    }
    let changed: Vec<&str> =
        then.config.keys().chain(x.config.keys()).filter(|k| then.config.get(*k) != x.config.get(*k)).map(String::as_str).collect();
    if !changed.is_empty() {
        let mut names = changed;
        names.sort_unstable();
        names.dedup();
        push("CONFIG", Severity::Notice, format!("Cambió la configuración del emulador ({}).", names.join(", ")));
    }
    out
}

pub fn worst(changes: &[EnvironmentChange]) -> Option<Severity> {
    changes.iter().map(|c| c.severity).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(root: &Path) -> EmuProfile {
        fs::create_dir_all(root.join("cores")).unwrap();
        for (f, b) in [("retroarch.exe", "exe-1"), ("cores/nes.dll", "core-1"), ("juego.nes", "rom-1")] {
            fs::write(root.join(f), b).unwrap();
        }
        fs::write(root.join("retroarch.cfg"), "system_directory = \"bios\"\nvideo_scale = \"3\"\n").unwrap();
        EmuProfile {
            adapter: "retroarch".into(),
            exe: root.join("retroarch.exe").display().to_string(),
            base_args: vec![],
            working_dir: None,
            content: Some(root.join("juego.nes").display().to_string()),
            config_path: Some(root.join("retroarch.cfg").display().to_string()),
            command_port: 55355,
            commands_enabled: true,
            core: Some(root.join("cores/nes.dll").display().to_string()),
            user_appendconfig: None,
        }
    }

    #[test]
    fn an_untouched_environment_has_no_changes() {
        let t = tempfile::tempdir().unwrap();
        let p = setup(t.path());
        let f = capture(&p).unwrap();
        assert!(compare(&f, &p).is_empty());
        // Un ajuste que no afecta al estado no genera avisos; tampoco copiar el mismo archivo.
        fs::write(t.path().join("retroarch.cfg"), "system_directory = \"bios\"\nvideo_scale = \"5\"\n").unwrap();
        fs::write(t.path().join("juego.nes"), "rom-1").unwrap();
        assert!(compare(&f, &p).is_empty(), "mismo contenido con otra fecha es el mismo juego");
    }

    #[test]
    fn each_change_has_its_own_severity() {
        let t = tempfile::tempdir().unwrap();
        let p = setup(t.path());
        let f = capture(&p).unwrap();
        let check = |file: &str, body: &str, what: &str, sev: Severity| {
            let path = t.path().join(file);
            let old = fs::read(&path).unwrap();
            fs::write(&path, body).unwrap();
            let c = compare(&f, &p);
            assert_eq!(c.len(), 1, "{c:?}");
            assert_eq!((c[0].what.as_str(), c[0].severity), (what, sev));
            fs::write(&path, old).unwrap();
        };
        check("juego.nes", "rom-2 otra revisión", "CONTENT", Severity::Block);
        check("juego.nes", "rom-X", "CONTENT", Severity::Block); // mismo tamaño
        check("cores/nes.dll", "core-2", "CORE", Severity::Confirm);
        check("retroarch.exe", "exe-2", "EMULATOR", Severity::Notice);
        check("retroarch.cfg", "system_directory = \"otra\"\n", "CONFIG", Severity::Notice);
        fs::remove_file(t.path().join("juego.nes")).unwrap();
        assert_eq!(worst(&compare(&f, &p)), Some(Severity::Block), "sin el juego no se carga");
    }

    #[test]
    fn another_core_is_never_accepted() {
        let t = tempfile::tempdir().unwrap();
        let mut p = setup(t.path());
        let f = capture(&p).unwrap();
        fs::write(t.path().join("cores/snes.dll"), "otro núcleo").unwrap();
        p.core = Some(t.path().join("cores/snes.dll").display().to_string());
        assert_eq!(worst(&compare(&f, &p)), Some(Severity::Block));
    }

    #[test]
    fn large_files_are_sampled_and_still_detect_changes() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("disco.iso");
        let f = fs::File::create(&path).unwrap();
        f.set_len(FULL_HASH_LIMIT + 1024).unwrap();
        let (a, sampled) = hash_content(&path, FULL_HASH_LIMIT + 1024).unwrap();
        assert!(sampled);
        let mut w = fs::OpenOptions::new().write(true).open(&path).unwrap();
        w.seek(SeekFrom::End(-10)).unwrap();
        std::io::Write::write_all(&mut w, b"x").unwrap();
        drop(w);
        assert_ne!(a, hash_content(&path, FULL_HASH_LIMIT + 1024).unwrap().0);
    }
}
