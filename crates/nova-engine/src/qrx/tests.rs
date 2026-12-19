//! Pruebas de QR-X con una plataforma **simulada**: procesos, hilos, ventanas y arranque de Windows
//! guionizados. Comprueban las decisiones del motor, no a Windows: la suspensión real se prueba con
//! `nova-qr-lab` y en la CI de Linux, y la hibernación real solo con el protocolo manual de
//! `docs/QR-X-S4-VALIDATION.md`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use nova_core::library::LaunchSpec;
use nova_core::qrx::CycleStatus;
use nova_core::sessions::SessionProc;
use nova_database::Database;
use nova_ipc::Request;
use nova_restore::platform::*;
use nova_storage::DataDirs;

use super::*;
use crate::recovery::PowerSignal;

const PID: u32 = 4242;
const HWND: isize = 0x77;

struct World {
    /// (pid, inicio) de cada proceso vivo.
    procs: Vec<(u32, u64)>,
    suspended: HashMap<u32, u32>,
    boot: i64,
    window: bool,
    responsive: bool,
    /// Windows deniega la suspensión.
    deny: bool,
}

struct Sim(Mutex<World>);

impl Sim {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(World {
            procs: vec![(PID, 7)],
            suspended: HashMap::new(),
            boot: 1_000,
            window: true,
            responsive: true,
            deny: false,
        })))
    }
    fn set(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.0.lock().unwrap())
    }
    fn win(&self) -> WindowInfo {
        WindowInfo { hwnd: HWND, pid: PID, visible: true, iconic: false, cloaked: false, tool: false, has_title: true, area: 1_000_000 }
    }
}

impl ProcessPlatform for Sim {
    fn name(&self) -> &'static str {
        "simulada"
    }
    fn snapshot(&self) -> Vec<ProcInfo> {
        let w = self.0.lock().unwrap();
        w.procs.iter().map(|(p, s)| ProcInfo { pid: *p, ppid: 1, name: "juego.exe".into(), image: None, start: *s }).collect()
    }
    fn alive(&self, id: &ProcId) -> bool {
        self.0.lock().unwrap().procs.contains(&(id.pid, id.start))
    }
    fn check_access(&self, _: u32) -> Access {
        Access::Ok
    }
    fn suspend(&self, id: &ProcId) -> Result<(), OpError> {
        if !self.alive(id) {
            return Err(OpError::Gone);
        }
        let mut w = self.0.lock().unwrap();
        if w.deny {
            return Err(OpError::Failed("denegado (prueba)".into()));
        }
        *w.suspended.entry(id.pid).or_default() += 1;
        Ok(())
    }
    fn resume(&self, id: &ProcId) -> Result<(), OpError> {
        if !self.alive(id) {
            return Err(OpError::Gone);
        }
        if let Some(c) = self.0.lock().unwrap().suspended.get_mut(&id.pid) {
            *c = c.saturating_sub(1);
        }
        Ok(())
    }
    fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts> {
        let w = self.0.lock().unwrap();
        let n = |p: u32| if w.suspended.get(&p).copied().unwrap_or(0) > 0 { 4 } else { 0 };
        w.procs.iter().filter(|(p, _)| pids.contains(p)).map(|(p, _)| (*p, ThreadCounts { total: 4, suspended: n(*p) })).collect()
    }
    fn memory(&self, _: u32) -> Option<MemCounters> {
        Some(MemCounters { working_set: 500 << 20, private: 600 << 20, private_ws: Some(400 << 20) })
    }
    fn can_trim(&self) -> bool {
        false
    }
    fn trim(&self, _: &ProcId) -> bool {
        false
    }
    fn windows_of(&self, _: &[u32]) -> Vec<WindowRef> {
        vec![]
    }
    fn minimize(&self, _: WindowRef) {}
    fn restore_focus(&self, _: WindowRef) -> bool {
        true
    }
    fn responsive(&self, _: WindowRef) -> Option<bool> {
        Some(self.0.lock().unwrap().responsive)
    }
    fn request_close(&self, _: &[u32]) {}
    fn foreground_pid(&self) -> Option<u32> {
        None
    }
    fn boot_time(&self) -> i64 {
        self.0.lock().unwrap().boot
    }
    fn candidate_windows(&self, _: &[u32]) -> Vec<WindowInfo> {
        if self.0.lock().unwrap().window {
            vec![self.win()]
        } else {
            vec![]
        }
    }
    fn window_info(&self, w: WindowRef) -> Option<WindowInfo> {
        (w.0 == HWND && self.0.lock().unwrap().window).then(|| self.win())
    }
}

