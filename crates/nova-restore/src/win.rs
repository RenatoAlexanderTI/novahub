//! Plataforma Windows para Quick Resume. FFI directa (sin crates externos) para poder verificar
//! los tipos también desde otras plataformas (`--cfg nova_check_windows`).
//!
//! - Procesos: Toolhelp32 (`CreateToolhelp32Snapshot`) + `QueryFullProcessImageNameW`.
//! - Identidad: PID + hora de creación (`GetProcessTimes`), para no confundir PIDs reutilizados.
//! - Suspender/reanudar: `NtSuspendProcess` / `NtResumeProcess` (ntdll, ADR-0004).
//! - Estado de hilos (solo lectura): `NtQuerySystemInformation(SystemProcessInformation)`; un hilo
//!   está suspendido si `ThreadState == Waiting (5)` y `WaitReason == Suspended (5)`.
//! - Memoria: `K32GetProcessMemoryInfo`; recorte: `K32EmptyWorkingSet`.
//! - Ventanas: `EnumWindows`, `IsWindow`, `IsWindowVisible`, `IsIconic`, `DwmGetWindowAttribute`
//!   (camuflada), `ShowWindowAsync`, `SetForegroundWindow` (una sola petición, resultado leído con
//!   `GetForegroundWindow`), `SendMessageTimeoutW(WM_NULL)`. El agente no tiene derecho propio a
//!   cambiar el primer plano: la interfaz se lo cede (`AllowSetForegroundWindow`) o activa ella la
//!   ventana (ver `docs/QUICK-RESUME-FOCUS.md`).
//! - Identidad en cada operación: el handle que suspende/reanuda/recorta/termina es el mismo en el
//!   que se comprueba la hora de creación, así un PID reutilizado nunca se toca.
//! - Procesos protegidos: `GetProcessInformation(ProcessProtectionLevelInfo)`.
//! - Working set privado: `PROCESS_MEMORY_COUNTERS_EX2::PrivateWorkingSetSize` (si existe).
//! - Dispositivos: `GetRawInputDeviceList` (huella) y `WM_DEVICECHANGE` (aviso tras reanudar).

#![allow(clippy::upper_case_acronyms)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform::*;

type Handle = isize;
type Hwnd = isize;
type Bool = i32;

const INVALID_HANDLE: Handle = -1;
const TH32CS_SNAPPROCESS: u32 = 0x2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_VM_READ: u32 = 0x0010;
const PROCESS_TERMINATE: u32 = 0x0001;
const ERROR_INVALID_PARAMETER: u32 = 87;
const PROCESS_PROTECTION_LEVEL_INFO_CLASS: u32 = 7;
const PROTECTION_LEVEL_NONE: u32 = 0xFFFF_FFFE;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOPMOST: isize = 0x8;
const HWND_NOTOPMOST: Hwnd = -2;
const HWND_MESSAGE: Hwnd = -3;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
const WM_DEVICECHANGE: u32 = 0x0219;
const DBT_DEVNODES_CHANGED: usize = 0x0007;
const STILL_ACTIVE: u32 = 259;
const ERROR_ACCESS_DENIED: u32 = 5;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;
const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
const GW_OWNER: u32 = 4;
const WS_EX_TOOLWINDOW: isize = 0x80;
const DWMWA_CLOAKED: u32 = 14;
const GWL_STYLE: i32 = -16;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_SHOW: i32 = 5;
const SW_SHOWMINNOACTIVE: i32 = 7;
const SW_MINIMIZE: i32 = 6;
const SW_RESTORE: i32 = 9;
const WM_NULL: u32 = 0x0000;
const WM_CLOSE: u32 = 0x0010;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

// Desplazamientos x64 de SYSTEM_PROCESS_INFORMATION / SYSTEM_THREAD_INFORMATION.
const SPI_SIZE: usize = 0x100;
const SPI_NEXT: usize = 0x00;
const SPI_THREADS: usize = 0x04;
const SPI_PID: usize = 0x50;
const STI_SIZE: usize = 0x50;
const STI_CLIENT_PID: usize = 0x28;
const STI_STATE: usize = 0x44;
const STI_WAIT_REASON: usize = 0x48;
const THREAD_WAITING: u32 = 5;
const WAIT_SUSPENDED: u32 = 5;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

