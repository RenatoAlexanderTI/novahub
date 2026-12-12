//! Secretos de NOVA (p. ej. la clave Web API de Steam).
//!
//! - En Windows se guardan en el **Administrador de credenciales** (credencial genérica, por
//!   usuario, cifrada por Windows con DPAPI). Nunca en la base de datos ni en archivos de NOVA.
//! - Nunca se devuelven a la interfaz ni se escriben en el registro de NOVA: el motor solo informa
//!   si hay un secreto guardado y sus 4 últimos caracteres.
//! - En otras plataformas no hay almacén seguro: guardar falla con un error claro (no se cae a un
//!   archivo en texto plano). Las pruebas usan [`MemoryStore`].

use std::collections::HashMap;
use std::sync::Mutex;

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Nombre de la credencial en Windows.
#[cfg(any(windows, nova_check_windows))]
fn target(key: &str) -> String {
    format!("NOVA HUB/{key}")
}

/// Almacén del sistema.
pub fn native() -> std::sync::Arc<dyn SecretStore> {
    #[cfg(any(windows, nova_check_windows))]
    {
        std::sync::Arc::new(win::CredentialStore)
    }
    #[cfg(not(any(windows, nova_check_windows)))]
    {
        std::sync::Arc::new(Unsupported)
    }
}

/// Muestra segura de un secreto: solo los 4 últimos caracteres.
pub fn hint(secret: &str) -> String {
    let tail: String = secret.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••{tail}")
}

#[cfg(not(any(windows, nova_check_windows)))]
struct Unsupported;

#[cfg(not(any(windows, nova_check_windows)))]
impl SecretStore for Unsupported {
    fn get(&self, _key: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _key: &str, _value: &str) -> Result<(), String> {
        Err("Esta plataforma no tiene un almacén seguro de credenciales: NOVA no guarda claves en texto plano.".into())
    }
    fn delete(&self, _key: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Almacén en memoria (pruebas).
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.remove(key);
        Ok(())
    }
}

#[cfg(any(windows, nova_check_windows))]
mod win {
    use std::ffi::c_void;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    const ERROR_NOT_FOUND: u32 = 1168;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct Credential {
        flags: u32,
        kind: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        blob_size: u32,
        blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredReadW(target: *const u16, kind: u32, flags: u32, cred: *mut *mut Credential) -> i32;
        fn CredWriteW(cred: *const Credential, flags: u32) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(buf: *mut c_void);
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct CredentialStore;

    impl super::SecretStore for CredentialStore {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            let t = wide(&super::target(key));
            let mut out: *mut Credential = std::ptr::null_mut();
            // SAFETY: `t` termina en 0; `out` lo libera CredFree.
            let ok = unsafe { CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut out) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return if err == ERROR_NOT_FOUND { Ok(None) } else { Err(format!("CredReadW falló (error {err})")) };
            }
            // SAFETY: CredReadW devolvió una credencial válida con `blob_size` bytes en `blob`.
            let value = unsafe {
                let c = &*out;
                let bytes = std::slice::from_raw_parts(c.blob, c.blob_size as usize).to_vec();
                CredFree(out.cast());
                bytes
            };
            String::from_utf8(value).map(Some).map_err(|_| "credencial con formato no válido".into())
        }

        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            let mut t = wide(&super::target(key));
            let mut user = wide("NOVA HUB");
            let mut blob = value.as_bytes().to_vec();
            let cred = Credential {
                flags: 0,
                kind: CRED_TYPE_GENERIC,
                target_name: t.as_mut_ptr(),
                comment: std::ptr::null_mut(),
                last_written: FileTime { low: 0, high: 0 },
                blob_size: blob.len() as u32,
                blob: blob.as_mut_ptr(),
                persist: CRED_PERSIST_LOCAL_MACHINE,
                attribute_count: 0,
                attributes: std::ptr::null_mut(),
                target_alias: std::ptr::null_mut(),
                user_name: user.as_mut_ptr(),
            };
            // SAFETY: los punteros apuntan a búferes vivos durante la llamada.
            if unsafe { CredWriteW(&cred, 0) } == 0 {
                return Err(format!("CredWriteW falló (error {})", unsafe { GetLastError() }));
            }
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            let t = wide(&super::target(key));
            // SAFETY: `t` termina en 0.
            if unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_NOT_FOUND {
                    return Err(format!("CredDeleteW falló (error {err})"));
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_and_hint() {
        let s = MemoryStore::default();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "ABCDEF123456").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("ABCDEF123456"));
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
        assert_eq!(hint("ABCDEF123456"), "••••3456");
        assert_eq!(hint("ab"), "••••ab");
    }
}