fn engine(data: &Path, sim: &Arc<Sim>) -> Arc<Engine> {
    let dirs = DataDirs::at(data.to_path_buf()).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    let platform: Arc<dyn ProcessPlatform> = Arc::clone(sim) as _;
    Engine::with_platform(dirs, db, vec![], platform)
}

fn add_game(e: &Engine, launch: LaunchSpec) -> GameId {
    e.with_db(|db| db.library().insert_custom("Juego", &launch, None, nova_core::library::LauncherRequirement::Unknown, None, now()))
        .unwrap()
}

/// Un juego abierto, con su proceso ya identificado.
fn running(e: &Engine, tier: SessionTier) -> Session {
    let g = add_game(e, LaunchSpec::Executable { path: "C:/Juegos/juego.exe".into(), args: vec![], working_dir: None });
    let mut s = Session::new(SessionId("s1".into()), g, "Juego".into(), tier, now());
    s.state = SessionState::Running;
    s.boot_time = Some(e.platform.boot_time());
    s.main_hwnd = Some(HWND as i64);
    s.processes = vec![SessionProc { pid: PID, start: 7, name: "juego.exe".into(), baseline_suspended: 0, kernel_pending: vec![] }];
    e.with_db(|db| db.sessions().insert(&s)).unwrap();
    e.refresh_live_count();
    s
}

async fn call(e: &Arc<Engine>, r: Request) -> Value {
    e.handle(r).await.unwrap()
}

fn suspend(s: &Session) -> Request {
    Request::SessionSuspend { id: s.id.to_string() }
}

fn resume(s: &Session) -> Request {
    Request::SessionResume { id: s.id.to_string() }
}

async fn view(e: &Arc<Engine>, s: &Session) -> Value {
    let st = call(e, Request::QuickResumeState).await;
    st["sessions"].as_array().unwrap().iter().find(|x| x["id"] == s.id.as_str()).cloned().unwrap()
}

async fn hibernate(e: &Arc<Engine>, requested_by_nova: bool, meanwhile: impl FnOnce()) {
    if requested_by_nova {
        e.note_hibernate_requested(true);
    }
    e.on_power(PowerSignal::Suspending).await;
    meanwhile();
    e.on_power(PowerSignal::Resumed).await;
}

fn cycles(e: &Engine, s: &Session) -> Vec<S4Cycle> {
    e.with_db(|db| db.qrx().cycles(s.game_id.as_ref().unwrap())).unwrap()
}

