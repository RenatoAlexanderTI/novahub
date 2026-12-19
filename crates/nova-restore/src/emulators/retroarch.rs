//! Adaptador RetroArch (QR-E).
//!
//! Mecanismos documentados por libretro:
//! - Network Control Interface: UDP en `network_cmd_port` (55355 por defecto) si
//!   `network_cmd_enable = "true"`. Comandos usados: `GET_STATUS`, `SAVE_STATE`, `QUIT`.
//!   `LOAD_STATE` carga la ranura activa.
//! - `--appendconfig <archivo>`: NOVA añade un `nova.cfg` por sesión (`savestate_directory`,
//!   ranura, registro a archivo) sin tocar la configuración del usuario.
//!
//! Hallazgos de pruebas reales con RetroArch 1.18 (ver docs/QUICK-RESUME.md):
//! - Solo guarda estados si encuentra la ficha `.info` del núcleo con `savestate = "true"` y el
//!   núcleo está en `libretro_directory`; si no, responde «Core does not support save states» y no
//!   escribe nada. `readiness` lo comprueba antes de ofrecer QR-E.
//! - Con `config_save_on_exit` activo, RetroArch **escribe en el retroarch.cfg del usuario** los
//!   valores de `--appendconfig` al salir. NOVA lo desactiva durante la sesión (efecto: los cambios
//!   de ajustes hechos en esa partida no se guardan).
//! - `--entryslot` no deja constancia verificable de la carga (y `0` no es válido), así que NOVA
//!   carga con `LOAD_STATE` una vez el juego está en marcha y confirma la línea
//!   `[State]: Loading state "<archivo>"` en el registro de la sesión.

use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nova_core::library::LaunchSpec;

use super::{sha256_file, EmuProfile, EmulatorAdapter, QuitRequest, SavedState};

pub struct RetroArch;

/// Opciones que llevan un valor a continuación.
const VALUE_FLAGS: &[&str] = &[
    "-L",
    "--libretro",
    "-c",
    "--config",
    "--appendconfig",
    "-S",
    "--savestate",
    "-s",
    "--save",
    "-e",
    "--entryslot",
    "--subsystem",
    "-N",
    "--nodevice",
    "-A",
    "--dualanalog",
    "-d",
    "--device",
    "-P",
    "--bsvplay",
    "-R",
    "--bsvrecord",
    "-r",
    "--record",
    "--size",
    "--max-frames",
    "--nick",
    "--port",
    "--host",
    "--connect",
    "-M",
    "--sram-mode",
    "--set-shader",
    "--command",
];
/// Opciones de estado que NOVA controla y quita de los argumentos originales.
const STATE_FLAGS: &[&str] = &["-S", "--savestate", "-e", "--entryslot", "--appendconfig", "--log-file"];

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn split_flag(a: &str) -> (&str, Option<&str>) {
    match a.split_once('=') {
        Some((k, v)) if k.starts_with("--") => (k, Some(v)),
        _ => (a, None),
    }
}

