//! Métricas del sistema. Todo valor es una **medición**; si algo no se puede medir es `None`
//! y la UI muestra "no disponible". Nunca se estima.
//!
//! Distinción obligatoria (ADR-0002):
//! - **RAM**: memoria física total y disponible.
//! - **Memoria comprometida** (commit charge): memoria reservada por los procesos, respaldada por
//!   RAM + archivo de paginación. Suspender un juego (QR-1) no la reduce.
//!
//! - **VRAM dedicada**: contadores PDH de Windows ([`gpu`]); `None` si el sistema no los ofrece.
//!
//! Fuentes en Windows (`CommitMonitor`):
//! - `GetPerformanceInfo`: commit usado (`CommitTotal`), límite (`CommitLimit`), pico, caché del
//!   sistema (incluye la lista standby) y RAM física total/disponible. Es la fuente principal.
//! - `GlobalMemoryStatusEx`: RAM total/disponible. Su `ullTotalPageFile` **es el límite de
//!   commit** (no el tamaño del archivo de paginación): no se suma a nada.
//! - Registro `Memory Management\PagingFiles`: configuración del archivo de paginación, para
//!   estimar cuánto puede crecer el límite. El tamaño actual **no** es el máximo posible.

pub mod gpu;

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskMetrics {
    pub path: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// Archivo de paginación (o swap). Todo salvo lo indicado es medición o configuración leída.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PagefileInfo {
    /// `Some(true)`: tamaño gestionado por Windows; `Some(false)`: tamaño fijo/personalizado;
    /// `None`: no hay archivo de paginación o no se pudo leer la configuración.
    pub system_managed: Option<bool>,
    /// Máximo configurado (solo tamaño personalizado).
    pub configured_max_bytes: Option<u64>,
    /// Tamaño actual aproximado (límite de commit − RAM).
    pub current_bytes: Option<u64>,
    /// Espacio libre en el volumen del archivo de paginación.
    pub volume_free_bytes: Option<u64>,
    /// **Estimación**: cuánto más podría crecer el límite de commit si Windows amplía el archivo
    /// (con 2 GB de disco de reserva). Nunca se usa como garantía.
    pub growth_estimate_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SystemMetrics {
    pub ram_total_bytes: Option<u64>,
    pub ram_available_bytes: Option<u64>,
    pub commit_used_bytes: Option<u64>,
    pub commit_limit_bytes: Option<u64>,
    /// ¿El sistema impide superar el límite de memoria comprometida? Windows siempre; Linux solo
    /// con `vm.overcommit_memory = 2`. Si no se impone, el límite no sirve para decidir.
    pub commit_limit_enforced: bool,
    /// VRAM dedicada en uso (todos los procesos), si Windows la expone.
    pub gpu_dedicated_used_bytes: Option<u64>,
    pub disk: Option<DiskMetrics>,
    /// Pico de memoria comprometida desde el arranque.
    pub commit_peak_bytes: Option<u64>,
    /// Caché del sistema (incluye la lista standby: RAM reutilizable al instante).
    pub system_cache_bytes: Option<u64>,
    pub pagefile: Option<PagefileInfo>,
}

impl SystemMetrics {
    /// Memoria comprometida (usada, límite) solo si el sistema impone ese límite.
    pub fn enforced_commit(&self) -> (Option<u64>, Option<u64>) {
        if self.commit_limit_enforced {
            (self.commit_used_bytes, self.commit_limit_bytes)
        } else {
            (None, None)
        }
    }

    /// Crecimiento estimado del límite de commit (para el controlador de admisión).
    pub fn commit_growth(&self) -> Option<u64> {
        self.pagefile.as_ref().and_then(|p| p.growth_estimate_bytes)
    }
}

/// Entrada de `PagingFiles`: `C:\pagefile.sys 4096 8192` (MB), `C:\pagefile.sys 0 0` o
/// `?:\pagefile.sys` (gestionado por el sistema).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagingEntry {
    /// Letra de unidad (`'?'` = la elige Windows).
    pub drive: char,
    pub system_managed: bool,
    pub max_bytes: Option<u64>,
}

pub fn parse_paging_files<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<PagingEntry> {
    lines
        .into_iter()
        .filter_map(|l| {
            let l = l.trim();
            let mut parts = l.split_whitespace();
            let path = parts.next()?;
            let drive = path.chars().next()?.to_ascii_uppercase();
            let min = parts.next().and_then(|v| v.parse::<u64>().ok());
            let max = parts.next().and_then(|v| v.parse::<u64>().ok());
            let system_managed = drive == '?' || matches!((min, max), (None, None) | (Some(0), Some(0)));
            Some(PagingEntry { drive, system_managed, max_bytes: if system_managed { None } else { max.map(|m| m * 1024 * 1024) } })
        })
        .collect()
}