async fn until(e: &Engine, s: &Session, want: CycleStatus) {
    for _ in 0..80 {
        if cycles(e, s).first().is_some_and(|c| c.status == want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("el ciclo no llegó a {want:?}: {:?}", cycles(e, s));
}

// ------------------------------------------------------------------ QR1 + S4

#[tokio::test]
async fn five_confirmed_hibernations_validate_a_game() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    for i in 1..=5 {
        call(&e, suspend(&s)).await;
        let v = view(&e, &s).await;
        assert_eq!((v["qrx"]["state"].as_str(), v["qrx"]["persistence"].as_str()), (Some("SUSPENDED"), Some("MEMORY")));
        assert!(!v["qrx"]["survives"].as_array().unwrap().iter().any(|x| x == "REBOOT"), "en memoria no sobrevive a un reinicio");
        hibernate(&e, true, || {}).await;
        assert_eq!(view(&e, &s).await["qrx"]["mechanism"], "QR1_S4");
        assert_eq!(cycles(&e, &s)[0].status, CycleStatus::Pending);

        let back = call(&e, resume(&s)).await;
        assert_eq!(back["processes"][0]["pid"], PID, "es el mismo proceso, no uno nuevo");
        until(&e, &s, CycleStatus::AwaitingUser).await;
        let c = &cycles(&e, &s)[0];
        assert_eq!((c.data["pid_before"].as_u64(), c.data["pid_after"].as_u64()), (Some(PID as u64), Some(PID as u64)));
        assert!(c.data["signals"]["window"].as_bool().unwrap() && c.data["signals"]["responsive"].as_bool().unwrap());
        assert!(c.data["resume_ms"].is_u64());

        let r = call(&e, Request::S4Confirm { cycle_id: c.id, image: true, audio: true, input: true, note: None }).await;
        assert_eq!(r["s4"]["streak"], i);
        assert_eq!(r["s4"]["level"], if i == 5 { "VALIDATED" } else { "IN_PROGRESS" });
    }
}

#[tokio::test]
async fn a_user_reported_problem_fails_the_cycle_and_the_streak() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    call(&e, suspend(&s)).await;
    hibernate(&e, true, || {}).await;
    call(&e, resume(&s)).await;
    until(&e, &s, CycleStatus::AwaitingUser).await;
    let id = cycles(&e, &s)[0].id;
    let ask = |audio| Request::S4Confirm { cycle_id: id, image: true, audio, input: true, note: Some(" chasquidos ".into()) };
    assert_eq!(call(&e, ask(false)).await["s4"]["level"], "FAILED");
    let c = &cycles(&e, &s)[0];
    assert!(c.data["failure"].as_str().unwrap().contains("el sonido"));
    assert_eq!(c.data["user"]["note"], "chasquidos");
    // Una prueba cerrada no se puede reescribir.
    assert_eq!(e.handle(ask(true)).await.unwrap_err().code, "INVALID_STATE");
}

#[tokio::test]
async fn an_ordinary_sleep_is_not_counted_as_a_hibernation() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    call(&e, suspend(&s)).await;
    hibernate(&e, false, || {}).await;
    assert!(cycles(&e, &s).is_empty());
    let v = view(&e, &s).await;
    assert_eq!((v["qrx"]["mechanism"].as_str(), v["continuity"].as_str()), (Some("QR1"), Some("PRESERVED")));
}

#[tokio::test]
async fn a_process_that_does_not_come_back_is_a_failed_cycle() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    call(&e, suspend(&s)).await;
    // El PID sigue existiendo, pero es otro proceso.
    hibernate(&e, true, || sim.set(|w| w.procs = vec![(PID, 99)])).await;
    assert_eq!(cycles(&e, &s)[0].status, CycleStatus::Failed);
    assert_eq!(view(&e, &s).await["qrx"]["state"], "LOST");
}

#[tokio::test]
async fn a_frozen_window_after_hibernating_fails_the_cycle_and_asks_for_attention() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    call(&e, suspend(&s)).await;
    hibernate(&e, true, || sim.set(|w| w.responsive = false)).await;
    call(&e, resume(&s)).await;
    until(&e, &s, CycleStatus::Failed).await;
    let v = view(&e, &s).await;
    assert_eq!(v["state"], "RUNNING", "el proceso existe…");
    assert_eq!(v["qrx"]["state"], "RECOVERY_REQUIRED", "…pero no se da por restaurado");
    assert_eq!(v["qrx"]["health"]["health"], "NOT_RESPONDING");
    // Si la ventana vuelve a responder, el vigilante retira el aviso. El ciclo sigue fallido.
    sim.set(|w| w.responsive = true);
    e.watch_tick().await;
    assert_eq!(view(&e, &s).await["qrx"]["state"], "RUNNING");
    assert_eq!(cycles(&e, &s)[0].status, CycleStatus::Failed);
}

#[tokio::test]
async fn a_reboot_is_lost_reboot_and_never_resumed() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let s = {
        let e = engine(t.path(), &sim);
        let s = running(&e, SessionTier::Qr1);
        call(&e, suspend(&s)).await;
        s
    };
    sim.set(|w| {
        w.boot += 5_000;
        w.procs.clear();
    });
    let e = engine(t.path(), &sim);
    e.reconcile_sessions();
    let v = view(&e, &s).await;
    assert_eq!((v["qrx"]["state"].as_str(), v["recoverable"].as_bool()), (Some("LOST_REBOOT"), Some(false)));
    assert!(e.handle(resume(&s)).await.is_err());
}