/// `PROCESS_MEMORY_COUNTERS_EX2` (Windows 10 21H2+ / 11): añade el working set privado.
#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx2 {
    base: ProcessMemoryCountersEx,
    private_working_set_size: usize,
    shared_commit_usage: u64,
}

#[repr(C)]
struct RawInputDeviceList {
    h_device: Handle,
    dw_type: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetProcessInformation(h: Handle, class: u32, info: *mut c_void, size: u32) -> Bool;
    fn TerminateProcess(h: Handle, code: u32) -> Bool;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snap: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn Process32NextW(snap: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> Handle;
    fn CloseHandle(h: Handle) -> Bool;
    fn QueryFullProcessImageNameW(h: Handle, flags: u32, buf: *mut u16, size: *mut u32) -> Bool;
    fn GetProcessTimes(h: Handle, creation: *mut FileTime, exit: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> Bool;
    fn GetExitCodeProcess(h: Handle, code: *mut u32) -> Bool;
    fn GetLastError() -> u32;
    fn K32GetProcessMemoryInfo(h: Handle, c: *mut c_void, cb: u32) -> Bool;
    fn K32EmptyWorkingSet(h: Handle) -> Bool;
    fn GetTickCount64() -> u64;
    fn SetLastError(code: u32);
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attr: u32, value: *mut c_void, size: u32) -> i32;
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show_cmd: u32,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
    normal: Rect,
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(h: Handle, access: u32, token: *mut Handle) -> Bool;
    fn GetTokenInformation(token: Handle, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> Bool;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(h: Handle) -> i32;
    fn NtResumeProcess(h: Handle) -> i32;
    fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> Bool, lparam: isize) -> Bool;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn GetWindow(hwnd: Hwnd, cmd: u32) -> Hwnd;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> Bool;
    fn IsIconic(hwnd: Hwnd) -> Bool;
    fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
    fn GetForegroundWindow() -> Hwnd;
    fn SendMessageTimeoutW(hwnd: Hwnd, msg: u32, w: usize, l: isize, flags: u32, timeout: u32, result: *mut usize) -> isize;
    fn PostMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> Bool;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> Bool;
    fn FindWindowExW(parent: Hwnd, after: Hwnd, class: *const u16, title: *const u16) -> Hwnd;
    fn GetRawInputDeviceList(list: *mut RawInputDeviceList, count: *mut u32, size: u32) -> u32;
    fn IsWindow(hwnd: Hwnd) -> Bool;
    fn ShowWindowAsync(hwnd: Hwnd, cmd: i32) -> Bool;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> Bool;
    fn GetWindowPlacement(hwnd: Hwnd, wp: *mut WindowPlacement) -> Bool;
    fn IsZoomed(hwnd: Hwnd) -> Bool;
}

#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut c_void) -> Bool;
    fn VerQueryValueW(block: *const c_void, sub: *const u16, value: *mut *mut c_void, len: *mut u32) -> Bool;
}

