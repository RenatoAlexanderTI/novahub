//! Servicios del sistema de Windows para el motor (`nova_engine::system::SystemService`):
//!
//! - **Volumen**: Core Audio (`IMMDeviceEnumerator` → dispositivo de salida predeterminado →
//!   `IAudioEndpointVolume`). Es el mismo volumen maestro que cambian las teclas de volumen; no
//!   toca procesos ajenos ni requiere permisos.
//! - **Inicio con Windows**: valor `NOVA` de `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//!   (por usuario, sin administrador, visible y desactivable en «Aplicaciones de inicio»).
//!
//! COM por tablas virtuales a mano, como el resto del FFI del proyecto (sin la caja `windows`).

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;

use nova_engine::system::{parse_run_command, run_command, HibernateSupport, StartupMode, SystemService, VolumeState};

type Hresult = i32;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIO_ENDPOINT_VOLUME: Guid = Guid(0x5CDF2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
const CLSCTX_ALL: u32 = 0x17;
const COINIT_MULTITHREADED: u32 = 0;
const E_RENDER: u32 = 0;
const E_CONSOLE: u32 = 0;

// Posiciones en las tablas virtuales (IUnknown ocupa 0–2).
const VT_RELEASE: usize = 2;
const VT_ENUM_GET_DEFAULT_ENDPOINT: usize = 4;
const VT_DEVICE_ACTIVATE: usize = 3;
const VT_VOL_SET_MASTER_SCALAR: usize = 7;
const VT_VOL_GET_MASTER_SCALAR: usize = 9;
const VT_VOL_SET_MUTE: usize = 14;
const VT_VOL_GET_MUTE: usize = 15;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hresult;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> Hresult;
}

const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x1;
const KEY_SET_VALUE: u32 = 0x2;
const REG_SZ: u32 = 1;
const RRF_RT_REG_SZ: u32 = 0x2;
const ERROR_FILE_NOT_FOUND: i32 = 2;
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "NOVA";

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub: *const u16, options: u32, sam: u32, out: *mut isize) -> i32;
    fn RegSetValueExW(key: isize, name: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> i32;
    fn RegDeleteValueW(key: isize, name: *const u16) -> i32;
    fn RegCloseKey(key: isize) -> i32;
    fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, len: *mut u32) -> i32;
}

// ── Hibernación ────────────────────────────────────────────────────────────────────────────
// `SetSuspendState(TRUE, …)` exige el privilegio SeShutdownPrivilege activado en el token. Los
// usuarios estándar lo tienen pero desactivado: se activa solo en este proceso, sin administrador.

#[link(name = "powrprof")]
extern "system" {
    fn IsPwrHibernateAllowed() -> u8;
    fn SetSuspendState(hibernate: u8, force: u8, wakeup_events_disabled: u8) -> u8;
}

#[repr(C)]
struct Luid {
    low: u32,
    high: i32,
}

#[repr(C)]
struct TokenPrivileges {
    count: u32,
    luid: Luid,
    attributes: u32,
}

const TOKEN_ADJUST_PRIVILEGES: u32 = 0x20;
const TOKEN_QUERY: u32 = 0x8;
const SE_PRIVILEGE_ENABLED: u32 = 0x2;
const ERROR_NOT_ALL_ASSIGNED: u32 = 1300;

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32;
    fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut Luid) -> i32;
    fn AdjustTokenPrivileges(
        token: isize,
        disable_all: i32,
        new: *const TokenPrivileges,
        len: u32,
        prev: *mut c_void,
        ret: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn GetLastError() -> u32;
}

fn enable_shutdown_privilege() -> Result<(), String> {
    let mut token: isize = 0;
    // SAFETY: token del propio proceso (pseudo-handle); se cierra abajo.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) } == 0 {
        return Err(format!("no se pudo abrir el token del proceso (error {})", unsafe { GetLastError() }));
    }
    let name = wide("SeShutdownPrivilege");
    let mut luid = Luid { low: 0, high: 0 };
    // SAFETY: nombre UTF-16 terminado en nulo; `luid` es local.
    let r = (|| {
        if unsafe { LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid) } == 0 {
            return Err(format!("privilegio de apagado desconocido (error {})", unsafe { GetLastError() }));
        }
        let tp = TokenPrivileges { count: 1, luid, attributes: SE_PRIVILEGE_ENABLED };
        // SAFETY: estructura TOKEN_PRIVILEGES con un único privilegio; sin estado anterior.
        let ok = unsafe { AdjustTokenPrivileges(token, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut()) };
        let err = unsafe { GetLastError() };
        if ok == 0 || err == ERROR_NOT_ALL_ASSIGNED {
            return Err("esta cuenta de Windows no tiene permiso para apagar o hibernar el equipo".into());
        }
        Ok(())
    })();
    // SAFETY: handle abierto arriba.
    unsafe { CloseHandle(token) };
    r
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Puntero COM que se libera al salir de ámbito.
struct Com(*mut c_void);

