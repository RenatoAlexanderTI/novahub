//! Recuperación de la ventana al reanudar, contra una plataforma con ventanas guionizadas.
//!
//! Cubre lo que en Linux no se puede reproducir con procesos reales: ventana minimizada, oculta
//! tras el «fantasma», destruida y recreada, de otro proceso, y Windows negando el primer plano.
//! La prueba real en Windows está en `nova-qr-lab focus` (nova-testgame --window).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nova_core::library::GameId;
use nova_core::sessions::{ResumeStage, Session, SessionId, SessionProc, SessionTier};
use nova_restore::platform::*;

use crate::window_mode::{minimize_for_overlay, WindowMode};

const STANDARD_CONFIRM: Duration = Duration::from_millis(400);

use crate::quick_resume::{
    activation_for_test, externally_thawed, hide_windows, plan_hide, recover_window, still_frozen_by_nova, thaw_leftovers, unhide_windows,
};

#[derive(Default)]
struct Script {
    windows: Vec<WindowInfo>,
    /// Llamadas a `candidate_windows` antes de que la ventana oculta vuelva a ser visible.
    hidden_for: usize,
    calls: usize,
    /// ¿Concede Windows el primer plano a este proceso?
    grant: bool,
    foreground: Option<u32>,
    /// HWND que se destruye al restaurarlo y su sustituto.
    recreate: Option<(isize, WindowInfo)>,
    restores: Vec<isize>,
    requests: Vec<isize>,
    /// Hilos por PID (para las pruebas de congelación).
    threads: HashMap<u32, ThreadCounts>,
    resumed: Vec<u32>,
    /// Ocultar/mostrar: estilos por HWND, ventanas que no procesan «ocultar» y lo que se mostró.
    styles: HashMap<isize, WindowStyle>,
    stuck: Vec<isize>,
    shown: Vec<(isize, bool)>,
    /// Minimizar: lo que se pidió.
    minimized: Vec<isize>,
    /// Primer plano que Windows concede tarde (cambio de modo de pantalla completa exclusiva):
    /// a partir de la consulta n.º `.0`, el primer plano pasa al proceso `.1`.
    fg_after: Option<(usize, u32)>,
    fg_polls: usize,
}

struct Scripted(Mutex<Script>);

