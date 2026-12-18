//! `nova-qr-lab suspend-diag <ejecutable> [--repeat N] [--gap S] [--observe MS]`
//!
//! Diagnóstico de una suspensión que NOVA no pudo verificar. Hace exactamente lo que hace NOVA
//! (mismo árbol con `tree::game_tree`, mismo orden hojas → raíz, mismo `NtSuspendProcess` por
//! proceso) y, en lugar de deshacerla a los 0,6 s, observa cada hilo cada 50 ms durante
//! `--observe` ms (2000 por defecto, máximo 8000). Después reanuda siempre (también si algo falla)
//! y comprueba que todo volvió a su contador de suspensión inicial.
//!
//! No cambia nada de NOVA, no usa otro mecanismo, no inyecta nada y no necesita administrador.
//! Escribe un informe legible y un JSON con todas las muestras (`suspend-diag-<hora>.json`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nova_restore::diag::{self, ThreadDetail};
use nova_restore::platform::{ProcId, ProcInfo, ProcessPlatform};
use nova_restore::{native_platform, tree};
use serde_json::json;

use crate::Report;

const SAMPLE_MS: u64 = 50;
const NOVA_VERIFY_MS: u128 = 600; // ventana de verificación de ProcessController (12 × 50 ms)

/// Reanuda en orden inverso lo suspendido aunque la prueba termine por un error o un pánico.
struct ResumeGuard {
    platform: Arc<dyn ProcessPlatform>,
    done: Vec<ProcId>,
}

impl ResumeGuard {
    fn resume_all(&mut self) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for id in self.done.drain(..).rev() {
            let r = self.platform.resume(&id);
            out.push((id.pid, format!("{r:?}")));
        }
        out
    }
}

impl Drop for ResumeGuard {
    fn drop(&mut self) {
        if !self.done.is_empty() {
            let _ = self.resume_all();
        }
    }
}

#[derive(Default)]
struct Track {
    first_suspended_ms: Option<u128>,
    first_user_time: Option<u64>,
    last: Option<ThreadDetail>,
    seen_after: bool,
}

fn mb(v: u64) -> String {
    format!("{:.1} GB", v as f64 / 1073741824.0)
}

fn describe(t: &ThreadDetail) -> String {
    if t.state == 5 {
        format!("Waiting/{} ({}), en espera {} ticks", diag::wait_reason_name(t.wait_reason), t.wait_reason, t.wait_time)
    } else {
        format!("{} ({})", diag::state_name(t.state), t.state)
    }
}

pub fn run(r: &mut Report, args: &[String]) {
    let Some(exe) = args.first() else {
        eprintln!("uso: nova-qr-lab suspend-diag <ejecutable.exe> [--repeat N] [--gap segundos] [--observe ms]");
        std::process::exit(2);
    };
    let opt = |name: &str, def: u64| -> u64 {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(def)
    };
    let repeat = opt("--repeat", 1).clamp(1, 20);
    let gap = opt("--gap", 10).clamp(2, 600);
    let observe = opt("--observe", 2000).clamp(600, 8000) as u128;

    let platform = native_platform();
    println!("Plataforma: {} · objetivo: {exe} · {repeat} intento(s), {gap} s entre intentos, observación {observe} ms\n", platform.name());
    let mut attempts = Vec::new();
    for n in 1..=repeat {
        println!("════════ Intento {n}/{repeat} ════════");
        match attempt(r, &platform, exe, observe) {
            Some(j) => attempts.push(j),
            None => break,
        }
        if n < repeat {
            println!("\n(esperando {gap} s; el juego sigue en marcha)\n");
            std::thread::sleep(Duration::from_secs(gap));
        }
    }
    let file = format!("suspend-diag-{}.json", diag::now_filetime());
    match std::fs::write(
        &file,
        serde_json::to_vec_pretty(&json!({ "exe": exe, "observe_ms": observe, "attempts": attempts })).unwrap_or_default(),
    ) {
        Ok(()) => println!("\nInforme completo (todas las muestras): {file}"),
        Err(e) => println!("\nNo se pudo escribir {file}: {e}"),
    }
}

