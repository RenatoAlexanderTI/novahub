//! Adaptador PCSX2 (QR-E) por PINE.
//!
//! Mecanismos de PCSX2 (versiones Qt, 1.7 y 2.x):
//! - **PINE** ([`super::pine`]): canal de control local que el usuario activa en Ajustes → Avanzado
//!   (`[EmuCore] EnablePINE = true`, ranura `PINESlot`, 28011 por defecto). NOVA usa solo
//!   `MsgStatus`, `MsgID` (serie del disco), `MsgUUID` (CRC) y `MsgSaveState`: no lee ni escribe la
//!   memoria del juego.
//! - Guardar: `MsgSaveState(99)` escribe `<serie> (<CRC>).99.p2s` (un ZIP) en la carpeta de estados
//!   de PCSX2 (`[Folders] Savestates`, `sstates` por defecto). PINE responde al **encolar** la orden,
//!   así que NOVA espera a que el archivo esté completo (tamaño estable y directorio central del ZIP
//!   presente), lo copia a la carpeta de la sesión, comprueba que la copia es idéntica y borra el
//!   original. La ranura 99 no aparece en los menús de PCSX2 (ranuras 1-10): NOVA nunca pisa los
//!   estados del usuario.
//! - Restaurar: `-statefile <archivo>` al arrancar. Si PCSX2 no puede cargar el estado al arrancar,
//!   apaga la máquina virtual (no sigue con una partida nueva); por eso «máquina en marcha + mismo
//!   CRC y serie» confirma que el estado se cargó. **Pendiente de validar con PCSX2 real** (ver
//!   docs/NOVA-2-IMPLEMENTATION-PLAN.md).
//! - Cerrar: PINE no tiene orden de salida; NOVA pide el cierre ordenado de la ventana (WM_CLOSE).
//!   Si el usuario tiene activado «Confirmar apagado», PCSX2 pregunta antes de cerrarse.
//!
//! Requisitos que no dependen de NOVA: la BIOS de PS2 (no redistribuible) y un PCSX2 configurado.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nova_core::library::LaunchSpec;

use super::pine::{self, EmuStatus, PineError};
use super::{sha256_file, EmuProfile, EmulatorAdapter, QuitRequest, SavedState};

pub struct Pcsx2;

/// Ranura que usa NOVA: fuera de las 10 que muestra PCSX2.
pub const NOVA_SLOT: u8 = 99;

/// Opciones de PCSX2 que llevan un valor a continuación.
const VALUE_FLAGS: &[&str] = &["-state", "-statefile", "-elf", "-disc", "-logfile", "-bios", "-gameargs"];
/// Opciones de estado que NOVA controla y quita de los argumentos originales.
const STATE_FLAGS: &[&str] = &["-state", "-statefile"];

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Valor de `clave` en la sección `[seccion]` de un INI de PCSX2.
pub fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = String::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = s.trim().to_string();
            continue;
        }
        if !current.eq_ignore_ascii_case(section) {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

/// Carpetas de datos posibles, en el orden en que PCSX2 las elige.
fn data_root_candidates(exe: &Path, portable_flag: bool) -> Vec<PathBuf> {
    let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    if portable_flag || exe_dir.join("portable.ini").is_file() || exe_dir.join("portable.txt").is_file() {
        return vec![exe_dir];
    }
    let mut c = Vec::new();
    // Windows: «Documentos\PCSX2» (la carpeta Documentos puede estar redirigida a OneDrive).
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        c.push(PathBuf::from(&profile).join("Documents").join("PCSX2"));
        c.push(PathBuf::from(&profile).join("OneDrive").join("Documents").join("PCSX2"));
    }
    if let Some(od) = std::env::var_os("OneDrive") {
        c.push(PathBuf::from(od).join("Documents").join("PCSX2"));
    }
    // Linux: ~/PCSX2 (instalaciones antiguas) y después $XDG_CONFIG_HOME/PCSX2 o ~/.config/PCSX2.
    if let Some(home) = std::env::var_os("HOME") {
        c.push(PathBuf::from(&home).join("PCSX2"));
        match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
            Some(x) => c.push(x.join("PCSX2")),
            None => c.push(PathBuf::from(&home).join(".config").join("PCSX2")),
        }
    }
    c.push(exe_dir);
    c
}