impl ProcessPlatform for Scripted {
    fn name(&self) -> &'static str {
        "guion"
    }
    fn snapshot(&self) -> Vec<ProcInfo> {
        vec![]
    }
    fn alive(&self, _id: &ProcId) -> bool {
        true
    }
    fn check_access(&self, _pid: u32) -> Access {
        Access::Ok
    }
    fn suspend(&self, _id: &ProcId) -> Result<(), OpError> {
        Ok(())
    }
    fn resume(&self, id: &ProcId) -> Result<(), OpError> {
        let mut s = self.0.lock().unwrap();
        s.resumed.push(id.pid);
        // NtResumeProcess: resta uno a cada hilo suspendido (aquí, todos los que congeló NOVA).
        if let Some(c) = s.threads.get_mut(&id.pid) {
            c.suspended = 0;
        }
        Ok(())
    }
    fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts> {
        self.0.lock().unwrap().threads.iter().filter(|(p, _)| pids.contains(p)).map(|(p, c)| (*p, *c)).collect()
    }
    fn memory(&self, _pid: u32) -> Option<MemCounters> {
        None
    }
    fn can_trim(&self) -> bool {
        false
    }
    fn trim(&self, _id: &ProcId) -> bool {
        false
    }
    fn windows_of(&self, _pids: &[u32]) -> Vec<WindowRef> {
        vec![]
    }
    fn minimize(&self, _w: WindowRef) {}
    fn minimize_async(&self, w: WindowRef) {
        let mut s = self.0.lock().unwrap();
        s.minimized.push(w.0);
        if s.stuck.contains(&w.0) {
            return; // encolado, pero el juego no lo procesa
        }
        for x in s.windows.iter_mut().filter(|x| x.hwnd == w.0) {
            x.iconic = true;
        }
    }
    fn restore_focus(&self, _w: WindowRef) -> bool {
        false
    }
    fn responsive(&self, _w: WindowRef) -> Option<bool> {
        Some(true)
    }
    fn request_close(&self, _pids: &[u32]) {}
    fn foreground_pid(&self) -> Option<u32> {
        let mut s = self.0.lock().unwrap();
        s.fg_polls += 1;
        if let Some((n, pid)) = s.fg_after {
            if s.fg_polls >= n {
                s.foreground = Some(pid);
            }
        }
        s.foreground
    }
    fn boot_time(&self) -> i64 {
        0
    }
    fn candidate_windows(&self, _pids: &[u32]) -> Vec<WindowInfo> {
        let mut s = self.0.lock().unwrap();
        s.calls += 1;
        let reveal = s.calls > s.hidden_for;
        if reveal {
            for w in &mut s.windows {
                w.visible = true;
            }
        }
        s.windows.clone()
    }
    fn window_info(&self, w: WindowRef) -> Option<WindowInfo> {
        self.0.lock().unwrap().windows.iter().find(|x| x.hwnd == w.0).copied()
    }
    fn show_window_async(&self, w: WindowRef) -> bool {
        let mut s = self.0.lock().unwrap();
        s.restores.push(w.0);
        if let Some((old, new)) = s.recreate {
            if old == w.0 {
                s.windows.retain(|x| x.hwnd != old);
                s.windows.push(new);
                return false;
            }
        }
        for x in s.windows.iter_mut().filter(|x| x.hwnd == w.0) {
            x.iconic = false;
            x.visible = true;
        }
        true
    }
    fn window_style(&self, w: WindowRef) -> Option<WindowStyle> {
        let s = self.0.lock().unwrap();
        s.windows.iter().any(|x| x.hwnd == w.0).then(|| s.styles.get(&w.0).copied().unwrap_or_default())
    }
    fn hide_window_async(&self, w: WindowRef) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.stuck.contains(&w.0) {
            return true; // encolado, pero el juego no lo procesa
        }
        for x in s.windows.iter_mut().filter(|x| x.hwnd == w.0) {
            x.visible = false;
        }
        true
    }
    fn show_window_noactivate(&self, w: WindowRef, minimized: bool) -> bool {
        let mut s = self.0.lock().unwrap();
        s.shown.push((w.0, minimized));
        for x in s.windows.iter_mut().filter(|x| x.hwnd == w.0) {
            x.visible = true;
            x.iconic = minimized;
        }
        true
    }
    fn request_foreground(&self, w: WindowRef) -> FocusAttempt {
        let mut s = self.0.lock().unwrap();
        s.requests.push(w.0);
        let owner = s.windows.iter().find(|x| x.hwnd == w.0).map(|x| x.pid);
        if s.grant {
            s.foreground = owner;
        }
        FocusAttempt { accepted: s.grant, error: if s.grant { 0 } else { 5 }, foreground: None, foreground_pid: s.foreground }
    }
}

fn win(hwnd: isize, pid: u32, visible: bool, iconic: bool) -> WindowInfo {
    WindowInfo { hwnd, pid, visible, iconic, cloaked: false, tool: false, has_title: true, area: 1920 * 1080 }
}

fn run(
    script: Script,
    pids: &[u32],
    hint: Option<isize>,
    wait: Duration,
) -> (crate::quick_resume::WindowOutcome, Vec<ResumeStage>, Scripted) {
    let p = Scripted(Mutex::new(script));
    let mut stages = Vec::new();
    let never = AtomicBool::new(false);
    // El primer PID hace de ejecutable principal en estas pruebas.
    let out = recover_window(&p, pids, pids.first().copied(), hint, wait, STANDARD_CONFIRM, &never, &mut |st, _| stages.push(st));
    (out, stages, p)
}

