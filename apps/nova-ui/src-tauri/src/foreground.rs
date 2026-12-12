//! Primer plano de Windows, desde el proceso de la interfaz.
//!
//! Windows solo deja cambiar la ventana en primer plano al proceso que recibió la última entrada
//! del usuario (o a quien ese proceso autorice). Cuando el usuario pulsa «Reanudar», «Ir al juego»
//! o elige un juego en el Switcher, ese proceso es **la interfaz**, no NOVA Agent. Por eso:
//!
//! 1. Antes de enviar la petición, la interfaz autoriza al agente (`AllowSetForegroundWindow` con
//!    el PID del agente): así el agente puede activar la ventana él mismo nada más reanudar.
//! 2. Si aun así el agente no lo consigue, devuelve `activation` (ventana + PID + creación del
//!    proceso) y la interfaz activa la ventana desde aquí, tras validarla.
//! 3. La interfaz informa al agente, que comprueba el primer plano real.
//!
//! No se usa `AttachThreadInput`, ni se simulan pulsaciones, ni se cambia el modo de pantalla del
//! juego. Los reintentos están acotados.

use serde_json::Value;

/// Autoriza a `pid` a cambiar el primer plano (solo surte efecto si este proceso tiene ese derecho
/// ahora mismo, es decir, si el usuario acaba de interactuar con NOVA).
pub fn allow_for(pid: u32) -> bool {
    imp::allow_for(pid)
}

/// Activa la ventana `hwnd` del proceso `pid` (con creación `start`, si se conoce) y devuelve un
/// diagnóstico sin datos sensibles.
pub fn activate(hwnd: i64, pid: u32, start: Option<u64>) -> Value {
    imp::activate(hwnd, pid, start)
}

#[cfg(any(windows, nova_check_windows))]
mod imp {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, Instant};

    type Hwnd = isize;
    type Handle = isize;

    const SW_RESTORE: i32 = 9;
    const SW_SHOW: i32 = 5;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    /// Intentos de `SetForegroundWindow` (cada uno con su comprobación).
    const MAX_ATTEMPTS: u32 = 3;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn ShowWindowAsync(hwnd: Hwnd, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
        fn SetLastError(code: u32);
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetProcessTimes(h: Handle, c: *mut FileTime, e: *mut FileTime, k: *mut FileTime, u: *mut FileTime) -> i32;
    }

    pub fn allow_for(pid: u32) -> bool {
        // SAFETY: llamada sin punteros.
        unsafe { AllowSetForegroundWindow(pid) != 0 }
    }

    fn owner(hwnd: Hwnd) -> u32 {
        let mut pid = 0u32;
        // SAFETY: lectura sobre una ventana; tolera un HWND inválido.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid
    }

    fn creation(pid: u32) -> Option<u64> {
        // SAFETY: handle de consulta limitada, cerrado antes de salir.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return None;
            }
            let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
            let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
            CloseHandle(h);
            ok.then_some(((c.high as u64) << 32) | c.low as u64)
        }
    }

    fn foreground_pid() -> Option<u32> {
        // SAFETY: lectura de la ventana en primer plano.
        let fg = unsafe { GetForegroundWindow() };
        (fg != 0).then(|| owner(fg))
    }

    pub fn activate(hwnd: i64, pid: u32, start: Option<u64>) -> Value {
        let t = Instant::now();
        let w = hwnd as Hwnd;
        // 1–2. La ventana existe y es de ese proceso exacto (un HWND o un PID pueden reutilizarse).
        // SAFETY: lectura.
        let exists = unsafe { IsWindow(w) } != 0;
        let owner_pid = if exists { owner(w) } else { 0 };
        let same_process = owner_pid == pid && start.is_none_or(|s| creation(pid) == Some(s));
        if !exists || !same_process {
            return json!({
                "valid": false,
                "exists": exists,
                "owner_pid": owner_pid,
                "reason": if !exists { "la ventana ya no existe" } else { "la ventana es de otro proceso" },
                "ms": t.elapsed().as_millis() as u64,
            });
        }
        // 3–4. Restaurar si está minimizada; mostrar si está oculta. Asíncrono: no se espera a un
        // juego que aún no responde.
        // SAFETY: operaciones sobre una ventana validada.
        let was_iconic = unsafe { IsIconic(w) } != 0;
        let was_visible = unsafe { IsWindowVisible(w) } != 0;
        if was_iconic || !was_visible {
            // SAFETY: ídem.
            unsafe { ShowWindowAsync(w, if was_iconic { SW_RESTORE } else { SW_SHOW }) };
            let until = Instant::now() + Duration::from_millis(1500);
            // SAFETY: lecturas.
            while Instant::now() < until && unsafe { IsIconic(w) != 0 || IsWindowVisible(w) == 0 } {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        // 5–8. Pedir el primer plano y comprobar el resultado real, con reintentos acotados (la
        // ventana puede tardar unos milisegundos en estar lista tras restaurarse).
        let mut attempts = 0;
        let mut accepted = false;
        let mut error = 0u32;
        let mut confirmed = false;
        while attempts < MAX_ATTEMPTS && !confirmed {
            attempts += 1;
            // SAFETY: una petición sobre una ventana validada; Windows decide.
            unsafe {
                SetLastError(0);
                accepted = SetForegroundWindow(w) != 0;
                error = GetLastError();
            }
            let until = Instant::now() + Duration::from_millis(300);
            loop {
                confirmed = foreground_pid() == Some(pid);
                if confirmed || Instant::now() >= until {
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            if !confirmed && attempts < MAX_ATTEMPTS {
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        json!({
            "valid": true,
            "was_iconic": was_iconic,
            "was_visible": was_visible,
            "accepted": accepted,
            "error": error,
            "attempts": attempts,
            "confirmed": confirmed,
            "foreground_pid": foreground_pid(),
            "ms": t.elapsed().as_millis() as u64,
        })
    }
}

#[cfg(not(any(windows, nova_check_windows)))]
mod imp {
    use super::*;

    pub fn allow_for(_pid: u32) -> bool {
        false
    }

    pub fn activate(_hwnd: i64, _pid: u32, _start: Option<u64>) -> Value {
        Value::Null
    }
}
