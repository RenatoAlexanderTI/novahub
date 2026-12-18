//! Atajo global del Switcher con `RegisterHotKey` (sin ganchos de teclado ni inyección).
//!
//! Un hilo propio con cola de mensajes de Win32 registra el atajo y espera `WM_HOTKEY`. Cambiar
//! el atajo registra primero el nuevo y solo después libera el anterior: si Windows rechaza el
//! nuevo (otra aplicación lo usa), el anterior sigue funcionando.

use std::sync::{mpsc, Arc, Mutex};

use nova_core::hotkey::Hotkey;
use nova_engine::{HotkeyService, HotkeyStatus};

const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;
const MOD_NOREPEAT: u32 = 0x4000;
const WM_HOTKEY: u32 = 0x0312;
const WM_APP_REREGISTER: u32 = 0x8001;
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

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
    fn RegisterHotKey(hwnd: isize, id: i32, modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
    fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn AllowSetForegroundWindow(pid: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetLastError() -> u32;
}

fn vk_of(key: &str) -> Option<u32> {
    match key {
        "Space" => Some(0x20),
        "PageUp" => Some(0x21),
        "PageDown" => Some(0x22),
        "End" => Some(0x23),
        "Home" => Some(0x24),
        "Insert" => Some(0x2D),
        "Pause" => Some(0x13),
        k if k.len() == 1 => k.chars().next().map(|c| c as u32),
        k => k.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n),
    }
}

fn mods_of(h: &Hotkey) -> u32 {
    let mut m = MOD_NOREPEAT;
    if h.alt {
        m |= MOD_ALT;
    }
    if h.ctrl {
        m |= MOD_CONTROL;
    }
    if h.shift {
        m |= MOD_SHIFT;
    }
    if h.win {
        m |= MOD_WIN;
    }
    m
}

/// Permite que la ventana del Switcher pase al primer plano: el proceso que recibe el atajo
/// tiene ese derecho y lo cede **solo** a los procesos de la interfaz (R2). Los PID vienen del
/// propio canal (`ServerConn::peer_pid`, verificado por Windows) o del proceso que el agente
/// acaba de lanzar; nunca se usa `ASFW_ANY`, que daría el derecho a cualquier proceso.
pub fn allow_foreground(pids: &[u32]) {
    for &pid in pids {
        if pid == 0 || pid == u32::MAX {
            continue;
        }
        // SAFETY: llamada sin punteros.
        unsafe {
            AllowSetForegroundWindow(pid);
        }
    }
}

struct Shared {
    status: HotkeyStatus,
    pending: Option<Hotkey>,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

pub struct WinHotkey {
    thread: u32,
    shared: Arc<Mutex<Shared>>,
}

fn try_register(id: i32, h: &Hotkey) -> Result<(), String> {
    let vk = vk_of(&h.key).ok_or_else(|| format!("La tecla {} no se puede registrar.", h.key))?;
    // SAFETY: hwnd nulo = el atajo se asocia a la cola de este hilo.
    let ok = unsafe { RegisterHotKey(0, id, mods_of(h), vk) };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: lectura del último error del hilo.
    let err = unsafe { GetLastError() };
    Err(if err == ERROR_HOTKEY_ALREADY_REGISTERED {
        format!("Otra aplicación ya usa {h}. Elige otra combinación o cierra esa aplicación.")
    } else {
        format!("Windows rechazó el atajo {h} (error {err}).")
    })
}

impl WinHotkey {
    /// Inicia el hilo del atajo. `on_press` se llama en ese hilo cada vez que se pulsa.
    pub fn start(initial: Hotkey, on_press: impl Fn() + Send + 'static) -> Arc<Self> {
        let shared = Arc::new(Mutex::new(Shared {
            status: HotkeyStatus { accelerator: initial.to_string(), registered: false, error: None },
            pending: None,
            reply: None,
        }));
        let (tid_tx, tid_rx) = mpsc::channel();
        let sh = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("nova-hotkey".into())
            .spawn(move || {
                // SAFETY: estructura POD; PeekMessage crea la cola de mensajes del hilo.
                let mut msg: Msg = unsafe { std::mem::zeroed() };
                unsafe {
                    PeekMessageW(&mut msg, 0, 0, 0, 0);
                    let _ = tid_tx.send(GetCurrentThreadId());
                }
                let mut id = 1;
                let first = try_register(id, &initial);
                if let Ok(mut s) = sh.lock() {
                    s.status.registered = first.is_ok();
                    s.status.error = first.as_ref().err().cloned();
                }
                match &first {
                    Ok(()) => tracing::info!(hotkey = %initial, "atajo del Switcher registrado"),
                    Err(e) => tracing::warn!(hotkey = %initial, error = %e, "no se pudo registrar el atajo"),
                }
                let mut active = first.is_ok();
                // SAFETY: bucle de mensajes estándar con un MSG propio.
                while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                    match msg.message {
                        WM_HOTKEY => on_press(),
                        WM_APP_REREGISTER => {
                            let (pending, reply) = match sh.lock() {
                                Ok(mut s) => (s.pending.take(), s.reply.take()),
                                Err(_) => (None, None),
                            };
                            let Some(h) = pending else { continue };
                            let new_id = if id == 1 { 2 } else { 1 };
                            let r = try_register(new_id, &h);
                            if r.is_ok() {
                                if active {
                                    // SAFETY: libera el atajo anterior de este mismo hilo.
                                    unsafe {
                                        UnregisterHotKey(0, id);
                                    }
                                }
                                id = new_id;
                                active = true;
                                if let Ok(mut s) = sh.lock() {
                                    s.status = HotkeyStatus { accelerator: h.to_string(), registered: true, error: None };
                                }
                            }
                            if let Some(tx) = reply {
                                let _ = tx.send(r);
                            }
                        }
                        _ => {}
                    }
                }
            })
            .expect("hilo del atajo");
        let thread = tid_rx.recv().unwrap_or(0);
        Arc::new(Self { thread, shared })
    }
}

impl HotkeyService for WinHotkey {
    fn apply(&self, hk: &Hotkey) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        {
            let mut s = self.shared.lock().map_err(|_| "estado del atajo bloqueado".to_string())?;
            s.pending = Some(hk.clone());
            s.reply = Some(tx);
        }
        // SAFETY: mensaje sin punteros a un hilo propio con cola creada.
        if unsafe { PostThreadMessageW(self.thread, WM_APP_REREGISTER, 0, 0) } == 0 {
            return Err("El hilo del atajo no responde.".into());
        }
        rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|_| "El hilo del atajo no respondió a tiempo.".to_string())?
    }

    fn status(&self) -> HotkeyStatus {
        self.shared.lock().map(|s| s.status.clone()).unwrap_or(HotkeyStatus {
            accelerator: String::new(),
            registered: false,
            error: Some("estado del atajo bloqueado".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keys() {
        assert_eq!(vk_of("Space"), Some(0x20));
        assert_eq!(vk_of("A"), Some(0x41));
        assert_eq!(vk_of("7"), Some(0x37));
        assert_eq!(vk_of("F1"), Some(0x70));
        assert_eq!(vk_of("F24"), Some(0x87));
        let h = Hotkey::parse("Ctrl+Alt+Space").unwrap();
        assert_eq!(mods_of(&h), MOD_NOREPEAT | MOD_ALT | MOD_CONTROL);
    }
}
