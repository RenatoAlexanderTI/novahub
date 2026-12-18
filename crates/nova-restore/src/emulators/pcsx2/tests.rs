use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

/// PCSX2 simulado: servidor PINE con el mismo formato de mensajes y el mismo punto de conexión
/// que el real. Guarda estados como PCSX2: responde al encolar y escribe el ZIP después, por partes.
struct FakePcsx2 {
    stop: Arc<AtomicBool>,
    status: Arc<AtomicU32>,
    identity: Arc<Mutex<(String, String)>>,
    saves: Arc<AtomicU32>,
}

impl FakePcsx2 {
    fn start(slot: u16, sstates: &Path, serial: &str, crc: &str) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(AtomicU32::new(0));
        let identity = Arc::new(Mutex::new((serial.to_string(), crc.to_string())));
        let saves = Arc::new(AtomicU32::new(0));
        let (st, stat, id, sv, dir) = (stop.clone(), status.clone(), identity.clone(), saves.clone(), sstates.to_path_buf());
        let listener = Listener::bind(slot);
        std::thread::spawn(move || {
            while !st.load(Ordering::SeqCst) {
                match listener.accept() {
                    Some(mut conn) => serve(&mut *conn, &stat, &id, &sv, &dir),
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        FakePcsx2 { stop, status, identity, saves }
    }
}

impl Drop for FakePcsx2 {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

trait Conn: std::io::Read + std::io::Write {}
impl<T: std::io::Read + std::io::Write> Conn for T {}

enum Listener {
    Tcp(std::net::TcpListener),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
}

impl Listener {
    fn bind(slot: u16) -> Self {
        match pine::endpoint(slot) {
            pine::Endpoint::Tcp(port) => {
                let l = std::net::TcpListener::bind(("127.0.0.1", port)).expect("puerto de prueba libre");
                l.set_nonblocking(true).unwrap();
                Listener::Tcp(l)
            }
            #[cfg(unix)]
            pine::Endpoint::Unix(path) => {
                let _ = fs::remove_file(&path);
                let l = std::os::unix::net::UnixListener::bind(&path).expect("socket de prueba");
                l.set_nonblocking(true).unwrap();
                Listener::Unix(l)
            }
        }
    }

    fn accept(&self) -> Option<Box<dyn Conn>> {
        match self {
            Listener::Tcp(l) => l.accept().ok().map(|(s, _)| {
                s.set_nonblocking(false).unwrap();
                Box::new(s) as Box<dyn Conn>
            }),
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().ok().map(|(s, _)| {
                s.set_nonblocking(false).unwrap();
                Box::new(s) as Box<dyn Conn>
            }),
        }
    }
}

fn reply(conn: &mut dyn Conn, result: u8, data: &[u8]) {
    let size = (5 + data.len()) as u32;
    let mut out = size.to_le_bytes().to_vec();
    out.push(result);
    out.extend_from_slice(data);
    let _ = conn.write_all(&out);
}

fn pine_string(s: &str) -> Vec<u8> {
    let mut v = ((s.len() + 1) as u32).to_le_bytes().to_vec();
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

fn serve(conn: &mut dyn Conn, status: &AtomicU32, id: &Mutex<(String, String)>, saves: &AtomicU32, dir: &Path) {
    let mut head = [0u8; 4];
    if conn.read_exact(&mut head).is_err() {
        return;
    }
    let size = u32::from_le_bytes(head) as usize;
    let mut body = vec![0u8; size - 4];
    if conn.read_exact(&mut body).is_err() {
        return;
    }
    let running = status.load(Ordering::SeqCst) != 2;
    let (serial, crc) = id.lock().unwrap().clone();
    match body[0] {
        pine::MSG_VERSION => reply(conn, pine::RES_OK, &pine_string("PCSX2 v2.2.0")),
        pine::MSG_STATUS => reply(conn, pine::RES_OK, &status.load(Ordering::SeqCst).to_le_bytes()),
        pine::MSG_ID if running => reply(conn, pine::RES_OK, &pine_string(&serial)),
        // PCSX2 devuelve el CRC en minúsculas y lo escribe en mayúsculas en el nombre del archivo.
        pine::MSG_UUID if running => reply(conn, pine::RES_OK, &pine_string(&crc.to_ascii_lowercase())),
        pine::MSG_SAVE_STATE if running && body.len() == 2 => {
            let slot = body[1];
            saves.fetch_add(1, Ordering::SeqCst);
            reply(conn, pine::RES_OK, &[]);
            let path = dir.join(format!("{serial} ({}).{slot:02}.p2s", crc.to_ascii_uppercase()));
            std::thread::spawn(move || {
                let mut f = fs::File::create(&path).unwrap();
                f.write_all(b"PK\x03\x04").unwrap();
                for _ in 0..4 {
                    f.write_all(&[7u8; 4096]).unwrap();
                    f.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(120));
                }
                f.write_all(b"PK\x05\x06").unwrap();
                f.write_all(&[0u8; 18]).unwrap();
            });
        }
        _ => reply(conn, pine::RES_FAIL, &[]),
    }
}

/// Instalación portable de PCSX2 con PINE activado en `slot`.
fn install(root: &Path, pine_enabled: bool, slot: u16) -> (PathBuf, PathBuf, PathBuf) {
    fs::create_dir_all(root.join("inis")).unwrap();
    fs::create_dir_all(root.join("sstates")).unwrap();
    fs::write(root.join("portable.ini"), "").unwrap();
    fs::write(
        root.join("inis/PCSX2.ini"),
        format!("[UI]\nConfirmShutdown = false\n\n[EmuCore]\nEnablePINE = {pine_enabled}\nPINESlot = {slot}\n\n[Folders]\nSavestates = sstates\n"),
    )
    .unwrap();
    let game = root.join("game.iso");
    fs::write(&game, b"iso").unwrap();
    (root.join("pcsx2-qt.exe"), game, root.join("sstates"))
}

fn launch(exe: &Path, args: &[&str]) -> LaunchSpec {
    LaunchSpec::Executable { path: exe.display().to_string(), args: args.iter().map(|s| s.to_string()).collect(), working_dir: None }
}

#[test]
fn detects_portable_install_and_strips_state_flags() {
    let t = tempfile::tempdir().unwrap();
    let (exe, game, _) = install(t.path(), true, 28012);
    let g = game.display().to_string();
    let p = Pcsx2.detect(&launch(&exe, &["-fullscreen", "-state", "3", "-statefile", "old.p2s", "--", &g])).unwrap();
    assert_eq!(p.adapter, "pcsx2");
    assert_eq!(p.base_args, vec!["-fullscreen".to_string(), "--".into(), g.clone()]);
    assert_eq!(p.content.as_deref(), Some(g.as_str()));
    assert!(p.commands_enabled);
    assert_eq!(p.command_port, 28012);
    Pcsx2.readiness(&p).unwrap();

    // Reanudar: `-statefile` con la copia verificada de NOVA; arranque normal: argumentos del usuario.
    let saved = SavedState { path: "C:/nova/s/SLUS-20312 (ABCD1234).99.p2s".into(), slot: 99, size: 1, sha256: "x".into(), saved_at: 0 };
    let LaunchSpec::Executable { args, .. } = Pcsx2.launch_spec(&p, t.path(), Some(&saved)) else { panic!() };
    assert_eq!(args[..2], ["-statefile".to_string(), saved.path.clone()]);
    assert_eq!(args[2..], p.base_args[..]);
    let LaunchSpec::Executable { args, .. } = Pcsx2.launch_spec(&p, t.path(), None) else { panic!() };
    assert_eq!(args, p.base_args);
}

#[test]
fn ignores_other_programs_and_launches_without_a_game() {
    assert!(Pcsx2.detect(&launch(Path::new("C:/x/retroarch.exe"), &["game.iso"])).is_none());
    assert!(Pcsx2.detect(&launch(Path::new("C:/x/pcsx2-qt.exe"), &["-bigpicture"])).is_none());
    assert!(Pcsx2.detect(&launch(Path::new("C:/x/pcsx2-qtx64-avx2.exe"), &["-batch", "D:/ps2/game.iso"])).is_some());
}

#[test]
fn readiness_explains_what_is_missing() {
    let t = tempfile::tempdir().unwrap();
    let (exe, game, _) = install(t.path(), false, pine::DEFAULT_SLOT);
    let p = Pcsx2.detect(&launch(&exe, &[&game.display().to_string()])).unwrap();
    assert_eq!(p.command_port, pine::DEFAULT_SLOT);
    assert!(Pcsx2.readiness(&p).unwrap_err().contains("Activa PINE"));
    let mut p2 = p.clone();
    p2.commands_enabled = true;
    p2.content = Some(t.path().join("missing.iso").display().to_string());
    assert!(Pcsx2.readiness(&p2).unwrap_err().contains("No se encuentra el juego"));
    p2.config_path = None;
    assert!(Pcsx2.readiness(&p2).unwrap_err().contains("configuración de PCSX2"));
}

#[test]
fn saves_through_pine_into_its_own_slot_and_keeps_user_states() {
    let t = tempfile::tempdir().unwrap();
    let slot = 47211;
    let (exe, game, sstates) = install(t.path(), true, slot);
    // Estado del usuario en la ranura 1: NOVA no lo toca.
    let user_state = sstates.join("SLUS-20312 (ABCD1234).01.p2s");
    fs::write(&user_state, b"user").unwrap();
    let fake = FakePcsx2::start(slot, &sstates, "SLUS-20312", "ABCD1234");
    let p = Pcsx2.detect(&launch(&exe, &[&game.display().to_string()])).unwrap();
    let session = t.path().join("session");

    let saved = Pcsx2.save_state(&p, &session, Duration::from_secs(10)).unwrap();
    assert_eq!(saved.slot, 99);
    assert!(saved.path.starts_with(&session.display().to_string()), "{}", saved.path);
    assert!(saved.path.ends_with("SLUS-20312 (ABCD1234).99.p2s"));
    super::super::verify_state(&saved).unwrap();
    assert!(zip_complete(Path::new(&saved.path)), "no se copia un ZIP a medio escribir");
    assert_eq!(fake.saves.load(Ordering::SeqCst), 1);
    assert!(!sstates.join("SLUS-20312 (ABCD1234).99.p2s").exists(), "el original de la ranura de NOVA se retira tras verificar la copia");
    assert_eq!(fs::read(&user_state).unwrap(), b"user");
    assert_eq!(Pcsx2.request_quit(&p).unwrap(), QuitRequest::CloseWindow);

    // Restaurar: el emulador en marcha con el mismo juego confirma la carga.
    Pcsx2.wait_running(&p, Duration::from_secs(5)).unwrap();
    Pcsx2.load_state(&p, &session, &saved, Duration::from_secs(5)).unwrap();

    // Otro juego en marcha: no se da por restaurado.
    *fake.identity.lock().unwrap() = ("SLES-50000".into(), "00000001".into());
    assert!(Pcsx2.load_state(&p, &session, &saved, Duration::from_secs(5)).unwrap_err().contains("otro juego"));

    // Máquina virtual apagada (p. ej. PCSX2 no pudo cargar el estado al arrancar): no se confirma.
    fake.status.store(2, Ordering::SeqCst);
    assert!(Pcsx2.wait_running(&p, Duration::from_secs(1)).is_err());
    assert!(Pcsx2.load_state(&p, &session, &saved, Duration::from_secs(1)).unwrap_err().contains("NO se ha restaurado"));
    assert!(Pcsx2.save_state(&p, &session, Duration::from_secs(1)).unwrap_err().contains("no tiene un juego en marcha"));
}

#[test]
fn save_fails_clearly_without_pine() {
    let t = tempfile::tempdir().unwrap();
    let (exe, game, _) = install(t.path(), true, 47212);
    let p = Pcsx2.detect(&launch(&exe, &[&game.display().to_string()])).unwrap();
    let err = Pcsx2.save_state(&p, &t.path().join("s"), Duration::from_secs(1)).unwrap_err();
    assert!(err.contains("PCSX2 no responde por PINE"), "{err}");
}

#[test]
fn zip_completeness_and_state_names() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.p2s");
    fs::write(&f, b"PK\x03\x04partial").unwrap();
    assert!(!zip_complete(&f));
    fs::write(&f, [b"PK\x03\x04data".as_slice(), b"PK\x05\x06", &[0u8; 18]].concat()).unwrap();
    assert!(zip_complete(&f));
    assert!(state_matches("SLUS-20312 (ABCD1234).99.p2s", "abcd1234", "SLUS-20312"));
    assert!(!state_matches("SLUS-20312 (ABCD1234).01.p2s", "abcd1234", "SLUS-20312"));
    assert!(!state_matches("SLUS-20312 (ABCD1234).99.p2s.backup", "abcd1234", "SLUS-20312"));
    assert!(!state_matches("SLES-50000 (ABCD1234).99.p2s", "abcd1234", "SLUS-20312"));
    assert!(!state_matches("SLUS-20312 (ABCD1234).99.p2s", "", ""));
}

#[test]
fn ini_sections() {
    let ini = "[UI]\nEnablePINE = false\n[EmuCore]\nEnablePINE = true\nPINESlot = 28100\n[Folders]\nSavestates = D:\\states\n";
    assert_eq!(ini_value(ini, "EmuCore", "EnablePINE").as_deref(), Some("true"));
    assert_eq!(ini_value(ini, "emucore", "pineslot").as_deref(), Some("28100"));
    assert_eq!(ini_value(ini, "Folders", "Savestates").as_deref(), Some("D:\\states"));
    assert_eq!(ini_value(ini, "Folders", "Missing"), None);
}