fn find_config(exe: &Path, portable_flag: bool) -> Option<PathBuf> {
    data_root_candidates(exe, portable_flag).into_iter().map(|d| d.join("inis").join("PCSX2.ini")).find(|p| p.is_file())
}

/// Carpeta de estados guardados según la configuración (`[Folders] Savestates`).
pub fn savestates_dir(config_path: &Path) -> PathBuf {
    let root = config_path.parent().and_then(Path::parent).unwrap_or(Path::new(".")).to_path_buf();
    let text = fs::read_to_string(config_path).unwrap_or_default();
    let v = ini_value(&text, "Folders", "Savestates").filter(|v| !v.is_empty()).unwrap_or_else(|| "sstates".into());
    let p = PathBuf::from(&v);
    if p.is_absolute() {
        p
    } else {
        root.join(p)
    }
}

/// ¿Es un ZIP completo? Busca el registro de fin del directorio central (`PK\x05\x06`) al final.
pub fn zip_complete(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    if len < 22 {
        return false;
    }
    let tail = len.min(22 + 65535);
    if f.seek(SeekFrom::Start(len - tail)).is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity(tail as usize);
    if f.take(tail).read_to_end(&mut buf).is_err() {
        return false;
    }
    buf.windows(4).any(|w| w == [0x50, 0x4B, 0x05, 0x06])
}

/// ¿Es `name` un estado de NOVA para el juego con ese CRC (y esa serie, si PCSX2 la conoce)?
pub fn state_matches(name: &str, crc: &str, serial: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(&format!(".{NOVA_SLOT:02}.p2s"))
        && !crc.is_empty()
        && n.contains(&crc.to_ascii_lowercase())
        && (serial.is_empty() || n.starts_with(&serial.to_ascii_lowercase()))
}

fn find_new_state(dir: &Path, crc: &str, serial: &str, since: SystemTime) -> Option<(PathBuf, u64)> {
    let rd = fs::read_dir(dir).ok()?;
    rd.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        if !state_matches(&name, crc, serial) {
            return None;
        }
        let m = e.metadata().ok()?;
        (m.modified().ok()? >= since).then(|| (e.path(), m.len()))
    })
}

fn unreachable_msg(e: &PineError) -> String {
    format!("PCSX2 no responde por PINE ({e}). Comprueba que PCSX2 está abierto y que PINE está activado.")
}

/// Identidad del juego en marcha: (serie, CRC).
fn running_identity(ep: &pine::Endpoint) -> Result<(String, String), String> {
    let crc = pine::game_crc(ep).map_err(|e| format!("PCSX2 no informa del juego en curso ({e})."))?;
    let serial = pine::game_id(ep).unwrap_or_default();
    if crc.is_empty() {
        return Err("PCSX2 no informa del CRC del juego en curso.".into());
    }
    Ok((serial, crc))
}

/// Copia `src` a `dst` de forma atómica (temporal + renombrado).
fn copy_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    let tmp = dst.with_extension("p2s.tmp");
    fs::copy(src, &tmp)?;
    // En Windows `sync_all` (FlushFileBuffers) exige el archivo abierto con permiso de escritura.
    fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
    fs::rename(&tmp, dst)
}

