//! Conversación entre NOVA Agent y el proceso `nova-gpu-lab`: una línea JSON por mensaje en su
//! salida estándar. En la entrada, la línea `cancel` (o el cierre del canal) detiene el experimento.

use serde::{Deserialize, Serialize};

use crate::model::{Mode, Phase, Sample};
use crate::pressure::Op;
use crate::report::Report;
use crate::safety::Limits;

pub const CANCEL: &str = "cancel";
/// Nombre del ejecutable (sin extensión), junto a `nova-agent`.
pub const LAB_EXE: &str = "nova-gpu-lab";

/// Qué se observa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Target {
    /// Solo la tarjeta.
    None,
    /// Juego de prueba del propio laboratorio, con esta VRAM. Es el único proceso que el
    /// laboratorio suspende y reanuda.
    TestGame { bytes: u64 },
    /// Procesos ya existentes. Solo se leen sus contadores: el laboratorio no los suspende, no los
    /// reanuda y no abre sus recursos.
    External { pids: Vec<u32>, label: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabRequest {
    pub mode: Mode,
    pub target: Target,
    #[serde(default)]
    pub limits: Limits,
    /// Duración del modo pasivo.
    #[serde(default = "default_observe")]
    pub observe_ms: u64,
}

fn default_observe() -> u64 {
    10_000
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LabMessage {
    Phase { phase: Phase },
    Sample { sample: Sample },
    Op { op: Op },
    Finished { report: Box<Report> },
    Failed { message: String },
}