fn attempt(r: &mut Report, platform: &Arc<dyn ProcessPlatform>, exe: &str, observe: u128) -> Option<serde_json::Value> {
    // ── Árbol, igual que NOVA: raíces por nombre + carpeta de instalación ──
    let snap = platform.snapshot();
    let roots: Vec<&ProcInfo> = snap.iter().filter(|p| p.name.eq_ignore_ascii_case(exe)).collect();
    if roots.is_empty() {
        r.check("Juego en marcha", false, format!("no hay ningún proceso {exe}"));
        return None;
    }
    let dir = roots[0].image.as_deref().and_then(|i| std::path::Path::new(i).parent()).and_then(|d| d.to_str()).map(str::to_owned);
    let t = tree::game_tree(&snap, dir.as_deref(), &roots.iter().map(|p| p.pid).collect::<Vec<_>>());
    let ids = tree::ids(&t);
    let pids: Vec<u32> = ids.iter().map(|i| i.pid).collect();
    let names: HashMap<u32, String> = t.iter().map(|p| (p.pid, p.name.clone())).collect();
    println!(
        "Árbol (orden de suspensión, hojas → raíz): {}",
        t.iter().map(|p| format!("{} #{}", p.name, p.pid)).collect::<Vec<_>>().join(" → ")
    );
    println!("Carpeta: {}", dir.as_deref().unwrap_or("(no disponible)"));
    for p in &t {
        let created_by =
            snap.iter().find(|q| q.pid == p.ppid).map(|q| q.name.clone()).unwrap_or_else(|| "(proceso que ya no existe)".into());
        println!("  · {} #{} — padre #{} {}", p.name, p.pid, p.ppid, created_by);
    }
    let windows: Vec<String> = platform.candidate_windows(&pids).iter().map(|w| format!("{w:?}")).collect();
    println!("Ventanas del árbol: {}", if windows.is_empty() { "ninguna".into() } else { windows.join(" | ") });
    let mem = diag::memory();
    if let Some(m) = mem {
        println!(
            "Memoria: carga {} % · RAM libre {} de {} · comprometida {} de {}",
            m.load_percent,
            mb(m.avail_phys),
            mb(m.total_phys),
            mb(m.commit_used),
            mb(m.commit_limit)
        );
    }

    // ── Antes ──
    let Some(pre) = diag::threads(&pids) else {
        r.check("Lectura de hilos", false, "Windows no entregó la información de hilos (o el formato no es el esperado)");
        return None;
    };
    let pre_tids: HashSet<u32> = pre.iter().map(|t| t.tid).collect();
    let pre_count: HashMap<u32, Result<u32, String>> = pre.iter().map(|t| (t.tid, diag::suspend_count(t.tid))).collect();
    let pre_by_tid: HashMap<u32, ThreadDetail> = pre.iter().map(|t| (t.tid, t.clone())).collect();
    let mut per_proc: BTreeMap<u32, usize> = BTreeMap::new();
    for t in &pre {
        *per_proc.entry(t.pid).or_default() += 1;
    }
    println!(
        "Hilos antes: {}",
        per_proc.iter().map(|(p, n)| format!("{} {n}", names.get(p).cloned().unwrap_or_default())).collect::<Vec<_>>().join(" · ")
    );
    let already: Vec<u32> = pre.iter().filter(|t| t.suspended_wait()).map(|t| t.tid).collect();
    if !already.is_empty() {
        println!("Ya suspendidos antes (línea base): {already:?}");
    }

    // ── Suspensión: igual que NOVA ──
    let t0_ft = diag::now_filetime();
    let t0 = Instant::now();
    let mut guard = ResumeGuard { platform: platform.clone(), done: Vec::new() };
    let mut susp_results = Vec::new();
    for id in &ids {
        let s = Instant::now();
        let res = platform.suspend(id);
        susp_results
            .push(json!({ "pid": id.pid, "name": names.get(&id.pid), "result": format!("{res:?}"), "us": s.elapsed().as_micros() }));
        println!(
            "NtSuspendProcess {} #{} → {:?} ({} µs)",
            names.get(&id.pid).cloned().unwrap_or_default(),
            id.pid,
            res,
            s.elapsed().as_micros()
        );
        match res {
            Ok(()) => guard.done.push(*id),
            Err(_) => break, // como NOVA: se deja de suspender y se deshace lo hecho
        }
    }

    // ── Observación ──
    let mut tracks: HashMap<u32, Track> = HashMap::new();
    let mut samples = Vec::new();
    let mut nova_verdict: Option<String> = None;
    let mut new_threads: HashMap<u32, ThreadDetail> = HashMap::new();
    // Muestras como las que toma NOVA para la excepción controlada (tras fallar la verificación
    // normal a los 0,6 s, durante la observación adicional), con el contador de los no verificados.
    let mut kw_samples: Vec<nova_restore::kernel_wait::Sample> = Vec::new();
    let kw_end = NOVA_VERIFY_MS + nova_restore::kernel_wait::MIN_OBSERVATION_MS as u128 + 2 * SAMPLE_MS as u128;
    loop {
        let ms = t0.elapsed().as_millis();
        let Some(now) = diag::threads(&pids) else { break };
        for th in &now {
            let tr = tracks.entry(th.tid).or_default();
            tr.seen_after = true;
            if tr.first_user_time.is_none() {
                tr.first_user_time = Some(th.user_time);
            }
            if th.suspended_wait() && tr.first_suspended_ms.is_none() {
                tr.first_suspended_ms = Some(ms);
            }
            tr.last = Some(th.clone());
            if !pre_tids.contains(&th.tid) {
                new_threads.entry(th.tid).or_insert_with(|| th.clone());
            }
        }
        if nova_verdict.is_none() && ms >= NOVA_VERIFY_MS {
            // Lo que habría concluido NOVA aquí: primer proceso (orden del árbol) con algún hilo sin «Suspended».
            let mut v = "todo suspendido".to_string();
            for pid in &pids {
                let total = now.iter().filter(|t| t.pid == *pid).count();
                let ok = now.iter().filter(|t| t.pid == *pid && t.suspended_wait()).count();
                if total == 0 || ok < total {
                    v = format!("{} #{pid}: {ok}/{total} hilos", names.get(pid).cloned().unwrap_or_default());
                    break;
                }
            }
            nova_verdict = Some(v);
        }
        if ms >= NOVA_VERIFY_MS && ms <= kw_end {
            let threads = now
                .iter()
                .map(|d| {
                    let (c, e) = if d.suspended_wait() {
                        (None, None)
                    } else {
                        match diag::suspend_count(d.tid) {
                            Ok(c) => (Some(c), None),
                            Err(e) => (None, Some(e)),
                        }
                    };
                    nova_restore::kernel_wait::SampledThread { detail: d.clone(), suspend_count: c, suspend_count_error: e }
                })
                .collect();
            kw_samples.push(nova_restore::kernel_wait::Sample { at_ms: ms as u64, threads });
        }
        samples.push(json!({ "ms": ms, "threads": now }));
        if ms >= observe {
            break;
        }
        std::thread::sleep(Duration::from_millis(SAMPLE_MS));
    }
    let post_count: HashMap<u32, Result<u32, String>> = tracks.keys().map(|tid| (*tid, diag::suspend_count(*tid))).collect();

    // ── Reanudación (siempre) y verificación ──
    let resumed = guard.resume_all();
    let suspend_ms = t0.elapsed().as_millis();
    std::thread::sleep(Duration::from_millis(600));
    let after = diag::threads(&pids).unwrap_or_default();
    let mut leftover = Vec::new();
    for th in &after {
        let base = pre_count.get(&th.tid).and_then(|c| c.as_ref().ok()).copied().unwrap_or(0);
        if let Ok(c) = diag::suspend_count(th.tid) {
            if c > base {
                leftover.push(format!(
                    "{} #{} TID {} contador {c} (antes {base})",
                    names.get(&th.pid).cloned().unwrap_or_default(),
                    th.pid,
                    th.tid
                ));
            }
        }
    }

    // ── Clasificación de cada hilo ──
    println!("\nVeredicto que habría dado NOVA a los 0,6 s: {}", nova_verdict.clone().unwrap_or_else(|| "sin muestra".into()));
    // Lo que decidiría la excepción controlada de NOVA con estas mismas muestras (solo si la
    // verificación normal falló). No cambia nada: es la misma función pura que usa el agente.
    let kw_verdict = if nova_verdict.as_deref() == Some("todo suspendido") {
        "no aplica: la verificación normal pasó".to_string()
    } else {
        let pre_map: HashMap<u32, nova_restore::kernel_wait::PreThread> = pre
            .iter()
            .map(|t| {
                (
                    t.tid,
                    nova_restore::kernel_wait::PreThread {
                        tid: t.tid,
                        pid: t.pid,
                        create_time: t.create_time,
                        suspend_count: pre_count[&t.tid].clone(),
                    },
                )
            })
            .collect();
        match nova_restore::kernel_wait::evaluate(&pre_map, &pids, &kw_samples) {
            Ok(p) => format!(
                "ACEPTADA ({} muestras): {}",
                kw_samples.len(),
                p.iter()
                    .map(|t| format!(
                        "{} TID {} {} contador {}→{}",
                        names.get(&t.pid).cloned().unwrap_or_default(),
                        t.tid,
                        t.wait_reason_name,
                        t.suspend_count_before,
                        t.suspend_count
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Err(e) => format!(
                "{} ({} muestras): {} — {}",
                if e.inconclusive { "INCONCLUSA" } else { "RECHAZADA" },
                kw_samples.len(),
                e.code,
                e.detail
            ),
        }
    };
    println!("Excepción controlada de NOVA con estas muestras: {kw_verdict}");
    let mut rows = Vec::new();
    let mut odd = 0;
    let mut by_pid: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for tid in pre_tids.iter().chain(new_threads.keys()) {
        let pid = pre_by_tid.get(tid).or_else(|| new_threads.get(tid)).map(|t| t.pid).unwrap_or(0);
        by_pid.entry(pid).or_default().push(*tid);
    }
    for (pid, tids) in &by_pid {
        let mut ok = 0;
        let mut lines = Vec::new();
        for tid in tids {
            let tr = tracks.get(tid);
            let before = pre_by_tid.get(tid);
            let last = tr.and_then(|t| t.last.as_ref());
            let c0 = pre_count
                .get(tid)
                .map(|c| match c {
                    Ok(v) => v.to_string(),
                    Err(e) => e.clone(),
                })
                .unwrap_or_else(|| "—".into());
            let c1 = post_count
                .get(tid)
                .map(|c| match c {
                    Ok(v) => v.to_string(),
                    Err(e) => e.clone(),
                })
                .unwrap_or_else(|| "—".into());
            let user_advanced = match (tr.and_then(|t| t.first_user_time), last) {
                (Some(a), Some(l)) => l.user_time > a,
                _ => false,
            };
            let class = if before.is_none() {
                let created = new_threads.get(tid).map(|t| t.create_time).unwrap_or(0);
                if created >= t0_ft {
                    "CREADO DURANTE LA SUSPENSIÓN (NtSuspendProcess no lo cubre)"
                } else {
                    "creado entre la enumeración y la suspensión"
                }
            } else if tr.is_none_or(|t| !t.seen_after) || last.is_none() {
                "terminó durante la operación"
            } else if last.is_some_and(|l| l.suspended_wait()) {
                "suspendido"
            } else if last.is_some_and(|l| l.state == 5 && l.wait_reason == 12) {
                "suspendido según el contador, pero Windows informa WrSuspended (12): el criterio de NOVA solo acepta Suspended (5)"
            } else if post_count.get(tid).is_some_and(|c| c.is_err()) {
                "estado de suspensión desconocido (no se pudo abrir el hilo)"
            } else if user_advanced {
                "NO SUSPENDIDO: siguió ejecutando código de usuario"
            } else if matches!((pre_count.get(tid), post_count.get(tid)), (Some(Ok(a)), Some(Ok(b))) if b > a) {
                "suspensión pendiente en el núcleo (contador subió, sin CPU de usuario; se detendrá al volver a modo usuario)"
            } else {
                "el contador de suspensión no subió"
            };
            if class == "suspendido" {
                ok += 1;
            } else {
                odd += 1;
                lines.push(format!(
                    "    TID {tid}: {class}\n      antes: {} · al final: {} · contador {c0} → {c1} · CPU usuario {} → {} · cambios de contexto {} → {}{}",
                    before.map(describe).unwrap_or_else(|| "—".into()),
                    last.map(describe).unwrap_or_else(|| "desapareció".into()),
                    before.map(|b| b.user_time).unwrap_or(0),
                    last.map(|l| l.user_time).unwrap_or(0),
                    before.map(|b| b.context_switches).unwrap_or(0),
                    last.map(|l| l.context_switches).unwrap_or(0),
                    tr.and_then(|t| t.first_suspended_ms).map(|m| format!(" · llegó a Suspended a los {m} ms")).unwrap_or_default(),
                ));
            }
            rows.push(json!({
                "tid": tid, "pid": pid, "class": class,
                "before": before, "last": last,
                "suspend_count_before": c0, "suspend_count_after": c1,
                "first_suspended_ms": tr.and_then(|t| t.first_suspended_ms),
                "user_time_advanced": user_advanced,
                "created_after_suspend": before.is_none() && new_threads.get(tid).map(|t| t.create_time >= t0_ft).unwrap_or(false),
            }));
        }
        let late: Vec<u128> =
            tids.iter().filter_map(|t| tracks.get(t).and_then(|x| x.first_suspended_ms)).filter(|m| *m > NOVA_VERIFY_MS).collect();
        println!(
            "{} #{pid}: {ok}/{} hilos suspendidos al final de la observación{}",
            names.get(pid).cloned().unwrap_or_default(),
            tids.len(),
            if late.is_empty() {
                String::new()
            } else {
                format!(" · {} llegaron a Suspended DESPUÉS de 0,6 s ({late:?} ms)", late.len())
            }
        );
        for l in lines {
            println!("{l}");
        }
    }

    r.check(
        "Reanudación de todos los procesos suspendidos",
        resumed.iter().all(|(_, s)| s == "Ok(())"),
        format!("{resumed:?} · suspendido {suspend_ms} ms en total"),
    );
    r.check(
        "Contadores de suspensión de vuelta a la línea base",
        leftover.is_empty(),
        if leftover.is_empty() { "todos".into() } else { leftover.join("; ") },
    );
    let alive = ids.iter().all(|id| platform.alive(id));
    r.check("Integridad: todos los procesos siguen vivos", alive, format!("{} procesos", ids.len()));
    let win_after = platform.candidate_windows(&pids).len();
    r.check("Ventanas del árbol tras reanudar", win_after == windows.len(), format!("{} antes · {win_after} después", windows.len()));
    if let Some(w) = platform.candidate_windows(&pids).into_iter().map(|w| w.hwnd).next() {
        let resp = platform.responsive(nova_restore::platform::WindowRef(w));
        r.check("La ventana responde tras reanudar", resp != Some(false), format!("{resp:?}"));
    }
    if odd == 0 {
        println!("\nTodos los hilos llegaron a Suspended durante la observación.");
    }
    Some(json!({
        "tree": t.iter().map(|p| json!({"pid": p.pid, "ppid": p.ppid, "name": p.name, "image": p.image})).collect::<Vec<_>>(),
        "memory": mem, "suspend": susp_results, "nova_verdict_600ms": nova_verdict, "kernel_wait_verdict": kw_verdict,
        "threads": rows, "resumed": resumed, "leftover": leftover, "samples": samples,
    }))
}
