//! NVML (NVIDIA), opcional: ocupación física de la tarjeta según el controlador. Es un contraste
//! independiente de los contadores de Windows y no decide nada. Solo lectura.
//!
//! La biblioteca se carga de System32 si existe. En WDDM no da memoria por proceso.

use std::ffi::c_void;

use nova_gpulab::model::AdapterInfo;
use windows::core::{s, w, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

/// `nvmlPciInfo_t`.
#[repr(C)]
#[derive(Default)]
struct PciInfo {
    bus_id_legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    /// Dispositivo en la parte alta y fabricante en la baja.
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [u8; 32],
}

type Simple = unsafe extern "C" fn() -> i32;
type GetCount = unsafe extern "C" fn(*mut u32) -> i32;
type GetHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type GetPci = unsafe extern "C" fn(*mut c_void, *mut PciInfo) -> i32;
type GetMemory = unsafe extern "C" fn(*mut c_void, *mut Memory) -> i32;

pub struct Nvml {
    lib: HMODULE,
    shutdown: Simple,
    memory: GetMemory,
    device: *mut c_void,
}

impl Nvml {
    /// `None` si no hay NVML, o si no se sabe cuál de sus tarjetas es la pedida.
    pub fn open(a: &AdapterInfo) -> Option<Self> {
        // SAFETY: firmas de la API C pública de NVML; las estructuras son locales y del tamaño que
        // documenta. La biblioteca sigue cargada mientras viva el valor devuelto.
        unsafe {
            let lib = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let sym = |n: PCSTR| GetProcAddress(lib, n);
            let symbols = (|| {
                Some((
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, Simple>(sym(s!("nvmlInit_v2"))?),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, Simple>(sym(s!("nvmlShutdown"))?),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetCount>(sym(s!("nvmlDeviceGetCount_v2"))?),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetHandle>(sym(s!("nvmlDeviceGetHandleByIndex_v2"))?),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetPci>(sym(s!("nvmlDeviceGetPciInfo_v3"))?),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetMemory>(sym(s!("nvmlDeviceGetMemoryInfo"))?),
                ))
            })();
            let Some((init, shutdown, count, handle, pci, memory)) = symbols else {
                let _ = FreeLibrary(lib);
                return None;
            };
            if init() != 0 {
                let _ = FreeLibrary(lib);
                return None;
            }
            let mut n = 0;
            let mut found = Vec::new();
            if count(&mut n) == 0 {
                for i in 0..n {
                    let (mut d, mut p) = (std::ptr::null_mut(), PciInfo::default());
                    if handle(i, &mut d) == 0 && pci(d, &mut p) == 0 && p.pci_device_id == a.device_id << 16 | a.vendor_id {
                        found.push(d);
                    }
                }
            }
            // Dos tarjetas iguales: no se puede saber cuál es, así que no se usa.
            let device = if let [one] = found[..] { one } else { std::ptr::null_mut() };
            let me = Self { lib, shutdown, memory, device };
            (!me.device.is_null()).then_some(me)
        }
    }

    pub fn used(&self) -> Option<u64> {
        let mut m = Memory::default();
        // SAFETY: dispositivo obtenido de NVML, aún inicializada.
        (unsafe { (self.memory)(self.device, &mut m) } == 0).then_some(m.used)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: se apaga y se descarga una sola vez.
        unsafe {
            (self.shutdown)();
            let _ = FreeLibrary(self.lib);
        }
    }
}
