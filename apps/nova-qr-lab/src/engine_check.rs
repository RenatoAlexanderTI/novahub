//! `nova-qr-lab engine`: flujo completo del motor de sesiones con procesos reales.
//!
//! Dos "juegos" de prueba (copias de nova-testgame en carpetas propias) se añaden como juegos
//! personalizados en una base de datos temporal y se usan exactamente como lo haría el Switcher:
//! lanzar → cambiar (suspende el anterior) → volver (reanuda el mismo proceso) → límite →
//! proceso perdido → reinicio del motor con la sesión viva.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nova_database::Database;
use nova_engine::Engine;
use nova_ipc::Request;
use nova_providers::custom::CustomGameInput;
use nova_storage::DataDirs;
use serde_json::Value;

use crate::{beat, Report};

fn engine(data: &Path) -> Arc<Engine> {
    let dirs = DataDirs::at(data.to_path_buf()).expect("carpeta de datos");
    let db = Database::open(&dirs.db_path()).expect("base de datos");
    Engine::new(dirs, db, vec![])
}

async fn qr_state(e: &Arc<Engine>) -> Value {
    e.handle(Request::QuickResumeState).await.unwrap_or(Value::Null)
}

pub(crate) async fn session(e: &Arc<Engine>, game: &str) -> Value {
    qr_state(e).await["sessions"].as_array().and_then(|a| a.iter().find(|s| s["game_id"] == game).cloned()).unwrap_or(Value::Null)
}