// ------------------------------------------------------------------ inventario

#[tokio::test]
async fn a_frozen_game_missing_from_the_database_is_recovered() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let s = {
        let e = engine(t.path(), &sim);
        let s = running(&e, SessionTier::Qr1);
        call(&e, suspend(&s)).await;
        s
    };
    for f in std::fs::read_dir(t.path()).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("nova.db")) {
        std::fs::remove_file(f.path()).unwrap();
    }
    let e = engine(t.path(), &sim);
    e.reconcile_sessions();
    let v = view(&e, &s).await;
    assert_eq!((v["qrx"]["state"].as_str(), v["recoverable"].as_bool()), (Some("RECOVERY_REQUIRED"), Some(true)));
    assert_eq!(call(&e, resume(&s)).await["state"], "RUNNING");
    assert_eq!(sim.0.lock().unwrap().suspended[&PID], 0);
}

#[tokio::test]
async fn the_inventory_never_revives_another_process_nor_a_closed_session() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    call(&e, suspend(&s)).await;
    // La base de datos la conoce: no se duplica.
    assert_eq!(e.recover_from_inventory(), 0);
    e.with_db(|db| db.sessions().find(&s.id)).unwrap().unwrap();
    // Desconocida, pero el PID es ya de otro programa: no se toca.
    let other = tempfile::tempdir().unwrap();
    let e2 = engine(other.path(), &sim);
    std::fs::create_dir_all(other.path().join("qrx")).unwrap();
    let file = "qrx/session-inventory.json";
    std::fs::copy(t.path().join(file), other.path().join(file)).unwrap();
    sim.set(|w| w.procs = vec![(PID, 8)]);
    assert_eq!(e2.recover_from_inventory(), 0);
    // Dañado: se ignora y queda en el diario.
    std::fs::write(other.path().join(file), "{\"sha256\":\"0\",\"body\":\"{}\"}").unwrap();
    assert_eq!(e2.recover_from_inventory(), 0);
    let log = e2.with_db(|db| db.power().recent(1)).unwrap();
    assert_eq!(log[0].kind, "INVENTORY_CORRUPT");
}

// ------------------------------------------------------------------ fallos

#[tokio::test]
async fn a_failed_suspension_leaves_the_game_running_and_says_so() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    sim.set(|w| w.deny = true);
    assert_eq!(e.handle(suspend(&s)).await.unwrap_err().code, "SUSPEND_FAILED");
    let v = view(&e, &s).await;
    assert_eq!((v["state"].as_str(), v["qrx"]["state"].as_str()), (Some("RUNNING"), Some("SUSPEND_FAILED")));
    // El aviso desaparece al conseguirlo.
    sim.set(|w| w.deny = false);
    call(&e, suspend(&s)).await;
    assert_eq!(view(&e, &s).await["qrx"]["state"], "SUSPENDED");
}

// ------------------------------------------------------------------ QRE

