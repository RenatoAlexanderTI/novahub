//! Lectura mínima del registro de Windows (solo valores de texto, solo lectura).
//!
//! Se usa FFI directa a `advapi32!RegGetValueW` para no depender de crates que solo compilan en
//! Windows; así el código se puede verificar con `--cfg nova_check_windows` desde otras
//! plataformas.

/// Raíces del registro que NOVA lee.
#[derive(Debug, Clone, Copy)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

/// Lee un valor `REG_SZ`/`REG_EXPAND_SZ`. Devuelve `None` si no existe o no es texto.
/// En plataformas que no son Windows siempre devuelve `None`.
pub fn read_string(hive: Hive, subkey: &str, value: &str) -> Option<String> {
    #[cfg(any(windows, nova_check_windows))]
    {
        win::read_string(hive, subkey, value)
    }
    #[cfg(not(any(windows, nova_check_windows)))]
    {
        let _ = (hive, subkey, value);
        None
    }
}

#[cfg(any(windows, nova_check_windows))]
mod win {
    use super::Hive;
    use std::ffi::c_void;

    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_EXPAND_SZ: u32 = 0x0000_0004;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_MORE_DATA: i32 = 234;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn read_string(hive: Hive, subkey: &str, value: &str) -> Option<String> {
        let root = match hive {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        };
        let sk = wide(subkey);
        let vn = wide(value);
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut buf: Vec<u16> = vec![0; 260];
        for _ in 0..4 {
            let mut bytes = (buf.len() * 2) as u32;
            // SAFETY: punteros válidos durante la llamada; `bytes` refleja el tamaño real de `buf`.
            let rc = unsafe {
                RegGetValueW(
                    root,
                    sk.as_ptr(),
                    vn.as_ptr(),
                    flags,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            match rc {
                ERROR_SUCCESS => {
                    let len = (bytes as usize / 2).min(buf.len());
                    let s = &buf[..len];
                    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                    return Some(String::from_utf16_lossy(&s[..end]));
                }
                ERROR_MORE_DATA => buf = vec![0; (bytes as usize / 2) + 1],
                _ => return None,
            }
        }
        None
    }
}
