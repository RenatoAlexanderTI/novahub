//! Pruebas del motor de sesiones con **procesos reales** (Linux: procfs + SIGSTOP/SIGCONT).
//! No hay plataforma simulada: se lanzan copias reales de `sleep` como "juegos".

use std::fs;
use std::path::Path;
use std::time::Duration;

use nova_core::sessions::SessionState;
use nova_providers::steam::SteamProvider;

use super::*;

fn engine(data: &Path) -> Arc<Engine> {
    let dirs = DataDirs::at(data.to_path_buf()).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    Engine::new(dirs, db, vec![Arc::new(SteamProvider::with_root(data.join("no-steam")))])
}

/// Pone en `exe` un proceso que duerme 120 s y devuelve sus argumentos. Normalmente es una copia de
/// `sleep`; con coreutils multillamada (uutils, p. ej. Ubuntu 26.04) el binario elige la utilidad por
/// su nombre y, renombrado como el juego, no arranca. Entonces se usa una copia de `python3` que
/// duerme: también es un único proceso dentro de la carpeta del juego y con su nombre.
fn install_sleeper(exe: &Path) -> Vec<String> {
    fs::copy("/bin/sleep", exe).unwrap();
    // `NOVA_TEST_PY_SLEEPER=1` fuerza la alternativa para probarla en un sistema con GNU coreutils.
    if std::env::var_os("NOVA_TEST_PY_SLEEPER").is_none()
        && std::process::Command::new(exe).arg("0").stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
    {
        return vec!["120".into()];
    }
    fs::copy("/usr/bin/python3", exe).unwrap();
    vec!["-I".into(), "-c".into(), "import time; time.sleep(120)".into()]
}

/// Copia `sleep` a `<root>/Games/<name>/<name>` y lo registra como juego personalizado.
/// (Se inserta directamente: la validación de la UI exige un ejecutable PE de Windows.)
async fn add_game(e: &Arc<Engine>, root: &Path, name: &str) -> String {
    let dir = root.join("Games").join(name);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(name);
    let args = install_sleeper(&exe);
    let launch = nova_core::library::LaunchSpec::Executable { path: exe.display().to_string(), args, working_dir: None };
    let dir_s = dir.display().to_string();
    let id = e
        .with_db(|db| {
            db.library().insert_custom(name, &launch, Some(&dir_s), nova_core::library::LauncherRequirement::Unknown, None, now())
        })
        .unwrap();
    let report = nova_restore::compat::preliminary_report(Some(&dir), now());
    e.with_db(|db| db.library().set_compat(&id, &report)).unwrap();
    id.to_string()
}

/// Juego de prueba hecho con una copia de `python3` (proceso único) que ejecuta `code`.
async fn add_py_game(e: &Arc<Engine>, root: &Path, name: &str, code: &str) -> String {
    let dir = root.join("Games").join(name);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(name);
    fs::copy("/usr/bin/python3", &exe).unwrap();
    let launch = nova_core::library::LaunchSpec::Executable {
        path: exe.display().to_string(),
        args: vec!["-I".into(), "-c".into(), code.into()],
        working_dir: None,
    };
    let dir_s = dir.display().to_string();
    let id = e
        .with_db(|db| {
            db.library().insert_custom(name, &launch, Some(&dir_s), nova_core::library::LauncherRequirement::Unknown, None, now())
        })
        .unwrap();
    let report = nova_restore::compat::preliminary_report(Some(&dir), now());
    e.with_db(|db| db.library().set_compat(&id, &report)).unwrap();
    id.to_string()
}

fn cpu_ticks(pid: u64) -> u64 {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let rest: Vec<&str> = s.rsplit_once(')').map(|(_, r)| r.split_whitespace().collect()).unwrap_or_default();
    rest.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) + rest.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)
}

async fn qr(e: &Arc<Engine>) -> Value {
    e.handle(Request::QuickResumeState).await.unwrap()
}

async fn session_of(e: &Arc<Engine>, game: &str) -> Value {
    let st = qr(e).await;
    st["sessions"].as_array().unwrap().iter().find(|s| s["game_id"] == game).cloned().unwrap_or(Value::Null)
}