pub(crate) async fn wait_state(e: &Arc<Engine>, game: &str, state: &str, secs: u64) -> Value {
    for _ in 0..secs * 5 {
        let s = session(e, game).await;
        if s["state"] == state {
            return s;
        }
        e.watch_tick().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    session(e, game).await
}

/// PID del proceso principal (el último del árbol, orden hojas → raíz).
pub(crate) fn pid_of(s: &Value) -> Option<u32> {
    s["processes"].as_array()?.last().and_then(|p| p["pid"].as_u64()).map(|v| v as u32)
}

pub(crate) fn kill(pid: u32) {
    #[cfg(windows)]
    let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("kill").args(["-9", &pid.to_string()]).output();
}

pub(crate) fn resume_all(pid: u32) {
    let p = nova_restore::native_platform();
    // La reanudación exige la identidad completa (PID + creación).
    if let Some(info) = p.snapshot().into_iter().find(|x| x.pid == pid) {
        let _ = p.resume(&info.id());
    }
}

pub async fn run(r: &mut Report) {
    if !cfg!(windows) {
        println!("La prueba `engine` usa juegos personalizados .exe (solo Windows). En Linux la cubren las pruebas de nova-engine.");
        return;
    }
    let me = std::env::current_exe().expect("exe");
    let tg = me.parent().expect("dir").join("nova-testgame.exe");
    let root = std::env::temp_dir().join(format!("nova-engine-lab-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut ids = Vec::new();
    let mut beats: Vec<PathBuf> = Vec::new();
    let e = engine(&root.join("data"));
    for name in ["LabAlpha", "LabBeta"] {
        let dir = root.join("Games").join(name);
        std::fs::create_dir_all(&dir).expect("carpeta");
        let exe = dir.join(format!("{name}.exe"));
        std::fs::copy(&tg, &exe).expect("copiar nova-testgame");
        let b = dir.join("beats");
        let g = e
            .handle(Request::CustomAdd {
                input: CustomGameInput {
                    name: name.into(),
                    target: exe.display().to_string(),
                    // LabAlpha abre una ventana real (en Windows): la reanudación debe recuperarla.
                    args: if name == "LabAlpha" { format!("\"{}\" --window", b.display()) } else { format!("\"{}\"", b.display()) },
                    ..Default::default()
                },
            })
            .await;
        match g {
            Ok(v) => ids.push(v["id"].as_str().unwrap_or_default().to_string()),
            Err(err) => {
                r.check("Juego de prueba añadido", false, err.message);
                return;
            }
        }
        beats.push(b);
    }
    let (a, b) = (ids[0].clone(), ids[1].clone());

    // 1. Lanzar desde NOVA → proceso identificado.
    let launched = e.handle(Request::GameLaunch { id: a.clone() }).await;
    r.check("Lanzar LabAlpha desde NOVA", launched.is_ok(), format!("{launched:?}"));
    let sa = wait_state(&e, &a, "RUNNING", 15).await;
    r.check("Proceso del juego identificado (árbol)", sa["state"] == "RUNNING", format!("procesos: {}", sa["processes"]));
    let pid_a = pid_of(&sa).unwrap_or(0);
    tokio::time::sleep(Duration::from_secs(2)).await;

    // 2. Cambiar a LabBeta: LabAlpha se suspende.
    let sw = e.handle(Request::SwitchTo { game_id: b.clone(), confirm_qr0: false }).await;
    r.check(
        "Cambiar a LabBeta (Switcher)",
        sw.is_ok(),
        format!("{}", sw.as_ref().map(|v| v["previous"]["action"].clone()).unwrap_or_else(|e| Value::String(e.message.clone()))),
    );
    let sa = session(&e, &a).await;
    r.check("LabAlpha suspendido", sa["state"] == "SUSPENDED", format!("estado {}", sa["state"]));
    // Fuera de Alt+Tab y de la barra de tareas mientras está suspendido, pero visible en NOVA.
    let hidden: Vec<isize> = sa["hidden_windows"]
        .as_array()
        .map(|v| v.iter().filter_map(|w| w["hwnd"].as_i64().map(|h| h as isize)).collect())
        .unwrap_or_default();
    if cfg!(windows) {
        let plat = nova_restore::native_platform();
        let out_of_switcher = !hidden.is_empty()
            && hidden.iter().all(|h| {
                plat.window_info(nova_restore::platform::WindowRef(*h)).is_some_and(|i| !nova_restore::window::in_task_switcher(&i))
            });
        r.check("LabAlpha suspendido: fuera de Alt+Tab y de la barra de tareas", out_of_switcher, format!("ventanas ocultas {hidden:?}"));
    }
    let qr_now = e.handle(Request::QuickResumeState).await.unwrap_or_default();
    let listed = qr_now["sessions"].as_array().is_some_and(|v| v.iter().any(|x| x["game_id"] == a.as_str() && x["state"] == "SUSPENDED"));
    r.check("LabAlpha sigue en Quick Resume de NOVA", listed, "");
    r.check(
        "Recién suspendido no se da por libre lo recortado",
        sa["resident_ram_freed_bytes"].is_null(),
        format!("recortada {} → {} · comprometida {}", sa["private_ws_before"], sa["private_ws_after"], sa["committed_bytes"]),
    );
    let before = beat(&beats[0], "main");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let after = beat(&beats[0], "main");
    r.check("Latido de LabAlpha congelado mientras LabBeta corre", before.is_some() && before == after, format!("{before:?} → {after:?}"));
    let sb = wait_state(&e, &b, "RUNNING", 15).await;
    r.check("LabBeta en marcha", sb["state"] == "RUNNING", format!("{}", sb["state"]));

    // 3. Volver a LabAlpha: mismo proceso, contador continúa.
    let back = e.handle(Request::SwitchTo { game_id: a.clone(), confirm_qr0: false }).await;
    r.check("Volver a LabAlpha", back.is_ok(), format!("{:?}", back.as_ref().err()));
    let sa = session(&e, &a).await;
    r.check(
        "LabAlpha reanudado sin relanzar (mismo PID)",
        sa["state"] == "RUNNING" && pid_of(&sa) == Some(pid_a),
        format!("PID {pid_a} → {:?}", pid_of(&sa)),
    );
    // Proceso reanudado ≠ ventana recuperada: la etapa de la ventana debe ser una de las finales.
    let stage = sa["resume_stage"].as_str().unwrap_or("").to_string();
    let window_ok = if cfg!(windows) {
        matches!(stage.as_str(), "FOREGROUND_CONFIRMED" | "FOCUS_REQUESTED" | "BACKGROUND_ACTIVE") && sa["main_hwnd"].is_i64()
    } else {
        stage == "NO_WINDOW"
    };
    r.check(
        "Ventana de LabAlpha localizada tras reanudar (etapa de ventana)",
        window_ok,
        format!("etapa {stage} · ventana {}", sa["main_hwnd"]),
    );
    if cfg!(windows) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let plat = nova_restore::native_platform();
        let back_in = !hidden.is_empty()
            && hidden.iter().all(|h| {
                plat.window_info(nova_restore::platform::WindowRef(*h)).is_some_and(|i| nova_restore::window::in_task_switcher(&i))
            });
        r.check(
            "LabAlpha reanudado: de vuelta en Alt+Tab y en la barra de tareas",
            back_in && sa["hidden_windows"].as_array().is_none_or(|v| v.is_empty()),
            format!("ventanas {hidden:?} · pendientes {}", sa["hidden_windows"]),
        );
    }
    if let Ok(v) = &back {
        if !v["target"]["activation"].is_null() {
            println!("[INFO]  El agente no tenía permiso de primer plano (esperado sin la interfaz): devolvió la ventana para que la active NOVA HUB — {}", v["target"]["activation"]);
        }
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let resumed = beat(&beats[0], "main");
    r.check(
        "Contador en memoria continúa (no reinició)",
        matches!((after, resumed), (Some((p1, c1)), Some((p2, c2))) if p1 == p2 && c2 > c1),
        format!("{after:?} → {resumed:?}"),
    );
    r.check("LabBeta suspendido ahora", session(&e, &b).await["state"] == "SUSPENDED", "");

    // 4. Varias sesiones: con LabBeta suspendido, LabAlpha también se suspende (modo automático).
    let sid_a = sa["id"].as_str().unwrap_or_default().to_string();
    let sid_b = session(&e, &b).await["id"].as_str().unwrap_or_default().to_string();
    let two = e.handle(Request::SessionSuspend { id: sid_a.clone() }).await;
    let both = session(&e, &a).await["state"] == "SUSPENDED" && session(&e, &b).await["state"] == "SUSPENDED";
    r.check(
        "Dos juegos suspendidos a la vez (modo automático según recursos)",
        two.is_ok() && both,
        format!("{:?}", two.as_ref().err().map(|x| x.message.clone())),
    );
    let st = e.handle(Request::QuickResumeState).await.unwrap_or(Value::Null);
    println!(
        "[INFO]  Suspendidos: {} · RAM residente retenida {} · comprometida {} · VRAM {} · margen comprometido {}",
        st["native_suspended"],
        st["suspended_totals"]["working_set"],
        st["suspended_totals"]["commit"],
        st["suspended_totals"]["vram_dedicated"],
        st["policy"]["commit_headroom_bytes"]
    );
    let b1 = beat(&beats[0], "main");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    r.check("Ambos congelados", b1.is_some() && b1 == beat(&beats[0], "main"), format!("{b1:?}"));

    // 4b. Tiempo de reanudación: profunda (working set recortado) frente a ligera.
    let deep = e.handle(Request::SessionResume { id: sid_a.clone() }).await;
    let deep_ms = deep.as_ref().ok().and_then(|v| v["resume_ms"].as_u64());
    r.check(
        "Reanudación tras suspensión profunda medida",
        deep_ms.is_some(),
        format!("{deep_ms:?} ms · RAM liberada antes: {}", sa["resident_ram_freed_bytes"]),
    );
    let _ = e.handle(Request::QrSetDeep { enabled: false }).await;
    let light = e.handle(Request::SessionSuspend { id: sid_a.clone() }).await;
    let light_freed = light.as_ref().ok().map(|v| v["resident_ram_freed_bytes"].clone());
    let light_back = e.handle(Request::SessionResume { id: sid_a.clone() }).await;
    let light_ms = light_back.as_ref().ok().and_then(|v| v["resume_ms"].as_u64());
    r.check("Reanudación tras suspensión ligera medida", light_ms.is_some(), format!("{light_ms:?} ms · RAM liberada: {light_freed:?}"));
    println!("[INFO]  Reanudación profunda {deep_ms:?} ms frente a ligera {light_ms:?} ms (nova-testgame, 200 MB tocados)");
    let _ = e.handle(Request::QrSetDeep { enabled: true }).await;

    // 4c. Límite manual respetado.
    let _ = e.handle(Request::QrSetMaxSuspended { value: 1 }).await;
    let lim = e.handle(Request::SessionSuspend { id: sid_a.clone() }).await;
    r.check(
        "Límite manual de sesiones respetado",
        matches!(&lim, Err(x) if x.code == "LIMIT"),
        format!("{:?}", lim.err().map(|x| x.message)),
    );
    let _ = e.handle(Request::QrSetMaxSuspended { value: 0 }).await;
    let _ = sid_b;

    // 5. Reinicio del motor (como reiniciar NOVA Agent): la sesión suspendida sigue viva.
    drop(e);
    let e = engine(&root.join("data"));
    e.reconcile_sessions();
    let sb = session(&e, &b).await;
    r.check(
        "Tras reiniciar NOVA, la sesión suspendida sigue recuperable",
        sb["state"] == "SUSPENDED" && sb["recoverable"] == true,
        format!("{} recoverable={}", sb["state"], sb["recoverable"]),
    );

    // 6. Proceso principal suspendido terminado → sesión perdida.
    let pid_b = pid_of(&sb).unwrap_or(0);
    kill(pid_b);
    let lost = wait_state(&e, &b, "FAILED", 10).await;
    r.check("Proceso terminado → «Sesión perdida»", lost["failure"] == "LOST", format!("{} {}", lost["state"], lost["failure"]));

    // Historial.
    let ev = e.handle(Request::SessionEvents { id: sid_a }).await.unwrap_or(Value::Null);
    let n = ev.as_array().map(|a| a.len()).unwrap_or(0);
    r.check("Historial de eventos registrado", n >= 6, format!("{n} eventos"));

    // Limpieza: reanudar y terminar los procesos de prueba.
    for s in qr_state(&e).await["sessions"].as_array().cloned().unwrap_or_default() {
        for p in s["processes"].as_array().cloned().unwrap_or_default() {
            let pid = p["pid"].as_u64().unwrap_or(0) as u32;
            resume_all(pid);
            kill(pid);
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `nova-qr-lab agent [atajo]`: consulta al NOVA Agent en ejecución (atajo, memoria, VRAM).
/// Con `atajo`, primero lo cambia (igual que Ajustes → Quick Resume) y lo guarda.
pub async fn agent(r: &mut Report, set_hotkey: Option<&str>) {
    let client = match nova_ipc::IpcClient::connect().await {
        Ok(c) => c,
        Err(e) => {
            r.check("Conexión con NOVA Agent", false, e.to_string());
            return;
        }
    };
    let info = client.call(Request::AgentInfo).await;
    r.check("Conexión con NOVA Agent", info.is_ok(), info.as_ref().map(|v| v.to_string()).unwrap_or_default());
    if let Some(hk) = set_hotkey {
        let res = client.call(Request::SwitcherSetHotkey { accelerator: hk.to_string() }).await;
        r.check(&format!("Cambiar el atajo a {hk}"), res.is_ok(), res.map(|v| v.to_string()).unwrap_or_else(|e| e.to_string()));
    }
    match client.call(Request::SwitcherConfig).await {
        Ok(v) => r.check(
            "Atajo del Switcher registrado en Windows",
            v["hotkey"]["registered"] == true,
            format!("{} · {}", v["hotkey"]["accelerator"], v["hotkey"]["error"]),
        ),
        Err(e) => r.check("Atajo del Switcher", false, e.to_string()),
    }
    match client.call(Request::MetricsSnapshot).await {
        Ok(v) => {
            let s = &v["system"];
            r.check(
                "RAM y memoria comprometida medidas",
                s["ram_total_bytes"].is_u64() && s["commit_limit_bytes"].is_u64(),
                format!("{s}"),
            );
            println!("[INFO]  VRAM dedicada en uso (PDH): {}", s["gpu_dedicated_used_bytes"]);
            println!("[INFO]  Presión de memoria: {}", v["quick_resume"]["pressure"]);
        }
        Err(e) => r.check("Métricas", false, e.to_string()),
    }
}

/// `nova-qr-lab inspect <nombre>`: aplica a un juego **ya abierto** las mismas reglas de
/// compatibilidad que el motor, en modo de solo lectura. Solo usa la instantánea de procesos (los
/// mismos permisos de consulta que el Administrador de tareas) y lee nombres de archivos de su
/// carpeta. No suspende, no pide permisos de suspensión ni de lectura de memoria y no toca el juego.
pub fn inspect(r: &mut Report, needle: &str) {
    let platform = nova_restore::native_platform();
    let snap = platform.snapshot();
    let n = needle.to_ascii_lowercase();
    let matched: Vec<_> = snap.iter().filter(|p| p.name.to_ascii_lowercase().contains(&n)).collect();
    r.check(
        &format!("Procesos de «{needle}» encontrados"),
        !matched.is_empty(),
        matched.iter().map(|p| format!("{}#{}", p.name, p.pid)).collect::<Vec<_>>().join(", "),
    );
    if matched.is_empty() {
        return;
    }
    // Proceso principal: el ejecutable con ruta más larga (el binario del juego, no el lanzador).
    let main =
        matched.iter().filter(|p| p.image.is_some()).max_by_key(|p| p.image.as_ref().map(String::len)).copied().unwrap_or(matched[0]);
    let dir = main.image.as_deref().and_then(|i| std::path::Path::new(i).parent()).map(|d| d.to_path_buf());
    println!("[INFO]  Proceso principal: {}#{} · {}", main.name, main.pid, main.image.as_deref().unwrap_or("(ruta no disponible)"));
    let roots: Vec<u32> = matched.iter().map(|p| p.pid).collect();
    let dir_s = dir.as_ref().map(|d| d.display().to_string());
    let specific = dir_s.as_deref().filter(|d| nova_restore::tree::folder_is_specific(d));
    let tree = nova_restore::tree::game_tree(&snap, specific, &roots);
    println!("[INFO]  Árbol del juego: {}", tree.iter().map(|p| format!("{}#{}", p.name, p.pid)).collect::<Vec<_>>().join(", "));
    let folder_ac = dir.as_deref().map(nova_restore::compat::detect_anticheat).unwrap_or_default();
    println!("[INFO]  Anticheat por carpeta ({}): {:?}", dir_s.as_deref().unwrap_or("?"), folder_ac);
    let running_ac = nova_restore::compat::anticheat_for_game(&snap, &tree);
    println!("[INFO]  Anticheat en ejecución ligado al juego: {running_ac:?}");
    let blocked = !folder_ac.is_empty() || !running_ac.is_empty();
    r.check(
        "Clasificación de NOVA",
        true,
        if blocked {
            "QR-0 · No compatible: NOVA lo abre normal y NUNCA lo suspende (ni pide permisos de suspensión)".to_string()
        } else {
            "QR-1 candidato: no se detectó anticheat (el preflight volvería a comprobarlo antes de suspender)".to_string()
        },
    );
    println!("[INFO]  Resultado de la regla: {}", if blocked { "BLOQUEADO" } else { "PERMITIDO" });
}
