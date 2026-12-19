//! NOVA QR Lab — verifica Quick Resume con procesos reales y controlados.
//!
//!   nova-qr-lab qr1                      # suspensión/reanudación con nova-testgame
//!   nova-qr-lab engine                   # motor de sesiones completo (Switcher) con procesos reales
//!   nova-qr-lab inspect <nombre>         # juego ya abierto: reglas de compatibilidad, solo lectura
//!   nova-qr-lab agent [atajo]            # NOVA Agent en ejecución: atajo (y cambiarlo), memoria
//!   nova-qr-lab qre <retroarch> <core> <rom>   # guardado/carga con RetroArch
//!   nova-qr-lab qre-pcsx2 <pcsx2-qt.exe> <iso>  # guardado/carga con PCSX2 por PINE (BIOS y PINE del usuario)
//!   nova-qr-lab ram                      # la RAM liberada que muestra NOVA frente a la que gana el equipo
//!   nova-qr-lab gpu-lab [estado.json]    # motor del agente + nova-gpu-lab reales, con datos temporales
//!   nova-qr-lab focus                    # recuperación de la ventana y del primer plano (Windows)
//!   nova-qr-lab overlay                  # «Activación controlada»: minimizar antes de la capa y volver (Windows)
//!   nova-qr-lab suspend-diag <exe> [--repeat N] [--gap S] [--observe MS]
//!                                        # diagnóstico hilo a hilo de una suspensión (juego ya abierto)
//!   nova-qr-lab power prepare|verify <estado.json> [--expect preserved|lost]
//!                                        # continuidad real ante suspensión/hibernación/apagado
//!
//! Escribe un informe legible y termina con código 0 solo si todas las pruebas pasan.

mod engine_check;
mod gpu_lab_check;
mod power;
mod ram_check;
mod suspend_diag;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nova_core::library::LaunchSpec;
use nova_restore::emulators::{self, verify_state};
use nova_restore::platform::Access;
use nova_restore::process::ProcessController;
use nova_restore::{native_platform, tree};

struct Report {
    ok: u32,
    failed: u32,
}

impl Report {
    fn check(&mut self, name: &str, ok: bool, detail: impl AsRef<str>) {
        if ok {
            self.ok += 1;
        } else {
            self.failed += 1;
        }
        println!("{} {name} — {}", if ok { "[OK]   " } else { "[FALLO]" }, detail.as_ref());
    }
}

fn beat(dir: &Path, who: &str) -> Option<(u32, u64)> {
    let s = std::fs::read_to_string(dir.join(format!("{who}.beat"))).ok()?;
    let mut it = s.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

fn spawn_hidden(exe: &Path, args: &[&str]) -> std::io::Result<Child> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
}

/// Termina un proceso de prueba (solo nova-testgame y sus copias).
fn kill_pid(pid: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
}

fn mb(v: u64) -> String {
    format!("{:.1} MB", v as f64 / 1048576.0)
}

