//! `nova-qr-lab gpu-lab`: el motor de NOVA Agent y el proceso `nova-gpu-lab` **reales**, con una
//! carpeta de datos temporal. No usa la base de datos del usuario ni su agente, y solo abre el
//! juego de prueba del laboratorio. Nunca llena la tarjeta.

use std::time::{Duration, Instant};

use nova_database::Database;
use nova_engine::Engine;
use nova_ipc::Request;
use nova_storage::DataDirs;
use serde_json::Value;

use crate::Report;

fn run(mode: &str, confirm: bool) -> Request {
    Request::GpuLabRun { mode: mode.into(), session_id: None, full_vram: false, confirm }
}

pub async fn check(r: &mut Report, save_state: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("nova-gpu-lab-check-{}", std::process::id()));
    let dirs = DataDirs::at(dir.clone()).expect("carpeta temporal");
    let db = Database::open(&dirs.db_path()).expect("base de datos temporal");
    let e = Engine::new(dirs, db, vec![]);
    let mut events = e.subscribe();

    let s = e.handle(Request::GpuLabState).await.expect("estado");
    r.check("Desactivado de fábrica", s["policy"] == "DISABLED" && s["info"].is_null(), s["policy"].to_string());
    r.check("nova-gpu-lab está junto al programa", s["available"] == true, s["available"].to_string());
    let no = e.handle(run("CONTROLLED", true)).await;
    r.check("Sin permiso no hay prueba", no.is_err(), format!("{:?}", no.err().map(|x| x.code)));

    let set = |m: &str| Request::GpuLabSetPolicy { mode: m.into(), real_games: false };
    e.handle(set("CONTROLLED")).await.expect("política");
    let s = e.handle(Request::GpuLabState).await.expect("estado");
    let gpu = s["info"]["adapters"][0]["name"].as_str().unwrap_or("ninguna").to_string();
    r.check("Tarjeta y presupuesto leídos", s["info"]["budget"]["local"]["budget"].as_u64().unwrap_or(0) > 0, gpu);
    let no = e.handle(run("CONTROLLED", false)).await;
    r.check("Pide confirmación", no.as_ref().is_err_and(|x| x.code == "CONFIRM_REQUIRED"), format!("{:?}", no.err().map(|x| x.code)));

    // Cancelación a mitad de la presión.
    e.handle(run("CONTROLLED", true)).await.expect("empezar");
    let reached = wait(&e, 40, |s| s["running"]["phase"] == "RAMP" || s["running"]["phase"] == "HOLD").await.is_some();
    let t = Instant::now();
    let _ = e.handle(Request::GpuLabCancel).await;
    let s = wait(&e, 30, |s| s["running"].is_null()).await.unwrap_or_default();
    r.check(
        "Cancelar suelta la memoria",
        reached && s["last"]["pressure"]["stop"]["code"] == "CANCELLED" && s["last"]["pressure"]["released"] == true,
        format!("{} ms · {}", t.elapsed().as_millis(), s["last"]["pressure"]["message"]),
    );

    // Experimento completo.
    e.handle(run("CONTROLLED", true)).await.expect("empezar");
    let s = wait(&e, 60, |s| s["running"].is_null()).await.unwrap_or_default();
    let last = &s["last"];
    r.check(
        "Experimento completo",
        last["simulated"] == false && last["verdict"]["outcome"] != "ERROR",
        last["verdict"]["reasons"].to_string(),
    );
    r.check("El juego de prueba vuelve intacto", last["recovery"]["content_intact"] == true, last["recovery"].to_string());
    let mut n = 0;
    while let Ok(ev) = events.try_recv() {
        n += usize::from(matches!(ev, nova_ipc::Event::GpuLabChanged));
    }
    r.check("La interfaz recibe el progreso", n > 5, format!("{n} avisos"));
    if let Some(p) = save_state {
        let _ = std::fs::write(p, s.to_string());
    }
    drop(e);
    let _ = std::fs::remove_dir_all(&dir);
}

async fn wait(e: &std::sync::Arc<Engine>, secs: u64, ok: impl Fn(&Value) -> bool) -> Option<Value> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        let s = e.handle(Request::GpuLabState).await.ok()?;
        if ok(&s) {
            return Some(s);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}
