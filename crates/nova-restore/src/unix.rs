//! Plataforma Linux (procfs + señales). Sirve para desarrollar y para que las pruebas automáticas
//! usen **procesos reales**: SIGSTOP/SIGCONT congelan y reanudan de verdad, y `/proc` informa del
//! estado de cada hilo. No recorta working set (no existe un equivalente seguro), así que la RAM
//! liberada se informa como "no disponible".
//!
//! Identidad: las señales se envían con `pidfd_send_signal` sobre un `pidfd` abierto **antes** de
//! comprobar la hora de inicio, así una señal nunca llega a un PID reutilizado (Linux ≥ 5.3). En
//! núcleos sin pidfd se comprueba la identidad justo antes de `kill` (ventana mínima).

use std::collections::HashMap;
use std::fs;

use crate::platform::*;

pub struct ProcfsPlatform;

fn stat_fields(pid: u32) -> Option<(String, char, u32, u64)> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let comm = s[open + 1..close].to_string();
    let rest: Vec<&str> = s[close + 2..].split_whitespace().collect();
    let state = rest.first()?.chars().next()?;
    let ppid = rest.get(1)?.parse().ok()?;
    let start = rest.get(19)?.parse().ok()?; // campo 22 (starttime)
    Some((comm, state, ppid, start))
}

fn thread_states(pid: u32) -> Option<ThreadCounts> {
    let mut c = ThreadCounts::default();
    for t in fs::read_dir(format!("/proc/{pid}/task")).ok()?.flatten() {
        let s = fs::read_to_string(t.path().join("stat")).ok()?;
        let close = s.rfind(')')?;
        let st = s[close + 2..].chars().next()?;
        c.total += 1;
        if st == 'T' || st == 't' {
            c.suspended += 1;
        }
    }
    Some(c)
}

/// Abre un pidfd y comprueba que el PID sigue siendo `id` (misma hora de inicio).
fn pidfd_of(id: &ProcId) -> Result<Option<i32>, OpError> {
    // SAFETY: llamada al sistema sin punteros; devuelve un descriptor propio o -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, id.pid as libc::c_long, 0 as libc::c_long) } as i32;
    if fd < 0 {
        return match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Err(OpError::Gone),
            // Núcleo sin pidfd (o restringido): se sigue con kill tras comprobar la identidad.
            Some(libc::ENOSYS) | Some(libc::EPERM) | Some(libc::EINVAL) => Ok(None),
            _ => Ok(None),
        };
    }
    // Con el pidfd abierto el proceso no puede ser sustituido por otro con el mismo descriptor:
    // si la hora de inicio coincide ahora, el descriptor apunta a `id`.
    let same = matches!(stat_fields(id.pid), Some((_, st, _, start)) if start == id.start && st != 'Z' && st != 'X');
    if !same {
        // SAFETY: cerramos nuestro propio descriptor.
        unsafe { libc::close(fd) };
        return Err(OpError::Gone);
    }
    Ok(Some(fd))
}

fn signal(id: &ProcId, sig: i32) -> Result<(), OpError> {
    match pidfd_of(id)? {
        Some(fd) => {
            // SAFETY: `fd` es un pidfd válido y propio; sin puntero de siginfo.
            let rc = unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd, sig, std::ptr::null::<libc::c_void>(), 0) };
            let err = std::io::Error::last_os_error();
            // SAFETY: cerramos nuestro propio descriptor.
            unsafe { libc::close(fd) };
            match rc {
                0 => Ok(()),
                _ if err.raw_os_error() == Some(libc::ESRCH) => Err(OpError::Gone),
                _ => Err(OpError::Failed(err.to_string())),
            }
        }
        None => {
            if !matches!(stat_fields(id.pid), Some((_, _, _, start)) if start == id.start) {
                return Err(OpError::Gone);
            }
            // SAFETY: llamada al sistema sin punteros.
            let rc = unsafe { libc::kill(id.pid as i32, sig) };
            if rc == 0 { Ok(()) } else { Err(OpError::Failed(std::io::Error::last_os_error().to_string())) }
        }
    }
}