fn qr1(r: &mut Report) {
    let platform = native_platform();
    println!("Plataforma: {}", platform.name());
    let me = std::env::current_exe().expect("exe");
    let dir = me.parent().expect("dir").to_path_buf();
    let game = dir.join(if cfg!(windows) { "nova-testgame.exe" } else { "nova-testgame" });
    r.check("nova-testgame existe", game.is_file(), game.display().to_string());
    let beats = std::env::temp_dir().join(format!("nova-qr-lab-{}", std::process::id()));
    let mut root = spawn_hidden(&game, &[beats.to_str().expect("utf8")]).expect("lanzar testgame");
    std::thread::sleep(Duration::from_millis(2500));

    // 1. Árbol de procesos por PID raíz (como un juego lanzado por NOVA).
    let snap = platform.snapshot();
    let t = tree::game_tree(&snap, None, &[root.id()]);
    let names: Vec<String> = t.iter().map(|p| format!("{}#{}", p.name, p.pid)).collect();
    r.check("Árbol del juego (principal + hijo)", t.len() == 2, names.join(", "));
    // 1b. Árbol por carpeta (como un juego de Steam sin PID propio).
    let by_dir = tree::game_tree(&snap, dir.to_str(), &[]);
    let found_root = by_dir.iter().any(|p| p.pid == root.id());
    r.check("Árbol por carpeta de instalación", found_root, format!("{} procesos dentro de {}", by_dir.len(), dir.display()));

    // 2. Acceso.
    let access: Vec<(u32, Access)> = t.iter().map(|p| (p.pid, platform.check_access(p.pid))).collect();
    r.check("Acceso para suspender", access.iter().all(|(_, a)| *a == Access::Ok), format!("{access:?}"));

    let ctl = ProcessController::new(platform.clone());
    let ids = tree::ids(&t);
    let before_main = beat(&beats, "main");
    let before_child = beat(&beats, "child");
    r.check(
        "Latido antes de suspender",
        before_main.is_some() && before_child.is_some(),
        format!("main {before_main:?} · child {before_child:?}"),
    );

    // 3. Suspensión transaccional.
    let t0 = Instant::now();
    let receipt = match ctl.suspend_tree(&ids, true) {
        Ok(rc) => {
            r.check("Suspensión del árbol", true, format!("{} ms", t0.elapsed().as_millis()));
            rc
        }
        Err(e) => {
            r.check("Suspensión del árbol", false, e.to_string());
            // El hijo también: si sobrevive, mantiene abierta la salida de la consola.
            for id in &ids {
                let _ = platform.resume(id);
                kill_pid(id.pid);
            }
            let _ = root.kill();
            let _ = root.wait();
            return;
        }
    };
    let threads = platform.threads(&ids.iter().map(|i| i.pid).collect::<Vec<_>>());
    let all_susp = threads.values().all(|c| c.total > 0 && c.suspended == c.total);
    r.check("Todos los hilos suspendidos", all_susp, format!("{threads:?}"));
    r.check(
        "RAM residente liberada (medida)",
        !platform.can_trim() || receipt.resident_freed().is_some_and(|f| f > 50 * 1048576),
        match receipt.resident_freed() {
            Some(f) => format!(
                "antes {} · después {} · liberada {} · comprometida {} (no cambia)",
                mb(receipt.working_set_before),
                mb(receipt.working_set_after.unwrap_or(0)),
                mb(f),
                mb(receipt.committed)
            ),
            None => "esta plataforma no recorta working set (no disponible)".into(),
        },
    );

    // 3b. Working set privado (Windows 10 21H2+/11) medido aparte del working set total.
    r.check(
        "Working set privado medido antes/después",
        !platform.can_trim() || receipt.private_ws_before.is_some(),
        format!(
            "privado antes {} · después {} · recorte rechazado en {:?}",
            receipt.private_ws_before.map(mb).unwrap_or_else(|| "no disponible".into()),
            receipt.private_ws_after.map(mb).unwrap_or_else(|| "no disponible".into()),
            receipt.trim_failed
        ),
    );
    // 3c. Identidad: una operación con la hora de creación equivocada no toca el proceso.
    if let Some(first) = ids.first() {
        let stale = nova_restore::platform::ProcId { pid: first.pid, start: first.start.wrapping_add(1) };
        let res = platform.resume(&stale);
        r.check("PID con otra identidad: no se toca", res == Err(nova_restore::platform::OpError::Gone), format!("{res:?}"));
    }
    // 3d. CPU mientras está suspendido (debe ser 0).
    let cpu_a: Option<u64> = ids.iter().map(|i| platform.cpu_time_ms(i)).sum();

    // 4. Congelado de verdad: el latido no avanza.
    let frozen_a = beat(&beats, "main");
    std::thread::sleep(Duration::from_millis(1500));
    let frozen_b = beat(&beats, "main");
    let child_a = beat(&beats, "child");
    r.check(
        "El juego está congelado (latido detenido 1,5 s)",
        frozen_a == frozen_b && frozen_a.is_some(),
        format!("{frozen_a:?} → {frozen_b:?} · hijo {child_a:?}"),
    );
    let cpu_b: Option<u64> = ids.iter().map(|i| platform.cpu_time_ms(i)).sum();
    r.check(
        "CPU consumida mientras está suspendido = 0",
        matches!((cpu_a, cpu_b), (Some(a), Some(b)) if a == b),
        format!("{cpu_a:?} ms → {cpu_b:?} ms"),
    );

    // 5. Reanudación: mismo proceso, el contador continúa.
    let t1 = Instant::now();
    match ctl.resume(&receipt) {
        Ok(rep) => r.check(
            "Reanudación verificada",
            rep.gone.is_empty(),
            format!("{} procesos en {} ms", rep.resumed.len(), t1.elapsed().as_millis()),
        ),
        Err(e) => r.check("Reanudación verificada", false, e.to_string()),
    }
    std::thread::sleep(Duration::from_millis(800));
    let after = beat(&beats, "main");
    let same_pid = after.map(|a| a.0) == frozen_b.map(|b| b.0);
    let continued = matches!((frozen_b, after), (Some(b), Some(a)) if a.1 > b.1);
    r.check("Mismo proceso, estado conservado", same_pid && continued, format!("{frozen_b:?} → {after:?}"));

    // 6. Sesión perdida: el proceso muere mientras está suspendido.
    let rc2 = ctl.suspend_tree(&ids, false).expect("segunda suspensión");
    let _ = root.kill();
    let _ = root.wait();
    let gone = ctl.resume(&rc2);
    let detected = match &gone {
        Ok(rep) => rep.gone.iter().any(|g| g.pid == root.id()),
        Err(_) => true,
    };
    r.check("Detecta proceso terminado durante la suspensión", detected, format!("{gone:?}"));
    // Limpieza del hijo.
    for id in &ids {
        if platform.alive(id) {
            platform.request_close(&[id.pid]);
            let _ = platform.resume(id);
            kill_pid(id.pid);
        }
    }

    // 7. Rechazo seguro: proceso protegido del sistema (Windows: csrss.exe es PPL).
    let sys = platform.snapshot().into_iter().find(|p| {
        let n = p.name.to_ascii_lowercase();
        n == "csrss.exe" || n == "wininit.exe"
    });
    if let Some(s) = sys {
        let a = platform.check_access(s.pid);
        r.check("Proceso protegido rechazado", a != Access::Ok, format!("{} → {a:?}", s.name));
    }
    // Clasificación PPL: csrss.exe niega incluso la consulta limitada a un usuario normal, así que
    // Windows no deja leer su nivel de protección (se rechaza como «Denied», que también es seguro).
    // Se busca un proceso PPL que sí permita la consulta limitada (p. ej. el antivirus) y se
    // comprueba que NOVA lo clasifica como protegido. Si no hay ninguno, se informa sin fallar.
    if cfg!(windows) {
        let ppl = platform.snapshot().into_iter().find_map(|p| match platform.check_access(p.pid) {
            Access::Protected(why) => Some((p.name, why)),
            _ => None,
        });
        match ppl {
            Some((name, why)) => r.check("Proceso PPL identificado como protegido", true, format!("{name}: {why}")),
            None => println!("[INFO]  Ningún proceso PPL de este equipo permite la consulta limitada: no se pudo comprobar la clasificación PPL (los procesos del sistema se rechazan igualmente)."),
        }
    }
    let _ = std::fs::remove_dir_all(&beats);
}