#[test]
fn minimized_window_is_restored_then_focused() {
    let s = Script { windows: vec![win(0x10, 7, true, true)], grant: true, foreground: Some(99), ..Default::default() };
    let (out, stages, p) = run(s, &[7], Some(0x10), Duration::from_secs(2));
    assert_eq!(out.stage, ResumeStage::ForegroundConfirmed);
    assert!(out.restored);
    assert_eq!(
        stages,
        vec![ResumeStage::WindowDiscovery, ResumeStage::WindowRestoring, ResumeStage::FocusRequested],
        "proceso reanudado y ventana recuperada son etapas distintas"
    );
    assert_eq!(p.0.lock().unwrap().requests, vec![0x10], "una sola petición de primer plano");
}

#[test]
fn denied_foreground_is_reported_not_faked_and_handed_to_the_ui() {
    // El agente no tiene derecho a cambiar el primer plano (el caso real de Geometry Dash).
    let s = Script { windows: vec![win(0x20, 7, true, true)], grant: false, foreground: Some(99), ..Default::default() };
    let (out, _, _) = run(s, &[7], Some(0x20), Duration::from_secs(2));
    assert_eq!(out.stage, ResumeStage::FocusRequested, "no se marca como recuperado");
    assert!(out.attempt.is_some_and(|a| !a.accepted && a.error == 5));
    let mut sess = Session::new(SessionId("s".into()), GameId("g".into()), "G".into(), SessionTier::Qr1, 0);
    sess.processes = vec![SessionProc { pid: 7, start: 1234, name: "g.exe".into(), baseline_suspended: 0, ..Default::default() }];
    let a = activation_for_test(&sess, &out);
    assert_eq!(a["hwnd"], 0x20);
    assert_eq!(a["pid"], 7);
    assert_eq!(a["start"], 1234, "la interfaz valida también la creación del proceso");
}

#[test]
fn ghost_hidden_window_is_awaited_and_found() {
    // Tras una congelación larga Windows oculta la ventana real hasta que el juego responde.
    let s = Script { windows: vec![win(0x30, 7, false, false)], hidden_for: 3, grant: true, ..Default::default() };
    let (out, _, _) = run(s, &[7], Some(0x30), Duration::from_secs(5));
    assert_eq!(out.window.map(|w| w.hwnd), Some(0x30));
    assert_eq!(out.stage, ResumeStage::ForegroundConfirmed);
}

#[test]
fn another_process_window_is_never_used() {
    let s = Script { windows: vec![win(0x40, 99, true, false)], grant: true, ..Default::default() };
    let (out, _, p) = run(s, &[7], Some(0x40), Duration::from_millis(300));
    assert_eq!(out.stage, ResumeStage::NoWindow);
    assert!(p.0.lock().unwrap().requests.is_empty(), "nunca se activa una ventana ajena");
}

#[test]
fn windowless_game_does_not_wait_for_a_window() {
    let t = Instant::now();
    let (out, _, _) = run(Script::default(), &[7], None, Duration::from_millis(600));
    assert_eq!(out.stage, ResumeStage::NoWindow);
    assert!(!out.expected);
    assert!(t.elapsed() < Duration::from_secs(2), "antes esperaba 10 s + 6 s");
}

#[test]
fn destroyed_and_recreated_window_is_followed() {
    let s = Script {
        windows: vec![win(0x50, 7, true, true)],
        recreate: Some((0x50, win(0x51, 7, true, false))),
        grant: true,
        ..Default::default()
    };
    let (out, _, p) = run(s, &[7], Some(0x50), Duration::from_secs(2));
    assert_eq!(out.window.map(|w| w.hwnd), Some(0x51));
    assert_eq!(out.stage, ResumeStage::ForegroundConfirmed);
    assert_eq!(p.0.lock().unwrap().requests, vec![0x51]);
}

#[test]
fn window_in_a_child_process_is_valid() {
    // Varios procesos: la ventana es del proceso hijo (render), no del principal.
    let s = Script { windows: vec![win(0x60, 8, true, false)], grant: true, ..Default::default() };
    let (out, _, _) = run(s, &[7, 8], None, Duration::from_millis(600));
    assert_eq!(out.stage, ResumeStage::ForegroundConfirmed);
    assert_eq!(out.window.map(|w| w.pid), Some(8));
}