/// Un «RetroArch» que atiende la interfaz de red: escribe un estado distinto en cada `SAVE_STATE`.
fn fake_retroarch(root: &Path) -> (LaunchSpec, PathBuf, std::net::UdpSocket) {
    for d in ["cores", "info"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    for (f, b) in [("retroarch.exe", "exe"), ("cores/nes_libretro.dll", "núcleo 1"), ("juego.nes", "rom")] {
        std::fs::write(root.join(f), b).unwrap();
    }
    std::fs::write(root.join("info/nes_libretro.info"), "savestate = \"true\"\n").unwrap();
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = sock.local_addr().unwrap().port();
    std::fs::write(root.join("retroarch.cfg"), format!("network_cmd_enable = \"true\"\nnetwork_cmd_port = \"{port}\"\n")).unwrap();
    let launch = LaunchSpec::Executable {
        path: root.join("retroarch.exe").display().to_string(),
        args: vec!["-L".into(), root.join("cores/nes_libretro.dll").display().to_string(), root.join("juego.nes").display().to_string()],
        working_dir: None,
    };
    (launch, root.to_path_buf(), sock)
}

/// Sesión de emulador en marcha y su servidor de red simulado.
fn emulated(e: &Engine, launch: LaunchSpec, sock: std::net::UdpSocket) -> Session {
    let g = add_game(e, launch.clone());
    let (_, profile) = nova_restore::emulators::detect(&launch).unwrap();
    let mut s = Session::new(SessionId("emu".into()), g, "Juego".into(), SessionTier::QrE, now());
    s.state = SessionState::Running;
    s.emu_json = serde_json::to_string(&profile).ok();
    s.processes = vec![SessionProc { pid: PID, start: 7, name: "retroarch.exe".into(), baseline_suspended: 0, kernel_pending: vec![] }];
    e.with_db(|db| db.sessions().insert(&s)).unwrap();
    let dir = e.session_dir(&s.id).join("nes");
    std::thread::spawn(move || {
        std::fs::create_dir_all(&dir).unwrap();
        let (mut buf, mut n) = ([0u8; 64], 0);
        while let Ok((len, from)) = sock.recv_from(&mut buf) {
            match &buf[..len] {
                b"GET_STATUS" => drop(sock.send_to(b"GET_STATUS PLAYING nes,juego,crc32=1", from)),
                b"SAVE_STATE" => {
                    n += 1;
                    std::fs::write(dir.join("juego.state1"), format!("estado número {n}")).unwrap();
                }
                _ => {}
            }
        }
    });
    s
}

#[tokio::test]
async fn named_states_are_saved_listed_renamed_and_deleted_only_with_confirmation() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(&t.path().join("datos"), &sim);
    let (launch, _, sock) = fake_retroarch(&t.path().join("ra"));
    let s = emulated(&e, launch, sock);
    let save = |name: &str| Request::StateSave { session_id: s.id.to_string(), name: name.into() };
    assert_eq!(e.handle(save("   ")).await.unwrap_err().code, "INVALID_INPUT");
    let a = call(&e, save("Antes del jefe")).await;
    assert_eq!(view(&e, &s).await["state"], "RUNNING", "guardar no cierra el juego");
    let game = s.game_id.clone().unwrap().to_string();
    let info = call(&e, Request::QrxGame { game_id: game.clone() }).await;
    assert_eq!((info["tier"].as_str(), info["states"].as_array().unwrap().len()), (Some("QRE"), 1));

    let id = a["id"].as_str().unwrap().to_string();
    assert_eq!(call(&e, Request::StateRename { id: id.clone(), name: "Jefe".into() }).await["name"], "Jefe");
    let del = |confirm| Request::StateDelete { id: id.clone(), confirm };
    assert_eq!(e.handle(del(false)).await.unwrap_err().code, "CONFIRM_STATE_DELETE");
    let dir = t.path().join("datos/states").join(&id);
    assert!(dir.join("manifest.json").is_file());
    call(&e, del(true)).await;
    assert!(!dir.exists());
}

#[tokio::test]
async fn restoring_a_named_state_keeps_the_one_it_replaces() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(&t.path().join("datos"), &sim);
    let (launch, _, sock) = fake_retroarch(&t.path().join("ra"));
    let s = emulated(&e, launch, sock);
    let first = call(&e, Request::StateSave { session_id: s.id.to_string(), name: "Uno".into() }).await;
    // No se puede cambiar de estado con el juego abierto.
    let restore = || Request::StateRestore { id: first["id"].as_str().unwrap().into(), accept_environment: false };
    assert_eq!(e.handle(restore()).await.unwrap_err().code, "INVALID_STATE");
    // Al suspender se guarda un estado más reciente (el proceso simulado termina al pedírselo).
    sim.set(|w| w.procs.clear());
    let saved = call(&e, suspend(&s)).await;
    assert_eq!((saved["state"].as_str(), saved["qrx"]["persistence"].as_str()), (Some("SAVED"), Some("DISK")));
    assert_eq!(saved["qrx"]["environment"]["status"], "SAME");
    let newest = saved["checkpoint"]["sha256"].as_str().unwrap().to_string();

    let row = e.with_db(|db| db.qrx().state(first["id"].as_str().unwrap())).unwrap().unwrap();
    let ready = e.prepare_restore(&row, false).await.unwrap();
    let cp = ready.checkpoint.unwrap();
    assert_eq!(cp.sha256, row.sha256);
    assert_eq!(std::fs::read_to_string(&cp.path).unwrap(), "estado número 1", "el archivo de trabajo es el elegido");
    let states = e.with_db(|db| db.qrx().states(s.game_id.as_ref().unwrap())).unwrap();
    let backup = states.iter().find(|x| x.kind == "BACKUP").expect("la partida anterior se conserva");
    assert_eq!(backup.sha256, newest);
}

