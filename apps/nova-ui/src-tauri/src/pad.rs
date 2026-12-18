//! Mando en la interfaz: lectura **nativa** de XInput en NOVA HUB (solo lectura).
//!
//! La API Gamepad de la WebView (WebView2) no ve los mandos XInput de forma fiable: la interfaz
//! dependía de ella y el mando no navegaba ni se podía capturar la combinación. Este hilo lee los
//! mandos con `XInputGetState` **solo mientras una ventana de NOVA está en primer plano** (con un
//! juego delante no consulta los mandos más que para saber si hay alguno, cada segundo) y envía a
//! esa ventana:
//!
//! - `nova://pad`: pulsaciones ya interpretadas (`up`, `down`, `left`, `right`, `a`, `b`, `x`, `y`,
//!   `lb`, `rb`, `lt`, `rt`, `view`, `menu`), con repetición al mantener una dirección.
//! - `nova://pad-state`: los botones mantenidos (bits de XInput, con LT/RT como 0x400/0x800), para
//!   capturar la combinación en Ajustes → Mandos.
//! - `nova://pad-presence` (a todas las ventanas): número de mandos conectados.
//!
//! View y Menu se envían **al soltarlos** y solo si no se pulsó otro botón mientras tanto: así la
//! combinación View + Menu (que gestiona NOVA Agent) no abre también el Switcher ni va a Inicio.
//! No se instala ningún gancho, no se toca el mando y no se simula ninguna pulsación del sistema.

// Fuera de Windows solo se usa en las pruebas.
#![cfg_attr(not(any(windows, nova_check_windows)), allow(dead_code))]

use std::time::Duration;

