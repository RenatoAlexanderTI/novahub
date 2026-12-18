//! Combinación del mando para abrir NOVA desde cualquier juego (XInput, solo lectura).
//!
//! Un hilo lee el estado de los mandos XInput unas 30 veces por segundo (los mandos
//! desconectados solo se vuelven a comprobar cada 2 s: consultar un hueco vacío es lento). No se
//! instala ningún gancho, no se toca el mando ni el juego, y no se simula ninguna pulsación.
//!
//! **Primer plano.** Windows solo deja cambiar la ventana activa a quien recibió la última
//! entrada del usuario, y la entrada de un mando XInput no cuenta como tal: sin ayuda, la ventana
//! de NOVA se abriría detrás del juego. Cuando —y solo cuando— el usuario mantiene la combinación,
//! el agente une durante un instante su cola de entrada a la del hilo de la ventana activa
//! (`AttachThreadInput`), pide el primer plano para la ventana de NOVA y la separa enseguida. No
//! se hace si la ventana activa no responde (evita bloquearse con un juego colgado), ni para
//! ninguna otra ventana que no sea de NOVA.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nova_core::padcombo::{ComboDetector, PadAction, PadCombo, LT, RT};
use nova_engine::{PadComboService, PadStatus};

const ERROR_SUCCESS: u32 = 0;
const POLL: Duration = Duration::from_millis(33);
const IDLE_POLL: Duration = Duration::from_millis(500);
const PROBE_EVERY: Duration = Duration::from_secs(2);
/// Umbral de los gatillos (0–255) para contarlos como pulsados.
const TRIGGER_THRESHOLD: u8 = 60;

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

#[link(name = "xinput")]
extern "system" {
    fn XInputGetState(user: u32, state: *mut XInputState) -> u32;
}

struct Shared {
    combo: PadCombo,
    controllers: u32,
}

pub struct WinPad {
    shared: Arc<Mutex<Shared>>,
}

impl WinPad {
    /// Inicia el lector. `on_fire` se llama (en el hilo del lector) cuando se completa la
    /// combinación.
    pub fn start(initial: PadCombo, on_fire: impl Fn(PadAction) + Send + 'static) -> Arc<Self> {
        let shared = Arc::new(Mutex::new(Shared { combo: initial, controllers: 0 }));
        let sh = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("nova-pad".into())
            .spawn(move || {
                let t0 = Instant::now();
                let mut detectors: [ComboDetector; 4] = Default::default();
                let mut connected = [false; 4];
                let mut next_probe = [t0; 4];
                loop {
                    let combo = sh.lock().map(|s| s.combo).unwrap_or_default();
                    if !combo.enabled {
                        detectors = Default::default();
                        std::thread::sleep(IDLE_POLL);
                        continue;
                    }
                    let now = Instant::now();
                    for i in 0..4u32 {
                        let k = i as usize;
                        if !connected[k] && now < next_probe[k] {
                            continue;
                        }
                        let mut st = XInputState::default();
                        // SAFETY: lectura del estado del mando en una estructura local.
                        let r = unsafe { XInputGetState(i, &mut st) };
                        if r != ERROR_SUCCESS {
                            if connected[k] {
                                tracing::info!(mando = i, "mando XInput desconectado");
                            }
                            connected[k] = false;
                            next_probe[k] = now + PROBE_EVERY;
                            detectors[k] = ComboDetector::default();
                            continue;
                        }
                        if !connected[k] {
                            tracing::info!(mando = i, "mando XInput conectado");
                        }
                        connected[k] = true;
                        let g = st.gamepad;
                        let mut pressed = g.buttons & !(LT | RT);
                        if g.left_trigger > TRIGGER_THRESHOLD {
                            pressed |= LT;
                        }
                        if g.right_trigger > TRIGGER_THRESHOLD {
                            pressed |= RT;
                        }
                        let ms = now.duration_since(t0).as_millis() as u64;
                        if detectors[k].feed(&combo, pressed, ms) {
                            tracing::info!(mando = i, combinacion = %combo.label(), accion = ?combo.action, "combinación del mando");
                            on_fire(combo.action);
                        }
                    }
                    if let Ok(mut s) = sh.lock() {
                        s.controllers = connected.iter().filter(|c| **c).count() as u32;
                    }
                    std::thread::sleep(POLL);
                }
            })
            .expect("hilo del mando");
        Arc::new(Self { shared })
    }
}

impl PadComboService for WinPad {
    fn apply(&self, combo: &PadCombo) {
        if let Ok(mut s) = self.shared.lock() {
            s.combo = *combo;
        }
    }

    fn status(&self) -> PadStatus {
        match self.shared.lock() {
            Ok(s) => PadStatus { active: s.combo.enabled, controllers: s.controllers, error: None },
            Err(_) => PadStatus { active: false, controllers: 0, error: Some("estado del lector bloqueado".into()) },
        }
    }
}

// ------------------------------------------------------------ primer plano de la ventana de NOVA

type Hwnd = isize;

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn AttachThreadInput(attach: u32, to: u32, on: i32) -> i32;
    fn SendMessageTimeoutW(hwnd: Hwnd, msg: u32, w: usize, l: isize, flags: u32, timeout: u32, result: *mut usize) -> isize;
    fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
}

const SW_RESTORE: i32 = 9;
const WM_NULL: u32 = 0;
const SMTO_ABORTIFHUNG: u32 = 0x2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// ¿La ventana es de un ejecutable de NOVA (nova-hub)? Evita activar otra ventana con ese título.
fn is_nova_window(hwnd: Hwnd) -> bool {
    let mut pid = 0u32;
    // SAFETY: lecturas; el handle se cierra antes de salir.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok && String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase().contains("nova-hub")
    }
}

/// Espera (con límite) a que la ventana de NOVA con ese título sea visible y la pone en primer
/// plano. Devuelve si Windows lo confirmó.
pub fn bring_nova_to_front(title: &str, wait: Duration) -> bool {
    let t = wide(title);
    let until = Instant::now() + wait;
    let hwnd = loop {
        // SAFETY: búsqueda por título; solo lectura.
        let h = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
        // SAFETY: lectura.
        if h != 0 && unsafe { IsWindowVisible(h) } != 0 && is_nova_window(h) {
            break h;
        }
        if Instant::now() >= until {
            tracing::warn!(ventana = title, "la ventana de NOVA no apareció a tiempo");
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // SAFETY: operaciones de ventana acotadas; la unión de colas se deshace siempre.
    unsafe {
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return true;
        }
        let mut msg: Msg = std::mem::zeroed();
        PeekMessageW(&mut msg, 0, 0, 0, 0); // crea la cola de mensajes de este hilo
        let me = GetCurrentThreadId();
        let fg_thread = if fg != 0 { GetWindowThreadProcessId(fg, std::ptr::null_mut()) } else { 0 };
        let mut r = 0usize;
        let fg_responds = fg == 0 || SendMessageTimeoutW(fg, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 250, &mut r) != 0;
        let attached = fg_thread != 0 && fg_thread != me && fg_responds && AttachThreadInput(me, fg_thread, 1) != 0;
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let accepted = SetForegroundWindow(hwnd) != 0;
        if attached {
            AttachThreadInput(me, fg_thread, 0);
        }
        let ok = GetForegroundWindow() == hwnd;
        tracing::info!(
            ventana = title,
            hwnd,
            unida = attached,
            responde = fg_responds,
            aceptado = accepted,
            confirmado = ok,
            "NOVA al frente con el mando"
        );
        ok
    }
}
