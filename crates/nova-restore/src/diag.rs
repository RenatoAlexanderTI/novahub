//! Diagnóstico de hilos (solo lectura). Lo usa `nova-qr-lab suspend-diag` para investigar
//! suspensiones que no se pueden verificar; NOVA Agent no lo usa para decidir nada.
//!
//! Todo sale de Windows tal cual:
//! - `NtQuerySystemInformation(SystemProcessInformation)`: por hilo, TID, PID, hora de creación,
//!   tiempo de CPU en modo usuario y núcleo, tiempo en espera, cambios de contexto, estado
//!   (`KTHREAD_STATE`) y motivo de espera (`KWAIT_REASON`).
//! - `NtQueryInformationThread(ThreadSuspendCount)`: contador de suspensión de cada hilo (Windows
//!   8.1+). Si el hilo no se puede abrir se guarda el error; no se inventa un valor.
//! - `GlobalMemoryStatusEx`: presión de memoria en el momento de la prueba.

use serde::{Deserialize, Serialize};

/// Un hilo tal como lo describe Windows en un instante.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadDetail {
    pub tid: u32,
    pub pid: u32,
    /// Hora de creación (FILETIME, unidades de 100 ns desde 1601).
    pub create_time: u64,
    /// CPU en modo núcleo / usuario (100 ns).
    pub kernel_time: u64,
    pub user_time: u64,
    /// Ticks que lleva en el estado de espera actual.
    pub wait_time: u32,
    pub context_switches: u32,
    pub priority: i32,
    /// `KTHREAD_STATE` (5 = Waiting).
    pub state: u32,
    /// `KWAIT_REASON` (5 = Suspended); solo significa algo con `state == 5`.
    pub wait_reason: u32,
}

impl ThreadDetail {
    /// El criterio de NOVA: en espera por suspensión.
    pub fn suspended_wait(&self) -> bool {
        self.state == 5 && self.wait_reason == 5
    }
}

/// Memoria del sistema en un instante.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct MemStatus {
    pub load_percent: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    /// Memoria comprometida en uso y límite (archivo de paginación incluido).
    pub commit_used: u64,
    pub commit_limit: u64,
}

pub fn state_name(s: u32) -> &'static str {
    match s {
        0 => "Initialized",
        1 => "Ready",
        2 => "Running",
        3 => "Standby",
        4 => "Terminated",
        5 => "Waiting",
        6 => "Transition",
        7 => "DeferredReady",
        8 => "GateWaitObsolete",
        9 => "WaitingForProcessInSwap",
        _ => "?",
    }
}

/// Nombres de `KWAIT_REASON` (phnt / Windows SDK).
pub fn wait_reason_name(r: u32) -> &'static str {
    const N: [&str; 42] = [
        "Executive",
        "FreePage",
        "PageIn",
        "PoolAllocation",
        "DelayExecution",
        "Suspended",
        "UserRequest",
        "WrExecutive",
        "WrFreePage",
        "WrPageIn",
        "WrPoolAllocation",
        "WrDelayExecution",
        "WrSuspended",
        "WrUserRequest",
        "WrEventPair",
        "WrQueue",
        "WrLpcReceive",
        "WrLpcReply",
        "WrVirtualMemory",
        "WrPageOut",
        "WrRendezvous",
        "WrKeyedEvent",
        "WrTerminated",
        "WrProcessInSwap",
        "WrCpuRateControl",
        "WrCalloutStack",
        "WrKernel",
        "WrResource",
        "WrPushLock",
        "WrMutex",
        "WrQuantumEnd",
        "WrDispatchInt",
        "WrPreempted",
        "WrYieldExecution",
        "WrFastMutex",
        "WrGuardedMutex",
        "WrRundown",
        "WrAlertByThreadId",
        "WrDeferredPreempt",
        "WrPhysicalFault",
        "WrIoRing",
        "WrMdlCache",
    ];
    N.get(r as usize).copied().unwrap_or("?")
}

#[cfg(any(windows, nova_check_windows))]
mod imp {
    use super::{MemStatus, ThreadDetail};

    type Handle = isize;

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(class: u32, buf: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
        fn NtQueryInformationThread(h: Handle, class: u32, buf: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetLastError() -> u32;
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
        fn GetSystemTimeAsFileTime(ft: *mut u64);
    }

    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatusEx {
        length: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    const THREAD_SUSPEND_COUNT: u32 = 35;
    const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x0800;
    const THREAD_QUERY_INFORMATION: u32 = 0x0040;
    // Mismas posiciones que usa `win.rs` (x64).
    const SPI_SIZE: usize = 0x100;
    const SPI_THREADS: usize = 0x04;
    const SPI_PID: usize = 0x50;
    const STI_SIZE: usize = 0x50;

    fn u32_at(b: &[u8], o: usize) -> Option<u32> {
        b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    }
    fn u64_at(b: &[u8], o: usize) -> Option<u64> {
        b.get(o..o + 8).map(|x| u64::from_le_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]))
    }