async fn wait_state(e: &Arc<Engine>, game: &str, state: &str) -> Value {
    for _ in 0..60 {
        let s = session_of(e, game).await;
        if s["state"] == state {
            return s;
        }
        e.watch_tick().await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("la sesión de {game} no llegó a {state}: {}", session_of(e, game).await);
}

fn proc_state(pid: u64) -> char {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    s.rfind(')').and_then(|i| s[i + 2..].chars().next()).unwrap_or('?')
}

fn kill(pid: u64) {
    // SAFETY: señal a un proceso hijo de la prueba.
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn launch_suspend_switch_resume_and_lose() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    let b = add_game(&e, t.path(), "beta").await;

    // 1. Lanzar desde NOVA → se identifica el proceso.
    let r = e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    assert_eq!(r["action"], "launched");
    let sa = wait_state(&e, &a, "RUNNING").await;
    assert_eq!(sa["tier"], "QR1");
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    assert_eq!(proc_state(pid_a), 'S');
    assert!(e.has_live_sessions());
    // La biblioteca ve la sesión solo como indicador (dominios separados).
    let g = e.handle(Request::GameGet { id: a.clone() }).await.unwrap();
    assert_eq!(g["session"]["state"], "RUNNING");

    // 2. Cambiar a beta: alpha se suspende de verdad (todos sus hilos detenidos).
    let r = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await.unwrap();
    assert_eq!(r["previous"]["action"], "suspended");
    let sa = session_of(&e, &a).await;
    assert_eq!(sa["state"], "SUSPENDED");
    assert_eq!(proc_state(pid_a), 'T');
    assert!(sa["captured_at"].is_i64());
    assert!(sa["committed_bytes"].is_u64(), "memoria comprometida medida");
    // En Linux no se recorta el working set: no se inventa una cifra.
    assert!(sa["resident_ram_freed_bytes"].is_null());
    let sb = wait_state(&e, &b, "RUNNING").await;
    let pid_b = sb["processes"][0]["pid"].as_u64().unwrap();
    // alpha sigue suspendido mientras beta corre.
    tokio::time::sleep(Duration::from_millis(500)).await;
    e.watch_tick().await;
    assert_eq!(session_of(&e, &a).await["state"], "SUSPENDED");
    assert_eq!(proc_state(pid_a), 'T');

    // 3. Volver a alpha: beta se suspende y alpha se reanuda (mismo PID, sin relanzar).
    let r = e.handle(Request::SwitchTo { game_id: a.clone(), confirm_qr0: false }).await.unwrap();
    assert_eq!(r["previous"]["action"], "suspended", "{r}");
    let sa = session_of(&e, &a).await;
    assert_eq!(sa["state"], "RUNNING");
    assert_eq!(sa["processes"][0]["pid"].as_u64().unwrap(), pid_a, "no se creó un proceso nuevo");
    assert!(sa["last_resumed_at"].is_i64());
    assert_eq!(proc_state(pid_a), 'S');
    assert_eq!(proc_state(pid_b), 'T');
    assert_eq!(qr(&e).await["native_suspended"], 1);

    // 4. Modo automático: varias sesiones a la vez mientras los recursos medidos lo permitan.
    let id_a = sa["id"].as_str().unwrap().to_string();
    let two = e.handle(Request::SessionSuspend { id: id_a.clone() }).await.unwrap();
    assert_eq!(two["state"], "SUSPENDED");
    assert!(two["suspend_ms"].is_u64(), "tiempo de suspensión medido");
    assert_eq!((proc_state(pid_a), proc_state(pid_b)), ('T', 'T'), "dos juegos suspendidos a la vez");
    let st = qr(&e).await;
    assert_eq!(st["native_suspended"], 2);
    assert_eq!(st["policy"]["mode"], "AUTO");
    let back = e.handle(Request::SessionResume { id: id_a.clone() }).await.unwrap();
    assert!(back["resume_ms"].is_u64(), "tiempo de reanudación medido");
    assert_eq!(proc_state(pid_a), 'S');
    // Límite manual: con beta suspendida y límite 1, suspender alpha se rechaza sin tocarlo.
    e.handle(Request::QrSetMaxSuspended { value: 1 }).await.unwrap();
    let err = e.handle(Request::SessionSuspend { id: id_a.clone() }).await.unwrap_err();
    assert_eq!(err.code, "LIMIT");
    assert_eq!(proc_state(pid_a), 'S', "el rechazo no toca el proceso");
    e.handle(Request::QrSetMaxSuspended { value: 0 }).await.unwrap();
    // Mediciones por juego registradas (mediana de reanudación disponible).
    let sa = session_of(&e, &a).await;
    assert!(sa["resume_median_ms"].is_u64());

    // 5. Si el proceso suspendido muere, la sesión se marca perdida.
    kill(pid_b);
    let sb = wait_state(&e, &b, "FAILED").await;
    assert_eq!(sb["failure"], "LOST");
    assert_eq!(sb["recoverable"], false);
    assert!(sb["actions"].as_array().unwrap().iter().any(|x| x == "discard"));
    let id_b = sb["id"].as_str().unwrap().to_string();
    e.handle(Request::SessionDiscard { id: id_b.clone(), confirm: false }).await.unwrap();
    assert!(session_of(&e, &b).await.is_null());

    // 6. Cerrar alpha: exige confirmación; luego cierre ordenado y la sesión termina.
    let err = e.handle(Request::SessionClose { id: id_a.clone(), confirm: false }).await.unwrap_err();
    assert_eq!(err.code, "CONFIRM_CLOSE");
    e.handle(Request::SessionClose { id: id_a.clone(), confirm: true }).await.unwrap();
    for _ in 0..40 {
        e.watch_tick().await;
        if session_of(&e, &a).await.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(session_of(&e, &a).await.is_null(), "sesión terminada al cerrarse el juego");
    assert!(!e.has_live_sessions());

    // Historial completo de transiciones.
    let ev = e.handle(Request::SessionEvents { id: id_a }).await.unwrap();
    let states: Vec<&str> = ev.as_array().unwrap().iter().filter_map(|x| x["to_state"].as_str()).collect();
    for s in ["LAUNCHING", "RUNNING", "CAPTURING", "SUSPENDED", "RESTORING", "ENDED"] {
        assert!(states.contains(&s), "falta {s} en {states:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_reconciliation_and_reboot_detection() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    let e = engine(&data);
    let a = add_game(&e, t.path(), "gamma").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    let id = s["id"].as_str().unwrap().to_string();
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    e.handle(Request::SessionSuspend { id: id.clone() }).await.unwrap();
    assert_eq!(proc_state(pid), 'T');
    drop(e);

    // NOVA se reinicia con el juego aún suspendido: la sesión sigue siendo recuperable.
    let e = engine(&data);
    e.reconcile_sessions();
    let s = session_of(&e, &a).await;
    assert_eq!(s["state"], "SUSPENDED");
    assert_eq!(s["recoverable"], true);
    assert!(e.has_live_sessions());
    drop(e);

    // Simula un reinicio de Windows: tras un reinicio real el proceso no existe y el arranque
    // registrado no coincide. (Si el proceso siguiera vivo con la misma identidad, no podría
    // venir de un arranque anterior y la sesión se conservaría: ver
    // `reconcile_keeps_live_sessions_even_if_boot_time_differs`.)
    kill(pid);
    tokio::time::sleep(Duration::from_millis(200)).await;
    {
        let db = Database::open(&data.join("nova.db")).unwrap();
        let mut sess = db.sessions().find(&SessionId(id.clone())).unwrap().unwrap();
        sess.boot_time = sess.boot_time.map(|b| b - 86_400);
        db.sessions().save(&sess, Some(sess.state), None, now()).unwrap();
    }
    let e = engine(&data);
    e.reconcile_sessions();
    let s = session_of(&e, &a).await;
    assert_eq!(s["state"], "FAILED");
    assert_eq!(s["failure"], "LOST_REBOOT");
    assert!(s["detail"].as_str().unwrap().contains("reinici"));
    // Limpieza: el proceso real se reanuda y se termina.
    unsafe {
        libc::kill(pid as i32, libc::SIGCONT);
    }
    kill(pid);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn incompatible_games_open_normally_and_are_never_suspended() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "delta").await;
    let b = add_game(&e, t.path(), "epsilon").await;
    // Anticheat en la carpeta de delta → QR-0.
    fs::create_dir_all(t.path().join("Games/delta/EasyAntiCheat")).unwrap();
    let report = nova_restore::compat::preliminary_report(Some(&t.path().join("Games/delta")), now());
    e.with_db(|db| db.library().set_compat(&GameId(a.clone()), &report)).unwrap();
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    assert_eq!(s["tier"], "QR0");
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    let id = s["id"].as_str().unwrap().to_string();
    assert!(!s["actions"].as_array().unwrap().iter().any(|x| x == "suspend"));
    let err = e.handle(Request::SessionSuspend { id: id.clone() }).await.unwrap_err();
    assert_eq!(err.code, "QR0");

    // Cambiar a otro juego exige confirmación y nunca suspende delta.
    let err = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await.unwrap_err();
    assert_eq!(err.code, "CONFIRM_QR0");
    assert!(err.message.contains("empezar de nuevo"));
    let r = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: true }).await.unwrap();
    assert_eq!(r["previous"]["action"], "left_running");
    assert_eq!(proc_state(pid), 'S', "QR-0 nunca se suspende");
    let sb = wait_state(&e, &b, "RUNNING").await;
    kill(pid);
    kill(sb["processes"][0]["pid"].as_u64().unwrap());
}

/// QR-E de extremo a extremo con RetroArch real. Requiere `NOVA_TEST_RETROARCH="<retroarch>|<núcleo>|<rom>"`
/// (y una sesión gráfica); sin la variable la prueba no hace nada.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qre_real_retroarch_save_quit_restore() {
    let Ok(spec) = std::env::var("NOVA_TEST_RETROARCH") else { return };
    let parts: Vec<&str> = spec.split('|').collect();
    let (ra, core, rom) = (parts[0], parts[1], parts[2]);
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    let e = engine(&data);
    let launch =
        nova_core::library::LaunchSpec::Executable { path: ra.into(), args: vec!["-L".into(), core.into(), rom.into()], working_dir: None };
    let id = e
        .with_db(|db| db.library().insert_custom("Retro", &launch, None, nova_core::library::LauncherRequirement::Unknown, None, now()))
        .unwrap()
        .to_string();
    e.handle(Request::GameLaunch { id: id.clone() }).await.unwrap();
    let s = wait_state(&e, &id, "RUNNING").await;
    assert_eq!(s["tier"], "QRE", "{s}");
    assert_eq!(s["emulator"], "RetroArch");
    let sid = s["id"].as_str().unwrap().to_string();
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;

    // Guardar = estado en disco verificado + emulador cerrado (libera RAM y VRAM de verdad).
    let saved = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    assert_eq!(saved["state"], "SAVED", "{saved}");
    assert!(saved["checkpoint"]["sha256"].as_str().unwrap().len() == 64);
    assert!(!Path::new(&format!("/proc/{pid}")).exists() || proc_state(pid) == 'Z', "RetroArch cerrado");

    // «Apagado completo»: el agente desaparece y el siguiente arranca en otro arranque de
    // Windows (boot_time distinto). El estado guardado sigue disponible y verificable.
    drop(e);
    {
        let db = Database::open(&data.join("nova.db")).unwrap();
        let mut sess = db.sessions().find(&SessionId(sid.clone())).unwrap().unwrap();
        sess.boot_time = sess.boot_time.map(|b| b - 86_400);
        db.sessions().save(&sess, Some(sess.state), None, now()).unwrap();
    }
    let e = engine(&data);
    e.reconcile_sessions();
    assert_eq!(session_of(&e, &id).await["state"], "SAVED", "el checkpoint sobrevive al «apagado»");

    // Restaurar = nuevo proceso + carga confirmada por RetroArch.
    let back = e.handle(Request::SessionResume { id: sid.clone() }).await.unwrap();
    assert_eq!(back["state"], "RUNNING", "{back}");
    let pid2 = back["processes"][0]["pid"].as_u64().unwrap();
    assert_ne!(pid, pid2);
    let ev = e.handle(Request::SessionEvents { id: sid.clone() }).await.unwrap();
    assert!(ev.to_string().contains("confirmado por el emulador"));

    // QR-P: guardar otra vez y dañar la copia de trabajo del emulador: se repone desde el
    // almacén de checkpoints (copia verificada + manifiesto) y la restauración sigue adelante.
    let saved = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    let path = saved["checkpoint"]["path"].as_str().unwrap().to_string();
    let store = e.checkpoint_store(&nova_core::sessions::SessionId(sid.clone()));
    let manifest = store.latest_valid().expect("checkpoint verificado en el almacén");
    assert_eq!(manifest.sha256, saved["checkpoint"]["sha256"].as_str().unwrap());
    assert_eq!(manifest.adapter, "retroarch");
    let mut bytes = fs::read(&path).unwrap();
    bytes[0] ^= 0xFF;
    fs::write(&path, &bytes).unwrap();
    let back = e.handle(Request::SessionResume { id: sid.clone() }).await.unwrap();
    assert_eq!(back["state"], "RUNNING", "reparado desde el almacén: {back}");

    // Si también se daña la copia del almacén, la restauración se niega (nunca se carga un
    // estado no verificado).
    let saved = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    let path = saved["checkpoint"]["path"].as_str().unwrap().to_string();
    let manifest = store.latest_valid().unwrap();
    for f in [std::path::PathBuf::from(&path), store.dir().join(&manifest.file)] {
        let mut bytes = fs::read(&f).unwrap();
        bytes[0] ^= 0xFF;
        fs::write(&f, bytes).unwrap();
    }
    let err = e.handle(Request::SessionResume { id: sid.clone() }).await.unwrap_err();
    assert_eq!(err.code, "CHECKPOINT_CORRUPT");
    let s = session_of(&e, &id).await;
    assert_eq!(s["failure"], "CORRUPT");
    e.handle(Request::SessionDiscard { id: sid, confirm: true }).await.unwrap();
    assert!(!Path::new(&path).exists());
    assert!(!store.dir().exists(), "descartar borra también el almacén");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn suspended_game_uses_no_cpu_and_is_closed_in_order() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    // Un «juego» que consume CPU sin parar.
    let a = add_py_game(&e, t.path(), "busy", "while True: pass").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    let id = s["id"].as_str().unwrap().to_string();
    // Control: en marcha consume CPU.
    let c0 = cpu_ticks(pid);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(cpu_ticks(pid) > c0, "el proceso de prueba debe consumir CPU en marcha");

    let v = e.handle(Request::SessionSuspend { id: id.clone() }).await.unwrap();
    assert_eq!(v["state"], "SUSPENDED");
    assert_eq!(v["lifecycle"], "SUSPENDED");
    assert!(v["cpu_time_at_suspend_ms"].is_u64(), "CPU medida al suspender");
    let c1 = cpu_ticks(pid);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(cpu_ticks(pid), c1, "suspendido no consume CPU");
    let s = session_of(&e, &a).await;
    assert_eq!(s["live"]["cpu_ms_while_suspended"], 0, "la vista lo mide: {}", s["live"]);
    assert!(s["live"]["private_ws"].is_u64(), "working set privado medido (RssAnon)");
    assert!(s["actions"].as_array().unwrap().iter().any(|x| x == "force_close"));

    // Cerrar una sesión suspendida: se descongela, se pide el cierre y se espera a que termine.
    let r = e.handle(Request::SessionClose { id: id.clone(), confirm: true }).await.unwrap();
    assert_eq!(r["close_requested"], true);
    // Ya no está congelado (si lo estuviera, SIGTERM quedaría pendiente para siempre).
    assert_ne!(proc_state(pid), 'T');
    let mut ended = false;
    for _ in 0..40 {
        e.watch_tick().await;
        if session_of(&e, &a).await.is_null() {
            ended = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ended, "el juego atendió el cierre y la sesión terminó");
    let ev = e.handle(Request::SessionEvents { id }).await.unwrap();
    let states: Vec<&str> = ev.as_array().unwrap().iter().filter_map(|x| x["to_state"].as_str()).collect();
    assert!(states.windows(2).any(|w| w == ["SUSPENDED", "CLOSING"]), "{states:?}");
    assert_eq!(*states.last().unwrap(), "ENDED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn game_that_ignores_close_is_reported_and_force_closed_only_on_confirmation() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_py_game(
        &e,
        t.path(),
        "stubborn",
        "import signal, time\nsignal.signal(signal.SIGTERM, signal.SIG_IGN)\nwhile True: time.sleep(1)",
    )
    .await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    let id = s["id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await; // que el juego instale su manejador
    e.handle(Request::SessionClose { id: id.clone(), confirm: true }).await.unwrap();
    assert_eq!(session_of(&e, &a).await["state"], "CLOSING");
    assert_eq!(session_of(&e, &a).await["lifecycle"], "CLOSING");
    // No se cierra: tras el tiempo límite vuelve a «en marcha» con aviso; no se mata nada.
    let s = wait_state(&e, &a, "RUNNING").await;
    assert!(s["detail"].as_str().unwrap().contains("no se cerró"), "{}", s["detail"]);
    assert_ne!(proc_state(pid), '?', "el proceso sigue vivo: NOVA no lo terminó por su cuenta");
    assert!(s["actions"].as_array().unwrap().iter().any(|x| x == "force_close"));
    // Forzar exige confirmación.
    let err = e.handle(Request::SessionForceClose { id: id.clone(), confirm: false }).await.unwrap_err();
    assert_eq!(err.code, "CONFIRM_FORCE_CLOSE");
    assert_ne!(proc_state(pid), '?');
    e.handle(Request::SessionForceClose { id: id.clone(), confirm: true }).await.unwrap();
    assert!(session_of(&e, &a).await.is_null(), "sesión terminada tras el cierre forzado");
    assert!(matches!(proc_state(pid), '?' | 'Z'), "proceso terminado");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn external_resume_is_detected_and_switching_never_duplicates_sessions() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "kappa").await;
    let b = add_game(&e, t.path(), "lambda").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    let pid_a = s["processes"][0]["pid"].as_u64().unwrap();
    let id_a = s["id"].as_str().unwrap().to_string();
    e.handle(Request::SessionSuspend { id: id_a.clone() }).await.unwrap();
    assert_eq!(proc_state(pid_a), 'T');
    // Otro programa lo reanuda: NOVA no debe seguir mostrándolo como suspendido.
    unsafe {
        libc::kill(pid_a as i32, libc::SIGCONT);
    }
    let s = wait_state(&e, &a, "RUNNING").await;
    assert!(s["detail"].as_str().unwrap().contains("fuera de NOVA"));

    // Alternar varias veces: una sola sesión por juego y los mismos procesos.
    for i in 0..4 {
        let target = if i % 2 == 0 { &b } else { &a };
        e.handle(Request::SwitchTo { game_id: target.clone(), confirm_qr0: false }).await.unwrap();
        wait_state(&e, target, "RUNNING").await;
    }
    let st = qr(&e).await;
    let sessions = st["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    assert_eq!(sessions.iter().filter(|x| x["game_id"] == a.as_str()).count(), 1);
    assert_eq!(session_of(&e, &a).await["processes"][0]["pid"].as_u64().unwrap(), pid_a, "mismo proceso, sin relanzar");
    assert_eq!(st["native_suspended"], 1);
    assert!(st["capacity"]["capacity"].is_string(), "capacidad informada: {}", st["capacity"]);
    for s in sessions {
        let pid = s["processes"][0]["pid"].as_u64().unwrap();
        unsafe {
            libc::kill(pid as i32, libc::SIGCONT);
        }
        kill(pid);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_restart_while_closing_keeps_the_game_running() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    let e = engine(&data);
    let a = add_game(&e, t.path(), "mu").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    let id = SessionId(s["id"].as_str().unwrap().to_string());
    drop(e);
    // El agente se cerró mientras esperaba un cierre que el juego no completó.
    {
        let db = Database::open(&data.join("nova.db")).unwrap();
        let mut sess = db.sessions().find(&id).unwrap().unwrap();
        sess.state = SessionState::Closing;
        db.sessions().save(&sess, Some(SessionState::Running), None, now()).unwrap();
    }
    let e = engine(&data);
    e.reconcile_sessions();
    let s = session_of(&e, &a).await;
    assert_eq!(s["state"], "RUNNING");
    assert!(s["detail"].as_str().unwrap().contains("sigue abierto"));
    kill(pid);
    let s = wait_state(&e, &a, "RUNNING").await; // el vigilante aún no pasó
    let _ = s;
    for _ in 0..20 {
        e.watch_tick().await;
        if session_of(&e, &a).await.is_null() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("la sesión debía terminar al cerrarse el juego");
}

/// Espera a que la sesión del juego termine (sale de la lista de sesiones vivas).
async fn wait_gone(e: &Arc<Engine>, game: &str) {
    for _ in 0..60 {
        let s = session_of(e, game).await;
        if s.is_null() || s["state"] == "ENDED" {
            return;
        }
        e.watch_tick().await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("la sesión de {game} no terminó");
}

/// Clasificación de compatibilidad con procesos reales: ciclos completos, migración de los
/// bloqueos heredados (un único fallo de una versión anterior), incompatibilidad confirmada y
/// reevaluación que conserva el historial.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compatibility_classification_end_to_end() {
    use crate::qr_compat::{Attempt, History, Outcome};
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "kappa").await;
    let ga = GameId(a.clone());

    // 1. Bloqueo heredado de la versión anterior tras un único fallo → migrado, no bloquea.
    e.with_db(|db| {
        db.settings().set(
            &format!("qr.blocked.{a}"),
            "La suspensión no fue segura (el proceso auxiliar x.exe (#1) no quedó completamente suspendido (9/11 hilos)). NOVA la canceló…",
        )
    })
    .unwrap();
    e.reconcile_sessions();
    assert!(e.with_db(|db| db.settings().get(&format!("qr.blocked.{a}"))).unwrap().is_none());
    let c = e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap();
    assert_eq!(c["compat"]["status"], "PENDING_TESTS");
    assert_eq!(c["attempts"][0]["outcome"], "LEGACY", "el bloqueo antiguo queda en el historial");

    // 2. Tres ciclos reales suspender + reanudar → Compatible.
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let s = wait_state(&e, &a, "RUNNING").await;
    assert_eq!(s["tier"], "QR1");
    let id = s["id"].as_str().unwrap().to_string();
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    for i in 0..3 {
        e.handle(Request::SessionSuspend { id: id.clone() }).await.unwrap();
        assert_eq!(proc_state(pid), 'T');
        e.handle(Request::SessionResume { id: id.clone() }).await.unwrap();
        assert_ne!(proc_state(pid), 'T');
        let c = e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap();
        let expect = if i < 2 { "PENDING_TESTS" } else { "COMPATIBLE" };
        assert_eq!(c["compat"]["status"], expect, "ciclo {i}: {c}");
    }
    kill(pid);
    wait_gone(&e, &a).await;

    // 3. Misma firma 3 veces en 2 lanzamientos → incompatibilidad confirmada: se abre en QR-0.
    let b = add_game(&e, t.path(), "lambda").await;
    let gb = GameId(b.clone());
    let mut h = History::default();
    for (i, sess) in ["s1", "s1", "s2"].iter().enumerate() {
        let mut x =
            Attempt::new(now() - 10 + i as i64, Some(sess.to_string()), Outcome::PartialSuspension, "crs-handler.exe no quedó suspendido");
        x.process = Some("crs-handler.exe".into());
        x.kind = Some("USER_CPU".into());
        h.attempts.push(x);
    }
    e.with_db(|db| db.settings().set(&crate::qr_compat::setting_key(&b), &serde_json::to_string(&h).unwrap())).unwrap();
    e.handle(Request::GameLaunch { id: b.clone() }).await.unwrap();
    let s = wait_state(&e, &b, "RUNNING").await;
    assert_eq!(s["tier"], "QR0");
    assert!(s["detail"].as_str().unwrap().starts_with("Incompatibilidad confirmada"), "{}", s["detail"]);
    let pid_b = s["processes"][0]["pid"].as_u64().unwrap();
    kill(pid_b);
    wait_gone(&e, &b).await;

    // 4. Volver a evaluar: el siguiente lanzamiento vuelve a intentarlo; el historial se conserva.
    e.handle(Request::QrResetGameCompat { game_id: b.clone() }).await.unwrap();
    let c = e.handle(Request::QrGameCompat { game_id: b.clone() }).await.unwrap();
    assert_eq!(c["compat"]["status"], "PENDING_TESTS");
    assert_eq!(c["attempts"].as_array().unwrap().len(), 3);
    e.handle(Request::GameLaunch { id: b.clone() }).await.unwrap();
    let s = wait_state(&e, &b, "RUNNING").await;
    assert_eq!(s["tier"], "QR1");
    kill(s["processes"][0]["pid"].as_u64().unwrap());
    let _ = (ga, gb);
}

/// R1: si el juego destino no llega a abrirse, el juego que el cambio suspendió se reanuda y el
/// error lo dice (el usuario nunca se queda sin juego en marcha).
#[tokio::test(flavor = "multi_thread")]
async fn switch_rolls_back_when_the_target_fails_to_launch() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    let b = add_game(&e, t.path(), "broken").await;
    // El ejecutable del destino desaparece después de registrarlo: el lanzamiento fallará.
    fs::remove_file(t.path().join("Games").join("broken").join("broken")).unwrap();

    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();

    let err = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await.unwrap_err();
    let data = err.data.clone().expect("el error informa del juego anterior");
    assert_eq!(data["previous_restored"], true, "{err:?}");
    assert_eq!(data["previous_session"], sa["id"]);
    assert!(err.message.contains("Se reanudó el juego anterior"), "{}", err.message);
    let sa = session_of(&e, &a).await;
    assert_eq!(sa["state"], "RUNNING");
    assert_eq!(proc_state(pid_a), 'S', "alpha vuelve a ejecutarse");
    assert_eq!(qr(&e).await["native_suspended"], 0);
    kill(pid_a);
}

/// R5: «no suspender nunca» se guarda, se informa y bloquea la suspensión sin cerrar el juego.
#[tokio::test(flavor = "multi_thread")]
async fn never_suspend_preference_blocks_suspension() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    let r = e.handle(Request::QrSetNever { game_id: a.clone(), never: true }).await.unwrap();
    assert_eq!(r["never"], true);
    assert_eq!(e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap()["never"], true);

    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    let err = e.handle(Request::SessionSuspend { id: sa["id"].as_str().unwrap().to_string() }).await.unwrap_err();
    assert_eq!(err.code, "USER_BLOCKED", "{err:?}");
    assert_eq!(proc_state(pid_a), 'S');
    assert_eq!(session_of(&e, &a).await["state"], "RUNNING");

    e.handle(Request::QrSetNever { game_id: a.clone(), never: false }).await.unwrap();
    assert_eq!(e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap()["never"], false);
    kill(pid_a);
}

/// Modo de foco y overlay por juego: se guarda, se informa, se valida y cambia la suspensión
/// («Activación controlada»: sus ventanas no se ocultan de Alt+Tab). Sin un juego en primer plano,
/// preparar la capa de NOVA no toca nada.
#[tokio::test(flavor = "multi_thread")]
async fn window_mode_is_per_game_and_changes_how_windows_are_handled() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    assert_eq!(e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap()["window_mode"], "STANDARD");
    let err = e.handle(Request::QrSetWindowMode { game_id: a.clone(), mode: "EXCLUSIVE".into() }).await.unwrap_err();
    assert_eq!(err.code, "INVALID_ARGUMENT");
    let r = e.handle(Request::QrSetWindowMode { game_id: a.clone(), mode: "CONTROLLED".into() }).await.unwrap();
    assert_eq!(r["window_mode"], "CONTROLLED");
    assert_eq!(r["label"], "Activación controlada");
    assert_eq!(e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap()["window_mode"], "CONTROLLED");

    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let sid = sa["id"].as_str().unwrap().to_string();
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    // Linux sin sesión gráfica: no hay primer plano, así que la capa se muestra sin tocar el juego.
    assert_eq!(e.prepare_overlay().await["action"], "none");
    let s = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    assert_eq!(s["state"], "SUSPENDED", "{s}");
    let ev = e.handle(Request::SessionEvents { id: sid.clone() }).await.unwrap().to_string();
    assert!(ev.contains("Activación controlada: ventanas minimizadas, sin ocultarlas de Alt+Tab"), "{ev}");
    let back = e.handle(Request::SessionResume { id: sid }).await.unwrap();
    assert_eq!(back["state"], "RUNNING", "{back}");

    e.handle(Request::QrSetWindowMode { game_id: a.clone(), mode: "STANDARD".into() }).await.unwrap();
    assert_eq!(e.handle(Request::QrGameCompat { game_id: a.clone() }).await.unwrap()["window_mode"], "STANDARD");
    kill(pid_a);
}

