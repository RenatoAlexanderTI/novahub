//! VRAM dedicada en uso, medida con los contadores de rendimiento de Windows (PDH):
//! - `\GPU Process Memory(pid_<PID>_luid_…_phys_<n>)\Dedicated Usage` — por proceso.
//! - `\GPU Adapter Memory(luid_…_phys_<n>)\Dedicated Usage` — total por adaptador.
//!
//! Existen desde Windows 10 1709 con controladores WDDM 2.x. Si el sistema no los ofrece, las
//! funciones devuelven `None` y la UI muestra "no disponible": nunca se estima.

use std::collections::HashMap;

/// Extrae el PID de una instancia `pid_1234_luid_0x…_phys_0`.
pub fn pid_of_instance(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("pid_")?;
    rest.split('_').next()?.parse().ok()
}

/// Memoria GPU de un proceso, medida.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct GpuProcMem {
    /// VRAM dedicada en uso (memoria de la tarjeta).
    pub dedicated: u64,
    /// Memoria GPU compartida: RAM del sistema usada por la GPU (incluye lo que Windows desplaza
    /// fuera de la VRAM cuando otro proceso la necesita).
    pub shared: u64,
}

/// Memoria GPU por proceso: dedicada y compartida.
pub fn usage_by_process() -> Option<HashMap<u32, GpuProcMem>> {
    let ded = platform::read(r"\GPU Process Memory(*)\Dedicated Usage")?;
    let sha = platform::read(r"\GPU Process Memory(*)\Shared Usage").unwrap_or_default();
    let mut out: HashMap<u32, GpuProcMem> = HashMap::new();
    for (name, v) in ded {
        if let Some(pid) = pid_of_instance(&name) {
            out.entry(pid).or_default().dedicated += v;
        }
    }
    for (name, v) in sha {
        if let Some(pid) = pid_of_instance(&name) {
            out.entry(pid).or_default().shared += v;
        }
    }
    Some(out)
}

/// Suma de la memoria GPU de un conjunto de procesos.
pub fn usage_of(pids: &[u32]) -> Option<GpuProcMem> {
    let all = usage_by_process()?;
    let mut t = GpuProcMem::default();
    for p in pids {
        if let Some(m) = all.get(p) {
            t.dedicated += m.dedicated;
            t.shared += m.shared;
        }
    }
    Some(t)
}

/// Uso del motor 3D de la GPU por esos procesos durante `ms` milisegundos (porcentaje sumado).
/// Mayor que 0: el proceso está renderizando. `None` si Windows no ofrece el contador.
pub fn engine_3d_utilization(pids: &[u32], ms: u32) -> Option<f64> {
    let items = platform::read_rate(r"\GPU Engine(*)\Utilization Percentage", ms)?;
    Some(
        items
            .into_iter()
            .filter(|(name, _)| name.contains("engtype_3D") && pid_of_instance(name).is_some_and(|p| pids.contains(&p)))
            .map(|(_, v)| v)
            .sum(),
    )
}

/// VRAM dedicada por proceso (suma de todos los adaptadores).
pub fn dedicated_by_process() -> Option<HashMap<u32, u64>> {
    let items = platform::read(r"\GPU Process Memory(*)\Dedicated Usage")?;
    let mut out: HashMap<u32, u64> = HashMap::new();
    for (name, v) in items {
        if let Some(pid) = pid_of_instance(&name) {
            *out.entry(pid).or_default() += v;
        }
    }
    Some(out)
}

/// VRAM dedicada en uso en todo el sistema (suma de adaptadores físicos).
pub fn dedicated_total() -> Option<u64> {
    let items = platform::read(r"\GPU Adapter Memory(*)\Dedicated Usage")?;
    Some(items.into_iter().map(|(_, v)| v).sum())
}

/// Suma de la VRAM dedicada de un conjunto de procesos (`None` si no hay medición).
pub fn dedicated_of(pids: &[u32]) -> Option<u64> {
    let all = dedicated_by_process()?;
    Some(pids.iter().filter_map(|p| all.get(p)).sum())
}

#[cfg(any(windows, nova_check_windows))]
mod platform {
    const PDH_FMT_LARGE: u32 = 0x0000_0400;
    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const ERROR_SUCCESS: u32 = 0;