impl EmulatorAdapter for Pcsx2 {
    fn id(&self) -> &'static str {
        "pcsx2"
    }

    fn label(&self) -> &'static str {
        "PCSX2"
    }

    fn detect(&self, launch: &LaunchSpec) -> Option<EmuProfile> {
        let LaunchSpec::Executable { path, args, working_dir } = launch else { return None };
        let stem = Path::new(path).file_stem()?.to_str()?.to_ascii_lowercase();
        if !stem.starts_with("pcsx2") {
            return None;
        }
        let mut base = Vec::new();
        let mut content = None;
        let mut portable = false;
        let mut positional_only = false;
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if positional_only || !a.starts_with('-') {
                if content.is_none() {
                    content = Some(a.clone());
                }
                base.push(a.clone());
                i += 1;
                continue;
            }
            if a == "--" {
                positional_only = true;
                base.push(a.clone());
                i += 1;
                continue;
            }
            if a.eq_ignore_ascii_case("-portable") {
                portable = true;
            }
            let flag = a.to_ascii_lowercase();
            if VALUE_FLAGS.contains(&flag.as_str()) {
                if !STATE_FLAGS.contains(&flag.as_str()) {
                    base.push(a.clone());
                    if let Some(v) = args.get(i + 1) {
                        base.push(v.clone());
                    }
                }
                i += 2;
                continue;
            }
            base.push(a.clone());
            i += 1;
        }
        content.as_ref()?; // sin imagen de disco no hay partida que guardar
        let cfg_path = find_config(Path::new(path), portable);
        let cfg = cfg_path.as_ref().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
        let enabled = ini_value(&cfg, "EmuCore", "EnablePINE").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let slot = ini_value(&cfg, "EmuCore", "PINESlot").and_then(|v| v.parse().ok()).unwrap_or(pine::DEFAULT_SLOT);
        Some(EmuProfile {
            adapter: self.id().into(),
            exe: path.clone(),
            base_args: base,
            working_dir: working_dir.clone(),
            content,
            config_path: cfg_path.map(|p| p.display().to_string()),
            command_port: slot,
            commands_enabled: enabled,
            core: None,
            user_appendconfig: None,
        })
    }

    fn readiness(&self, p: &EmuProfile) -> Result<(), String> {
        let Some(cfg) = &p.config_path else {
            return Err(
                "No se encuentra la configuración de PCSX2 (inis\\PCSX2.ini). Abre PCSX2 una vez y completa el asistente inicial.".into()
            );
        };
        if !p.commands_enabled {
            return Err(format!(
                "Activa PINE en PCSX2 (Ajustes → Avanzado → PINE) o añade EnablePINE = true en la sección [EmuCore] de {cfg}, y reinicia PCSX2."
            ));
        }
        match &p.content {
            Some(c) if Path::new(c).is_file() => Ok(()),
            Some(c) => Err(format!("No se encuentra el juego {c}.")),
            None => Err("El acceso de PCSX2 no indica qué juego cargar.".into()),
        }
    }

    fn launch_spec(&self, p: &EmuProfile, _state_dir: &Path, resume: Option<&SavedState>) -> LaunchSpec {
        let mut args = Vec::new();
        if let Some(s) = resume {
            args.push("-statefile".to_string());
            args.push(s.path.clone());
        }
        args.extend(p.base_args.iter().cloned());
        LaunchSpec::Executable { path: p.exe.clone(), args, working_dir: p.working_dir.clone() }
    }

    fn save_state(&self, p: &EmuProfile, state_dir: &Path, timeout: Duration) -> Result<SavedState, String> {
        let ep = pine::endpoint(p.command_port);
        let status = pine::status(&ep).map_err(|e| unreachable_msg(&e))?;
        if status == EmuStatus::Shutdown {
            return Err("PCSX2 no tiene un juego en marcha.".into());
        }
        let (serial, crc) = running_identity(&ep)?;
        let cfg = p.config_path.as_deref().ok_or("No se encuentra la configuración de PCSX2.")?;
        let sstates = savestates_dir(Path::new(cfg));
        let since = SystemTime::now() - Duration::from_secs(1);
        pine::save_state(&ep, NOVA_SLOT).map_err(|e| match e {
            PineError::Refused => "PCSX2 rechazó guardar el estado.".to_string(),
            other => unreachable_msg(&other),
        })?;
        fs::create_dir_all(state_dir).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + timeout;
        let mut last: Option<(PathBuf, u64)> = None;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
            let cur = find_new_state(&sstates, &crc, &serial, since);
            // Completo: mismo tamaño en dos lecturas seguidas y ZIP con su directorio central.
            if let (Some((p1, s1)), Some((p0, s0))) = (&cur, &last) {
                if p1 == p0 && s1 == s0 && *s1 > 0 && zip_complete(p1) {
                    let name = p1.file_name().ok_or("Nombre de estado no válido.")?;
                    let dst = state_dir.join(name);
                    let src_sha = sha256_file(p1).map_err(|e| e.to_string())?;
                    copy_atomic(p1, &dst).map_err(|e| format!("No se pudo copiar el estado a la sesión: {e}"))?;
                    let sha = sha256_file(&dst).map_err(|e| e.to_string())?;
                    // Si PCSX2 tocó el archivo durante la copia, se vuelve a esperar.
                    if sha != src_sha || sha256_file(p1).ok().as_deref() != Some(src_sha.as_str()) {
                        last = None;
                        continue;
                    }
                    let size = fs::metadata(&dst).map_err(|e| e.to_string())?.len();
                    // El original (ranura propia de NOVA) ya no hace falta: la copia está verificada.
                    let _ = fs::remove_file(p1);
                    let mut backup = p1.clone().into_os_string();
                    backup.push(".backup");
                    let _ = fs::remove_file(PathBuf::from(backup));
                    return Ok(SavedState {
                        path: dst.display().to_string(),
                        slot: u32::from(NOVA_SLOT),
                        size,
                        sha256: sha,
                        saved_at: now(),
                    });
                }
            }
            last = cur;
        }
        Err(format!("PCSX2 no escribió el estado en {} dentro de {} s.", sstates.display(), timeout.as_secs()))
    }

    fn request_quit(&self, _p: &EmuProfile) -> Result<QuitRequest, String> {
        // PINE no tiene orden de salida: cierre ordenado de la ventana.
        Ok(QuitRequest::CloseWindow)
    }

    fn wait_running(&self, p: &EmuProfile, timeout: Duration) -> Result<(), String> {
        let ep = pine::endpoint(p.command_port);
        let deadline = Instant::now() + timeout;
        let mut last = String::from("sin respuesta");
        while Instant::now() < deadline {
            match pine::status(&ep) {
                Ok(EmuStatus::Running | EmuStatus::Paused) => return Ok(()),
                Ok(s) => last = format!("{s:?}"),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        Err(format!("PCSX2 no confirmó que el juego esté en marcha ({last})."))
    }

    fn load_state(&self, p: &EmuProfile, _state_dir: &Path, saved: &SavedState, timeout: Duration) -> Result<(), String> {
        // El estado se cargó al arrancar (`-statefile`); si hubiera fallado, PCSX2 habría apagado la
        // máquina virtual. Aquí se confirma que sigue en marcha y que es el mismo juego.
        let name = Path::new(&saved.path).file_name().and_then(|n| n.to_str()).ok_or("Ruta de estado no válida.")?;
        let ep = pine::endpoint(p.command_port);
        let deadline = Instant::now() + timeout;
        let mut last = String::from("sin respuesta");
        while Instant::now() < deadline {
            match pine::status(&ep) {
                Ok(EmuStatus::Running | EmuStatus::Paused) => {
                    let (serial, crc) = running_identity(&ep)?;
                    if state_matches(name, &crc, &serial) {
                        return Ok(());
                    }
                    return Err(format!("PCSX2 está ejecutando otro juego ({serial} {crc}); el estado {name} NO se ha cargado."));
                }
                Ok(s) => last = format!("{s:?}"),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        Err(format!("PCSX2 no confirmó la carga del estado ({last}); la partida NO se ha restaurado."))
    }
}

#[cfg(test)]
mod tests;