/// Bits de XInput (`XINPUT_GAMEPAD_*`) y los dos gatillos como bits propios (igual que el agente).
pub mod bits {
    pub const UP: u16 = 0x0001;
    pub const DOWN: u16 = 0x0002;
    pub const LEFT: u16 = 0x0004;
    pub const RIGHT: u16 = 0x0008;
    pub const MENU: u16 = 0x0010;
    pub const VIEW: u16 = 0x0020;
    pub const LB: u16 = 0x0100;
    pub const RB: u16 = 0x0200;
    pub const LT: u16 = 0x0400;
    pub const RT: u16 = 0x0800;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// Mandos XInput conectados (lo consulta la interfaz al arrancar con `pad_status`).
pub static CONNECTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Número de mandos XInput conectados.
#[tauri::command]
pub fn pad_status() -> usize {
    CONNECTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Vibración breve y opcional del mando (Ajustes → Mandos; desactivada por defecto). Usa
/// `XInputSetState` en los mandos conectados y la apaga al terminar. `strength` de 0 a 1;
/// `ms` se limita a 400 ms.
#[tauri::command]
pub fn pad_rumble(strength: f32, ms: u64) {
    #[cfg(any(windows, nova_check_windows))]
    win::rumble(strength.clamp(0.0, 1.0), ms.min(400));
    #[cfg(not(any(windows, nova_check_windows)))]
    let _ = (strength, ms);
}

/// Primera repetición al mantener una dirección y ritmo después.
pub const REPEAT_DELAY: Duration = Duration::from_millis(380);
pub const REPEAT_EVERY: Duration = Duration::from_millis(110);
/// Zona muerta del stick izquierdo para navegar (de 32767).
pub const STICK_DEAD: i16 = 16_000;
/// Umbral de los gatillos (0–255).
pub const TRIGGER: u8 = 60;

/// Estado crudo de un mando → bits (botones + gatillos) y bits de dirección del stick.
pub fn mask_of(buttons: u16, lt: u8, rt: u8, lx: i16, ly: i16) -> (u16, u16) {
    let mut m = buttons & !(bits::LT | bits::RT);
    if lt > TRIGGER {
        m |= bits::LT;
    }
    if rt > TRIGGER {
        m |= bits::RT;
    }
    let mut stick = 0;
    if ly > STICK_DEAD {
        stick |= bits::UP;
    }
    if ly < -STICK_DEAD {
        stick |= bits::DOWN;
    }
    if lx < -STICK_DEAD {
        stick |= bits::LEFT;
    }
    if lx > STICK_DEAD {
        stick |= bits::RIGHT;
    }
    (m, stick)
}

const PRESS: [(u16, &str); 8] = [
    (bits::A, "a"),
    (bits::B, "b"),
    (bits::X, "x"),
    (bits::Y, "y"),
    (bits::LB, "lb"),
    (bits::RB, "rb"),
    (bits::LT, "lt"),
    (bits::RT, "rt"),
];
const DIRS: [(u16, &str); 4] = [(bits::UP, "up"), (bits::DOWN, "down"), (bits::LEFT, "left"), (bits::RIGHT, "right")];
const SOLO: [(u16, &str); 2] = [(bits::VIEW, "view"), (bits::MENU, "menu")];

/// Traduce el estado del mando a pulsaciones de navegación (lógica pura, probada en Linux).
#[derive(Debug, Default)]
pub struct PadNav {
    prev: u16,
    /// Próxima repetición por dirección (ms desde el inicio del lector).
    next_repeat: [Option<u64>; 4],
    /// View/Menu mantenidos: ¿se pulsó otro botón mientras tanto?
    chorded: bool,
}

impl PadNav {
    /// `mask` = botones + gatillos + direcciones (cruceta o stick). Devuelve las pulsaciones.
    pub fn feed(&mut self, mask: u16, now_ms: u64) -> Vec<&'static str> {
        let mut out = Vec::new();
        let down = mask & !self.prev;
        let up = self.prev & !mask;
        for (i, (bit, name)) in DIRS.iter().enumerate() {
            if mask & bit == 0 {
                self.next_repeat[i] = None;
            } else if down & bit != 0 {
                out.push(*name);
                self.next_repeat[i] = Some(now_ms + REPEAT_DELAY.as_millis() as u64);
            } else if let Some(t) = self.next_repeat[i] {
                if now_ms >= t {
                    out.push(*name);
                    self.next_repeat[i] = Some(now_ms + REPEAT_EVERY.as_millis() as u64);
                }
            }
        }
        for (bit, name) in PRESS {
            if down & bit != 0 {
                out.push(name);
            }
        }
        // View/Menu: al soltar, y solo si fueron una pulsación suelta (no parte de un acorde).
        let solo_held = self.prev & (bits::VIEW | bits::MENU);
        if solo_held != 0 && down & !(bits::VIEW | bits::MENU) != 0 {
            self.chorded = true;
        }
        if mask & bits::VIEW != 0 && mask & bits::MENU != 0 {
            self.chorded = true;
        }
        if self.prev & (bits::VIEW | bits::MENU) == 0
            && down & (bits::VIEW | bits::MENU) != 0
            && (self.prev & !(bits::VIEW | bits::MENU)) != 0
        {
            self.chorded = true; // se empezó con otro botón ya pulsado
        }
        for (bit, name) in SOLO {
            if up & bit != 0 && !self.chorded {
                out.push(name);
            }
        }
        if mask & (bits::VIEW | bits::MENU) == 0 {
            self.chorded = false;
        }
        self.prev = mask;
        out
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(any(windows, nova_check_windows))]
pub use win::start;

/// Fuera de Windows no hay XInput: la interfaz usa la API Gamepad del navegador.
#[cfg(not(any(windows, nova_check_windows)))]
pub fn start(_app: tauri::AppHandle) {}

#[cfg(any(windows, nova_check_windows))]
mod win {
    use std::time::{Duration, Instant};

    use serde_json::json;
    use tauri::{AppHandle, Emitter, Manager};

    use super::{mask_of, PadNav};

    const ERROR_SUCCESS: u32 = 0;
    const POLL: Duration = Duration::from_millis(16);
    const IDLE: Duration = Duration::from_millis(1000);
    const PROBE_EVERY: Duration = Duration::from_secs(2);

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct XInputGamepad {
        buttons: u16,
        left_trigger: u8,
        right_trigger: u8,
        thumb_lx: i16,
        thumb_ly: i16,
        thumb_rx: i16,
        thumb_ry: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct XInputState {
        packet: u32,
        gamepad: XInputGamepad,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct XInputVibration {
        left: u16,
        right: u16,
    }

    #[link(name = "xinput")]
    extern "system" {
        fn XInputGetState(user: u32, state: *mut XInputState) -> u32;
        fn XInputSetState(user: u32, vibration: *mut XInputVibration) -> u32;
    }

    pub fn rumble(strength: f32, ms: u64) {
        let pads: Vec<u32> = (0..4u32)
            .filter(|i| {
                super::CONNECTED.load(std::sync::atomic::Ordering::Relaxed) > 0 && {
                    let mut st = XInputState::default();
                    // SAFETY: lectura del estado en una estructura local.
                    unsafe { XInputGetState(*i, &mut st) == ERROR_SUCCESS }
                }
            })
            .collect();
        if pads.is_empty() {
            return;
        }
        let level = (strength * 65535.0) as u16;
        let _ = std::thread::Builder::new().name("nova-ui-rumble".into()).spawn(move || {
            for i in &pads {
                // Motor grave a media potencia y agudo a la indicada: un pulso suave.
                let mut v = XInputVibration { left: level / 2, right: level };
                // SAFETY: estructura local; solo cambia la vibración del mando.
                unsafe { XInputSetState(*i, &mut v) };
            }
            std::thread::sleep(Duration::from_millis(ms));
            for i in &pads {
                let mut v = XInputVibration::default();
                unsafe { XInputSetState(*i, &mut v) };
            }
        });
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    }

    /// Ventana de NOVA en primer plano (`main` o `switcher`), si la hay. Los HWND de las ventanas
    /// se guardan en `cache` (pedirlos pasa por el hilo principal): solo se vuelven a pedir cuando
    /// la ventana activa es de NOVA y no está en la caché.
    fn our_foreground(app: &AppHandle, cache: &mut Vec<(String, isize)>) -> Option<String> {
        // SAFETY: lecturas sin efectos.
        let fg = unsafe { GetForegroundWindow() };
        if fg == 0 {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        if pid != std::process::id() {
            return None;
        }
        if let Some((label, _)) = cache.iter().find(|(_, h)| *h == fg) {
            return Some(label.clone());
        }
        cache.clear();
        for (label, w) in app.webview_windows() {
            #[cfg(windows)]
            let h = w.hwnd().map(|h| h.0 as isize).unwrap_or(0);
            // Comprobación de tipos en Linux (`nova_check_windows`): no hay HWND.
            #[cfg(not(windows))]
            let h = if w.is_focused().unwrap_or(false) { fg } else { 0 };
            if h != 0 {
                cache.push((label, h));
            }
        }
        Some(cache.iter().find(|(_, h)| *h == fg).map(|(l, _)| l.clone()).unwrap_or_else(|| "main".into()))
    }

    pub fn start(app: AppHandle) {
        let _ = std::thread::Builder::new().name("nova-ui-pad".into()).spawn(move || {
            let t0 = Instant::now();
            let mut nav = PadNav::default();
            let mut connected = [false; 4];
            let mut next_probe = [t0; 4];
            let mut last_count = usize::MAX;
            let mut last_state: u16 = 0;
            let mut last_target: Option<String> = None;
            let mut hwnds: Vec<(String, isize)> = Vec::new();
            loop {
                let target = our_foreground(&app, &mut hwnds);
                let active = target.is_some();
                let now = Instant::now();
                let mut mask = 0u16;
                let mut dirs = 0u16;
                for i in 0..4u32 {
                    let k = i as usize;
                    // Con NOVA delante se leen los mandos conectados en cada vuelta; sin NOVA delante
                    // solo se comprueba si sigue habiendo mandos (cada segundo). Los huecos vacíos,
                    // cada 2 s (consultarlos es lento).
                    if now < next_probe[k] && (!connected[k] || !active) {
                        continue;
                    }
                    let mut st = XInputState::default();
                    // SAFETY: lectura del estado del mando en una estructura local.
                    let r = unsafe { XInputGetState(i, &mut st) };
                    if r != ERROR_SUCCESS {
                        if connected[k] {
                            tracing_log(&format!("mando {i} desconectado"));
                        }
                        connected[k] = false;
                        next_probe[k] = now + PROBE_EVERY;
                        continue;
                    }
                    if !connected[k] {
                        tracing_log(&format!("mando {i} conectado (XInput)"));
                    }
                    connected[k] = true;
                    if !active {
                        next_probe[k] = now + IDLE;
                    }
                    let g = st.gamepad;
                    let (m, s) = mask_of(g.buttons, g.left_trigger, g.right_trigger, g.thumb_lx, g.thumb_ly);
                    mask |= m;
                    dirs |= s;
                }
                let count = connected.iter().filter(|c| **c).count();
                if count != last_count {
                    last_count = count;
                    super::CONNECTED.store(count, std::sync::atomic::Ordering::Relaxed);
                    let _ = app.emit("nova://pad-presence", count);
                }
                match &target {
                    Some(label) => {
                        if last_target.as_deref() != Some(label.as_str()) {
                            // Cambió la ventana: lo que estuviera pulsado no cuenta como nueva pulsación.
                            nav.reset();
                            nav.feed(mask | dirs, now.duration_since(t0).as_millis() as u64);
                            last_state = mask;
                            last_target = Some(label.clone());
                        } else {
                            for name in nav.feed(mask | dirs, now.duration_since(t0).as_millis() as u64) {
                                let _ = app.emit_to(label.as_str(), "nova://pad", name);
                            }
                            if mask != last_state {
                                last_state = mask;
                                let _ = app.emit_to(label.as_str(), "nova://pad-state", json!({ "buttons": mask }));
                            }
                        }
                        std::thread::sleep(POLL);
                    }
                    None => {
                        if last_target.take().is_some() {
                            nav.reset();
                            last_state = 0;
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        });
    }

    /// Diagnóstico a la consola de depuración (la interfaz no tiene registro propio en disco).
    fn tracing_log(msg: &str) {
        eprintln!("[nova-hub] {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::bits::*;
    use super::*;

    #[test]
    fn directions_press_once_then_repeat_while_held() {
        let mut n = PadNav::default();
        assert_eq!(n.feed(DOWN, 0), vec!["down"]);
        assert!(n.feed(DOWN, 100).is_empty(), "sin repetir antes del retardo");
        assert_eq!(n.feed(DOWN, 380), vec!["down"]);
        assert!(n.feed(DOWN, 450).is_empty());
        assert_eq!(n.feed(DOWN, 490), vec!["down"]);
        assert!(n.feed(0, 500).is_empty());
        assert_eq!(n.feed(DOWN, 510), vec!["down"], "nueva pulsación tras soltar");
    }

    #[test]
    fn buttons_fire_on_press_only() {
        let mut n = PadNav::default();
        assert_eq!(n.feed(A, 0), vec!["a"]);
        assert!(n.feed(A, 16).is_empty());
        assert!(n.feed(0, 32).is_empty());
        assert_eq!(n.feed(LB | RT, 48), vec!["lb", "rt"]);
    }

    #[test]
    fn view_and_menu_fire_on_release_unless_part_of_a_chord() {
        let mut n = PadNav::default();
        assert!(n.feed(MENU, 0).is_empty(), "Menu: al soltar");
        assert_eq!(n.feed(0, 100), vec!["menu"]);
        // View + Menu (la combinación del agente): ni Inicio ni Switcher.
        assert!(n.feed(VIEW, 200).is_empty());
        assert!(n.feed(VIEW | MENU, 210).is_empty());
        assert!(n.feed(MENU, 800).is_empty());
        assert!(n.feed(0, 820).is_empty());
        // LB + View: tampoco.
        assert_eq!(n.feed(LB, 900), vec!["lb"]);
        assert!(n.feed(LB | VIEW, 910).is_empty());
        assert!(n.feed(0, 950).is_empty());
        // View suelto otra vez: sí.
        assert!(n.feed(VIEW, 1000).is_empty());
        assert_eq!(n.feed(0, 1050), vec!["view"]);
    }

    #[test]
    fn stick_and_triggers_map_to_bits() {
        assert_eq!(mask_of(0, 0, 0, 0, 20_000), (0, UP));
        assert_eq!(mask_of(0, 0, 0, -20_000, -20_000), (0, LEFT | DOWN));
        assert_eq!(mask_of(0, 0, 0, 3000, -3000), (0, 0), "zona muerta");
        assert_eq!(mask_of(A, 200, 10, 0, 0), (A | LT, 0));
    }
}