fn qre(r: &mut Report, ra: &str, core: &str, rom: &str) {
    let launch = LaunchSpec::Executable { path: ra.into(), args: vec!["-L".into(), core.into(), rom.into()], working_dir: None };
    qre_run(r, launch);
}

fn qre_pcsx2(r: &mut Report, exe: &str, iso: &str) {
    let launch = LaunchSpec::Executable { path: exe.into(), args: vec![iso.into()], working_dir: None };
    qre_run(r, launch);
}

/// Pide al emulador que se cierre: por su canal o, si no tiene orden de salida, cerrando su ventana.
fn quit_emulator(adapter: &dyn emulators::EmulatorAdapter, profile: &emulators::EmuProfile, child: &Child) -> String {
    match adapter.request_quit(profile) {
        Ok(emulators::QuitRequest::CloseWindow) => {
            native_platform().request_close(&[child.id()]);
            "cierre ordenado de la ventana".into()
        }
        other => format!("{other:?}"),
    }
}

fn qre_run(r: &mut Report, launch: LaunchSpec) {
    let Some((adapter, profile)) = emulators::detect(&launch) else {
        r.check("Emulador detectado", false, "el lanzamiento no se reconoce");
        return;
    };
    let name = adapter.label();
    r.check(&format!("{name} detectado"), true, format!("config {:?} · puerto/ranura {}", profile.config_path, profile.command_port));
    if let Err(e) = adapter.readiness(&profile) {
        r.check(&format!("{name} listo para QR-E"), false, e);
        return;
    }
    let cfg_before = profile.config_path.as_ref().and_then(|c| std::fs::read(c).ok());
    let state_dir = std::env::temp_dir().join(format!("nova-qre-{}", std::process::id()));
    std::fs::create_dir_all(&state_dir).expect("dir");
    let spawn = |spec: &LaunchSpec| -> Child {
        let LaunchSpec::Executable { path, args, .. } = spec else { unreachable!() };
        Command::new(path).args(args).spawn().expect("lanzar el emulador")
    };
    let mut first = spawn(&adapter.launch_spec(&profile, &state_dir, None));
    let up = adapter.wait_running(&profile, Duration::from_secs(60));
    r.check(&format!("{name} ejecutando el juego"), up.is_ok(), format!("{up:?}"));
    std::thread::sleep(Duration::from_secs(5));
    let saved = adapter.save_state(&profile, &state_dir, Duration::from_secs(30));
    r.check("Estado guardado y verificado", saved.is_ok(), format!("{saved:?}"));
    let quit = quit_emulator(adapter.as_ref(), &profile, &first);
    let exited = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(200));
        matches!(first.try_wait(), Ok(Some(_)))
    });
    r.check(&format!("{name} se cerró (libera RAM y VRAM)"), exited, format!("{quit} · si pidió confirmación, ciérralo y repite"));
    if !exited {
        let _ = first.kill();
        let _ = first.wait();
    }
    let Ok(saved) = saved else { return };
    r.check("Integridad del estado", verify_state(&saved).is_ok(), format!("sha256 {}", &saved.sha256[..16]));
    let mut second = spawn(&adapter.launch_spec(&profile, &state_dir, Some(&saved)));
    let up2 = adapter.wait_running(&profile, Duration::from_secs(60));
    r.check(&format!("Nuevo proceso de {name} en marcha"), up2.is_ok(), format!("{up2:?}"));
    let loaded = adapter.load_state(&profile, &state_dir, &saved, Duration::from_secs(20));
    r.check(&format!("Estado cargado y confirmado por {name}"), loaded.is_ok(), format!("ranura {} · {loaded:?}", saved.slot));
    // Corrupción detectada antes de cargar.
    let mut bad = saved.clone();
    bad.sha256 = "0".repeat(64);
    r.check("Estado alterado rechazado", verify_state(&bad).is_err(), "hash distinto → no se carga");
    let _ = quit_emulator(adapter.as_ref(), &profile, &second);
    let gone = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(200));
        matches!(second.try_wait(), Ok(Some(_)))
    });
    if !gone {
        let _ = second.kill();
    }
    let _ = second.wait();
    let cfg_after = profile.config_path.as_ref().and_then(|c| std::fs::read(c).ok());
    r.check("Configuración del usuario intacta", cfg_before == cfg_after, "NOVA no escribe la configuración del emulador");
    let _ = std::fs::remove_dir_all(&state_dir);
}