    pub fn threads(pids: &[u32]) -> Option<Vec<ThreadDetail>> {
        let mut size: u32 = 1 << 20;
        let mut buf: Vec<u64>;
        loop {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            let mut ret = 0u32;
            // SAFETY: `buf` tiene al menos `size` bytes y alineación de 8.
            let st = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr().cast(), size, &mut ret) };
            if st == STATUS_INFO_LENGTH_MISMATCH {
                size = ret.max(size) + (64 << 10);
                if size > (64 << 20) {
                    return None;
                }
                continue;
            }
            if st < 0 {
                return None;
            }
            break;
        }
        // SAFETY: mismo búfer visto como bytes.
        let b: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 8) };
        let mut out = Vec::new();
        let mut off = 0usize;
        loop {
            let next = u32_at(b, off)? as usize;
            let n = u32_at(b, off + SPI_THREADS)? as usize;
            let pid = u64_at(b, off + SPI_PID)? as u32;
            if pids.contains(&pid) {
                for t in 0..n {
                    let s = off + SPI_SIZE + t * STI_SIZE;
                    if u64_at(b, s + 0x28)? as u32 != pid {
                        return None; // formato inesperado: no se informa nada antes que informar mal
                    }
                    out.push(ThreadDetail {
                        kernel_time: u64_at(b, s)?,
                        user_time: u64_at(b, s + 0x08)?,
                        create_time: u64_at(b, s + 0x10)?,
                        wait_time: u32_at(b, s + 0x18)?,
                        pid,
                        tid: u64_at(b, s + 0x30)? as u32,
                        priority: u32_at(b, s + 0x38)? as i32,
                        context_switches: u32_at(b, s + 0x40)?,
                        state: u32_at(b, s + 0x44)?,
                        wait_reason: u32_at(b, s + 0x48)?,
                    });
                }
            }
            if next == 0 {
                break;
            }
            off += next;
        }
        Some(out)
    }

    pub fn suspend_count(tid: u32) -> Result<u32, String> {
        for access in [THREAD_QUERY_LIMITED_INFORMATION, THREAD_QUERY_INFORMATION] {
            // SAFETY: llamada sin punteros; el handle se cierra abajo.
            let h = unsafe { OpenThread(access, 0, tid) };
            if h == 0 {
                // SAFETY: sin argumentos.
                let e = unsafe { GetLastError() };
                if access == THREAD_QUERY_INFORMATION {
                    return Err(format!("OpenThread: error de Windows {e}"));
                }
                continue;
            }
            let mut count = 0u32;
            let mut ret = 0u32;
            // SAFETY: el búfer es un u32 de 4 bytes.
            let st = unsafe { NtQueryInformationThread(h, THREAD_SUSPEND_COUNT, (&mut count as *mut u32).cast(), 4, &mut ret) };
            // SAFETY: handle propio.
            unsafe { CloseHandle(h) };
            if st >= 0 {
                return Ok(count);
            }
            if access == THREAD_QUERY_INFORMATION {
                return Err(format!("NtQueryInformationThread: NTSTATUS 0x{:08X}", st as u32));
            }
        }
        Err("sin acceso".into())
    }

    pub fn memory() -> Option<MemStatus> {
        let mut m = MemoryStatusEx { length: std::mem::size_of::<MemoryStatusEx>() as u32, ..Default::default() };
        // SAFETY: estructura con `length` correcto.
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
            return None;
        }
        Some(MemStatus {
            load_percent: m.load,
            total_phys: m.total_phys,
            avail_phys: m.avail_phys,
            commit_used: m.total_page_file.saturating_sub(m.avail_page_file),
            commit_limit: m.total_page_file,
        })
    }

    pub fn now() -> u64 {
        let mut ft = 0u64;
        // SAFETY: puntero a variable local de 8 bytes.
        unsafe { GetSystemTimeAsFileTime(&mut ft) };
        ft
    }
}

#[cfg(all(unix, not(nova_check_windows)))]
mod imp {
    use super::{MemStatus, ThreadDetail};
    pub fn threads(_pids: &[u32]) -> Option<Vec<ThreadDetail>> {
        None
    }
    pub fn suspend_count(_tid: u32) -> Result<u32, String> {
        Err("solo Windows".into())
    }
    pub fn memory() -> Option<MemStatus> {
        None
    }
    /// Misma unidad que FILETIME (100 ns), contada desde 1970: comparable con `create_time` de
    /// `ProcfsPlatform::thread_details`.
    pub fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_nanos() / 100) as u64).unwrap_or(0)
    }
}

/// Hilos de esos procesos (`None` si el sistema no lo permite o el formato no es el esperado).
pub fn threads(pids: &[u32]) -> Option<Vec<ThreadDetail>> {
    imp::threads(pids)
}

/// Contador de suspensión de un hilo, o el error de Windows.
pub fn suspend_count(tid: u32) -> Result<u32, String> {
    imp::suspend_count(tid)
}

pub fn memory() -> Option<MemStatus> {
    imp::memory()
}

/// Hora actual en FILETIME (para comparar con `create_time`).
pub fn now_filetime() -> u64 {
    imp::now()
}
