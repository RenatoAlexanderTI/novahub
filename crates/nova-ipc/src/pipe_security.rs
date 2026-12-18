//! DACL explícita del named pipe del agente (ADR-0003, R3).
//!
//! Descriptor en formato SDDL:
//!
//! ```text
//! D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;<SID del usuario>)
//! ```
//!
//! - `P`: DACL protegida (no hereda ACEs).
//! - `D;;GA;;;NU`: deniega todo a los inicios de sesión de red (el canal es solo local).
//! - `A;;GA;;;SY`: SYSTEM.
//! - `A;;GA;;;<SID>`: el usuario que ejecuta el agente (el mismo que ejecuta la interfaz).
//!
//! Se usa el SID del token (`TokenUser`) y no el alias `OW` (propietario): si el agente se
//! ejecutara elevado, el propietario por defecto podría ser el grupo Administradores.

use std::ffi::c_void;
use std::io;

use interprocess::os::windows::security_descriptor::SecurityDescriptor;
use widestring::U16CString;

type Handle = *mut c_void;

#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}

const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(token: Handle, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn LocalFree(p: *mut c_void) -> *mut c_void;
}

/// SID (texto) del usuario del proceso actual.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: todos los punteros apuntan a variables locales o a búferes del tamaño indicado; el
    // token y la cadena del SID se liberan en todos los caminos.
    unsafe {
        let mut token: Handle = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TOKEN_USER_CLASS, std::ptr::null_mut(), 0, &mut len);
        if len == 0 {
            let e = io::Error::last_os_error();
            CloseHandle(token);
            return Err(e);
        }
        // Búfer alineado a 8 bytes (TOKEN_USER contiene punteros).
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let ok = GetTokenInformation(token, TOKEN_USER_CLASS, buf.as_mut_ptr().cast(), len, &mut len);
        let e = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(e);
        }
        let user = &*(buf.as_ptr() as *const SidAndAttributes);
        let mut s: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.sid, &mut s) == 0 || s.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0usize;
        while *s.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s.cast());
        Ok(sid)
    }
}

/// Texto SDDL de la DACL del pipe para el SID indicado.
pub(crate) fn sddl_for(sid: &str) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;{sid})")
}

/// Descriptor de seguridad del pipe del agente.
pub(crate) fn descriptor() -> io::Result<SecurityDescriptor> {
    let sid = current_user_sid()?;
    let w = U16CString::from_str(sddl_for(&sid)).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    SecurityDescriptor::deserialize(&w)
}