/// QR-S: Windows suspende/hiberna el equipo con una sesión suspendida y otra en marcha. Al volver,
/// la suspendida sigue siendo la misma (PID + creación) y se puede reanudar; la que se cerró
/// durante la suspensión se marca como perdida. Nada se reanuda solo.
#[tokio::test(flavor = "multi_thread")]
async fn system_sleep_preserves_sessions_and_reports_losses() {
    use crate::recovery::PowerSignal;
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    let b = add_game(&e, t.path(), "beta").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await.unwrap();
    let sb = wait_state(&e, &b, "RUNNING").await;
    let pid_b = sb["processes"][0]["pid"].as_u64().unwrap();
    assert_eq!(session_of(&e, &a).await["state"], "SUSPENDED");

    let r = e.on_power(PowerSignal::Suspending).await;
    assert_eq!(r["sessions"], 2);
    assert_eq!(session_of(&e, &a).await["continuity"], "SYSTEM_SUSPENDED");
    assert_eq!(e.handle(Request::PowerState).await.unwrap()["phase"], "SYSTEM_SUSPENDING");
    // Durante la transición el vigilante no actúa.
    e.watch_tick().await;
    assert_eq!(proc_state(pid_a), 'T');

    // beta se cierra «durante la hibernación».
    kill(pid_b);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = e.on_power(PowerSignal::Resumed).await;
    assert_eq!(r["scenario"], "SYSTEM_RESUME");
    assert_eq!((r["preserved"].as_u64(), r["lost"].as_u64()), (Some(1), Some(1)), "{r}");

    let sa = session_of(&e, &a).await;
    assert_eq!(sa["state"], "SUSPENDED", "no se reanuda sola");
    assert_eq!(sa["continuity"], "PRESERVED");
    assert_eq!(proc_state(pid_a), 'T');
    let beta_id = nova_core::sessions::SessionId(sb["id"].as_str().unwrap().to_string());
    let beta = e.with_db(|db| db.sessions().get(&beta_id)).unwrap();
    assert_eq!(beta.state, SessionState::Ended);
    assert_eq!(beta.continuity, Some(nova_core::sessions::Continuity::Lost));

    let ps = e.handle(Request::PowerState).await.unwrap();
    assert_eq!(ps["phase"], "NORMAL");
    let kinds: Vec<&str> = ps["events"].as_array().unwrap().iter().filter_map(|x| x["kind"].as_str()).collect();
    assert_eq!(&kinds[..3], ["RECONCILED", "SYSTEM_RESUMED", "SYSTEM_SUSPENDING"], "{kinds:?}");
    assert_eq!(ps["last_recovery"]["preserved"], 1);

    // La sesión conservada se reanuda con el mismo proceso.
    e.handle(Request::SwitchTo { game_id: a.clone(), confirm_qr0: false }).await.unwrap();
    let sa = session_of(&e, &a).await;
    assert_eq!(sa["state"], "RUNNING");
    assert_eq!(sa["processes"][0]["pid"].as_u64().unwrap(), pid_a);
    assert_eq!(proc_state(pid_a), 'S');
    kill(pid_a);
}

