//! Laboratorio de continuidad ante suspensión, hibernación y apagado de Windows (QR-S).
//!
//! Se ejecuta en dos tiempos, con un cambio de estado de energía REAL entre medias:
//!
//!   nova-qr-lab power prepare <estado.json>     # lanza nova-testgame y lo suspende (QR1)
//!   (suspender, hibernar o apagar Windows; volver a iniciar sesión)
//!   nova-qr-lab power verify <estado.json> [--expect preserved|lost]
//!
//! `verify` comprueba con la misma regla que NOVA Agent (`recovery::assess_suspended`): el proceso
//! debe ser el mismo (PID + hora de creación), seguir congelado (su latido no avanzó durante la
//! suspensión de Windows) y volver a funcionar al reanudarlo. Si no existe, explica por qué según
//! el arranque de Windows y la configuración de Inicio rápido. Nunca da por buena una sesión cuya
//! identidad no se puede verificar.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nova_engine::recovery::{assess_suspended, Evidence, Scenario, Verdict};
use nova_restore::platform::ProcId;
use nova_restore::process::{ProcessController, SuspendReceipt};
use nova_restore::{native_platform, tree};
use serde::{Deserialize, Serialize};

use crate::{beat, kill_pid, spawn_hidden, Report};

/// Diferencia de arranque que se considera otro arranque de Windows (como el agente).
const BOOT_TOLERANCE_SECS: i64 = 120;

#[derive(Serialize, Deserialize)]
struct LabState {
    receipt: SuspendReceipt,
    main: ProcId,
    beats_dir: PathBuf,
    beat_main: Option<(u32, u64)>,
    beat_child: Option<(u32, u64)>,
    boot_time: i64,
    prepared_at: i64,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn run(r: &mut Report, args: &[String]) {
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("prepare"), Some(state)) => prepare(r, Path::new(state)),
        (Some("verify"), Some(state)) => {
            let expect = args.iter().position(|a| a == "--expect").and_then(|i| args.get(i + 1)).map(String::as_str);
            verify(r, Path::new(state), expect)
        }
        _ => {
            eprintln!("uso: nova-qr-lab power prepare <estado.json> | power verify <estado.json> [--expect preserved|lost]");
            std::process::exit(2);
        }
    }
}

fn prepare(r: &mut Report, state: &Path) {
    let platform = native_platform();
    let me = std::env::current_exe().expect("exe");
    let game = me.parent().expect("dir").join(if cfg!(windows) { "nova-testgame.exe" } else { "nova-testgame" });
    r.check("nova-testgame existe", game.is_file(), game.display().to_string());
    let beats = state.with_extension("beats");
    let _ = std::fs::remove_dir_all(&beats);
    // En Unix, un proceso detenido en un grupo huérfano recibe SIGHUP al terminar el laboratorio:
    // se lanza en su propia sesión (`setsid` ejecuta el juego con el mismo PID). En Windows no aplica.
    #[cfg(unix)]
    let root = spawn_hidden(Path::new("setsid"), &[game.to_str().expect("utf8"), beats.to_str().expect("utf8")]);
    #[cfg(not(unix))]
    let root = spawn_hidden(&game, &[beats.to_str().expect("utf8")]);
    let root = match root {
        Ok(c) => c,
        Err(e) => return r.check("Lanzar nova-testgame", false, e.to_string()),
    };
    std::thread::sleep(Duration::from_millis(2500));
    let snap = platform.snapshot();
    let t = tree::game_tree(&snap, None, &[root.id()]);
    let ids = tree::ids(&t);
    let Some(main) = ids.iter().find(|i| i.pid == root.id()).cloned() else {
        return r.check("Árbol de nova-testgame", false, "no se encontró el proceso principal");
    };
    let ctl = ProcessController::new(platform.clone());
    let receipt = match ctl.suspend_tree(&ids, true) {
        Ok(rc) => rc,
        Err(e) => {
            for id in &ids {
                kill_pid(id.pid);
            }
            return r.check("Suspensión (QR1)", false, e.to_string());
        }
    };
    r.check("Suspensión (QR1)", true, format!("{} procesos", receipt.suspended.len()));
    std::thread::sleep(Duration::from_millis(1500));
    let (bm, bc) = (beat(&beats, "main"), beat(&beats, "child"));
    std::thread::sleep(Duration::from_millis(1500));
    let frozen = beat(&beats, "main") == bm && beat(&beats, "child") == bc;
    r.check("Latido congelado tras suspender", frozen && bm.is_some(), format!("main {bm:?} · child {bc:?}"));
    let st =
        LabState { receipt, main, beats_dir: beats, beat_main: bm, beat_child: bc, boot_time: platform.boot_time(), prepared_at: now() };
    match std::fs::write(state, serde_json::to_vec_pretty(&st).expect("json")) {
        Ok(()) => r.check("Estado guardado", true, state.display().to_string()),
        Err(e) => r.check("Estado guardado", false, e.to_string()),
    }
    println!(
        "\nAhora cambia el estado de energía (suspender, hibernar o apagar) y, al volver, ejecuta:\n  nova-qr-lab power verify {}",
        state.display()
    );
}