    #[repr(C)]
    struct FmtValue {
        status: u32,
        _pad: u32,
        large: i64,
    }

    #[repr(C)]
    struct FmtItem {
        name: *const u16,
        value: FmtValue,
    }

    #[repr(C)]
    struct FmtValueF {
        status: u32,
        _pad: u32,
        double: f64,
    }

    #[repr(C)]
    struct FmtItemF {
        name: *const u16,
        value: FmtValueF,
    }

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut isize) -> u32;
        fn PdhAddEnglishCounterW(query: isize, path: *const u16, user: usize, counter: *mut isize) -> u32;
        fn PdhCollectQueryData(query: isize) -> u32;
        fn PdhGetFormattedCounterArrayW(counter: isize, format: u32, size: *mut u32, count: *mut u32, buf: *mut u8) -> u32;
        fn PdhCloseQuery(query: isize) -> u32;
    }

    struct Query(isize);
    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: consulta abierta por PdhOpenQueryW.
            unsafe {
                PdhCloseQuery(self.0);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_wstr(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }

    /// Lee un contador con comodín. Los contadores de memoria son instantáneos: basta una muestra.
    pub fn read(path: &str) -> Option<Vec<(String, u64)>> {
        // SAFETY: llamadas PDH con punteros a variables locales y un búfer del tamaño pedido.
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != ERROR_SUCCESS {
                return None;
            }
            let q = Query(q);
            let mut c = 0isize;
            let p = wide(path);
            if PdhAddEnglishCounterW(q.0, p.as_ptr(), 0, &mut c) != ERROR_SUCCESS {
                return None;
            }
            if PdhCollectQueryData(q.0) != ERROR_SUCCESS {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let r = PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, std::ptr::null_mut());
            if r != PDH_MORE_DATA || size == 0 {
                return if r == ERROR_SUCCESS { Some(Vec::new()) } else { None };
            }
            // Búfer alineado a 8 para las estructuras.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, buf.as_mut_ptr() as *mut u8) != ERROR_SUCCESS {
                return None;
            }
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const FmtItem, count as usize);
            Some(
                items
                    .iter()
                    .filter(|i| i.value.status <= 1 && i.value.large >= 0) // 0 = VALID_DATA, 1 = NEW_DATA
                    .map(|i| (read_wstr(i.name), i.value.large as u64))
                    .collect(),
            )
        }
    }

    /// Contador de tasa (necesita dos muestras separadas `ms`), en coma flotante.
    pub fn read_rate(path: &str, ms: u32) -> Option<Vec<(String, f64)>> {
        // SAFETY: igual que `read`.
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != ERROR_SUCCESS {
                return None;
            }
            let q = Query(q);
            let mut c = 0isize;
            let p = wide(path);
            if PdhAddEnglishCounterW(q.0, p.as_ptr(), 0, &mut c) != ERROR_SUCCESS {
                return None;
            }
            if PdhCollectQueryData(q.0) != ERROR_SUCCESS {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(ms as u64));
            if PdhCollectQueryData(q.0) != ERROR_SUCCESS {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let r = PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut());
            if r != PDH_MORE_DATA || size == 0 {
                return if r == ERROR_SUCCESS { Some(Vec::new()) } else { None };
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, buf.as_mut_ptr() as *mut u8) != ERROR_SUCCESS {
                return None;
            }
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const FmtItemF, count as usize);
            Some(items.iter().filter(|i| i.value.status <= 1).map(|i| (read_wstr(i.name), i.value.double)).collect())
        }
    }
}

#[cfg(all(unix, not(nova_check_windows)))]
mod platform {
    /// Sin contadores equivalentes fiables fuera de Windows.
    pub fn read(_path: &str) -> Option<Vec<(String, u64)>> {
        None
    }
    pub fn read_rate(_path: &str, _ms: u32) -> Option<Vec<(String, f64)>> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn instance_names() {
        assert_eq!(super::pid_of_instance("pid_1234_luid_0x00000000_0x0000D1F2_phys_0"), Some(1234));
        assert_eq!(super::pid_of_instance("luid_0x00000000_0x0000D1F2_phys_0"), None);
    }
}