impl Com {
    /// Entrada `i` de la tabla virtual.
    ///
    /// SAFETY: `self.0` es una interfaz COM válida cuya tabla tiene al menos `i + 1` entradas.
    unsafe fn slot(&self, i: usize) -> *const c_void {
        let vtbl = *(self.0 as *const *const *const c_void);
        *vtbl.add(i)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: interfaz COM válida; Release está en la posición 2 de toda interfaz.
            unsafe {
                let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.slot(VT_RELEASE));
                release(self.0);
            }
        }
    }
}

fn check(hr: Hresult, what: &str) -> Result<(), String> {
    if hr < 0 {
        Err(format!("{what} falló (HRESULT 0x{:08X})", hr as u32))
    } else {
        Ok(())
    }
}

/// Ejecuta `f` con COM inicializado en el hilo actual (hilo bloqueante de tokio).
fn with_com<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    // SAFETY: inicialización COM estándar; solo se desinicializa si esta llamada la inició.
    let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
    let r = f();
    if hr >= 0 {
        // SAFETY: equilibra el CoInitializeEx anterior que tuvo éxito (S_OK o S_FALSE).
        unsafe { CoUninitialize() };
    }
    r
}

/// `IAudioEndpointVolume` del dispositivo de salida predeterminado (consola).
fn endpoint_volume() -> Result<Com, String> {
    let mut p: *mut c_void = std::ptr::null_mut();
    // SAFETY: CLSID/IID constantes; `p` recibe la interfaz.
    check(
        unsafe { CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut p) },
        "MMDeviceEnumerator",
    )?;
    let enumerator = Com(p);
    let mut dev: *mut c_void = std::ptr::null_mut();
    // SAFETY: GetDefaultAudioEndpoint(this, dataFlow, role, **device) en la posición 4.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> Hresult =
            std::mem::transmute(enumerator.slot(VT_ENUM_GET_DEFAULT_ENDPOINT));
        f(enumerator.0, E_RENDER, E_CONSOLE, &mut dev)
    };
    check(hr, "No hay dispositivo de salida de audio predeterminado:")?;
    let device = Com(dev);
    let mut vol: *mut c_void = std::ptr::null_mut();
    // SAFETY: IMMDevice::Activate(this, iid, clsctx, params, **out) en la posición 3.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *const Guid, u32, *mut c_void, *mut *mut c_void) -> Hresult =
            std::mem::transmute(device.slot(VT_DEVICE_ACTIVATE));
        f(device.0, &IID_IAUDIO_ENDPOINT_VOLUME, CLSCTX_ALL, std::ptr::null_mut(), &mut vol)
    };
    check(hr, "IAudioEndpointVolume")?;
    Ok(Com(vol))
}

fn read_volume(v: &Com) -> Result<VolumeState, String> {
    let mut level: f32 = 0.0;
    let mut muted: i32 = 0;
    // SAFETY: GetMasterVolumeLevelScalar(this, *float) y GetMute(this, *BOOL).
    unsafe {
        let get_level: extern "system" fn(*mut c_void, *mut f32) -> Hresult = std::mem::transmute(v.slot(VT_VOL_GET_MASTER_SCALAR));
        check(get_level(v.0, &mut level), "GetMasterVolumeLevelScalar")?;
        let get_mute: extern "system" fn(*mut c_void, *mut i32) -> Hresult = std::mem::transmute(v.slot(VT_VOL_GET_MUTE));
        check(get_mute(v.0, &mut muted), "GetMute")?;
    }
    Ok(VolumeState { level: (level * 100.0).round() / 100.0, muted: muted != 0 })
}