impl ProcessPlatform for ProcfsPlatform {
    /// Diagnóstico en Linux (desarrollo y pruebas): los estados de procfs se expresan con los
    /// códigos de Windows para que el registro tenga la misma forma. «T» (detenido) equivale a
    /// Waiting/Suspended; Linux no tiene contador de suspensión por hilo.
    fn thread_details(&self, pids: &[u32]) -> Option<Vec<crate::diag::ThreadDetail>> {
        let mut out = Vec::new();
        for pid in pids {
            for t in fs::read_dir(format!("/proc/{pid}/task")).ok()?.flatten() {
                let Ok(s) = fs::read_to_string(t.path().join("stat")) else { continue };
                let Some(close) = s.rfind(')') else { continue };
                let f: Vec<&str> = s[close + 2..].split_whitespace().collect();
                let st = f.first().and_then(|x| x.chars().next()).unwrap_or('?');
                let (state, wait_reason) = match st {
                    'T' | 't' => (5, 5),
                    'R' => (2, 0),
                    'S' => (5, 6),
                    'D' => (5, 0),
                    'Z' | 'X' => (4, 0),
                    _ => (5, 0),
                };
                let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                // starttime está en ticks desde el arranque: se pasa a 100 ns desde 1970, como `diag::now_filetime`.
                // SAFETY: sysconf sin punteros.
                let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
                let boot = self.boot_time().max(0) as u64;
                let created = boot * 10_000_000 + num(19) * 10_000_000 / hz;
                out.push(crate::diag::ThreadDetail {
                    tid: t.file_name().to_str().and_then(|n| n.parse().ok()).unwrap_or(0),
                    pid: *pid,
                    // Campos de /proc/<pid>/task/<tid>/stat a partir del estado (índice 0 = campo 3).
                    create_time: created,
                    kernel_time: num(12),
                    user_time: num(11),
                    wait_time: 0,
                    context_switches: 0,
                    priority: num(15) as i32,
                    state,
                    wait_reason,
                });
            }
        }
        Some(out)
    }

    fn name(&self) -> &'static str {
        "linux-procfs"
    }

    fn snapshot(&self) -> Vec<ProcInfo> {
        let Ok(rd) = fs::read_dir("/proc") else { return vec![] };
        rd.flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                let (comm, _, ppid, start) = stat_fields(pid)?;
                let image = fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.display().to_string());
                let name = image
                    .as_deref()
                    .and_then(|i| i.rsplit('/').next())
                    .map(str::to_string)
                    .unwrap_or(comm);
                Some(ProcInfo { pid, ppid, name, image, start })
            })
            .collect()
    }

    fn alive(&self, id: &ProcId) -> bool {
        matches!(stat_fields(id.pid), Some((_, st, _, start)) if start == id.start && st != 'Z' && st != 'X')
    }

    fn check_access(&self, pid: u32) -> Access {
        // SAFETY: señal 0 solo comprueba permisos, no envía nada.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        if rc == 0 {
            Access::Ok
        } else {
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ESRCH) => Access::Gone,
                _ => Access::Denied("permiso denegado".into()),
            }
        }
    }

    fn suspend(&self, id: &ProcId) -> Result<(), OpError> {
        signal(id, libc::SIGSTOP)
    }

    fn resume(&self, id: &ProcId) -> Result<(), OpError> {
        signal(id, libc::SIGCONT)
    }

    fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts> {
        pids.iter().filter_map(|p| thread_states(*p).map(|c| (*p, c))).collect()
    }

    fn memory(&self, pid: u32) -> Option<MemCounters> {
        let s = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let kb = |k: &str| {
            s.lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .map(|v| v * 1024)
        };
        Some(MemCounters {
            working_set: kb("VmRSS:")?,
            private: kb("RssAnon:").unwrap_or(0) + kb("VmSwap:").unwrap_or(0),
            // RssAnon = páginas anónimas residentes (privadas).
            private_ws: kb("RssAnon:"),
        })
    }

    fn can_trim(&self) -> bool {
        false
    }

    fn trim(&self, _id: &ProcId) -> bool {
        false
    }

    fn windows_of(&self, _pids: &[u32]) -> Vec<WindowRef> {
        vec![]
    }

    fn minimize(&self, _w: WindowRef) {}

    fn restore_focus(&self, _w: WindowRef) -> bool {
        false
    }

    fn responsive(&self, _w: WindowRef) -> Option<bool> {
        None
    }

    fn request_close(&self, pids: &[u32]) {
        for p in pids {
            // SAFETY: llamada al sistema sin punteros.
            unsafe {
                libc::kill(*p as i32, libc::SIGTERM);
            }
        }
    }

    fn foreground_pid(&self) -> Option<u32> {
        None
    }

    fn boot_time(&self) -> i64 {
        fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("btime ")).and_then(|l| l[6..].trim().parse().ok()))
            .unwrap_or(0)
    }

    fn cpu_time_ms(&self, id: &ProcId) -> Option<u64> {
        let s = fs::read_to_string(format!("/proc/{}/stat", id.pid)).ok()?;
        let rest: Vec<&str> = s[s.rfind(')')? + 2..].split_whitespace().collect();
        if rest.get(19)?.parse::<u64>().ok()? != id.start {
            return None;
        }
        let ticks: u64 = rest.get(11)?.parse::<u64>().ok()? + rest.get(12)?.parse::<u64>().ok()?;
        // SAFETY: consulta de configuración sin punteros.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        Some(ticks * 1000 / hz)
    }

    fn terminate(&self, id: &ProcId) -> Result<(), OpError> {
        signal(id, libc::SIGKILL)
    }
}
