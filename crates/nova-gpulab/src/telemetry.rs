//! Telemetría común: contadores de Windows por adaptador y proceso (PDH) y memoria del sistema.
//! Lo que exige una API gráfica (DXGI) o del fabricante (NVML) llega por [`Probe`].

use std::time::Instant;

use nova_memory::gpu::{self, Luid, ProcessAdapterMem};

use crate::model::{Budget, Phase, Sample};
use crate::pressure::Telemetry;

/// Lecturas propias del proceso del laboratorio.
pub trait Probe {
    fn budget(&self) -> Option<Budget>;
    fn nvml_used(&self) -> Option<u64>;
}

pub struct WindowsTelemetry<'a> {
    pub luid: Luid,
    pub lab_pid: u32,
    pub target_pids: Vec<u32>,
    pub probe: &'a dyn Probe,
    pub clock: Instant,
}

/// Suma de los contadores de varios procesos. `None` si ninguno aparece: no usan ese adaptador.
pub fn sum_processes(all: &std::collections::HashMap<u32, ProcessAdapterMem>, pids: &[u32]) -> Option<ProcessAdapterMem> {
    pids.iter().filter_map(|p| all.get(p)).copied().reduce(|a, b| ProcessAdapterMem {
        dedicated: a.dedicated + b.dedicated,
        shared: a.shared + b.shared,
        committed: a.committed.zip(b.committed).map(|(x, y)| x + y),
    })
}

impl Telemetry for WindowsTelemetry<'_> {
    fn sample(&mut self, phase: Phase, experimental: u64) -> Sample {
        let snap = gpu::adapter_snapshot(self.luid);
        let m = nova_memory::memory_only();
        Sample {
            t_ms: self.clock.elapsed().as_millis() as u64,
            phase,
            target: snap.as_ref().and_then(|s| sum_processes(&s.processes, &self.target_pids)),
            lab: snap.as_ref().map(|s| s.processes.get(&self.lab_pid).copied().unwrap_or_default()),
            adapter: snap.map(|s| s.adapter),
            budget: self.probe.budget(),
            experimental,
            ram_available: m.ram_available_bytes,
            ram_total: m.ram_total_bytes,
            commit_available: m.commit_limit_bytes.zip(m.commit_used_bytes).map(|(l, u)| l.saturating_sub(u)),
            nvml_used: self.probe.nvml_used(),
        }
    }
}
