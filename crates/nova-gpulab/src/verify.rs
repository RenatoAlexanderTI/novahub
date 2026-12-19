//! Verificador: ¿desplazó Windows la VRAM **del proceso observado**, y sirvió para algo?
//!
//! Una bajada global de VRAM no demuestra nada. Se exige, con mediciones del mismo adaptador:
//!
//! 1. que baje la dedicada del proceso observado, por encima del ruido medido;
//! 2. que su contenido siga existiendo (memoria asignada estable, o la compartida sube): si no,
//!    pudo liberarla él mismo;
//! 3. que la presión obligara a Windows a elegir (más demanda que VRAM libre): si no, la causa es
//!    otra;
//! 4. que el laboratorio obtuviera VRAM que antes no estaba libre.
//!
//! Si falta el punto 2 o el 3, el resultado es `INCONCLUSIVE`, no un éxito con matices.

use serde::{Deserialize, Serialize};

use crate::model::{Mode, Phase, Sample};
use crate::pressure::PressureOutcome;
use crate::{human, MB};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Success,
    Partial,
    NoEffect,
    Inconclusive,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// Medianas de una fase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhaseStats {
    pub phase: Phase,
    pub samples: usize,
    pub adapter_dedicated: Option<u64>,
    pub adapter_shared: Option<u64>,
    pub target_dedicated: Option<u64>,
    pub target_shared: Option<u64>,
    pub target_committed: Option<u64>,
    /// Diferencia entre la mayor y la menor lectura: ruido del contador en esa fase.
    pub target_jitter: u64,
    pub lab_dedicated: Option<u64>,
    pub lab_shared: Option<u64>,
    pub others_dedicated: Option<u64>,
    pub budget: Option<u64>,
    pub budget_usage: Option<u64>,
    pub ram_available: Option<u64>,
    pub nvml_used: Option<u64>,
}

fn median(mut v: Vec<u64>) -> Option<u64> {
    v.sort_unstable();
    v.get(v.len() / 2).copied()
}

/// Estadística de las muestras dadas (`phase` es la etiqueta del grupo).
pub fn stats(phase: Phase, samples: &[&Sample]) -> Option<PhaseStats> {
    if samples.is_empty() {
        return None;
    }
    let med = |f: &dyn Fn(&Sample) -> Option<u64>| median(samples.iter().filter_map(|s| f(s)).collect());
    let ded: Vec<u64> = samples.iter().filter_map(|s| s.target.map(|t| t.dedicated)).collect();
    Some(PhaseStats {
        phase,
        samples: samples.len(),
        adapter_dedicated: med(&|s| s.adapter.map(|a| a.dedicated)),
        adapter_shared: med(&|s| s.adapter.map(|a| a.shared)),
        target_dedicated: med(&|s| s.target.map(|t| t.dedicated)),
        target_shared: med(&|s| s.target.map(|t| t.shared)),
        target_committed: med(&|s| s.target.and_then(|t| t.committed)),
        target_jitter: ded.iter().max().copied().unwrap_or(0) - ded.iter().min().copied().unwrap_or(0),
        lab_dedicated: med(&|s| s.lab.map(|l| l.dedicated)),
        lab_shared: med(&|s| s.lab.map(|l| l.shared)),
        others_dedicated: med(&|s| s.others_dedicated()),
        budget: med(&|s| s.budget.map(|b| b.local.budget)),
        budget_usage: med(&|s| s.budget.map(|b| b.local.current_usage)),
        ram_available: med(&|s| s.ram_available),
        nvml_used: med(&|s| s.nvml_used),
    })
}

/// Muestras del final de la presión: cuánto quedó desplazado, no un valor suelto a mitad de rampa.
const PRESSURE_TAIL: usize = 4;