#[test]
fn hidden_window_of_an_auxiliary_process_is_never_restored() {
    // Spider-Man, 2026-12-05: NOVA restauró la ventana oculta de crs-handler.exe (gestor de fallos)
    // creyendo que era la del juego. Ahora no se elige ni se toca.
    let s = Script { windows: vec![win(0x70, 8, false, false)], hidden_for: usize::MAX, grant: true, ..Default::default() };
    let (out, _, p) = run(s, &[7, 8], None, Duration::from_millis(400));
    assert_eq!(out.stage, ResumeStage::NoWindow);
    assert!(out.window.is_none() && !out.restored);
    let s = p.0.lock().unwrap();
    assert!(s.shown.is_empty() && s.requests.is_empty(), "no se mostró ni se activó la ventana auxiliar");
}

fn tc(total: u32, suspended: u32) -> ThreadCounts {
    ThreadCounts { total, suspended }
}

#[test]
fn a_thread_injected_into_a_suspended_game_is_not_an_external_resume() {
    // Geometry Dash, 2026-12-05: 8 hilos congelados por NOVA y uno nuevo creado desde fuera.
    assert!(!externally_thawed(tc(9, 8), 0), "un hilo nuevo no descongela el juego");
    assert!(still_frozen_by_nova(tc(9, 8), 0));
    // Otro programa lo reanudó de verdad: ningún hilo congelado por encima de la línea base.
    assert!(externally_thawed(tc(9, 0), 0));
    assert!(!still_frozen_by_nova(tc(9, 0), 0));
    // Un juego que ya tenía 2 hilos suspendidos por sí mismo.
    assert!(externally_thawed(tc(20, 2), 2));
    assert!(!still_frozen_by_nova(tc(20, 2), 2));
    // En marcha, con algún hilo propio suspendido más: no es una congelación de NOVA.
    assert!(!still_frozen_by_nova(tc(20, 3), 2));
    // Sin datos de hilos no se decide nada.
    assert!(!externally_thawed(tc(0, 0), 0));
    assert!(!still_frozen_by_nova(tc(0, 0), 0));
}

#[test]
fn bringing_back_a_game_left_frozen_resumes_it_first() {
    let p = Scripted(Mutex::new(Script::default()));
    {
        let mut s = p.0.lock().unwrap();
        s.threads.insert(8772, tc(9, 8)); // congelado, con un hilo inyectado activo
        s.threads.insert(9000, tc(6, 0)); // auxiliar en marcha
    }
    let mut s = Session::new(SessionId("gd".into()), GameId("g".into()), "Geometry Dash".into(), SessionTier::Qr1, 0);
    s.processes = vec![
        SessionProc { pid: 9000, start: 2, name: "helper.exe".into(), baseline_suspended: 0, ..Default::default() },
        SessionProc { pid: 8772, start: 1, name: "GeometryDash.exe".into(), baseline_suspended: 0, ..Default::default() },
    ];
    assert_eq!(thaw_leftovers(&p, &s), vec![8772], "solo se reanuda el proceso que sigue congelado");
    assert_eq!(p.0.lock().unwrap().resumed, vec![8772]);
    // Una segunda vez no hace nada: ya no queda nada congelado.
    assert!(thaw_leftovers(&p, &s).is_empty());
}

// ── Ocultar de Alt+Tab y de la barra de tareas mientras está suspendido ──────────────────────

fn tool(hwnd: isize, pid: u32) -> WindowInfo {
    WindowInfo { tool: true, area: 300 * 80, ..win(hwnd, pid, true, false) }
}

/// Juego con dos procesos: ventana principal (maximizada), ventana secundaria en el hijo, una
/// ventana de herramientas y una auxiliar oculta; más la ventana de otro programa.
fn game_script() -> Script {
    let mut styles = HashMap::new();
    styles.insert(0x10, WindowStyle { maximized: true, style: 0x16CF_0000, ex_style: 0x100 });
    styles.insert(0x11, WindowStyle { maximized: false, style: 0x14CF_0000, ex_style: 0x100 });
    Script {
        windows: vec![
            win(0x10, 7, true, false),                                   // principal
            WindowInfo { area: 640 * 480, ..win(0x11, 8, true, false) }, // secundaria (proceso hijo)
            tool(0x12, 7),                                               // herramientas: no está en Alt+Tab
            win(0x13, 7, false, false),                                  // auxiliar oculta
            win(0x99, 99, true, false),                                  // Steam / Discord / otro juego
        ],
        hidden_for: usize::MAX,
        styles,
        ..Default::default()
    }
}