/// Recuperación de la ventana con ventanas REALES (nova-testgame --window): localizar la ventana
/// correcta entre varios juegos, restaurarla si está minimizada tras una suspensión larga, pedir el
/// primer plano y comprobar que lo informado coincide con `GetForegroundWindow`.
fn focus(r: &mut Report) {
    use nova_restore::platform::WindowRef;
    use nova_restore::window::pick_main_window;
    let platform = native_platform();
    if !cfg!(windows) {
        println!("[INFO]  Solo Windows tiene ventanas que recuperar; aquí solo se comprueba que no se espera una ventana inexistente.");
    }
    let me = std::env::current_exe().expect("exe");
    let game = me.parent().expect("dir").join(if cfg!(windows) { "nova-testgame.exe" } else { "nova-testgame" });
    let base = std::env::temp_dir().join(format!("nova-qr-focus-{}", std::process::id()));
    let spawn = |tag: &str, flag: &str| {
        let d = base.join(tag);
        spawn_hidden(&game, &[d.to_str().expect("utf8"), flag]).expect("lanzar testgame")
    };
    let mut a = spawn("a", "--window");
    let mut b = spawn("b", "--window");
    let mut c = spawn("c", "--window-child");
    std::thread::sleep(Duration::from_millis(2500));
    let snap = platform.snapshot();
    let tree_a = tree::game_tree(&snap, None, &[a.id()]);
    let tree_b = tree::game_tree(&snap, None, &[b.id()]);
    let tree_c = tree::game_tree(&snap, None, &[c.id()]);
    let pids = |t: &[nova_restore::platform::ProcInfo]| t.iter().map(|p| p.pid).collect::<Vec<u32>>();
    let (pa, pb, pc) = (pids(&tree_a), pids(&tree_b), pids(&tree_c));
    let cleanup = |kids: &mut [&mut Child], all: &[u32]| {
        for p in all {
            kill_pid(*p);
        }
        for k in kids.iter_mut() {
            let _ = k.kill();
            let _ = k.wait();
        }
        let _ = std::fs::remove_dir_all(&base);
    };
    let all: Vec<u32> = pa.iter().chain(&pb).chain(&pc).copied().collect();

    // 1. Ventana correcta entre varios juegos con ventana.
    let wa = pick_main_window(&platform.candidate_windows(&pa), &pa, pa.last().copied(), None);
    let wb = pick_main_window(&platform.candidate_windows(&pb), &pb, pb.last().copied(), None);
    if cfg!(windows) {
        r.check("Ventana de A localizada y es de A", wa.is_some_and(|w| pa.contains(&w.pid)), format!("{wa:?}"));
        r.check(
            "Nunca elige la ventana de otro juego (B)",
            wa.is_some() && wb.is_some() && wa.map(|w| w.hwnd) != wb.map(|w| w.hwnd),
            format!("A {:?} · B {:?}", wa.map(|w| w.hwnd), wb.map(|w| w.hwnd)),
        );
        // 1b. Ventana en el proceso hijo.
        let wc = pick_main_window(&platform.candidate_windows(&pc), &pc, pc.last().copied(), None);
        let child_pid = tree_c.iter().find(|p| p.pid != c.id()).map(|p| p.pid);
        r.check(
            "Ventana en un proceso hijo localizada",
            wc.is_some_and(|w| Some(w.pid) == child_pid),
            format!("{wc:?} · hijo {child_pid:?}"),
        );
    }

    // 2. Minimizar, suspender varios segundos (Windows la sustituye por el «fantasma») y reanudar.
    let hint = wa.map(|w| w.hwnd);
    if let Some(w) = wa {
        platform.minimize(WindowRef(w.hwnd));
        std::thread::sleep(Duration::from_millis(400));
        r.check("Ventana de A minimizada antes de suspender", platform.window_info(WindowRef(w.hwnd)).is_some_and(|i| i.iconic), "");
    }
    let ctl = ProcessController::new(platform.clone());
    let ids = tree::ids(&tree_a);
    let receipt = match ctl.suspend_tree(&ids, true) {
        Ok(rc) => rc,
        Err(e) => {
            r.check("Suspender A", false, e.to_string());
            cleanup(&mut [&mut a, &mut b, &mut c], &all);
            return;
        }
    };
    std::thread::sleep(Duration::from_secs(7));
    let fg_before = platform.foreground_pid();
    let t0 = Instant::now();
    let rep = ctl.resume(&receipt);
    r.check("Proceso de A reanudado (etapa PROCESS_RESUMED)", rep.is_ok(), format!("{:?} ms", t0.elapsed().as_millis()));
    let never = std::sync::atomic::AtomicBool::new(false);
    let mut stages = Vec::new();
    // Mismo criterio que el motor: se espera la ventana solo si la había al suspender.
    let wait = if hint.is_some() { Duration::from_secs(10) } else { Duration::from_millis(600) };
    let out =
        nova_engine::recover_window(platform.as_ref(), &pa, pa.last().copied(), hint, wait, STANDARD_CONFIRM, &never, &mut |st, _| {
            stages.push(st.key())
        });
    let fg_after = platform.foreground_pid();
    println!(
        "[INFO]  Etapas: {} · ventana {:?} · restaurada {} · responde {:?} · SetForegroundWindow {:?} (error {:?}) · primer plano antes PID {fg_before:?}, después PID {fg_after:?} · {} ms",
        stages.join(" → "),
        out.window.map(|w| w.hwnd),
        out.restored,
        out.responsive,
        out.attempt.map(|x| x.accepted),
        out.attempt.map(|x| x.error),
        t0.elapsed().as_millis()
    );
    if cfg!(windows) {
        let info = out.window.and_then(|w| platform.window_info(WindowRef(w.hwnd)));
        r.check(
            "Misma ventana recuperada tras la suspensión",
            out.window.map(|w| w.hwnd) == hint,
            format!("{:?} → {:?}", hint, out.window.map(|w| w.hwnd)),
        );
        r.check("Ventana restaurada (visible y no minimizada)", info.is_some_and(|i| i.visible && !i.iconic), format!("{info:?}"));
        r.check(
            "Ventana responde tras reanudar",
            out.responsive == Some(true),
            format!("{:?} a los {:?} ms", out.responsive, out.responsive_ms),
        );
        // Lo informado debe coincidir con Windows: nunca se declara un primer plano que no hay.
        let real = fg_after.is_some_and(|f| pa.contains(&f));
        let claimed = out.stage == nova_core::sessions::ResumeStage::ForegroundConfirmed;
        r.check(
            "Etapa de primer plano coherente con GetForegroundWindow",
            real == claimed,
            format!("etapa {} · primer plano real del juego: {real}", out.stage.key()),
        );
        if !claimed {
            println!("[INFO]  Windows no concedió el primer plano a este laboratorio (no recibió tu última pulsación). En NOVA HUB lo pide la interfaz, que sí la recibe: compruébalo con «Reanudar» en la app.");
        }
    } else {
        r.check(
            "Sin ventanas: no se espera una ventana inexistente",
            out.stage == nova_core::sessions::ResumeStage::NoWindow && t0.elapsed() < Duration::from_secs(3),
            format!("{} ms", t0.elapsed().as_millis()),
        );
    }
    cleanup(&mut [&mut a, &mut b, &mut c], &all);
}

