//! Informes: JSON completo, muestras en CSV y un resumen acumulado con una línea por experimento.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{AdapterInfo, Mode, Phase, Sample, Sources};
use crate::pressure::{Op, PressureOutcome};
use crate::safety::Limits;
use crate::verify::{PhaseStats, Verdict};

/// Tiempos de los «fotogramas» del juego de prueba.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameStats {
    pub frames: u32,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl FrameStats {
    pub fn of(mut ms: Vec<f64>) -> Option<Self> {
        if ms.is_empty() {
            return None;
        }
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| (ms[((ms.len() - 1) as f64 * q).round() as usize] * 1000.0).round() / 1000.0;
        Some(Self { frames: ms.len() as u32, median_ms: at(0.5), p95_ms: at(0.95), max_ms: at(1.0) })
    }
}

/// Qué pasó al reanudar el proceso observado.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    pub resume_ms: Option<u64>,
    /// VRAM que le faltaba en la tarjeta en el momento de reanudarlo.
    pub missing_at_resume: Option<u64>,
    /// Hasta volver a tener en la tarjeta el 90 % de lo que tenía. `None`: no volvió en el plazo, o
    /// nunca salió (ver `missing_at_resume`).
    pub vram_back_ms: Option<u64>,
    pub frames_before: Option<FrameStats>,
    pub frames_first_second: Option<FrameStats>,
    pub frames_settled: Option<FrameStats>,
    /// El contenido de la VRAM es exactamente el de antes (leído de vuelta y comparado).
    pub content_intact: Option<bool>,
    /// El dispositivo gráfico del proceso sigue siendo válido.
    pub device_ok: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema: u32,
    pub id: String,
    /// Milisegundos Unix.
    pub started_at_ms: u64,
    pub duration_ms: u64,
    /// `true`: tarjeta simulada en una prueba. Nunca cuenta como medición.
    pub simulated: bool,
    pub mode: Mode,
    pub target: String,
    pub os: String,
    pub adapter: Option<AdapterInfo>,
    pub sources: Sources,
    pub limits: Limits,
    pub phases: Vec<PhaseStats>,
    pub pressure: Option<PressureOutcome>,
    pub recovery: Option<Recovery>,
    pub verdict: Verdict,
    pub errors: Vec<String>,
    pub ops: Vec<Op>,
    pub samples: Vec<Sample>,
}

impl Report {
    pub fn phase(&self, p: Phase) -> Option<&PhaseStats> {
        self.phases.iter().find(|s| s.phase == p)
    }
}

fn cell(v: Option<u64>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

/// Comillas solo cuando hacen falta.
fn text(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn key<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

const SAMPLE_COLUMNS: &str = "experiment,t_ms,phase,adapter_dedicated,adapter_shared,target_dedicated,target_shared,target_committed,lab_dedicated,lab_shared,experimental,budget,budget_usage,available_for_reservation,ram_available,commit_available,nvml_used";

pub fn samples_csv(r: &Report) -> String {
    let mut out = format!("{SAMPLE_COLUMNS}\n");
    for s in &r.samples {
        let b = s.budget.map(|b| b.local);
        out += &[
            text(&r.id),
            s.t_ms.to_string(),
            s.phase.key().into(),
            cell(s.adapter.map(|a| a.dedicated)),
            cell(s.adapter.map(|a| a.shared)),
            cell(s.target.map(|a| a.dedicated)),
            cell(s.target.map(|a| a.shared)),
            cell(s.target.and_then(|a| a.committed)),
            cell(s.lab.map(|a| a.dedicated)),
            cell(s.lab.map(|a| a.shared)),
            s.experimental.to_string(),
            cell(b.map(|b| b.budget)),
            cell(b.map(|b| b.current_usage)),
            cell(b.map(|b| b.available_for_reservation)),
            cell(s.ram_available),
            cell(s.commit_available),
            cell(s.nvml_used),
        ]
        .join(",");
        out.push('\n');
    }
    out
}

const SUMMARY_COLUMNS: &str = "experiment,started_at_ms,simulated,mode,target,gpu,driver,os,budget_initial,dedicated_initial,dedicated_pressure,dedicated_after,target_suspended,target_pressure,target_after,shared_initial,shared_pressure,ram_available_initial,ram_available_pressure,experimental_peak,reclaim_ms,release_ms,vram_back_ms,result,confidence,errors";

pub fn summary_row(r: &Report) -> String {
    let start = r.phase(Phase::Suspended).or(r.phase(Phase::Observe));
    let hold = r.phase(Phase::Hold);
    let after = r.phase(Phase::Released);
    [
        text(&r.id),
        r.started_at_ms.to_string(),
        r.simulated.to_string(),
        r.mode.key().into(),
        text(&r.target),
        text(r.adapter.as_ref().map_or("", |a| &a.name)),
        text(r.adapter.as_ref().and_then(|a| a.driver.as_deref()).unwrap_or("")),
        text(&r.os),
        cell(start.and_then(|s| s.budget)),
        cell(start.and_then(|s| s.adapter_dedicated)),
        cell(hold.and_then(|s| s.adapter_dedicated)),
        cell(after.and_then(|s| s.adapter_dedicated)),
        cell(start.and_then(|s| s.target_dedicated)),
        cell(hold.and_then(|s| s.target_dedicated)),
        cell(after.and_then(|s| s.target_dedicated)),
        cell(start.and_then(|s| s.adapter_shared)),
        cell(hold.and_then(|s| s.adapter_shared)),
        cell(start.and_then(|s| s.ram_available)),
        cell(hold.and_then(|s| s.ram_available)),
        cell(r.pressure.as_ref().map(|p| p.peak_bytes)),
        cell(r.verdict.reclaim_ms),
        cell(r.pressure.as_ref().map(|p| p.release_ms)),
        cell(r.recovery.as_ref().and_then(|x| x.vram_back_ms)),
        key(&r.verdict.outcome),
        key(&r.verdict.confidence),
        text(&r.errors.join(" | ")),
    ]
    .join(",")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub json: PathBuf,
    pub samples: PathBuf,
    pub summary: PathBuf,
}

/// Escribe `<id>.json` y `<id>.csv`, y añade una línea a `resumen.csv`.
pub fn save(r: &Report, dir: &Path) -> std::io::Result<Saved> {
    std::fs::create_dir_all(dir)?;
    let saved =
        Saved { json: dir.join(format!("{}.json", r.id)), samples: dir.join(format!("{}.csv", r.id)), summary: dir.join("resumen.csv") };
    std::fs::write(&saved.json, serde_json::to_vec_pretty(r)?)?;
    std::fs::write(&saved.samples, samples_csv(r))?;
    let new = !saved.summary.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&saved.summary)?;
    if new {
        writeln!(f, "{SUMMARY_COLUMNS}")?;
    }
    writeln!(f, "{}", summary_row(r))?;
    Ok(saved)
}

/// Último informe guardado en una carpeta (la fecha del experimento va en el nombre).
pub fn latest(dir: &Path) -> Option<Report> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("gpu-")))
        .collect();
    files.sort();
    files.iter().rev().find_map(|p| serde_json::from_slice(&std::fs::read(p).ok()?).ok())
}