fn verify(r: &mut Report, state: &Path, expect: Option<&str>) {
    let st: LabState =
        match std::fs::read(state).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())) {
            Ok(s) => s,
            Err(e) => return r.check("Leer el estado de prepare", false, e),
        };
    let platform = native_platform();
    let boot = platform.boot_time();
    let boot_changed = (boot - st.boot_time).abs() > BOOT_TOLERANCE_SECS;
    let caps = nova_memory::power_capabilities();
    let main_alive = platform.alive(&st.main);
    println!(
        "Preparado hace {} s · arranque {} → {} ({}) · hibernación {:?} · Inicio rápido {:?}",
        now() - st.prepared_at,
        st.boot_time,
        boot,
        if boot_changed { "otro arranque" } else { "mismo arranque" },
        caps.hibernate_enabled,
        caps.fast_startup
    );
    let verdict = assess_suspended(
        Scenario::AgentStart,
        &Evidence { main_alive, boot_changed, through_system_sleep: false, fast_startup: caps.fast_startup },
        "nova-testgame",
    );
    let preserved = matches!(verdict, Verdict::Preserved);
    match &verdict {
        Verdict::Preserved => {
            r.check("Identidad del proceso (PID + hora de creación)", true, format!("PID {} es el mismo proceso", st.main.pid))
        }
        Verdict::Lost { message, .. } => r.check("Identidad del proceso (PID + hora de creación)", expect == Some("lost"), message.clone()),
    }
    if let Some(e) = expect {
        r.check(&format!("Resultado esperado: {e}"), (e == "preserved") == preserved, if preserved { "conservado" } else { "perdido" });
    }
    if !preserved {
        // Un PID reutilizado nunca se toca: solo se limpian procesos con la identidad registrada.
        for id in &st.receipt.suspended {
            if platform.alive(id) {
                kill_pid(id.pid);
            }
        }
        return;
    }
    let all_alive = st.receipt.suspended.iter().all(|id| platform.alive(id));
    r.check("Todo el árbol sigue existiendo", all_alive, format!("{} procesos", st.receipt.suspended.len()));
    let pids: Vec<u32> = st.receipt.suspended.iter().map(|i| i.pid).collect();
    let threads = platform.threads(&pids);
    r.check(
        "Sigue suspendido (ningún hilo se reanudó)",
        threads.values().all(|c| c.total > 0 && c.suspended >= c.total),
        format!("{threads:?}"),
    );
    let still = beat(&st.beats_dir, "main") == st.beat_main && beat(&st.beats_dir, "child") == st.beat_child;
    r.check("No se ejecutó durante el cambio de energía (latido igual)", still, format!("main {:?}", beat(&st.beats_dir, "main")));
    let ctl = ProcessController::new(platform.clone());
    match ctl.resume(&st.receipt) {
        Ok(rep) => r.check("Reanudación verificada", true, format!("{rep:?}")),
        Err(e) => r.check("Reanudación verificada", false, e.to_string()),
    }
    std::thread::sleep(Duration::from_millis(2500));
    let advanced = beat(&st.beats_dir, "main").map(|b| b.1) > st.beat_main.map(|b| b.1);
    r.check("Vuelve a ejecutarse (latido avanza)", advanced, format!("{:?} → {:?}", st.beat_main, beat(&st.beats_dir, "main")));
    for id in st.receipt.suspended.iter().rev() {
        if platform.alive(id) {
            kill_pid(id.pid);
        }
    }
}