#[test]
fn suspended_game_windows_leave_alt_tab_and_only_the_game_is_touched() {
    let p = Scripted(Mutex::new(game_script()));
    let plan = plan_hide(&p, &[7, 8], Some(0x10));
    assert_eq!(plan.iter().map(|w| w.hwnd).collect::<Vec<_>>(), vec![0x10, 0x11], "principal y secundaria; ni herramientas ni auxiliares");
    assert!(plan[0].main && plan[0].was_maximized && plan[0].style == 0x16CF_0000, "estado original guardado: {:?}", plan[0]);
    let (hidden, still) = hide_windows(&p, plan);
    assert_eq!(hidden.len(), 2);
    assert!(still.is_empty());
    let s = p.0.lock().unwrap();
    let vis = |h: isize| s.windows.iter().find(|x| x.hwnd == h).unwrap();
    assert!(
        !nova_restore::window::in_task_switcher(vis(0x10)) && !nova_restore::window::in_task_switcher(vis(0x11)),
        "fuera de Alt+Tab y de la barra de tareas"
    );
    assert!(vis(0x12).visible, "la ventana de herramientas no se toca");
    assert!(vis(0x99).visible, "la ventana de otro programa nunca se oculta");
}

#[test]
fn resuming_shows_windows_again_main_last_and_minimized_for_focus_recovery() {
    let p = Scripted(Mutex::new(game_script()));
    let (hidden, _) = hide_windows(&p, plan_hide(&p, &[7, 8], Some(0x10)));
    let rep = unhide_windows(&p, &hidden, &[7, 8], Duration::from_millis(200));
    assert_eq!((rep.shown, rep.skipped, rep.styles_changed), (2, 0, 0));
    let s = p.0.lock().unwrap();
    assert_eq!(s.shown, vec![(0x11, false), (0x10, true)], "secundaria normal sin activar; la principal al final, minimizada");
    assert!(s.windows.iter().filter(|w| w.hwnd == 0x10 || w.hwnd == 0x11).all(|w| w.visible), "de vuelta en Alt+Tab y en la barra");
    drop(s);
    // La recuperación de foco existente la restaura (Windows recuerda que estaba maximizada).
    let never = AtomicBool::new(false);
    p.0.lock().unwrap().grant = true;
    let out = recover_window(&p, &[7, 8], Some(7), Some(0x10), Duration::from_secs(1), STANDARD_CONFIRM, &never, &mut |_, _| {});
    assert_eq!(out.stage, ResumeStage::ForegroundConfirmed);
    assert!(out.restored);
}

#[test]
fn failed_suspension_rollback_makes_windows_visible_again() {
    // Mismo camino que `suspend_locked` cuando `suspend_tree` falla.
    let p = Scripted(Mutex::new(game_script()));
    let (hidden, _) = hide_windows(&p, plan_hide(&p, &[7, 8], Some(0x10)));
    assert!(p.0.lock().unwrap().windows.iter().filter(|w| w.pid != 99 && !w.tool && w.hwnd != 0x13).all(|w| !w.visible));
    unhide_windows(&p, &hidden, &[7, 8], Duration::ZERO);
    assert!(p.0.lock().unwrap().windows.iter().filter(|w| w.hwnd == 0x10 || w.hwnd == 0x11).all(|w| w.visible));
}

#[test]
fn window_that_does_not_process_hide_is_reported_not_faked() {
    let mut sc = game_script();
    sc.stuck = vec![0x11];
    let p = Scripted(Mutex::new(sc));
    let (hidden, still) = hide_windows(&p, plan_hide(&p, &[7, 8], Some(0x10)));
    assert_eq!(hidden.iter().map(|w| w.hwnd).collect::<Vec<_>>(), vec![0x10]);
    assert_eq!(still.iter().map(|w| w.hwnd).collect::<Vec<_>>(), vec![0x11]);
}