/// Las cinco fases del experimento (A–E). La C resume el final de la presión.
pub fn phases(samples: &[Sample]) -> Vec<PhaseStats> {
    let of = |p: Phase| samples.iter().filter(|s| s.phase == p).collect::<Vec<_>>();
    let pressure: Vec<&Sample> = samples.iter().filter(|s| matches!(s.phase, Phase::Ramp | Phase::Hold)).collect();
    let tail = &pressure[pressure.len().saturating_sub(PRESSURE_TAIL)..];
    let resumed = of(Phase::Resumed);
    let settled = &resumed[resumed.len().saturating_sub(PRESSURE_TAIL)..];
    [
        stats(Phase::Observe, &of(Phase::Observe)),
        stats(Phase::Before, &of(Phase::Before)),
        stats(Phase::Suspended, &of(Phase::Suspended)),
        stats(Phase::Hold, tail),
        stats(Phase::Released, &of(Phase::Released)),
        stats(Phase::Resumed, settled),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub outcome: Outcome,
    pub confidence: Confidence,
    pub reasons: Vec<String>,
    /// Dedicada que perdió el proceso observado durante la presión.
    pub displaced_bytes: Option<u64>,
    /// Sobre lo que tenía suspendido (0–1).
    pub displaced_ratio: Option<f64>,
    /// VRAM que obtuvo el laboratorio por encima de la que estaba libre.
    pub gained_bytes: Option<u64>,
    /// Dedicada que perdieron los demás programas.
    pub collateral_bytes: Option<u64>,
    /// VRAM del proceso observado que seguía fuera de la tarjeta al soltar la presión: la que
    /// encontraría libre otro juego.
    pub still_displaced_bytes: Option<u64>,
    /// La presión pidió más VRAM de la que había libre.
    pub demand_exceeded_free: bool,
    /// Desde la primera reserva hasta el 90 % de lo desplazado.
    pub reclaim_ms: Option<u64>,
}

impl Verdict {
    fn plain(outcome: Outcome, confidence: Confidence, reason: impl Into<String>) -> Self {
        Self {
            outcome,
            confidence,
            reasons: vec![reason.into()],
            displaced_bytes: None,
            displaced_ratio: None,
            gained_bytes: None,
            collateral_bytes: None,
            still_displaced_bytes: None,
            demand_exceeded_free: false,
            reclaim_ms: None,
        }
    }
}

/// Desde aquí se considera recuperada «la mayor parte».
const FULL_RATIO: f64 = 0.8;
/// Windows puede mover memoria un poco antes de llenar la tarjeta.
const NEAR_FULL: u64 = 256 * MB;

pub struct Evidence<'a> {
    pub mode: Mode,
    pub samples: &'a [Sample],
    pub pressure: Option<&'a PressureOutcome>,
    pub vram_total: u64,
    /// El proceso observado es el juego de prueba: se sabe exactamente qué reservó y no cambia.
    pub own_target: bool,
    /// Se observaba algún proceso.
    pub has_target: bool,
    /// Errores ajenos a la presión (no se pudo suspender, contenido dañado…).
    pub errors: &'a [String],
}