#[tokio::test]
async fn a_changed_core_needs_consent_and_another_game_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(&t.path().join("datos"), &sim);
    let (launch, ra, sock) = fake_retroarch(&t.path().join("ra"));
    let s = emulated(&e, launch, sock);
    sim.set(|w| w.procs.clear());
    call(&e, suspend(&s)).await;

    std::fs::write(ra.join("cores/nes_libretro.dll"), "núcleo 2, actualizado").unwrap();
    assert_eq!(view(&e, &s).await["qrx"]["state"], "ENVIRONMENT_MISMATCH");
    let err = e.handle(resume(&s)).await.unwrap_err();
    assert_eq!((err.code.as_str(), err.data.unwrap()["can_accept"].as_bool()), ("ENVIRONMENT_MISMATCH", Some(true)));
    assert_eq!(view(&e, &s).await["state"], "SAVED", "el estado no se toca");
    call(&e, Request::SessionAcceptEnvironment { id: s.id.to_string() }).await;
    e.check_environment(&e.load_session(&s.id).unwrap()).await.expect("aceptado para estos archivos");
    std::fs::write(ra.join("cores/nes_libretro.dll"), "núcleo 3").unwrap();
    assert!(e.check_environment(&e.load_session(&s.id).unwrap()).await.is_err(), "otro cambio vuelve a preguntar");

    std::fs::write(ra.join("juego.nes"), "otro juego distinto").unwrap();
    let err = e.handle(Request::SessionAcceptEnvironment { id: s.id.to_string() }).await.unwrap_err();
    assert_eq!(err.data.unwrap()["can_accept"], false, "un juego distinto no se puede aceptar");
}

#[tokio::test]
async fn a_damaged_named_state_is_never_loaded() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(&t.path().join("datos"), &sim);
    let (launch, _, sock) = fake_retroarch(&t.path().join("ra"));
    let s = emulated(&e, launch, sock);
    let a = call(&e, Request::StateSave { session_id: s.id.to_string(), name: "Uno".into() }).await;
    let id = a["id"].as_str().unwrap().to_string();
    e.with_db(|db| {
        let mut s = db.sessions().find(&s.id)?.unwrap();
        s.state = SessionState::Ended;
        db.sessions().save(&s, None, None, now())
    })
    .unwrap();
    std::fs::write(t.path().join("datos/states").join(&id).join("juego.state1"), "estado número X").unwrap();
    let err = e.handle(Request::StateRestore { id, accept_environment: true }).await.unwrap_err();
    assert_eq!(err.code, "CHECKPOINT_CORRUPT");
}

#[tokio::test]
async fn native_games_have_no_disk_states_and_autosave_is_opt_in() {
    let t = tempfile::tempdir().unwrap();
    let sim = Sim::new();
    let e = engine(t.path(), &sim);
    let s = running(&e, SessionTier::Qr1);
    let r = e.handle(Request::StateSave { session_id: s.id.to_string(), name: "x".into() }).await;
    assert_eq!(r.unwrap_err().code, "UNSUPPORTED");
    assert_eq!(e.autosave_minutes(), 0);
    assert_eq!(e.handle(Request::QreSetAutosave { minutes: 7 }).await.unwrap_err().code, "INVALID_INPUT");
    call(&e, Request::QreSetAutosave { minutes: 10 }).await;
    assert_eq!(e.autosave_minutes(), 10);
}