/// Crecimiento estimado del archivo de paginación. Regla documentada por Microsoft para el
/// tamaño gestionado por el sistema: máximo 3 × RAM o 4 GB (lo mayor), limitado a 1/8 del volumen.
pub fn estimate_growth(entry: &PagingEntry, ram_total: u64, current: u64, volume_free: u64, volume_total: u64) -> u64 {
    const RESERVE: u64 = 2 * 1024 * 1024 * 1024;
    let max = if entry.system_managed {
        (3 * ram_total).max(4 * 1024 * 1024 * 1024).min(volume_total / 8)
    } else {
        entry.max_bytes.unwrap_or(current)
    };
    let reachable = max.min(current + volume_free.saturating_sub(RESERVE));
    reachable.saturating_sub(current)
}

/// Toma una muestra. `disk_path` es la carpeta cuyo volumen se mide (la de datos de NOVA).
pub fn sample(disk_path: &Path) -> SystemMetrics {
    let mut m = platform::memory();
    m.disk = platform::disk(disk_path);
    m.gpu_dedicated_used_bytes = gpu::dedicated_total();
    m.pagefile = platform::pagefile(&m);
    m
}

/// Solo RAM y memoria comprometida: para muestrear varias veces por segundo.
pub fn memory_only() -> SystemMetrics {
    platform::memory()
}

/// RAM ocupada por páginas que ya no están en ningún proceso, pero que Windows todavía no ha
/// llevado al disco. No está disponible para otros programas sin más trabajo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RetainedRam {
    /// Lista de páginas modificadas: pendientes de comprimir o de escribir.
    pub modified: u64,
    /// Memoria comprimida (proceso «Memory Compression»).
    pub compressed: u64,
}

impl RetainedRam {
    pub fn total(&self) -> u64 {
        self.modified + self.compressed
    }
}

/// `None` si el sistema no da alguno de los dos contadores: sin ellos no se puede saber cuánta RAM
/// quedó libre tras un recorte.
pub fn retained_ram() -> Option<RetainedRam> {
    let mut r = gpu::read_counters(&[r"\Memory\Modified Page List Bytes", r"\Process(*)\Working Set"])?;
    let processes = r.pop()??;
    let modified = r.pop()??.first()?.1;
    // Con la compresión desactivada ese proceso no existe y no hay nada comprimido.
    let compressed = processes.iter().find(|(n, _)| n == "Memory Compression").map_or(0, |(_, v)| *v);
    Some(RetainedRam { modified, compressed })
}

/// Configuración de energía de Windows relevante para la continuidad de los juegos (QR-S).
///
/// - Hibernación (S4): Windows guarda la RAM en `hiberfil.sys` y la restaura al encender; los
///   procesos (también los suspendidos por NOVA) siguen existiendo con la misma identidad.
/// - Inicio rápido (Fast Startup): un «Apagar» **cierra la sesión del usuario** (los juegos se
///   cierran) y solo hiberna el kernel; no conserva juegos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PowerCapabilities {
    /// `HKLM\SYSTEM\CurrentControlSet\Control\Power\HibernateEnabled` (`None` = no consta).
    pub hibernate_enabled: Option<bool>,
    /// `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power\HiberbootEnabled`.
    pub fast_startup: Option<bool>,
    pub platform: &'static str,
}

/// Configuración de energía actual (solo lectura del registro).
pub fn power_capabilities() -> PowerCapabilities {
    platform::power_capabilities()
}

#[cfg(any(windows, nova_check_windows))]
mod platform {
    use super::{DiskMetrics, SystemMetrics};
    use std::path::Path;

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[repr(C)]
    struct PerformanceInformation {
        cb: u32,
        commit_total: usize,
        commit_limit: usize,
        commit_peak: usize,
        physical_total: usize,
        physical_available: usize,
        system_cache: usize,
        kernel_total: usize,
        kernel_paged: usize,
        kernel_nonpaged: usize,
        page_size: usize,
        handle_count: u32,
        process_count: u32,
        thread_count: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        fn K32GetPerformanceInfo(p: *mut PerformanceInformation, cb: u32) -> i32;
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
    }