pub fn verify(e: &Evidence) -> Verdict {
    if let Some(first) = e.errors.first() {
        return Verdict::plain(Outcome::Error, Confidence::High, first.clone());
    }
    if e.mode != Mode::Controlled {
        return Verdict::plain(Outcome::Inconclusive, Confidence::High, "Solo se midió: sin presión no se puede concluir nada.");
    }
    let Some(p) = e.pressure else {
        return Verdict::plain(Outcome::Inconclusive, Confidence::High, "Se canceló antes de ejercer presión.");
    };
    if p.stop.is_error() {
        return Verdict::plain(Outcome::Error, Confidence::High, p.message.clone());
    }
    if !p.released {
        return Verdict::plain(Outcome::Error, Confidence::High, "El laboratorio no pudo soltar toda su memoria.");
    }

    if !e.has_target {
        return Verdict::plain(
            Outcome::Inconclusive,
            Confidence::High,
            "No se observaba ningún proceso: solo se midió la memoria del laboratorio.",
        );
    }

    let ph = phases(e.samples);
    let find = |x: Phase| ph.iter().find(|s| s.phase == x);
    let (Some(b), Some(c)) = (find(Phase::Suspended), find(Phase::Hold)) else {
        return Verdict::plain(Outcome::Inconclusive, Confidence::Low, "Faltan mediciones de alguna fase.");
    };
    let (Some(b_ded), Some(c_ded), Some(b_all)) = (b.target_dedicated, c.target_dedicated, b.adapter_dedicated) else {
        return Verdict::plain(
            Outcome::Inconclusive,
            Confidence::Low,
            "Windows no dio la VRAM del proceso observado: no se sabe de quién era la memoria desplazada.",
        );
    };
    if b_ded < 64 * MB {
        return Verdict::plain(Outcome::Inconclusive, Confidence::Medium, "El proceso observado apenas tenía VRAM en la tarjeta.");
    }

    let threshold = (32 * MB).max(b_ded / 20).max(2 * b.target_jitter);
    let displaced = b_ded.saturating_sub(c_ded);
    let ratio = displaced as f64 / b_ded as f64;
    let free_before = e.vram_total.saturating_sub(b_all);
    let exceeded = p.peak_bytes + NEAR_FULL > free_before;
    let gained = c.lab_dedicated.map(|l| l.saturating_sub(free_before));
    let collateral = b.others_dedicated.zip(c.others_dedicated).map(|(x, y)| x.saturating_sub(y));
    let still = find(Phase::Released).and_then(|d| d.target_dedicated).map(|d| b_ded.saturating_sub(d));

    let mut v = Verdict {
        outcome: Outcome::NoEffect,
        confidence: if e.own_target { Confidence::High } else { Confidence::Medium },
        reasons: vec![],
        displaced_bytes: Some(displaced),
        displaced_ratio: Some((ratio * 1000.0).round() / 1000.0),
        gained_bytes: gained,
        collateral_bytes: collateral,
        still_displaced_bytes: still,
        demand_exceeded_free: exceeded,
        reclaim_ms: None,
    };
    if let Some(x) = collateral.filter(|x| exceeded && *x > threshold) {
        v.reasons.push(format!("Los demás programas usaban {} menos de VRAM (puede ser su actividad normal).", human(x)));
    }

    if displaced < threshold {
        v.reasons.insert(
            0,
            if exceeded {
                "Windows no movió la memoria del proceso suspendido, aunque la presión llenó la tarjeta.".into()
            } else {
                "Quedaba VRAM libre, así que Windows no tuvo que mover nada. No indica qué haría con la tarjeta llena.".into()
            },
        );
        return v;
    }

    // ¿Sigue existiendo lo que salió de la tarjeta?
    let shared_rise = b.target_shared.zip(c.target_shared).map(|(x, y)| y.saturating_sub(x));
    let committed_drop = b.target_committed.zip(c.target_committed).map(|(x, y)| x.saturating_sub(y));
    let in_shared = shared_rise.is_some_and(|r| r * 2 >= displaced);
    let still_assigned = committed_drop.is_some_and(|d| d < threshold);
    if !in_shared && !still_assigned {
        v.outcome = Outcome::Inconclusive;
        v.confidence = Confidence::Low;
        v.reasons.insert(
            0,
            match committed_drop {
                Some(_) => "La memoria asignada también bajó: el proceso pudo liberarla él mismo.".into(),
                None => "Bajó la VRAM dedicada, pero no se sabe adónde fue su contenido.".into(),
            },
        );
        return v;
    }
    if !exceeded {
        v.outcome = Outcome::Inconclusive;
        v.confidence = Confidence::Low;
        v.reasons.insert(0, "La VRAM del proceso bajó aunque quedaba espacio libre: la causa no fue la presión.".into());
        return v;
    }

    v.reclaim_ms = reclaim_time(e.samples, b_ded, displaced);
    v.outcome = if ratio >= FULL_RATIO && gained.is_some_and(|g| g > 0) { Outcome::Success } else { Outcome::Partial };
    // «Alta» solo con el juego de prueba y las dos señales; con un proceso ajeno nunca pasa de media.
    v.confidence = match (e.own_target, in_shared && still_assigned) {
        (true, true) => Confidence::High,
        (false, false) => Confidence::Low,
        _ => Confidence::Medium,
    };
    v.reasons.insert(0, format!("Windows sacó de la tarjeta {} de {} del proceso suspendido.", human(displaced), human(b_ded)));
    if gained.is_none_or(|g| g == 0) {
        v.reasons.push("El laboratorio no llegó a obtener más VRAM de la que estaba libre.".into());
    }
    match still {
        Some(s) if s >= threshold => v.reasons.push(format!("Al soltar la presión, {} seguían fuera de la tarjeta.", human(s))),
        Some(_) => v.reasons.push("Al soltar la presión, Windows devolvió la memoria a la tarjeta.".into()),
        None => {}
    }
    v
}

fn reclaim_time(samples: &[Sample], before: u64, displaced: u64) -> Option<u64> {
    let start = samples.iter().find(|s| s.phase == Phase::Ramp)?.t_ms;
    let goal = before.saturating_sub(displaced / 10 * 9);
    let hit =
        samples.iter().filter(|s| matches!(s.phase, Phase::Ramp | Phase::Hold)).find(|s| s.target.is_some_and(|t| t.dedicated <= goal))?;
    Some(hit.t_ms - start)
}