#[test]
fn stale_or_reused_window_handles_are_never_restored() {
    let p = Scripted(Mutex::new(game_script()));
    let (hidden, _) = hide_windows(&p, plan_hide(&p, &[7, 8], Some(0x10)));
    {
        let mut s = p.0.lock().unwrap();
        s.windows.retain(|w| w.hwnd != 0x11); // el juego destruyó la secundaria
        s.windows.iter_mut().find(|w| w.hwnd == 0x10).unwrap().pid = 55; // HWND reutilizado por otro proceso
    }
    let rep = unhide_windows(&p, &hidden, &[7, 8], Duration::ZERO);
    assert_eq!((rep.shown, rep.skipped), (0, 2));
    assert!(p.0.lock().unwrap().shown.is_empty(), "no se muestra a ciegas");
    // Procesos ya no vivos (p. ej., tras reiniciar Windows): nada que restaurar.
    let p = Scripted(Mutex::new(game_script()));
    let (hidden, _) = hide_windows(&p, plan_hide(&p, &[7, 8], Some(0x10)));
    assert_eq!(unhide_windows(&p, &hidden, &[], Duration::ZERO).shown, 0);
}

// ---------------------------------------------------------------- modo de foco y overlay

#[test]
fn controlled_activation_minimizes_only_the_game_before_the_overlay() {
    let p = Scripted(Mutex::new(game_script()));
    let prep = minimize_for_overlay(&p, &[7, 8], Duration::from_millis(500));
    assert_eq!((prep.windows, prep.minimized), (2, 2), "{prep:?}");
    let s = p.0.lock().unwrap();
    assert_eq!(s.minimized, vec![0x10, 0x11], "principal y secundaria del juego");
    let st = |h: isize| *s.windows.iter().find(|x| x.hwnd == h).unwrap();
    assert!(st(0x10).iconic && st(0x11).iconic);
    assert!(!st(0x12).iconic && !st(0x13).iconic, "herramientas y auxiliares no se tocan");
    assert!(!st(0x99).iconic, "la ventana de otro programa nunca se minimiza");
}

#[test]
fn already_minimized_or_unresponsive_windows_never_block_the_overlay() {
    let mut sc = game_script();
    sc.windows[1].iconic = true; // la secundaria ya estaba minimizada: no se vuelve a pedir
    sc.stuck = vec![0x10]; // la principal no procesa «minimizar» (juego ocupado)
    let p = Scripted(Mutex::new(sc));
    let t = Instant::now();
    let prep = minimize_for_overlay(&p, &[7, 8], Duration::from_millis(300));
    assert!(t.elapsed() < Duration::from_millis(900), "con límite: la capa de NOVA aparece igual");
    assert_eq!((prep.windows, prep.minimized), (1, 0), "{prep:?}");
    assert_eq!(p.0.lock().unwrap().minimized, vec![0x10]);
}

#[test]
fn controlled_activation_waits_for_a_slow_exclusive_fullscreen_switch() {
    // Windows concede el primer plano ~1 s después de pedirlo (cambio de modo de pantalla completa
    // exclusiva). En modo estándar NOVA no lo confirma (0,4 s) y lo deja en «Primer plano
    // solicitado»; en «Activación controlada» espera hasta 3 s y lo confirma.
    let script = || Script { windows: vec![win(0x10, 7, true, true)], fg_after: Some((20, 7)), ..Default::default() };
    let never = AtomicBool::new(false);
    for (mode, confirmed) in [(WindowMode::Standard, false), (WindowMode::Controlled, true)] {
        let p = Scripted(Mutex::new(script()));
        let out = recover_window(&p, &[7], Some(7), Some(0x10), Duration::from_secs(1), mode.focus_confirm(), &never, &mut |_, _| {});
        assert_eq!(out.stage == ResumeStage::ForegroundConfirmed, confirmed, "{mode:?}: {:?}", out.stage);
        assert!(out.restored, "la ventana minimizada se restaura en ambos modos");
    }
}