/// QR-S: sin notificación de energía, un salto de reloj entre pasadas del vigilante dispara la
/// reconciliación (idempotente; la sesión viva se conserva).
#[tokio::test(flavor = "multi_thread")]
async fn clock_gap_triggers_reconciliation() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    e.handle(Request::SessionSuspend { id: sa["id"].as_str().unwrap().to_string() }).await.unwrap();

    assert!(!e.power_watch(1_000));
    assert!(!e.power_watch(1_002));
    assert!(e.power_watch(1_002 + crate::recovery::CLOCK_GAP_SECS), "salto de reloj detectado");
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if e.handle(Request::PowerState).await.unwrap()["last_recovery"].is_object() {
            break;
        }
    }
    let ps = e.handle(Request::PowerState).await.unwrap();
    assert_eq!(ps["last_recovery"]["scenario"], "CLOCK_GAP", "{ps}");
    assert_eq!(session_of(&e, &a).await["state"], "SUSPENDED");
    assert_eq!(proc_state(pid_a), 'T');
    kill(pid_a);
}

/// La identidad verificada manda sobre el instante de arranque: un proceso suspendido que sigue
/// vivo con la misma identidad no se marca como «perdido por reinicio» aunque el arranque
/// registrado no coincida (reloj reajustado tras hibernar, Inicio rápido…).
#[tokio::test(flavor = "multi_thread")]
async fn reconcile_keeps_live_sessions_even_if_boot_time_differs() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let a = add_game(&e, t.path(), "alpha").await;
    e.handle(Request::GameLaunch { id: a.clone() }).await.unwrap();
    let sa = wait_state(&e, &a, "RUNNING").await;
    let pid_a = sa["processes"][0]["pid"].as_u64().unwrap();
    let id = sa["id"].as_str().unwrap().to_string();
    e.handle(Request::SessionSuspend { id: id.clone() }).await.unwrap();
    let sid = nova_core::sessions::SessionId(id);
    let mut s = e.with_db(|db| db.sessions().get(&sid)).unwrap();
    s.boot_time = s.boot_time.map(|b| b - 100_000);
    e.with_db(|db| db.sessions().save(&s, Some(s.state), None, now())).unwrap();

    e.reconcile_sessions();
    assert_eq!(session_of(&e, &a).await["state"], "SUSPENDED");
    assert_eq!(proc_state(pid_a), 'T');
    kill(pid_a);
}