/// Ocultar de Alt+Tab y de la barra de tareas mientras está suspendido, con ventanas REALES:
/// juego A con varias ventanas (principal, panel, herramientas, diálogo con dueño) y juego B.
/// Usa las mismas funciones que el motor (`plan_hide`, `hide_windows`, `unhide_windows`).
fn hide(r: &mut Report) {
    use nova_restore::platform::{WindowInfo, WindowRef};
    use nova_restore::window::{in_task_switcher, pick_main_window, styles_preserved};
    if !cfg!(windows) {
        println!("[INFO]  Solo Windows tiene Alt+Tab y barra de tareas: prueba omitida en esta plataforma.");
        return;
    }
    let platform = native_platform();
    let me = std::env::current_exe().expect("exe");
    let game = me.parent().expect("dir").join("nova-testgame.exe");
    let base = std::env::temp_dir().join(format!("nova-qr-hide-{}", std::process::id()));
    let (da, db) = (base.join("a"), base.join("b"));
    let mut a = spawn_hidden(&game, &[da.to_str().expect("utf8"), "--window", "--multi"]).expect("lanzar A");
    let mut b = spawn_hidden(&game, &[db.to_str().expect("utf8"), "--window"]).expect("lanzar B");
    std::thread::sleep(Duration::from_millis(2500));
    let snap = platform.snapshot();
    let tree_a = tree::game_tree(&snap, None, &[a.id()]);
    let tree_b = tree::game_tree(&snap, None, &[b.id()]);
    let pa: Vec<u32> = tree_a.iter().map(|p| p.pid).collect();
    let pb: Vec<u32> = tree_b.iter().map(|p| p.pid).collect();
    let all: Vec<u32> = pa.iter().chain(&pb).copied().collect();
    let cleanup = |a: &mut Child, b: &mut Child| {
        for p in &all {
            kill_pid(*p);
        }
        for k in [a, b] {
            let _ = k.kill();
            let _ = k.wait();
        }
        let _ = std::fs::remove_dir_all(&base);
    };
    let info = |h: isize| platform.window_info(WindowRef(h));
    let cands_a = platform.candidate_windows(&pa);
    let main = pick_main_window(&cands_a, &pa, pa.last().copied(), None).map(|w| w.hwnd);
    let tool = cands_a.iter().find(|w| w.tool).map(|w| w.hwnd);
    let other = pick_main_window(&platform.candidate_windows(&pb), &pb, pb.last().copied(), None).map(|w| w.hwnd);
    let styles_before: Vec<(isize, (i64, i64))> =
        cands_a.iter().filter_map(|w| platform.window_style(WindowRef(w.hwnd)).map(|s| (w.hwnd, (s.style, s.ex_style)))).collect();

    // 1. Plan: principal y panel (están en Alt+Tab); ni la de herramientas ni ventanas de B.
    let plan = nova_engine::plan_hide(platform.as_ref(), &pa, main);
    let planned: Vec<isize> = plan.iter().map(|w| w.hwnd as isize).collect();
    r.check(
        "Ventanas del juego elegidas para ocultar (principal + panel)",
        main.is_some() && planned.len() == 2 && main.is_some_and(|m| planned.contains(&m)),
        format!("plan {planned:?} · principal {main:?} · ventanas sin dueño de A: {}", cands_a.len()),
    );
    r.check(
        "La ventana de herramientas no se elige (no está en Alt+Tab)",
        tool.is_some_and(|t| !planned.contains(&t)),
        format!("herramientas {tool:?}"),
    );
    r.check("Nunca se elige una ventana de otro juego (B)", other.is_some_and(|o| !planned.contains(&o)), format!("B {other:?}"));

    // 2. Mismo orden que el motor: minimizar, ocultar, congelar.
    for w in platform.windows_of(&pa) {
        platform.drop_topmost(w);
        platform.minimize(w);
    }
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    let (hidden, still) = nova_engine::hide_windows(platform.as_ref(), plan);
    let hide_ms = t0.elapsed().as_millis();
    let ctl = ProcessController::new(platform.clone());
    let receipt = match ctl.suspend_tree(&tree::ids(&tree_a), true) {
        Ok(rc) => rc,
        Err(e) => {
            r.check("Suspender A", false, e.to_string());
            cleanup(&mut a, &mut b);
            return;
        }
    };
    let gone_from_switcher = |hs: &[isize]| hs.iter().all(|h| info(*h).is_some_and(|i: WindowInfo| !in_task_switcher(&i)));
    let hidden_h: Vec<isize> = hidden.iter().map(|w| w.hwnd as isize).collect();
    r.check(
        "Suspendido: sus ventanas desaparecen de Alt+Tab y de la barra de tareas",
        still.is_empty() && hidden_h.len() == 2 && gone_from_switcher(&hidden_h),
        format!("ocultas {hidden_h:?} en {hide_ms} ms · sin ocultar {:?}", still.iter().map(|w| w.hwnd).collect::<Vec<_>>()),
    );
    r.check(
        "La ventana del otro juego (B) sigue visible",
        other.and_then(info).is_some_and(|i| in_task_switcher(&i)),
        format!("{:?}", other.and_then(info)),
    );
    // 3. Varios segundos suspendido y oculto: sigue oculto (sin «fantasma» de Windows).
    let beat_before = beat(&da, "main");
    std::thread::sleep(Duration::from_secs(6));
    r.check("Tras 6 s suspendido sigue fuera de Alt+Tab (sin ventana «fantasma»)", gone_from_switcher(&hidden_h), "");
    r.check(
        "Congelado mientras está oculto (latido detenido)",
        beat(&da, "main") == beat_before && beat_before.is_some(),
        format!("{beat_before:?}"),
    );

    // 4. Reanudar: procesos, ventanas visibles de nuevo y recuperación de foco existente.
    let rep = ctl.resume(&receipt);
    r.check("Procesos de A reanudados", rep.is_ok(), format!("{rep:?}"));
    let shown = nova_engine::unhide_windows(platform.as_ref(), &hidden, &pa, Duration::ZERO);
    let never = std::sync::atomic::AtomicBool::new(false);
    let out = nova_engine::recover_window(
        platform.as_ref(),
        &pa,
        pa.last().copied(),
        main,
        Duration::from_secs(10),
        STANDARD_CONFIRM,
        &never,
        &mut |_, _| {},
    );
    std::thread::sleep(Duration::from_millis(300));
    r.check(
        "Reanudado: sus ventanas vuelven a Alt+Tab y a la barra de tareas",
        shown.shown == 2 && hidden_h.iter().all(|h| info(*h).is_some_and(|i| in_task_switcher(&i))),
        format!("mostradas {} · omitidas {} · {:?}", shown.shown, shown.skipped, hidden_h.iter().map(|h| info(*h)).collect::<Vec<_>>()),
    );
    r.check(
        "Ventana principal restaurada (no minimizada) y funcional",
        main.and_then(info).is_some_and(|i| i.visible && !i.iconic) && out.responsive == Some(true),
        format!("{:?} · responde {:?}", main.and_then(info), out.responsive),
    );
    let real = platform.foreground_pid().is_some_and(|f| pa.contains(&f));
    let claimed = out.stage == nova_core::sessions::ResumeStage::ForegroundConfirmed;
    r.check(
        "Primer plano coherente con GetForegroundWindow",
        real == claimed,
        format!("etapa {} · primer plano real del juego: {real}", out.stage.key()),
    );
    std::thread::sleep(Duration::from_millis(500));
    let beat_after = beat(&da, "main");
    r.check(
        "Mismo proceso y estado conservado (el contador continúa)",
        matches!((beat_before, beat_after), (Some((p1, c1)), Some((p2, c2))) if p1 == p2 && c2 > c1),
        format!("{beat_before:?} → {beat_after:?}"),
    );
    let styles_ok = styles_before
        .iter()
        .all(|(h, before)| platform.window_style(WindowRef(*h)).is_some_and(|s| styles_preserved(*before, (s.style, s.ex_style))));
    r.check(
        "Estilos de ventana intactos (WS_EX_APPWINDOW/TOOLWINDOW, etc.)",
        styles_ok,
        format!("{} ventanas comprobadas", styles_before.len()),
    );
    r.check(
        "La ventana de herramientas no se ocultó (sigue siendo de herramientas)",
        tool.and_then(info).is_some_and(|i| i.visible && i.tool),
        format!("{:?}", tool.and_then(info)),
    );

    // 5. Suspensión fallida: se ocultan y, como hace el motor ante el error, vuelven a verse.
    let plan = nova_engine::plan_hide(platform.as_ref(), &pa, main);
    let (hidden2, _) = nova_engine::hide_windows(platform.as_ref(), plan);
    let was_hidden = hidden2.iter().all(|w| info(w.hwnd as isize).is_some_and(|i| !i.visible));
    nova_engine::unhide_windows(platform.as_ref(), &hidden2, &pa, Duration::from_secs(1));
    r.check(
        "Suspensión fallida: las ventanas vuelven a ser visibles",
        was_hidden && !hidden2.is_empty() && hidden2.iter().all(|w| info(w.hwnd as isize).is_some_and(|i| i.visible)),
        format!("{} ventanas", hidden2.len()),
    );
    cleanup(&mut a, &mut b);
}

