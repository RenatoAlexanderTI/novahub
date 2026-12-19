//! Integración del laboratorio de VRAM con el agente, con un laboratorio **simulado**: permisos,
//! cancelación y registro. No mide ninguna tarjeta.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nova_core::library::{LaunchSpec, LauncherRequirement};
use nova_core::sessions::{Session, SessionId, SessionProc, SessionState, SessionTier};
use nova_database::Database;
use nova_gpulab::model::{AdapterInfo, LabInfo, Mode, Phase, Sources};
use nova_gpulab::protocol::{LabMessage, LabRequest, Target};
use nova_gpulab::report::Report;
use nova_gpulab::safety::Limits;
use nova_gpulab::verify::{Confidence, Outcome, Verdict};
use nova_gpulab::GB;
use nova_ipc::{Event, Request};
use nova_memory::gpu::{AdapterMem, Luid};
use nova_storage::DataDirs;
use serde_json::Value;

use crate::gpu_lab::LabHost;
use crate::{now, Engine};

#[derive(Default)]
struct FakeLab {
    opened: AtomicUsize,
    ran: Mutex<Vec<LabRequest>>,
    /// Sigue «midiendo» hasta que lo cancelan.
    endless: AtomicBool,
    cancelled: AtomicBool,
    crash: AtomicBool,
}

impl LabHost for FakeLab {
    fn available(&self) -> bool {
        true
    }
    fn info(&self) -> Result<LabInfo, String> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(LabInfo {
            adapters: vec![AdapterInfo {
                index: 0,
                name: "GPU simulada".into(),
                luid: Luid { high: 0, low: 1 },
                vendor_id: 0,
                device_id: 0,
                dedicated_video_memory: 8 * GB,
                shared_system_memory: 8 * GB,
                driver: None,
                software: false,
            }],
            selected: Some(0),
            budget: None,
            memory: Some(AdapterMem { dedicated: GB, ..Default::default() }),
            os: "simulado".into(),
            sources: Sources::default(),
        })
    }
    fn run(&self, req: &LabRequest, cancel: &AtomicBool, on: &mut dyn FnMut(LabMessage)) -> Result<(), String> {
        self.ran.lock().unwrap().push(req.clone());
        on(LabMessage::Phase { phase: Phase::Ramp });
        if self.crash.load(Ordering::SeqCst) {
            return Err("se cerró solo".into());
        }
        while self.endless.load(Ordering::SeqCst) {
            if cancel.load(Ordering::SeqCst) {
                self.cancelled.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        on(LabMessage::Finished { report: Box::new(report(req)) });
        Ok(())
    }
}

fn report(req: &LabRequest) -> Report {
    Report {
        schema: 1,
        id: "gpu-1".into(),
        started_at_ms: 1,
        duration_ms: 1,
        simulated: true,
        mode: req.mode,
        target: "prueba".into(),
        os: "simulado".into(),
        adapter: None,
        sources: Sources::default(),
        limits: req.limits.clone(),
        phases: vec![],
        pressure: None,
        recovery: None,
        verdict: Verdict {
            outcome: Outcome::Partial,
            confidence: Confidence::Medium,
            reasons: vec![],
            displaced_bytes: Some(GB),
            displaced_ratio: None,
            gained_bytes: None,
            collateral_bytes: None,
            still_displaced_bytes: None,
            demand_exceeded_free: true,
            reclaim_ms: None,
        },
        errors: vec![],
        ops: vec![],
        samples: vec![],
    }
}

fn engine(dir: &Path) -> (Arc<Engine>, Arc<FakeLab>) {
    let dirs = DataDirs::at(dir.to_path_buf()).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    let e = Engine::new(dirs, db, vec![]);
    let lab = Arc::new(FakeLab::default());
    e.set_lab_host(lab.clone());
    (e, lab)
}

fn session(e: &Engine, state: SessionState) -> SessionId {
    let launch = LaunchSpec::Executable { path: "C:/Juegos/juego.exe".into(), args: vec![], working_dir: None };
    let g = e.with_db(|db| db.library().insert_custom("Juego", &launch, None, LauncherRequirement::Unknown, None, now())).unwrap();
    let mut s = Session::new(SessionId("s1".into()), g, "Juego".into(), SessionTier::Qr1, now());
    s.state = state;
    s.processes = vec![SessionProc { pid: 4_000_000_001, ..Default::default() }];
    e.with_db(|db| db.sessions().insert(&s)).unwrap();
    s.id
}

fn run(mode: &str, session_id: Option<&SessionId>, full_vram: bool, confirm: bool) -> Request {
    Request::GpuLabRun { mode: mode.into(), session_id: session_id.map(|s| s.to_string()), full_vram, confirm }
}

async fn policy(e: &Arc<Engine>, mode: &str, real_games: bool) -> Value {
    e.handle(Request::GpuLabSetPolicy { mode: mode.into(), real_games }).await.unwrap()
}

async fn code(e: &Arc<Engine>, r: Request) -> String {
    e.handle(r).await.unwrap_err().code
}

async fn idle(e: &Arc<Engine>) -> Value {
    for _ in 0..200 {
        let s = e.handle(Request::GpuLabState).await.unwrap();
        if s["running"].is_null() {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("el experimento no terminó");
}

#[tokio::test]
async fn off_by_default_and_never_opens_the_lab() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    let s = e.handle(Request::GpuLabState).await.unwrap();
    assert_eq!(s["policy"], "DISABLED");
    assert_eq!(s["real_games"], false);
    for m in ["PASSIVE", "CONTROLLED"] {
        assert_eq!(code(&e, run(m, None, false, true)).await, "GPU_LAB_DISABLED");
    }
    assert_eq!(code(&e, run("OTRA", None, false, true)).await, "INVALID_INPUT");
    assert_eq!(lab.opened.load(Ordering::SeqCst), 0);
    assert!(lab.ran.lock().unwrap().is_empty());
}

#[tokio::test]
async fn passive_only_measures_and_controlled_needs_confirmation() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    policy(&e, "PASSIVE", true).await;
    assert_eq!(e.handle(Request::GpuLabState).await.unwrap()["real_games"], false, "no se habilitan con esta política");
    assert_eq!(code(&e, run("CONTROLLED", None, false, true)).await, "GPU_LAB_DISABLED");
    e.handle(run("PASSIVE", None, false, false)).await.unwrap();
    idle(&e).await;
    policy(&e, "CONTROLLED", false).await;
    assert_eq!(code(&e, run("CONTROLLED", None, false, false)).await, "CONFIRM_REQUIRED");
    e.handle(run("CONTROLLED", None, false, true)).await.unwrap();
    let s = idle(&e).await;
    assert_eq!(s["last"]["verdict"]["outcome"], "PARTIAL");
    let ran = lab.ran.lock().unwrap();
    assert_eq!((ran[0].mode, &ran[0].target), (Mode::Passive, &Target::None));
    assert_eq!((ran[1].mode, &ran[1].target), (Mode::Controlled, &Target::TestGame { bytes: 2 * GB }));
    assert!(!ran[1].limits.allow_full_vram);
    assert_eq!(ran[1].limits, Limits::default());
}

#[tokio::test]
async fn real_games_need_their_own_permission_and_to_be_suspended() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    let id = session(&e, SessionState::Suspended);
    policy(&e, "CONTROLLED", false).await;
    assert_eq!(code(&e, run("CONTROLLED", Some(&id), false, true)).await, "GPU_LAB_DISABLED");
    policy(&e, "CONTROLLED", true).await;
    e.handle(run("CONTROLLED", Some(&id), false, true)).await.unwrap();
    idle(&e).await;
    assert!(matches!(&lab.ran.lock().unwrap()[0].target, Target::External { pids, .. } if pids == &[4_000_000_001]));
    // El experimento no cambia la sesión: solo añade una nota a su historial.
    let (s, events) = e.with_db(|db| Ok((db.sessions().get(&id)?, db.sessions().events(&id)?))).unwrap();
    assert_eq!(s.state, SessionState::Suspended);
    let note = events.last().unwrap();
    assert!(note.detail.as_deref().unwrap().contains("PARTIAL") && note.to_state.is_none());

    policy(&e, "PASSIVE", false).await;
    policy(&e, "CONTROLLED", false).await;
    assert_eq!(e.handle(Request::GpuLabState).await.unwrap()["real_games"], false);
}

