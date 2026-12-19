//! Datos del experimento. Todo lo opcional es `None` cuando no se pudo medir: nunca se estima.

use nova_memory::gpu::{AdapterMem, Luid, ProcessAdapterMem};
use serde::{Deserialize, Serialize};

/// Política del laboratorio. De fábrica, `DISABLED`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mode {
    /// No hace nada.
    #[default]
    Disabled,
    /// Solo mide.
    Passive,
    /// Reserva VRAM propia, poco a poco y con límites.
    Controlled,
}

impl Mode {
    pub fn key(self) -> &'static str {
        match self {
            Mode::Disabled => "DISABLED",
            Mode::Passive => "PASSIVE",
            Mode::Controlled => "CONTROLLED",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        [Mode::Disabled, Mode::Passive, Mode::Controlled].into_iter().find(|m| m.key().eq_ignore_ascii_case(k))
    }
}

/// Adaptador gráfico tal como lo describe DXGI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterInfo {
    pub index: u32,
    pub name: String,
    pub luid: Luid,
    pub vendor_id: u32,
    pub device_id: u32,
    /// `DedicatedVideoMemory`: VRAM física que Windows reparte.
    pub dedicated_video_memory: u64,
    /// `SharedSystemMemory`: RAM que la GPU puede llegar a usar.
    pub shared_system_memory: u64,
    /// Versión del controlador (`32.0.16.2147`).
    pub driver: Option<String>,
    /// Adaptador por software (WARP): no sirve para el experimento.
    pub software: bool,
}

/// `DXGI_QUERY_VIDEO_MEMORY_INFO` de un segmento. **Describe al proceso que pregunta**, no al
/// sistema ni a otro proceso.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentBudget {
    pub budget: u64,
    pub current_usage: u64,
    pub available_for_reservation: u64,
    pub current_reservation: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// Memoria de la tarjeta.
    pub local: SegmentBudget,
    /// RAM que usa la GPU.
    pub non_local: SegmentBudget,
}

/// Momento del experimento al que pertenece una muestra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    /// A: antes de suspender.
    Before,
    /// B: suspendido, sin presión.
    Suspended,
    /// C: el laboratorio va reservando.
    Ramp,
    /// C: mantiene lo reservado.
    Hold,
    /// D: el laboratorio soltó su memoria.
    Released,
    /// E: el proceso vuelve a ejecutarse.
    Resumed,
    /// Solo medir.
    Observe,
}

impl Phase {
    pub fn key(self) -> &'static str {
        match self {
            Phase::Before => "BEFORE",
            Phase::Suspended => "SUSPENDED",
            Phase::Ramp => "RAMP",
            Phase::Hold => "HOLD",
            Phase::Released => "RELEASED",
            Phase::Resumed => "RESUMED",
            Phase::Observe => "OBSERVE",
        }
    }
}

/// Una lectura. Las cifras por proceso son contadores de Windows, no una lista de asignaciones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub t_ms: u64,
    pub phase: Phase,
    /// Todo el adaptador, todos los procesos.
    pub adapter: Option<AdapterMem>,
    /// Proceso observado (juego de prueba).
    pub target: Option<ProcessAdapterMem>,
    /// El propio laboratorio.
    pub lab: Option<ProcessAdapterMem>,
    /// Presupuesto que Windows da al laboratorio (DXGI).
    pub budget: Option<Budget>,
    /// Memoria que el laboratorio tiene reservada ahora (lo que pidió, no lo que es residente).
    pub experimental: u64,
    pub ram_available: Option<u64>,
    pub ram_total: Option<u64>,
    /// Margen de memoria comprometida del sistema.
    pub commit_available: Option<u64>,
    /// Uso físico según NVIDIA (NVML): fuente independiente de Windows, solo como contraste.
    pub nvml_used: Option<u64>,
}

impl Sample {
    /// VRAM dedicada de los demás procesos (ni el observado ni el laboratorio).
    pub fn others_dedicated(&self) -> Option<u64> {
        let a = self.adapter?.dedicated;
        Some(a.saturating_sub(self.target.map_or(0, |t| t.dedicated)).saturating_sub(self.lab.map_or(0, |l| l.dedicated)))
    }
}

/// De dónde sale cada dato y qué falta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sources {
    pub dxgi: bool,
    pub pdh: bool,
    pub nvml: bool,
    /// Traza de DxgKrnl: exige administrador y NOVA no lo es. Siempre `false` (ver la documentación).
    pub etw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabInfo {
    pub adapters: Vec<AdapterInfo>,
    /// Adaptador elegido (el de más VRAM que no sea por software).
    pub selected: Option<u32>,
    /// Presupuesto que Windows da ahora a un proceso nuevo en ese adaptador.
    pub budget: Option<Budget>,
    pub memory: Option<AdapterMem>,
    pub os: String,
    pub sources: Sources,
}

impl LabInfo {
    pub fn adapter(&self) -> Option<&AdapterInfo> {
        self.adapters.iter().find(|a| Some(a.index) == self.selected)
    }
}

/// El adaptador del experimento: el de más VRAM dedicada que no sea por software.
pub fn pick_adapter(list: &[AdapterInfo]) -> Option<u32> {
    list.iter().filter(|a| !a.software && a.dedicated_video_memory > 0).max_by_key(|a| a.dedicated_video_memory).map(|a| a.index)
}
