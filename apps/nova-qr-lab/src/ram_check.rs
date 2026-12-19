//! `nova-qr-lab ram`: la «RAM liberada» que muestra NOVA, comparada con la RAM que ganó el equipo.
//!
//! Motor real con datos temporales y dos copias de nova-testgame (2 GB y 1 GB, medio comprimibles)
//! que recorren su memoria sin parar, como un juego. No usa los juegos ni los datos del usuario.

use std::sync::Arc;
use std::time::Duration;

use nova_database::Database;
use nova_engine::Engine;
use nova_ipc::Request;
use nova_providers::custom::CustomGameInput;
use nova_storage::DataDirs;
use serde_json::Value;

use crate::engine_check::{kill, pid_of, resume_all, session, wait_state};
use crate::Report;

const MB: i64 = 1 << 20;
/// Lo que pueden variar los demás programas del equipo durante la comparación.
const TOLERANCE_MB: i64 = 300;

fn available() -> i64 {
    nova_memory::memory_only().ram_available_bytes.unwrap_or(0) as i64
}

/// Espera la cifra del agente (llega unos segundos después de suspender).
async fn figure(e: &Arc<Engine>, game: &str) -> Option<i64> {
    for _ in 0..75 {
        if let Some(v) = session(e, game).await["resident_ram_freed_bytes"].as_i64() {
            return Some(v);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

fn compare(r: &mut Report, what: &str, shown: Option<i64>, real: i64, trimmed: &Value) {
    let trimmed = trimmed.as_i64().unwrap_or(0);
    r.check(
        what,
        shown.is_some_and(|s| (s - real).abs() < TOLERANCE_MB * MB),
        format!("recortada {} MB · NOVA muestra {:?} MB · el equipo ganó {} MB", trimmed / MB, shown.map(|s| s / MB), real / MB),
    );
}

pub async fn check(r: &mut Report) {
    if !cfg!(windows) {
        println!("La prueba `ram` mide la compresión de memoria de Windows.");
        return;
    }
    let tg = std::env::current_exe().expect("exe").with_file_name("nova-testgame.exe");
    let root = std::env::temp_dir().join(format!("nova-ram-lab-{}", std::process::id()));
    let dirs = DataDirs::at(root.join("data")).expect("carpeta temporal");
    let db = Database::open(&dirs.db_path()).expect("base de datos temporal");
    let e = Engine::new(dirs, db, vec![]);
    let mut games = Vec::new();
    for (name, mb) in [("RamAlpha", 2048), ("RamBeta", 1024)] {
        let dir = root.join("Games").join(name);
        std::fs::create_dir_all(&dir).expect("carpeta");
        let exe = dir.join(format!("{name}.exe"));
        std::fs::copy(&tg, &exe).expect("copiar nova-testgame");
        let input = CustomGameInput {
            name: name.into(),
            target: exe.display().to_string(),
            args: format!("\"{}\" --ram {mb}", dir.join("beats").display()),
            ..Default::default()
        };
        let g = e.handle(Request::CustomAdd { input }).await.expect("juego de prueba");
        games.push(g["id"].as_str().unwrap_or_default().to_string());
    }
    let (a, b) = (games[0].clone(), games[1].clone());
    let mut pids = Vec::new();

    // 1. Suspender sin abrir nada más.
    let _ = e.handle(Request::GameLaunch { id: a.clone() }).await;
    let sa = wait_state(&e, &a, "RUNNING", 15).await;
    pids.extend(pid_of(&sa));
    tokio::time::sleep(Duration::from_secs(4)).await;
    let before = available();
    let id = sa["id"].as_str().unwrap_or_default().to_string();
    let s = e.handle(Request::SessionSuspend { id }).await.unwrap_or_default();
    r.check("Recién suspendido, sin cifra todavía", s["state"] == "SUSPENDED" && s["resident_ram_freed_bytes"].is_null(), "");
    let freed_a = figure(&e, &a).await;
    compare(r, "Suspender un juego", freed_a, available() - before, &s["private_ws_before"]);

    // 2. Cambiar entre dos suspendidos: uno se comprime mientras el otro se descomprime.
    let _ = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await;
    let sb = wait_state(&e, &b, "RUNNING", 15).await;
    pids.extend(pid_of(&sb));
    tokio::time::sleep(Duration::from_secs(4)).await;
    let before = available();
    let _ = e.handle(Request::SwitchTo { game_id: a.clone(), confirm_qr0: false }).await;
    let freed_b = figure(&e, &b).await;
    let sb = session(&e, &b).await;
    // El equipo gana lo del que se va y pierde lo que había ganado con el que vuelve.
    let real = available() - before + freed_a.unwrap_or(0);
    compare(r, "Cambiar a otro juego suspendido", freed_b, real, &sb["private_ws_before"]);

    for p in pids {
        resume_all(p);
        kill(p);
    }
    drop(e);
    let _ = std::fs::remove_dir_all(&root);
}