    pub fn memory() -> SystemMetrics {
        let mut out = SystemMetrics {
            ram_total_bytes: None,
            ram_available_bytes: None,
            commit_used_bytes: None,
            commit_limit_bytes: None,
            commit_limit_enforced: true,
            gpu_dedicated_used_bytes: None,
            disk: None,
            commit_peak_bytes: None,
            system_cache_bytes: None,
            pagefile: None,
        };
        // SAFETY: estructura `repr(C)` inicializada a cero con `dw_length` correcto.
        unsafe {
            let mut ms: MemoryStatusEx = std::mem::zeroed();
            ms.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
            if GlobalMemoryStatusEx(&mut ms) != 0 {
                out.ram_total_bytes = Some(ms.ull_total_phys);
                out.ram_available_bytes = Some(ms.ull_avail_phys);
            }
            let mut pi: PerformanceInformation = std::mem::zeroed();
            let cb = std::mem::size_of::<PerformanceInformation>() as u32;
            pi.cb = cb;
            if K32GetPerformanceInfo(&mut pi, cb) != 0 {
                let page = pi.page_size as u64;
                out.commit_used_bytes = Some(pi.commit_total as u64 * page);
                out.commit_limit_bytes = Some(pi.commit_limit as u64 * page);
                out.commit_peak_bytes = Some(pi.commit_peak as u64 * page);
                out.system_cache_bytes = Some(pi.system_cache as u64 * page);
            }
        }
        out
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, ty: *mut u32, data: *mut u16, len: *mut u32) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_MULTI_SZ: u32 = 0x0000_0020;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

    /// Valor DWORD de HKLM (solo lectura). `None` si no existe.
    pub(super) fn hklm_dword(sub: &str, value: &str) -> Option<u32> {
        let (sub, val) = (wide(sub), wide(value));
        let mut data: u32 = 0;
        let mut len: u32 = 4;
        // SAFETY: `data` es un u32 local y `len` su tamaño en bytes.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut len,
            )
        };
        (r == 0).then_some(data)
    }

    pub fn power_capabilities() -> super::PowerCapabilities {
        let hib = hklm_dword("SYSTEM\\CurrentControlSet\\Control\\Power", "HibernateEnabled");
        let fast = hklm_dword("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power", "HiberbootEnabled");
        super::PowerCapabilities {
            hibernate_enabled: hib.map(|v| v != 0),
            // Inicio rápido solo funciona con la hibernación activada.
            fast_startup: fast.map(|v| v != 0 && hib != Some(0)),
            platform: "windows",
        }
    }

    /// Líneas de `PagingFiles` (solo lectura del registro).
    fn paging_files() -> Option<Vec<String>> {
        let sub = wide("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management");
        let val = wide("PagingFiles");
        let mut len: u32 = 0;
        // SAFETY: primera llamada solo para conocer el tamaño.
        if unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_MULTI_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut len,
            )
        } != 0
        {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2) + 2];
        let mut len2 = (buf.len() * 2) as u32;
        // SAFETY: `len2` es la capacidad real del búfer en bytes.
        if unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_MULTI_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                &mut len2,
            )
        } != 0
        {
            return None;
        }
        Some(buf.split(|c| *c == 0).map(String::from_utf16_lossy).filter(|l| !l.trim().is_empty()).collect())
    }

    pub fn pagefile(m: &SystemMetrics) -> Option<super::PagefileInfo> {
        let lines = paging_files()?;
        let entries = super::parse_paging_files(lines.iter().map(String::as_str));
        let current = m.commit_limit_bytes.zip(m.ram_total_bytes).map(|(l, r)| l.saturating_sub(r));
        let Some(first) = entries.first() else {
            return Some(super::PagefileInfo {
                system_managed: None,
                configured_max_bytes: None,
                current_bytes: current,
                volume_free_bytes: None,
                growth_estimate_bytes: Some(0),
            });
        };
        let drive =
            if first.drive == '?' { std::env::var("SystemDrive").ok().and_then(|d| d.chars().next()).unwrap_or('C') } else { first.drive };
        let vol = disk(Path::new(&format!("{drive}:\\")));
        let growth = match (current, m.ram_total_bytes, &vol) {
            (Some(c), Some(ram), Some(v)) => Some(super::estimate_growth(first, ram, c, v.free_bytes, v.total_bytes)),
            _ => None,
        };
        Some(super::PagefileInfo {
            system_managed: Some(first.system_managed),
            configured_max_bytes: first.max_bytes,
            current_bytes: current,
            volume_free_bytes: vol.map(|v| v.free_bytes),
            growth_estimate_bytes: growth,
        })
    }

    pub fn disk(path: &Path) -> Option<DiskMetrics> {
        // `to_string_lossy` mantiene el módulo verificable fuera de Windows (`nova_check_windows`).
        let w: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
        // SAFETY: cadena terminada en NUL y punteros a variables locales.
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut total_free) };
        (ok != 0).then(|| DiskMetrics { path: path.display().to_string(), free_bytes: free, total_bytes: total })
    }
}