/// Lee `clave = "valor"` del archivo de configuración.
pub(crate) fn cfg_value(cfg: &str, key: &str) -> Option<String> {
    cfg.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

fn find_config(exe: &Path, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(c) = explicit {
        return Some(PathBuf::from(c));
    }
    let mut cands = Vec::new();
    if let Some(dir) = exe.parent() {
        cands.push(dir.join("retroarch.cfg")); // instalación portable de Windows
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        cands.push(PathBuf::from(appdata).join("RetroArch").join("retroarch.cfg"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        cands.push(PathBuf::from(home).join(".config/retroarch/retroarch.cfg"));
    }
    cands.into_iter().find(|p| p.is_file())
}

fn send(port: u16, cmd: &str, want_reply: bool) -> Result<Option<String>, String> {
    let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_millis(800))).map_err(|e| e.to_string())?;
    sock.send_to(cmd.as_bytes(), ("127.0.0.1", port)).map_err(|e| e.to_string())?;
    if !want_reply {
        return Ok(None);
    }
    let mut buf = [0u8; 4096];
    match sock.recv_from(&mut buf) {
        Ok((n, _)) => Ok(Some(String::from_utf8_lossy(&buf[..n]).trim().to_string())),
        Err(_) => Ok(None),
    }
}

/// Intentos de `GET_STATUS`: UDP no garantiza la entrega y RetroArch puede tardar en atender la red
/// si su bucle principal va cargado; un solo datagrama perdido no debe hacer fallar el guardado.
const STATUS_ATTEMPTS: u32 = 4;

fn get_status(port: u16) -> Result<Option<String>, String> {
    for _ in 0..STATUS_ATTEMPTS {
        if let Some(s) = send(port, "GET_STATUS", true)? {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

/// Slot a partir del nombre: `x.state` → 0, `x.state7` → 7. Ignora `.state.auto` y similares.
pub fn slot_of(file_name: &str) -> Option<u32> {
    let idx = file_name.rfind(".state")?;
    let rest = &file_name[idx + 6..];
    if rest.is_empty() {
        Some(0)
    } else {
        rest.parse().ok()
    }
}

fn newest_state_since(dir: &Path, since: SystemTime) -> Option<(PathBuf, u64)> {
    let mut best: Option<(PathBuf, SystemTime, u64)> = None;
    let mut visit = |d: &Path| {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            if slot_of(name).is_none() {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let Ok(mt) = m.modified() else { continue };
            if mt >= since && best.as_ref().is_none_or(|b| mt > b.1) {
                best = Some((p, mt, m.len()));
            }
        }
    };
    visit(dir);
    // RetroArch puede ordenar estados en subcarpetas por núcleo o por contenido.
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.path().is_dir() {
                visit(&e.path());
            }
        }
    }
    best.map(|(p, _, len)| (p, len))
}

/// Nombre del registro que RetroArch escribe en la carpeta de la sesión.
pub const SESSION_LOG: &str = "retroarch.log";

/// Contenido del `nova.cfg` de una sesión.
pub fn nova_cfg_text(state_dir: &Path, slot: u32) -> String {
    // RetroArch acepta barras normales también en Windows.
    let dir = state_dir.display().to_string().replace('\\', "/");
    [
        format!("savestate_directory = \"{dir}\""),
        "savestate_auto_save = \"false\"".into(),
        "savestate_auto_load = \"false\"".into(),
        "savestate_auto_index = \"false\"".into(),
        format!("state_slot = \"{slot}\""),
        // Evita que RetroArch copie estos valores al retroarch.cfg del usuario al salir.
        "config_save_on_exit = \"false\"".into(),
        // Sin confirmación al salir: NOVA cierra el emulador después de verificar el estado.
        "quit_press_twice = \"false\"".into(),
        "log_verbosity = \"true\"".into(),
        "log_to_file = \"true\"".into(),
        "log_to_file_timestamp = \"false\"".into(),
        format!("log_dir = \"{dir}\""),
        String::new(),
    ]
    .join("\n")
}

/// Busca en el registro de la sesión la confirmación de carga de `file_name`.
pub fn log_confirms_load(log: &str, file_name: &str) -> Option<bool> {
    for line in log.lines().rev() {
        if !line.contains("[State]") || !line.contains(file_name) {
            continue;
        }
        if line.contains("Loading state") {
            return Some(true);
        }
        if line.to_ascii_lowercase().contains("fail") {
            return Some(false);
        }
    }
    None
}

/// Expande las rutas de RetroArch: `:` al inicio = carpeta del ejecutable; `~` = carpeta personal.
fn expand(value: &str, exe_dir: &Path) -> PathBuf {
    if let Some(rest) = value.strip_prefix(':') {
        return exe_dir.join(rest.trim_start_matches(['/', '\\']));
    }
    if let Some(rest) = value.strip_prefix('~') {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        if let Some(h) = home {
            return PathBuf::from(h).join(rest.trim_start_matches(['/', '\\']));
        }
    }
    PathBuf::from(value)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Ruta real del núcleo indicado en el acceso (las relativas se resuelven como lo hace RetroArch).
pub(crate) fn core_path(p: &EmuProfile) -> Option<PathBuf> {
    let core_raw = p.core.as_deref()?;
    let core = PathBuf::from(core_raw);
    if !core.is_relative() {
        return Some(core);
    }
    let exe_dir = Path::new(&p.exe).parent().unwrap_or(Path::new(".")).to_path_buf();
    let base = p.working_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| exe_dir.clone());
    let candidate = base.join(&core);
    Some(if candidate.is_file() { candidate } else { exe_dir.join(core_raw) })
}

/// Comprueba que RetroArch podrá guardar estados con este núcleo.
fn core_check(p: &EmuProfile) -> Result<(), String> {
    let exe_dir = Path::new(&p.exe).parent().unwrap_or(Path::new(".")).to_path_buf();
    let cfg = p.config_path.as_ref().and_then(|c| fs::read_to_string(c).ok()).unwrap_or_default();
    let core_path = core_path(p).ok_or("El acceso no indica el núcleo (-L).")?;
    let cores_dir = cfg_value(&cfg, "libretro_directory")
        .filter(|v| !v.is_empty() && v != "default")
        .map(|v| expand(&v, &exe_dir))
        .unwrap_or_else(|| exe_dir.join("cores"));
    if !core_path.is_file() {
        return Err(format!("No se encuentra el núcleo {}.", core_path.display()));
    }
    let core_parent = core_path.parent().unwrap_or(Path::new(""));
    if !same_dir(core_parent, &cores_dir) {
        return Err(format!(
            "El núcleo está en {} pero RetroArch busca núcleos en {}. Sin coincidencia RetroArch no reconoce el núcleo y rechaza guardar estados. Mueve el núcleo o ajusta «Directorios → Núcleos».",
            core_parent.display(),
            cores_dir.display()
        ));
    }
    let stem = core_path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
    let info_dir = cfg_value(&cfg, "libretro_info_path")
        .filter(|v| !v.is_empty() && v != "default")
        .map(|v| expand(&v, &exe_dir))
        .unwrap_or_else(|| exe_dir.join("info"));
    let info = info_dir.join(format!("{stem}.info"));
    let text = fs::read_to_string(&info).map_err(|_| {
        format!(
            "Falta la ficha del núcleo ({}). Descárgala en RetroArch: Actualizador en línea → Actualizar información de núcleos.",
            info.display()
        )
    })?;
    match cfg_value(&text, "savestate").as_deref() {
        Some("true") => Ok(()),
        _ => Err(format!("El núcleo {stem} no admite estados guardados; este juego no puede usar QR-E.")),
    }
}

impl EmulatorAdapter for RetroArch {
    fn id(&self) -> &'static str {
        "retroarch"
    }

    fn label(&self) -> &'static str {
        "RetroArch"
    }

    fn detect(&self, launch: &LaunchSpec) -> Option<EmuProfile> {
        let LaunchSpec::Executable { path, args, working_dir } = launch else { return None };
        let stem = Path::new(path).file_stem()?.to_str()?.to_ascii_lowercase();
        if stem != "retroarch" {
            return None;
        }
        let mut base = Vec::new();
        let mut config = None;
        let mut content = None;
        let mut core = None;
        let mut user_append = None;
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            let (flag, inline) = split_flag(a);
            if VALUE_FLAGS.contains(&flag) {
                let value = inline.map(str::to_string).or_else(|| args.get(i + 1).cloned());
                if matches!(flag, "-c" | "--config") {
                    config = value.clone();
                }
                if matches!(flag, "-L" | "--libretro") {
                    core = value.clone();
                }
                if flag == "--appendconfig" {
                    user_append = value.clone();
                }
                if !STATE_FLAGS.contains(&flag) {
                    base.push(a.clone());
                    if inline.is_none() {
                        if let Some(v) = args.get(i + 1) {
                            base.push(v.clone());
                        }
                    }
                }
                i += if inline.is_some() { 1 } else { 2 };
                continue;
            }
            if !a.starts_with('-') && content.is_none() {
                content = Some(a.clone());
            }
            base.push(a.clone());
            i += 1;
        }
        core.as_ref()?; // sin núcleo no hay juego que guardar
        let cfg_path = find_config(Path::new(path), config.as_deref());
        let cfg = cfg_path.as_ref().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
        let enabled = cfg_value(&cfg, "network_cmd_enable").as_deref() == Some("true");
        let port = cfg_value(&cfg, "network_cmd_port").and_then(|v| v.parse().ok()).unwrap_or(55355);
        Some(EmuProfile {
            adapter: self.id().into(),
            exe: path.clone(),
            base_args: base,
            working_dir: working_dir.clone(),
            content,
            config_path: cfg_path.map(|p| p.display().to_string()),
            command_port: port,
            commands_enabled: enabled,
            core,
            user_appendconfig: user_append,
        })
    }

    fn readiness(&self, p: &EmuProfile) -> Result<(), String> {
        if !p.commands_enabled {
            return Err(format!(
                "Activa los comandos de red de RetroArch (Ajustes → Red → Comandos de red) o añade network_cmd_enable = \"true\" en {}.",
                p.config_path.as_deref().unwrap_or("retroarch.cfg")
            ));
        }
        match &p.content {
            Some(c) if Path::new(c).is_file() => {}
            Some(c) => return Err(format!("No se encuentra el juego {c}.")),
            None => return Err("El acceso de RetroArch no indica qué juego cargar.".into()),
        }
        core_check(p)
    }

    fn launch_spec(&self, p: &EmuProfile, state_dir: &Path, resume: Option<&SavedState>) -> LaunchSpec {
        let slot = resume.map(|s| s.slot).unwrap_or(1);
        let nova_cfg = state_dir.join("nova.cfg");
        // Si no se puede escribir, RetroArch arrancará con su configuración normal y el guardado
        // fallará de forma visible en `save_state` (no se finge éxito).
        let _ = fs::create_dir_all(state_dir).and_then(|_| fs::write(&nova_cfg, nova_cfg_text(state_dir, slot.max(1))));
        // Un registro anterior no puede servir de confirmación para esta ejecución.
        let _ = fs::remove_file(state_dir.join(SESSION_LOG));
        let append = match &p.user_appendconfig {
            Some(u) => format!("{u}|{}", nova_cfg.display()),
            None => nova_cfg.display().to_string(),
        };
        let mut args = vec!["--appendconfig".to_string(), append];
        args.extend(p.base_args.iter().cloned());
        LaunchSpec::Executable { path: p.exe.clone(), args, working_dir: p.working_dir.clone() }
    }

    fn save_state(&self, p: &EmuProfile, state_dir: &Path, timeout: Duration) -> Result<SavedState, String> {
        let status = get_status(p.command_port)?.ok_or("RetroArch no responde a los comandos de red. ¿Están activados?")?;
        if !(status.contains("PLAYING") || status.contains("PAUSED")) {
            return Err(format!("RetroArch no tiene un juego en curso ({status})."));
        }
        let since = SystemTime::now() - Duration::from_secs(1);
        send(p.command_port, "SAVE_STATE", false)?;
        let start = Instant::now();
        let deadline = start + timeout;
        let mut last: Option<(PathBuf, u64)> = None;
        // Los comandos van por UDP sin confirmación: si a 1/3 y 2/3 del plazo no ha aparecido
        // ningún archivo, se repite la orden (guarda en la misma ranura; no duplica nada).
        let mut resent = 0u32;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            let cur = newest_state_since(state_dir, since);
            if cur.is_none() && resent < 2 && start.elapsed() >= timeout * (resent + 1) / 3 {
                resent += 1;
                let _ = send(p.command_port, "SAVE_STATE", false);
            }
            // Archivo completo: existe, no vacío y mismo tamaño en dos lecturas seguidas.
            if let (Some((p1, s1)), Some((p0, s0))) = (&cur, &last) {
                if p1 == p0 && s1 == s0 && *s1 > 0 {
                    let name = p1.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    let sha = sha256_file(p1).map_err(|e| e.to_string())?;
                    return Ok(SavedState {
                        path: p1.display().to_string(),
                        slot: slot_of(name).unwrap_or(0),
                        size: *s1,
                        sha256: sha,
                        saved_at: now(),
                    });
                }
            }
            last = cur;
        }
        Err(format!("RetroArch no escribió el estado en {} dentro de {} s.", state_dir.display(), timeout.as_secs()))
    }

    fn request_quit(&self, p: &EmuProfile) -> Result<QuitRequest, String> {
        // RetroArch moderno pide confirmar el cierre (`quit_press_twice`, activo por defecto en la
        // configuración del usuario): un segundo QUIT lo confirma. Si ya se cerró con el primero,
        // el segundo datagrama UDP no llega a nadie y no tiene efecto.
        send(p.command_port, "QUIT", false)?;
        std::thread::sleep(Duration::from_millis(300));
        let _ = send(p.command_port, "QUIT", false);
        Ok(QuitRequest::Sent)
    }

    fn wait_running(&self, p: &EmuProfile, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut last = String::from("sin respuesta");
        while Instant::now() < deadline {
            if let Ok(Some(s)) = send(p.command_port, "GET_STATUS", true) {
                if s.contains("PLAYING") {
                    return Ok(());
                }
                last = s;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Err(format!("RetroArch no confirmó que el juego esté en curso ({last})."))
    }

    fn load_state(&self, p: &EmuProfile, state_dir: &Path, saved: &SavedState, timeout: Duration) -> Result<(), String> {
        let file = Path::new(&saved.path);
        let name = file.file_name().and_then(|n| n.to_str()).ok_or("Ruta de estado no válida.")?;
        if slot_of(name) != Some(saved.slot) {
            return Err("El estado no corresponde a la ranura registrada.".into());
        }
        let log_path = state_dir.join(SESSION_LOG);
        send(p.command_port, "LOAD_STATE", false)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            let log = fs::read_to_string(&log_path).unwrap_or_default();
            match log_confirms_load(&log, name) {
                Some(true) => return Ok(()),
                Some(false) => return Err("RetroArch informó que no pudo cargar el estado.".into()),
                None => {}
            }
        }
        Err(format!(
            "RetroArch no confirmó la carga del estado en {} s; la partida sigue abierta pero NO se ha restaurado.",
            timeout.as_secs()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_survives_a_lost_datagram() {
        // Un «RetroArch» que ignora la primera petición (datagrama perdido) y responde a la segunda.
        let fake = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = fake.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let (n, _) = fake.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"GET_STATUS");
            let (_, from) = fake.recv_from(&mut buf).unwrap();
            fake.send_to(b"GET_STATUS PLAYING snes,game,crc32=0", from).unwrap();
        });
        let status = get_status(port).unwrap().expect("respuesta al reintento");
        assert!(status.contains("PLAYING"));
        server.join().unwrap();
    }

    #[test]
    fn detects_and_strips_state_flags() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("retroarch.cfg");
        fs::write(&cfg, "network_cmd_enable = \"true\"\nnetwork_cmd_port = \"55400\"\n").unwrap();
        let launch = LaunchSpec::Executable {
            path: dir.path().join("retroarch.exe").display().to_string(),
            args: vec![
                "-L".into(),
                "cores/nestopia.dll".into(),
                "-e".into(),
                "3".into(),
                "--savestate=/x".into(),
                "--appendconfig".into(),
                "mine.cfg".into(),
                "D:/roms/game.nes".into(),
            ],
            working_dir: None,
        };
        let p = RetroArch.detect(&launch).unwrap();
        assert_eq!(p.base_args, vec!["-L", "cores/nestopia.dll", "D:/roms/game.nes"]);
        assert_eq!(p.content.as_deref(), Some("D:/roms/game.nes"));
        assert!(p.commands_enabled);
        assert_eq!(p.command_port, 55400);
        assert_eq!(p.user_appendconfig.as_deref(), Some("mine.cfg"));
        let sdir = dir.path().join("s1");
        let LaunchSpec::Executable { args, .. } = RetroArch.launch_spec(
            &p,
            &sdir,
            Some(&SavedState { path: String::new(), slot: 2, size: 0, sha256: String::new(), saved_at: 0 }),
        ) else {
            panic!()
        };
        assert!(args[1].starts_with("mine.cfg|"));
        assert!(!args.iter().any(|a| a == "-e"));
        let written = fs::read_to_string(sdir.join("nova.cfg")).unwrap();
        assert!(written.contains("savestate_directory"));
        assert!(written.contains("state_slot = \"2\""));
        assert!(written.contains("config_save_on_exit = \"false\""));
        assert_eq!(args[0], "--appendconfig");
    }

    #[test]
    fn ignores_other_programs_and_coreless_launches() {
        let l = LaunchSpec::Executable { path: "C:/x/dolphin.exe".into(), args: vec![], working_dir: None };
        assert!(RetroArch.detect(&l).is_none());
        let l = LaunchSpec::Executable { path: "C:/x/retroarch.exe".into(), args: vec!["--menu".into()], working_dir: None };
        assert!(RetroArch.detect(&l).is_none());
    }

    #[test]
    fn readiness_requires_core_info_with_savestates() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("cores")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        fs::write(root.join("cores/nestopia_libretro.dll"), b"x").unwrap();
        fs::write(root.join("game.nes"), b"x").unwrap();
        fs::write(
            root.join("retroarch.cfg"),
            "network_cmd_enable = \"true\"\nlibretro_directory = \":\\cores\"\nlibretro_info_path = \":\\info\"\n",
        )
        .unwrap();
        let launch = LaunchSpec::Executable {
            path: root.join("retroarch.exe").display().to_string(),
            args: vec!["-L".into(), "cores/nestopia_libretro.dll".into(), root.join("game.nes").display().to_string()],
            working_dir: None,
        };
        let p = RetroArch.detect(&launch).unwrap();
        assert!(RetroArch.readiness(&p).unwrap_err().contains("Falta la ficha"));
        fs::write(root.join("info/nestopia_libretro.info"), "savestate = \"false\"\n").unwrap();
        assert!(RetroArch.readiness(&p).unwrap_err().contains("no admite"));
        fs::write(root.join("info/nestopia_libretro.info"), "savestate = \"true\"\n").unwrap();
        RetroArch.readiness(&p).unwrap();
    }

    #[test]
    fn load_confirmation_from_log() {
        let log =
            "[INFO] [State]: Saving state \"/s/Core/g.state1\", 10 bytes.\n[INFO] [State]: Loading state \"/s/Core/g.state1\", 10 bytes.\n";
        assert_eq!(log_confirms_load(log, "g.state1"), Some(true));
        assert_eq!(log_confirms_load("[INFO] [State]: Saving state \"/s/g.state1\"", "g.state1"), None);
        assert_eq!(log_confirms_load("[ERROR] [State]: Failed to load state \"/s/g.state1\"", "g.state1"), Some(false));
    }

    #[test]
    fn slot_names() {
        assert_eq!(slot_of("Game.state"), Some(0));
        assert_eq!(slot_of("Game.state12"), Some(12));
        assert_eq!(slot_of("Game.state.auto"), None);
        assert_eq!(slot_of("Game.srm"), None);
    }
}