#[tokio::test]
async fn resource_profile_is_stored_and_reported() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"));
    let st = e.handle(Request::QuickResumeState).await.unwrap();
    assert_eq!(st["policy"]["profile"], "BALANCED");
    let r = e.handle(Request::QrSetResourceProfile { profile: "PERFORMANCE".into() }).await.unwrap();
    assert_eq!(r["safety_margin_bytes"], 3u64 * 1024 * 1024 * 1024);
    let st = e.handle(Request::QuickResumeState).await.unwrap();
    assert_eq!(st["policy"]["profile"], "PERFORMANCE");
    assert_eq!(st["policy"]["safety_margin_bytes"], 3u64 * 1024 * 1024 * 1024);
    let bad = e.handle(Request::QrSetResourceProfile { profile: "TURBO".into() }).await.unwrap_err();
    assert_eq!(bad.code, "INVALID_INPUT");
}

/// QR-E con PCSX2 por PINE de extremo a extremo, contra un PCSX2 simulado (`testdata/fake_pcsx2.py`)
/// que habla PINE por el mismo socket que el real: guardar en la ranura de NOVA, cerrar el emulador
/// pidiendo el cierre de su ventana (PINE no tiene orden de salida), reabrir con `-statefile` y
/// confirmar por PINE que es el mismo juego. Se omite si no hay python3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qre_pcsx2_pine_save_close_restore() {
    if std::process::Command::new("python3").arg("-c").arg("0").status().map(|s| !s.success()).unwrap_or(true) {
        eprintln!("python3 no disponible: se omite la prueba de PCSX2 simulado");
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("PCSX2");
    fs::create_dir_all(root.join("inis")).unwrap();
    fs::create_dir_all(root.join("sstates")).unwrap();
    fs::write(root.join("portable.ini"), "").unwrap();
    fs::write(root.join("inis/PCSX2.ini"), "[EmuCore]\nEnablePINE = true\nPINESlot = 47213\n[Folders]\nSavestates = sstates\n").unwrap();
    let exe = root.join("pcsx2-qt");
    fs::write(&exe, include_str!("testdata/fake_pcsx2.py")).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let iso = root.join("game.iso");
    fs::write(&iso, b"iso").unwrap();
    let user_state = root.join("sstates/SLUS-20312 (ABCD1234).01.p2s");
    fs::write(&user_state, b"user").unwrap();

    let data = t.path().join("data");
    let e = engine(&data);
    let launch = nova_core::library::LaunchSpec::Executable {
        path: exe.display().to_string(),
        args: vec![iso.display().to_string()],
        working_dir: None,
    };
    let id = e
        .with_db(|db| db.library().insert_custom("PS2", &launch, None, nova_core::library::LauncherRequirement::Unknown, None, now()))
        .unwrap()
        .to_string();
    e.handle(Request::GameLaunch { id: id.clone() }).await.unwrap();
    let s = wait_state(&e, &id, "RUNNING").await;
    assert_eq!(s["tier"], "QRE", "{s}");
    assert_eq!(s["emulator"], "PCSX2");
    let sid = s["id"].as_str().unwrap().to_string();
    let pid = s["processes"][0]["pid"].as_u64().unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await; // el simulado abre su socket

    // Guardar = estado verificado en la carpeta de la sesión + emulador cerrado por su ventana.
    let saved = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    assert_eq!(saved["state"], "SAVED", "{saved}");
    assert!(saved["detail"].is_null(), "sin avisos: {saved}");
    let path = saved["checkpoint"]["path"].as_str().unwrap().to_string();
    assert!(path.contains(&sid) && path.ends_with(".99.p2s"), "{path}");
    assert!(!Path::new(&format!("/proc/{pid}")).exists() || proc_state(pid) == 'Z', "PCSX2 cerrado");
    assert_eq!(fs::read(&user_state).unwrap(), b"user", "los estados del usuario no se tocan");
    let store = e.checkpoint_store(&SessionId(sid.clone()));
    assert_eq!(store.latest_valid().expect("checkpoint verificado").adapter, "pcsx2");

    // Restaurar = nuevo proceso con `-statefile` y confirmación por PINE.
    let back = e.handle(Request::SessionResume { id: sid.clone() }).await.unwrap();
    assert_eq!(back["state"], "RUNNING", "{back}");
    let pid2 = back["processes"][0]["pid"].as_u64().unwrap();
    assert_ne!(pid, pid2);
    let log = fs::read_to_string(root.join("fake.log")).unwrap();
    assert!(log.contains(&format!("statefile {path} loaded")), "{log}");
    let ev = e.handle(Request::SessionEvents { id: sid.clone() }).await.unwrap();
    assert!(ev.to_string().contains("confirmado por el emulador"));

    // Guardar otra vez y descartar: se borran el estado y el almacén de checkpoints.
    let saved = e.handle(Request::SessionSuspend { id: sid.clone() }).await.unwrap();
    assert_eq!(saved["state"], "SAVED", "{saved}");
    assert!(!Path::new(&format!("/proc/{pid2}")).exists() || proc_state(pid2) == 'Z', "PCSX2 cerrado otra vez");
    let path = saved["checkpoint"]["path"].as_str().unwrap().to_string();
    e.handle(Request::SessionDiscard { id: sid, confirm: true }).await.unwrap();
    assert!(!Path::new(&path).exists());
    assert!(!store.dir().exists(), "descartar borra también el almacén");
    assert_eq!(fs::read(&user_state).unwrap(), b"user");
}