#[cfg(all(unix, not(nova_check_windows)))]
mod platform {
    use super::{DiskMetrics, SystemMetrics};
    use std::path::Path;

    pub fn memory() -> SystemMetrics {
        let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let kb = |key: &str| -> Option<u64> {
            info.lines()
                .find(|l| l.starts_with(key) && l[key.len()..].starts_with(':'))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .map(|v| v * 1024)
        };
        SystemMetrics {
            ram_total_bytes: kb("MemTotal"),
            ram_available_bytes: kb("MemAvailable"),
            commit_used_bytes: kb("Committed_AS"),
            commit_limit_bytes: kb("CommitLimit"),
            commit_limit_enforced: std::fs::read_to_string("/proc/sys/vm/overcommit_memory").map(|v| v.trim() == "2").unwrap_or(false),
            gpu_dedicated_used_bytes: None,
            disk: None,
            commit_peak_bytes: None,
            system_cache_bytes: kb("Cached"),
            pagefile: None,
        }
    }

    /// Linux (desarrollo): no se consulta la configuración de energía.
    pub fn power_capabilities() -> super::PowerCapabilities {
        super::PowerCapabilities { hibernate_enabled: None, fast_startup: None, platform: "linux" }
    }

    /// Linux: la swap no crece sola; se informa su tamaño, sin crecimiento.
    pub fn pagefile(_m: &SystemMetrics) -> Option<super::PagefileInfo> {
        let info = std::fs::read_to_string("/proc/meminfo").ok()?;
        let swap = info
            .lines()
            .find(|l| l.starts_with("SwapTotal:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())?
            * 1024;
        Some(super::PagefileInfo {
            // Sin swap no hay «archivo de paginación»: `None`, no un tamaño fijo de 0.
            system_managed: (swap > 0).then_some(false),
            configured_max_bytes: Some(swap),
            current_bytes: Some(swap),
            volume_free_bytes: None,
            growth_estimate_bytes: Some(0),
        })
    }

    pub fn disk(path: &Path) -> Option<DiskMetrics> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `c` es una cadena C válida y `st` se inicializa por la llamada.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
        (rc == 0).then(|| DiskMetrics {
            path: path.display().to_string(),
            free_bytes: st.f_bavail as u64 * st.f_frsize as u64,
            total_bytes: st.f_blocks as u64 * st.f_frsize as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn retained_ram_is_measured_on_windows_only() {
        let r = super::retained_ram();
        assert_eq!(r.is_some(), cfg!(windows));
        if let Some(r) = r {
            assert!(r.total() < super::memory_only().ram_total_bytes.unwrap());
        }
    }

    #[test]
    fn sample_reports_measured_values() {
        let m = super::sample(std::path::Path::new("."));
        let total = m.ram_total_bytes.expect("RAM total medible");
        assert!(total > 0);
        assert!(m.ram_available_bytes.unwrap() <= total);
        assert!(m.disk.unwrap().total_bytes > 0);
    }

    #[test]
    fn paging_files_config() {
        use super::*;
        const GB: u64 = 1024 * 1024 * 1024;
        let e = parse_paging_files(["?:\\pagefile.sys"]);
        assert!(e[0].system_managed && e[0].drive == '?');
        let e = parse_paging_files(["C:\\pagefile.sys 0 0"]);
        assert!(e[0].system_managed);
        let e = parse_paging_files(["d:\\pagefile.sys 4096 8192"]);
        assert_eq!((e[0].drive, e[0].system_managed, e[0].max_bytes), ('D', false, Some(8 * GB)));
        // Gestionado: 16 GB de RAM → hasta 48 GB, limitado a 1/8 de un disco de 1 TB (125 GB);
        // con 8 GB actuales y 20 GB libres solo puede crecer 18 GB (2 GB de reserva).
        let sys = PagingEntry { drive: 'C', system_managed: true, max_bytes: None };
        assert_eq!(estimate_growth(&sys, 16 * GB, 8 * GB, 20 * GB, 1000 * GB), 18 * GB);
        // Fijo a 8 GB y ya en 8 GB: no crece.
        assert_eq!(estimate_growth(&e[0], 16 * GB, 8 * GB, 500 * GB, 1000 * GB), 0);
        // Disco pequeño: 1/8 de 64 GB = 8 GB máximo.
        assert_eq!(estimate_growth(&sys, 16 * GB, 4 * GB, 30 * GB, 64 * GB), 4 * GB);
    }
}