/// Confirmación del primer plano del modo estándar (la del motor).
const STANDARD_CONFIRM: Duration = Duration::from_millis(400);

/// «Activación controlada» con ventanas reales: el juego se minimiza antes de la capa de NOVA (solo
/// él, nunca otro programa) y vuelve restaurado con la confirmación ampliada del primer plano.
fn overlay(r: &mut Report) {
    use nova_engine::window_mode::{minimize_for_overlay, WindowMode, OVERLAY_MINIMIZE_TIMEOUT};
    use nova_restore::platform::WindowRef;
    use nova_restore::window::pick_main_window;
    let platform = native_platform();
    if !cfg!(windows) {
        println!("[INFO]  Solo Windows tiene ventanas: aquí solo se comprueba que no se espera ninguna.");
    }
    let me = std::env::current_exe().expect("exe");
    let game = me.parent().expect("dir").join(if cfg!(windows) { "nova-testgame.exe" } else { "nova-testgame" });
    let base = std::env::temp_dir().join(format!("nova-qr-overlay-{}", std::process::id()));
    let spawn = |tag: &str| spawn_hidden(&game, &[base.join(tag).to_str().expect("utf8"), "--window"]).expect("lanzar testgame");
    let (mut a, mut b) = (spawn("a"), spawn("b"));
    std::thread::sleep(Duration::from_millis(2500));
    let snap = platform.snapshot();
    let pa: Vec<u32> = tree::game_tree(&snap, None, &[a.id()]).iter().map(|p| p.pid).collect();
    let pb: Vec<u32> = tree::game_tree(&snap, None, &[b.id()]).iter().map(|p| p.pid).collect();
    let wa = pick_main_window(&platform.candidate_windows(&pa), &pa, pa.last().copied(), None);
    let wb = pick_main_window(&platform.candidate_windows(&pb), &pb, pb.last().copied(), None);
    let info = |h: isize| platform.window_info(WindowRef(h));

    // 1. Antes de mostrar el Switcher sobre A: A se minimiza; B (otro programa) no se toca.
    let prep = minimize_for_overlay(platform.as_ref(), &pa, OVERLAY_MINIMIZE_TIMEOUT);
    println!("[INFO]  Preparación de la capa: {prep:?}");
    if cfg!(windows) {
        r.check(
            "Ventanas de A minimizadas antes de la capa de NOVA",
            prep.windows >= 1 && prep.minimized == prep.windows,
            format!("{prep:?}"),
        );
        r.check("A minimizada", wa.and_then(|w| info(w.hwnd)).is_some_and(|i| i.iconic), format!("{wa:?}"));
        r.check("B (otro programa) no se toca", wb.and_then(|w| info(w.hwnd)).is_some_and(|i| i.visible && !i.iconic), format!("{wb:?}"));
        r.check("Con límite de tiempo", prep.ms <= OVERLAY_MINIMIZE_TIMEOUT.as_millis() as u64 + 200, format!("{} ms", prep.ms));
    } else {
        r.check("Sin ventanas: no se espera", prep.windows == 0 && prep.ms < 200, format!("{prep:?}"));
    }

    // 2. Volver a A (B / Esc en el Switcher): restaurar y pedir el primer plano con la confirmación
    //    del modo controlado. Lo informado debe coincidir con Windows.
    let never = std::sync::atomic::AtomicBool::new(false);
    let confirm = WindowMode::Controlled.focus_confirm();
    let out = nova_engine::recover_window(
        platform.as_ref(),
        &pa,
        pa.last().copied(),
        wa.map(|w| w.hwnd),
        Duration::from_secs(5),
        confirm,
        &never,
        &mut |_, _| {},
    );
    if cfg!(windows) {
        let i = out.window.and_then(|w| info(w.hwnd));
        r.check("A restaurada (visible y no minimizada)", i.is_some_and(|i| i.visible && !i.iconic), format!("{i:?}"));
        let real = platform.foreground_pid().is_some_and(|f| pa.contains(&f));
        let claimed = out.stage == nova_core::sessions::ResumeStage::ForegroundConfirmed;
        r.check(
            "El primer plano informado coincide con Windows",
            claimed == real,
            format!(
                "etapa {} · primer plano real del juego: {real} (el laboratorio no es la interfaz: Windows puede negarlo)",
                out.stage.key()
            ),
        );
    }
    for p in pa.iter().chain(&pb) {
        kill_pid(*p);
    }
    for k in [&mut a, &mut b] {
        let _ = k.kill();
        let _ = k.wait();
    }
    let _ = std::fs::remove_dir_all(&base);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut r = Report { ok: 0, failed: 0 };
    match args.get(1).map(String::as_str) {
        Some("qr1") => qr1(&mut r),
        Some("focus") => focus(&mut r),
        Some("hide") => hide(&mut r),
        Some("overlay") => overlay(&mut r),
        Some("inspect") => engine_check::inspect(&mut r, args.get(2).map(String::as_str).unwrap_or("fortnite")),
        Some(cmd @ ("engine" | "agent")) => {
            let rt = tokio::runtime::Runtime::new().expect("tokio");
            if cmd == "engine" {
                rt.block_on(engine_check::run(&mut r));
            } else {
                rt.block_on(engine_check::agent(&mut r, args.get(2).map(String::as_str)));
            }
        }
        Some("ram") => {
            let rt = tokio::runtime::Runtime::new().expect("tokio");
            rt.block_on(ram_check::check(&mut r));
        }
        Some("gpu-lab") => {
            let rt = tokio::runtime::Runtime::new().expect("tokio");
            rt.block_on(gpu_lab_check::check(&mut r, args.get(2).map(String::as_str)));
        }
        Some("qre") if args.len() >= 5 => qre(&mut r, &args[2], &args[3], &args[4]),
        Some("qre-pcsx2") if args.len() >= 4 => qre_pcsx2(&mut r, &args[2], &args[3]),
        Some("suspend-diag") => suspend_diag::run(&mut r, &args[2..]),
        Some("power") => power::run(&mut r, &args[2..]),
        _ => {
            eprintln!("uso: nova-qr-lab qr1 | focus | hide | overlay | engine | agent | qre <retroarch> <core> <rom> | qre-pcsx2 <pcsx2-qt.exe> <juego.iso> | suspend-diag <exe> [--repeat N] [--gap S] [--observe MS] | power prepare|verify <estado.json> [--expect preserved|lost]");
            std::process::exit(2);
        }
    }
    println!("\nRESULTADO: {} correctas, {} fallidas", r.ok, r.failed);
    std::process::exit(if r.failed == 0 { 0 } else { 1 });
}