/// Lee la entrada `Run` de NOVA (`None` si no existe).
fn read_run_value() -> Result<Option<String>, String> {
    let (sub, name) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut buf = vec![0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` tiene `len` bytes; RegGetValueW termina la cadena en nulo.
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len)
    };
    match r {
        0 => {
            let chars = (len as usize / 2).saturating_sub(1);
            Ok(Some(String::from_utf16_lossy(&buf[..chars.min(buf.len())])))
        }
        ERROR_FILE_NOT_FOUND => Ok(None),
        e => Err(format!("No se pudo leer el inicio con Windows (error {e})")),
    }
}

fn write_run_value(cmd: Option<&str>) -> Result<(), String> {
    let sub = wide(RUN_KEY);
    let mut key: isize = 0;
    // SAFETY: abre una clave existente de HKCU; se cierra abajo.
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut key) };
    if r != 0 {
        return Err(format!("No se pudo abrir la clave de inicio de Windows (error {r})"));
    }
    let name = wide(RUN_VALUE);
    let r = match cmd {
        Some(c) => {
            let data = wide(c);
            // SAFETY: `data` es una cadena UTF-16 terminada en nulo; la longitud va en bytes.
            unsafe { RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) }
        }
        None => {
            // SAFETY: borra el valor `NOVA` de la clave abierta.
            let r = unsafe { RegDeleteValueW(key, name.as_ptr()) };
            if r == ERROR_FILE_NOT_FOUND {
                0
            } else {
                r
            }
        }
    };
    // SAFETY: `key` se abrió arriba.
    unsafe { RegCloseKey(key) };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("No se pudo cambiar el inicio con Windows (error {r})"))
    }
}

pub struct WinSystem {
    ui_exe: Option<PathBuf>,
}

impl WinSystem {
    pub fn new(ui_exe: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self { ui_exe })
    }
}

impl SystemService for WinSystem {
    fn volume(&self) -> Result<VolumeState, String> {
        with_com(|| read_volume(&endpoint_volume()?))
    }

    fn set_volume(&self, level: Option<f32>, muted: Option<bool>) -> Result<VolumeState, String> {
        with_com(|| {
            let v = endpoint_volume()?;
            // SAFETY: SetMasterVolumeLevelScalar(this, float, LPCGUID) y SetMute(this, BOOL, LPCGUID);
            // contexto de evento nulo.
            unsafe {
                if let Some(l) = level {
                    let f: extern "system" fn(*mut c_void, f32, *const Guid) -> Hresult =
                        std::mem::transmute(v.slot(VT_VOL_SET_MASTER_SCALAR));
                    check(f(v.0, l.clamp(0.0, 1.0), std::ptr::null()), "SetMasterVolumeLevelScalar")?;
                }
                if let Some(m) = muted {
                    let f: extern "system" fn(*mut c_void, i32, *const Guid) -> Hresult = std::mem::transmute(v.slot(VT_VOL_SET_MUTE));
                    check(f(v.0, i32::from(m), std::ptr::null()), "SetMute")?;
                }
            }
            read_volume(&v)
        })
    }

    fn startup(&self) -> Result<StartupMode, String> {
        Ok(parse_run_command(read_run_value()?.as_deref()))
    }

    fn set_startup(&self, mode: StartupMode) -> Result<StartupMode, String> {
        let agent = std::env::current_exe().map_err(|e| e.to_string())?;
        let ui = self.ui_exe.as_ref().map(|p| p.display().to_string());
        let cmd = run_command(mode, &agent.display().to_string(), ui.as_deref());
        if mode != StartupMode::Off && cmd.is_none() {
            return Err("No se encontró nova-hub.exe junto al agente: solo está disponible el modo «Solo agente».".into());
        }
        write_run_value(cmd.as_deref())?;
        self.startup()
    }

    fn hibernate_support(&self) -> HibernateSupport {
        // SAFETY: consulta sin parámetros.
        if unsafe { IsPwrHibernateAllowed() } != 0 {
            return HibernateSupport { available: true, reason: None };
        }
        let reason = match nova_memory::power_capabilities().hibernate_enabled {
            Some(false) => "La hibernación está desactivada en Windows. Para activarla, ejecuta «powercfg /hibernate on» en una consola de administrador.",
            _ => "Este equipo no admite hibernación (firmware, controladores o directiva del sistema).",
        };
        HibernateSupport { available: false, reason: Some(reason.into()) }
    }

    fn hibernate(&self) -> Result<(), String> {
        enable_shutdown_privilege()?;
        // SAFETY: hibernar (S4); vuelve cuando el sistema se reanuda.
        if unsafe { SetSuspendState(1, 0, 0) } == 0 {
            return Err(format!("SetSuspendState falló (error {})", unsafe { GetLastError() }));
        }
        Ok(())
    }
}