/// Versión declarada en los recursos de un ejecutable (`1.19.1.0`). `None` si no la declara.
pub fn file_version(path: &std::path::Path) -> Option<String> {
    let wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let root: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` y `root` terminan en cero y viven durante las llamadas; `data` tiene el tamaño
    // que pidió Windows (alineado a 4) y `value` apunta dentro de él.
    unsafe {
        let mut ignored = 0u32;
        let len = GetFileVersionInfoSizeW(wide.as_ptr(), &mut ignored);
        if len == 0 {
            return None;
        }
        let mut data = vec![0u32; (len as usize).div_ceil(4)];
        if GetFileVersionInfoW(wide.as_ptr(), 0, len, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut value, mut size) = (std::ptr::null_mut::<c_void>(), 0u32);
        // VS_FIXEDFILEINFO: la firma y, en los campos 2 y 3, la versión del archivo.
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut value, &mut size) == 0 || size < 16 || value.is_null() {
            return None;
        }
        let f = std::slice::from_raw_parts(value.cast::<u32>(), 4);
        if f[0] != 0xFEEF_04BD || (f[2] == 0 && f[3] == 0) {
            return None;
        }
        Some(format!("{}.{}.{}.{}", f[2] >> 16, f[2] & 0xFFFF, f[3] >> 16, f[3] & 0xFFFF))
    }
}

/// Estado de una ventana (lecturas sin efectos). `None` si ya no existe.
fn window_info_of(hwnd: Hwnd) -> Option<WindowInfo> {
    // SAFETY: lecturas sobre una ventana; todas toleran un HWND inválido.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let iconic = IsIconic(hwnd) != 0;
        let mut r = Rect::default();
        if iconic {
            let mut wp = WindowPlacement { length: std::mem::size_of::<WindowPlacement>() as u32, ..Default::default() };
            if GetWindowPlacement(hwnd, &mut wp) != 0 {
                r = wp.normal;
            }
        } else {
            GetWindowRect(hwnd, &mut r);
        }
        let area = ((r.right - r.left).max(0) as u64) * ((r.bottom - r.top).max(0) as u64);
        let mut cloaked = 0u32;
        let hr = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        Some(WindowInfo {
            hwnd,
            pid,
            visible: IsWindowVisible(hwnd) != 0,
            iconic,
            cloaked: hr >= 0 && cloaked != 0,
            tool: GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW != 0,
            has_title: GetWindowTextLengthW(hwnd) > 0,
            area,
        })
    }
}

struct CandCtx {
    pids: Vec<u32>,
    out: Vec<WindowInfo>,
}

extern "system" fn cand_cb(hwnd: Hwnd, lparam: isize) -> Bool {
    // SAFETY: `lparam` apunta a un `CandCtx` vivo durante EnumWindows.
    let ctx = unsafe { &mut *(lparam as *mut CandCtx) };
    let mut pid = 0u32;
    // SAFETY: lecturas sobre una ventana entregada por el sistema.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if ctx.pids.contains(&pid) && GetWindow(hwnd, GW_OWNER) == 0 {
            if let Some(info) = window_info_of(hwnd) {
                ctx.out.push(info);
            }
        }
    }
    1
}

/// Handle que se cierra solo.
struct Owned(Handle);

impl Owned {
    fn open(access: u32, pid: u32) -> Result<Self, u32> {
        // SAFETY: OpenProcess no toma punteros; devuelve 0 si falla.
        let h = unsafe { OpenProcess(access, 0, pid) };
        if h == 0 {
            // SAFETY: lectura del último error del hilo.
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: el handle es válido y nos pertenece.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Abre el proceso y comprueba que sigue siendo `id` (mismo instante de creación) **con ese
/// mismo handle**. Mientras el handle esté abierto, Windows no reutiliza el PID.
fn open_verified(access: u32, id: &ProcId) -> Result<Owned, OpError> {
    let h = match Owned::open(access | PROCESS_QUERY_LIMITED_INFORMATION, id.pid) {
        Ok(h) => h,
        Err(ERROR_INVALID_PARAMETER) => return Err(OpError::Gone),
        Err(e) => return Err(OpError::Failed(format!("OpenProcess falló (error {e})"))),
    };
    let mut code = 0u32;
    // SAFETY: puntero a variable local.
    let running = unsafe { GetExitCodeProcess(h.0, &mut code) } != 0 && code == STILL_ACTIVE;
    if !running || creation_time(&h) != id.start {
        return Err(OpError::Gone);
    }
    Ok(h)
}

fn creation_time(h: &Owned) -> u64 {
    let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
    // SAFETY: punteros a variables locales.
    if unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) } != 0 {
        ((c.high as u64) << 32) | c.low as u64
    } else {
        0
    }
}

fn image_path(h: &Owned) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `len` indica la capacidad real de `buf`.
    if unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) } != 0 {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

fn is_elevated(pid: u32) -> bool {
    let Ok(h) = Owned::open(PROCESS_QUERY_LIMITED_INFORMATION, pid) else { return false };
    let mut token: Handle = 0;
    // SAFETY: `token` recibe un handle que se cierra abajo.
    if unsafe { OpenProcessToken(h.0, TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let token = Owned(token);
    let mut elevated: u32 = 0;
    let mut ret = 0u32;
    // SAFETY: TOKEN_ELEVATION es un u32.
    let ok = unsafe { GetTokenInformation(token.0, TOKEN_ELEVATION_CLASS, (&mut elevated as *mut u32).cast(), 4, &mut ret) };
    ok != 0 && elevated != 0
}

/// ¿Proceso protegido (PPL)? `None` si no se pudo consultar.
fn protection_level(pid: u32) -> Option<u32> {
    let h = Owned::open(PROCESS_QUERY_LIMITED_INFORMATION, pid).ok()?;
    let mut level: u32 = PROTECTION_LEVEL_NONE;
    // SAFETY: PROCESS_PROTECTION_LEVEL_INFORMATION es un u32.
    let ok = unsafe { GetProcessInformation(h.0, PROCESS_PROTECTION_LEVEL_INFO_CLASS, (&mut level as *mut u32).cast(), 4) };
    (ok != 0).then_some(level)
}

struct AllWindowsCtx {
    pids: Vec<u32>,
    out: Vec<Hwnd>,
}

extern "system" fn enum_all_cb(hwnd: Hwnd, lparam: isize) -> Bool {
    // SAFETY: `lparam` apunta a un `AllWindowsCtx` vivo durante EnumWindows.
    let ctx = unsafe { &mut *(lparam as *mut AllWindowsCtx) };
    let mut pid = 0u32;
    // SAFETY: lectura sobre una ventana entregada por el sistema.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if ctx.pids.contains(&pid) {
        ctx.out.push(hwnd);
    }
    1
}

fn read_u32(buf: &[u8], off: usize) -> Option<u32> {
    buf.get(off..off + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_usize(buf: &[u8], off: usize) -> Option<usize> {
    buf.get(off..off + 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize)
}

/// Estado de hilos de todos los procesos (lectura).
fn system_threads() -> Option<HashMap<u32, ThreadCounts>> {
    let mut size: u32 = 1 << 20;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let mut ret = 0u32;
        // SAFETY: `buf` tiene al menos `size` bytes y alineación de 8.
        let status = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr().cast(), size, &mut ret) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            size = ret.max(size) + (64 << 10);
            if size > (64 << 20) {
                return None;
            }
            continue;
        }
        if status < 0 {
            return None;
        }
        break;
    }
    // SAFETY: reinterpretación del búfer como bytes, misma longitud.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 8) };
    let mut out = HashMap::new();
    let mut off = 0usize;
    loop {
        let next = read_u32(bytes, off + SPI_NEXT)? as usize;
        let nthreads = read_u32(bytes, off + SPI_THREADS)?;
        let pid = read_usize(bytes, off + SPI_PID)? as u32;
        let mut c = ThreadCounts::default();
        for t in 0..nthreads as usize {
            let base = off + SPI_SIZE + t * STI_SIZE;
            // Comprobación de formato: cada hilo debe pertenecer a este proceso.
            if read_usize(bytes, base + STI_CLIENT_PID)? as u32 != pid {
                return None;
            }
            let state = read_u32(bytes, base + STI_STATE)?;
            let reason = read_u32(bytes, base + STI_WAIT_REASON)?;
            c.total += 1;
            if state == THREAD_WAITING && reason == WAIT_SUSPENDED {
                c.suspended += 1;
            }
        }
        out.insert(pid, c);
        if next == 0 {
            break;
        }
        off += next;
    }
    Some(out)
}

struct EnumCtx {
    pids: Vec<u32>,
    out: Vec<Hwnd>,
}

extern "system" fn enum_cb(hwnd: Hwnd, lparam: isize) -> Bool {
    // SAFETY: `lparam` apunta a un `EnumCtx` vivo durante EnumWindows.
    let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
    let mut pid = 0u32;
    // SAFETY: llamadas de solo lectura sobre una ventana entregada por el sistema.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if ctx.pids.contains(&pid) && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER) == 0 && GetWindowTextLengthW(hwnd) > 0 {
            ctx.out.push(hwnd);
        }
    }
    1
}

pub struct WindowsPlatform;

impl ProcessPlatform for WindowsPlatform {
    fn thread_details(&self, pids: &[u32]) -> Option<Vec<crate::diag::ThreadDetail>> {
        crate::diag::threads(pids)
    }

    fn thread_suspend_count(&self, tid: u32) -> Result<u32, String> {
        crate::diag::suspend_count(tid)
    }

    fn name(&self) -> &'static str {
        "windows"
    }

    fn snapshot(&self) -> Vec<ProcInfo> {
        // SAFETY: instantánea de solo lectura; se cierra con `Owned`.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE {
            return vec![];
        }
        let snap = Owned(snap);
        // SAFETY: estructura POD inicializada a cero con dw_size correcto.
        let mut e: ProcessEntry32W = unsafe { std::mem::zeroed() };
        e.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut out = Vec::new();
        // SAFETY: `e` válido durante la enumeración.
        let mut ok = unsafe { Process32FirstW(snap.0, &mut e) };
        while ok != 0 {
            let end = e.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
            let name = String::from_utf16_lossy(&e.sz_exe_file[..end]);
            let pid = e.th32_process_id;
            let (image, start) = match Owned::open(PROCESS_QUERY_LIMITED_INFORMATION, pid) {
                Ok(h) => (image_path(&h), creation_time(&h)),
                Err(_) => (None, 0),
            };
            out.push(ProcInfo { pid, ppid: e.th32_parent_process_id, name, image, start });
            // SAFETY: igual que arriba.
            ok = unsafe { Process32NextW(snap.0, &mut e) };
        }
        out
    }

    fn alive(&self, id: &ProcId) -> bool {
        let Ok(h) = Owned::open(PROCESS_QUERY_LIMITED_INFORMATION, id.pid) else { return false };
        let mut code = 0u32;
        // SAFETY: puntero a variable local.
        let running = unsafe { GetExitCodeProcess(h.0, &mut code) } != 0 && code == STILL_ACTIVE;
        running && creation_time(&h) == id.start
    }

    fn check_access(&self, pid: u32) -> Access {
        if let Some(level) = protection_level(pid) {
            if level != PROTECTION_LEVEL_NONE {
                return Access::Protected(format!("proceso protegido por Windows (nivel 0x{level:X})"));
            }
        }
        let need = PROCESS_SUSPEND_RESUME | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA | PROCESS_VM_READ;
        match Owned::open(need, pid) {
            Ok(_) => Access::Ok,
            Err(ERROR_ACCESS_DENIED) if is_elevated(pid) => Access::Elevated,
            Err(ERROR_ACCESS_DENIED) => Access::Denied("acceso denegado (proceso protegido o de otro usuario)".into()),
            Err(87) => Access::Gone,
            Err(e) => Access::Denied(format!("error de Windows {e}")),
        }
    }

    fn suspend(&self, id: &ProcId) -> Result<(), OpError> {
        let h = open_verified(PROCESS_SUSPEND_RESUME, id)?;
        // SAFETY: handle verificado con PROCESS_SUSPEND_RESUME.
        let st = unsafe { NtSuspendProcess(h.0) };
        if st >= 0 {
            Ok(())
        } else {
            Err(OpError::Failed(format!("NtSuspendProcess devolvió 0x{:08X}", st as u32)))
        }
    }

    fn resume(&self, id: &ProcId) -> Result<(), OpError> {
        let h = open_verified(PROCESS_SUSPEND_RESUME, id)?;
        // SAFETY: handle verificado con PROCESS_SUSPEND_RESUME.
        let st = unsafe { NtResumeProcess(h.0) };
        if st >= 0 {
            Ok(())
        } else {
            Err(OpError::Failed(format!("NtResumeProcess devolvió 0x{:08X}", st as u32)))
        }
    }

    fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts> {
        // Si el formato no es el esperado se devuelve vacío: la verificación falla y se hace rollback.
        system_threads().map(|all| all.into_iter().filter(|(p, _)| pids.contains(p)).collect()).unwrap_or_default()
    }

    fn memory(&self, pid: u32) -> Option<MemCounters> {
        let h = Owned::open(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, pid).ok()?;
        // Primero la versión EX2 (con working set privado); si el sistema no la admite, EX.
        let mut c2 = ProcessMemoryCountersEx2::default();
        let cb2 = std::mem::size_of::<ProcessMemoryCountersEx2>() as u32;
        c2.base.cb = cb2;
        // SAFETY: estructura con `cb` correcto.
        if unsafe { K32GetProcessMemoryInfo(h.0, (&mut c2 as *mut ProcessMemoryCountersEx2).cast(), cb2) } != 0 {
            return Some(MemCounters {
                working_set: c2.base.working_set_size as u64,
                private: c2.base.private_usage as u64,
                private_ws: Some(c2.private_working_set_size as u64),
            });
        }
        let mut c = ProcessMemoryCountersEx { cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32, ..Default::default() };
        // SAFETY: estructura con `cb` correcto.
        let ok = unsafe { K32GetProcessMemoryInfo(h.0, (&mut c as *mut ProcessMemoryCountersEx).cast(), c.cb) };
        (ok != 0).then_some(MemCounters { working_set: c.working_set_size as u64, private: c.private_usage as u64, private_ws: None })
    }

    fn can_trim(&self) -> bool {
        true
    }

    fn trim(&self, id: &ProcId) -> bool {
        let Ok(h) = open_verified(PROCESS_SET_QUOTA, id) else { return false };
        // SAFETY: handle verificado con los permisos requeridos.
        unsafe { K32EmptyWorkingSet(h.0) != 0 }
    }

    fn windows_of(&self, pids: &[u32]) -> Vec<WindowRef> {
        let mut ctx = EnumCtx { pids: pids.to_vec(), out: Vec::new() };
        // SAFETY: `ctx` vive durante toda la enumeración síncrona.
        unsafe {
            EnumWindows(enum_cb, &mut ctx as *mut EnumCtx as isize);
        }
        ctx.out.into_iter().map(WindowRef).collect()
    }

    fn minimize(&self, w: WindowRef) {
        // SAFETY: operación sobre una ventana; inofensiva si ya no existe.
        unsafe {
            ShowWindow(w.0, SW_MINIMIZE);
        }
    }

    fn restore_focus(&self, w: WindowRef) -> bool {
        // Sin derecho de primer plano (el agente no lo tiene por sí mismo) esto solo restaura la
        // ventana; el resultado real se lee de GetForegroundWindow.
        self.show_window_async(w);
        let a = self.request_foreground(w);
        a.foreground == Some(w.0)
    }

    fn responsive(&self, w: WindowRef) -> Option<bool> {
        let mut r = 0usize;
        // SAFETY: WM_NULL no tiene efectos; espera como máximo 3 s.
        Some(unsafe { SendMessageTimeoutW(w.0, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 3000, &mut r) } != 0)
    }

    fn request_close(&self, pids: &[u32]) {
        for w in self.windows_of(pids) {
            // SAFETY: mensaje estándar de cierre; el juego decide cómo cerrar.
            unsafe {
                PostMessageW(w.0, WM_CLOSE, 0, 0);
            }
        }
    }

    fn foreground_pid(&self) -> Option<u32> {
        // SAFETY: lectura de la ventana en primer plano.
        unsafe {
            let w = GetForegroundWindow();
            if w == 0 {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, &mut pid);
            (pid != 0).then_some(pid)
        }
    }

    fn boot_time(&self) -> i64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        // SAFETY: sin argumentos.
        now - (unsafe { GetTickCount64() } / 1000) as i64
    }

    fn cpu_time_ms(&self, id: &ProcId) -> Option<u64> {
        let h = open_verified(0, id).ok()?;
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        // SAFETY: punteros a variables locales.
        if unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) } == 0 {
            return None;
        }
        let t = |f: FileTime| ((f.high as u64) << 32) | f.low as u64;
        // Unidades de 100 ns.
        Some((t(k) + t(u)) / 10_000)
    }

    fn drop_topmost(&self, w: WindowRef) {
        // SAFETY: lectura de estilo y cambio de orden Z asíncrono (no bloquea si el juego no responde).
        unsafe {
            if GetWindowLongPtrW(w.0, GWL_EXSTYLE) & WS_EX_TOPMOST != 0 {
                SetWindowPos(w.0, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
    }

    fn device_fingerprint(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let size = std::mem::size_of::<RawInputDeviceList>() as u32;
        let mut count = 0u32;
        // SAFETY: primera llamada solo para obtener el número de dispositivos.
        if unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut count, size) } == u32::MAX {
            return None;
        }
        let mut list: Vec<RawInputDeviceList> = (0..count + 8).map(|_| RawInputDeviceList { h_device: 0, dw_type: 0 }).collect();
        let mut n = list.len() as u32;
        // SAFETY: `n` es la capacidad real de `list`.
        let got = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut n, size) };
        if got == u32::MAX {
            return None;
        }
        let mut ids: Vec<(isize, u32)> = list[..got as usize].iter().map(|d| (d.h_device, d.dw_type)).collect();
        ids.sort_unstable();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ids.hash(&mut h);
        Some(h.finish())
    }

    fn notify_devices_changed(&self, pids: &[u32]) -> usize {
        // Ventanas de nivel superior (también ocultas) y ventanas solo-mensaje del juego: los
        // motores suelen escuchar los cambios de dispositivos en una ventana oculta.
        let mut ctx = AllWindowsCtx { pids: pids.to_vec(), out: Vec::new() };
        // SAFETY: `ctx` vive durante la enumeración síncrona.
        unsafe {
            EnumWindows(enum_all_cb, &mut ctx as *mut AllWindowsCtx as isize);
            let mut child: Hwnd = 0;
            loop {
                child = FindWindowExW(HWND_MESSAGE, child, std::ptr::null(), std::ptr::null());
                if child == 0 {
                    break;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(child, &mut pid);
                if pids.contains(&pid) {
                    ctx.out.push(child);
                }
            }
        }
        let mut n = 0;
        for w in ctx.out {
            // SAFETY: mensaje de difusión estándar; PostMessage no espera al juego.
            if unsafe { PostMessageW(w, WM_DEVICECHANGE, DBT_DEVNODES_CHANGED, 0) } != 0 {
                n += 1;
            }
        }
        n
    }

    fn terminate(&self, id: &ProcId) -> Result<(), OpError> {
        let h = open_verified(PROCESS_TERMINATE, id)?;
        // SAFETY: handle verificado con PROCESS_TERMINATE.
        if unsafe { TerminateProcess(h.0, 1) } != 0 {
            Ok(())
        } else {
            // SAFETY: lectura del último error del hilo.
            Err(OpError::Failed(format!("TerminateProcess falló (error {})", unsafe { GetLastError() })))
        }
    }

    fn foreground_window(&self) -> Option<WindowRef> {
        // SAFETY: lectura de la ventana en primer plano.
        let w = unsafe { GetForegroundWindow() };
        (w != 0).then_some(WindowRef(w))
    }

    fn candidate_windows(&self, pids: &[u32]) -> Vec<WindowInfo> {
        let mut ctx = CandCtx { pids: pids.to_vec(), out: Vec::new() };
        // SAFETY: `ctx` vive durante toda la enumeración síncrona.
        unsafe {
            EnumWindows(cand_cb, &mut ctx as *mut CandCtx as isize);
        }
        ctx.out
    }

    fn window_info(&self, w: WindowRef) -> Option<WindowInfo> {
        window_info_of(w.0)
    }

    fn show_window_async(&self, w: WindowRef) -> bool {
        // SAFETY: ShowWindowAsync solo encola la petición: no espera a un juego que no responde.
        unsafe {
            if IsWindow(w.0) == 0 {
                return false;
            }
            ShowWindowAsync(w.0, if IsIconic(w.0) != 0 { SW_RESTORE } else { SW_SHOW }) != 0 || IsWindowVisible(w.0) != 0
        }
    }

    fn window_style(&self, w: WindowRef) -> Option<WindowStyle> {
        // SAFETY: lecturas; toleran un HWND inválido.
        unsafe {
            if IsWindow(w.0) == 0 {
                return None;
            }
            Some(WindowStyle {
                maximized: IsZoomed(w.0) != 0,
                style: GetWindowLongPtrW(w.0, GWL_STYLE) as i64,
                ex_style: GetWindowLongPtrW(w.0, GWL_EXSTYLE) as i64,
            })
        }
    }

    fn minimize_async(&self, w: WindowRef) {
        // SAFETY: ShowWindowAsync solo encola la petición en el hilo de la ventana.
        unsafe {
            if IsWindow(w.0) != 0 {
                ShowWindowAsync(w.0, SW_MINIMIZE);
            }
        }
    }

    fn hide_window_async(&self, w: WindowRef) -> bool {
        // SAFETY: ShowWindowAsync solo encola la petición en el hilo de la ventana.
        unsafe { IsWindow(w.0) != 0 && (ShowWindowAsync(w.0, SW_HIDE) != 0 || IsWindowVisible(w.0) == 0) }
    }

    fn show_window_noactivate(&self, w: WindowRef, minimized: bool) -> bool {
        // SAFETY: ídem; no activa la ventana ni cambia el primer plano.
        unsafe { IsWindow(w.0) != 0 && ShowWindowAsync(w.0, if minimized { SW_SHOWMINNOACTIVE } else { SW_SHOWNOACTIVATE }) != 0 }
    }

    fn request_foreground(&self, w: WindowRef) -> FocusAttempt {
        // SAFETY: una sola petición; Windows decide si la concede según sus reglas de primer plano.
        unsafe {
            SetLastError(0);
            let accepted = SetForegroundWindow(w.0) != 0;
            let error = GetLastError();
            let fg = GetForegroundWindow();
            let mut fg_pid = 0u32;
            if fg != 0 {
                GetWindowThreadProcessId(fg, &mut fg_pid);
            }
            FocusAttempt { accepted, error, foreground: (fg != 0).then_some(fg), foreground_pid: (fg_pid != 0).then_some(fg_pid) }
        }
    }
}