#[tokio::test]
async fn no_pressure_while_a_game_runs() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    let id = session(&e, SessionState::Running);
    policy(&e, "CONTROLLED", true).await;
    assert_eq!(code(&e, run("CONTROLLED", None, false, true)).await, "GAME_RUNNING");
    assert_eq!(code(&e, run("CONTROLLED", Some(&id), false, true)).await, "INVALID_STATE");
    e.handle(run("PASSIVE", Some(&id), false, false)).await.unwrap();
    idle(&e).await;
    assert_eq!(lab.ran.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn cancelled_by_the_user_by_a_game_and_by_windows() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    policy(&e, "CONTROLLED", false).await;
    for how in ["usuario", "juego", "energía", "política"] {
        lab.endless.store(true, Ordering::SeqCst);
        lab.cancelled.store(false, Ordering::SeqCst);
        e.handle(run("CONTROLLED", None, true, true)).await.unwrap();
        assert_eq!(code(&e, run("CONTROLLED", None, false, true)).await, "GPU_LAB_BUSY");
        tokio::time::sleep(Duration::from_millis(50)).await;
        match how {
            "usuario" => assert_eq!(e.handle(Request::GpuLabCancel).await.unwrap()["cancelled"], true),
            "juego" => e.emit(Event::GameLaunched { id: "x".into() }),
            "energía" => e.emit(Event::PowerChanged { phase: "SYSTEM_SUSPENDING".into() }),
            _ => drop(policy(&e, "DISABLED", false).await),
        }
        idle(&e).await;
        assert!(lab.cancelled.load(Ordering::SeqCst), "{how} no canceló");
    }
    assert!(lab.ran.lock().unwrap().iter().all(|r| r.limits.allow_full_vram));
    assert_eq!(e.handle(Request::GpuLabCancel).await.unwrap()["cancelled"], false);
}

#[tokio::test]
async fn a_lab_that_dies_is_reported_and_can_run_again() {
    let t = tempfile::tempdir().unwrap();
    let (e, lab) = engine(t.path());
    policy(&e, "CONTROLLED", false).await;
    lab.crash.store(true, Ordering::SeqCst);
    e.handle(run("CONTROLLED", None, false, true)).await.unwrap();
    assert_eq!(idle(&e).await["error"], "se cerró solo");
    lab.crash.store(false, Ordering::SeqCst);
    e.handle(run("CONTROLLED", None, false, true)).await.unwrap();
    assert!(idle(&e).await["error"].is_null());
}
