//! Límites y vigilancia. Se consulta **antes** de cada reserva y con cada muestra mientras se
//! mantiene la presión; ante la duda (telemetría perdida), se detiene.

use serde::{Deserialize, Serialize};

use crate::model::{AdapterInfo, Sample};
use crate::{human, GB, MB};

/// Límites del experimento. Los valores fuera de rango se rechazan ([`Limits::validate`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Memoria experimental máxima.
    pub max_bytes: u64,
    /// Cuánto se pide cada vez.
    pub step_bytes: u64,
    pub step_interval_ms: u64,
    /// Cuánto se mantiene la presión.
    pub hold_ms: u64,
    /// VRAM física que nunca se ocupa (todos los procesos). No se aplica con `allow_full_vram`.
    pub min_free_vram: u64,
    /// Distancia que se deja respecto al presupuesto que Windows da al laboratorio. No se aplica
    /// con `allow_full_vram`.
    pub budget_margin: u64,
    /// RAM libre mínima, contando con que lo desplazado acabará en la RAM.
    pub min_ram_available: u64,
    pub min_commit_available: u64,
    /// Pérdida de VRAM tolerada en los demás procesos (escritorio, navegador…).
    pub max_collateral: u64,
    /// Duración máxima de la presión completa.
    pub timeout_ms: u64,
    /// Permite pedir más VRAM de la que hay libre (hasta `max_over_free`). Es lo único que obliga a
    /// Windows a mover memoria, y también lo que llena la tarjeta: nunca se activa solo.
    ///
    /// El presupuesto no sirve de límite aquí: al llenarse la tarjeta, Windows lo recorta para
    /// dejar sitio a los demás procesos, también a los suspendidos (medido), así que quien lo
    /// respeta no desplaza a nadie.
    pub allow_full_vram: bool,
    /// Con `allow_full_vram`: cuánto se puede pedir por encima de lo que estaba libre al empezar.
    pub max_over_free: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 2 * GB,
            step_bytes: 128 * MB,
            step_interval_ms: 200,
            hold_ms: 3_000,
            min_free_vram: 768 * MB,
            budget_margin: 256 * MB,
            min_ram_available: 2 * GB,
            min_commit_available: 2 * GB,
            max_collateral: 384 * MB,
            timeout_ms: 30_000,
            allow_full_vram: false,
            max_over_free: 512 * MB,
        }
    }
}

/// Topes que ninguna configuración puede superar.
pub const MAX_TIMEOUT_MS: u64 = 120_000;
pub const MAX_STEP: u64 = 512 * MB;
pub const MIN_STEP: u64 = 16 * MB;
pub const MIN_FREE_VRAM: u64 = 256 * MB;
pub const MIN_BUDGET_MARGIN: u64 = 128 * MB;
pub const MIN_RAM: u64 = GB;
pub const MAX_OVER_FREE: u64 = 4 * GB;

impl Limits {
    /// Para pedir más VRAM de la que hay libre, hasta 1 GB por encima.
    pub fn full(a: &AdapterInfo) -> Self {
        Self {
            max_bytes: a.dedicated_video_memory / 10 * 9,
            step_bytes: 256 * MB,
            step_interval_ms: 150,
            allow_full_vram: true,
            max_over_free: GB,
            ..Default::default()
        }
    }

    pub fn validate(&self, adapter: Option<&AdapterInfo>) -> Result<(), String> {
        let range = |ok: bool, msg: String| if ok { Ok(()) } else { Err(msg) };
        range(
            (MIN_STEP..=MAX_STEP).contains(&self.step_bytes),
            format!("Cada reserva debe estar entre {} y {}.", human(MIN_STEP), human(MAX_STEP)),
        )?;
        range(self.max_bytes >= self.step_bytes, "El máximo debe ser al menos una reserva.".into())?;
        range(self.min_free_vram >= MIN_FREE_VRAM, format!("Deja libres al menos {} de VRAM.", human(MIN_FREE_VRAM)))?;
        range(
            self.budget_margin >= MIN_BUDGET_MARGIN,
            format!("El margen con el presupuesto debe ser de al menos {}.", human(MIN_BUDGET_MARGIN)),
        )?;
        range(
            self.min_ram_available >= MIN_RAM && self.min_commit_available >= MIN_RAM,
            format!("Deja libre al menos {} de RAM.", human(MIN_RAM)),
        )?;
        range((1_000..=MAX_TIMEOUT_MS).contains(&self.timeout_ms), "El tiempo máximo debe estar entre 1 y 120 segundos.".into())?;
        range(self.hold_ms <= self.timeout_ms, "Mantener la presión no puede durar más que el tiempo máximo.".into())?;
        range((20..=5_000).contains(&self.step_interval_ms), "El intervalo debe estar entre 20 ms y 5 segundos.".into())?;
        range(self.max_over_free <= MAX_OVER_FREE, format!("No se puede pasar de la VRAM libre en más de {}.", human(MAX_OVER_FREE)))?;
        if let Some(a) = adapter {
            let top = a.dedicated_video_memory / 10 * 9;
            range(self.max_bytes <= top, format!("El máximo en esta tarjeta es {} (90 % de su VRAM).", human(top)))?;
        }
        Ok(())
    }
}

/// Por qué terminó la presión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StopReason {
    /// Se alcanzó el máximo configurado.
    MaxReached,
    /// La siguiente reserva dejaría menos VRAM libre que el mínimo.
    VramFloor,
    /// La siguiente reserva se acercaría demasiado al presupuesto de Windows.
    BudgetMargin,
    /// Se pidió todo lo que se permitía por encima de la VRAM libre.
    OverFree,
    /// Windows ya está moviendo la memoria del propio laboratorio: insistir no aporta nada.
    LabDisplaced,
    RamLow,
    CommitLow,
    /// Otros programas están perdiendo VRAM.
    Collateral,
    Timeout,
    Cancelled,
    /// Se cerró el canal con quien pidió el experimento (NOVA Agent).
    ControlLost,
    TelemetryLost,
    AllocationFailed(String),
    /// Windows reinició el controlador o quitó el dispositivo.
    DeviceLost(String),
}

impl StopReason {
    /// Fin previsto: se puede mantener la presión y medir.
    pub fn is_limit(&self) -> bool {
        matches!(self, Self::MaxReached | Self::VramFloor | Self::BudgetMargin | Self::OverFree | Self::LabDisplaced)
    }
    pub fn is_error(&self) -> bool {
        matches!(self, Self::AllocationFailed(_) | Self::DeviceLost(_) | Self::TelemetryLost)
    }
    pub fn message(&self) -> String {
        match self {
            Self::MaxReached => "Se alcanzó la memoria experimental máxima.".into(),
            Self::VramFloor => "Se detuvo para respetar la VRAM libre mínima.".into(),
            Self::BudgetMargin => "Se detuvo antes de llegar al presupuesto que Windows da al laboratorio.".into(),
            Self::OverFree => "Se pidió todo lo permitido por encima de la VRAM que estaba libre.".into(),
            Self::LabDisplaced => "Windows empezó a mover la memoria del propio laboratorio.".into(),
            Self::RamLow => "Quedaba poca RAM libre.".into(),
            Self::CommitLow => "Quedaba poco margen de memoria comprometida.".into(),
            Self::Collateral => "Otros programas estaban perdiendo VRAM.".into(),
            Self::Timeout => "Se agotó el tiempo máximo.".into(),
            Self::Cancelled => "Se canceló el experimento.".into(),
            Self::ControlLost => "Se perdió la comunicación con NOVA Agent.".into(),
            Self::TelemetryLost => "Windows dejó de dar las mediciones de la GPU.".into(),
            Self::AllocationFailed(e) => format!("Falló una reserva de VRAM: {e}"),
            Self::DeviceLost(e) => format!("El controlador gráfico quitó el dispositivo: {e}"),
        }
    }
}

pub struct SafetyController<'a> {
    limits: &'a Limits,
    vram_total: u64,
    /// Muestra justo antes de presionar: referencia para el daño colateral y la RAM.
    baseline: Sample,
    started_ms: u64,
}

impl<'a> SafetyController<'a> {
    pub fn new(limits: &'a Limits, vram_total: u64, baseline: Sample) -> Self {
        Self { limits, vram_total, started_ms: baseline.t_ms, baseline }
    }

    /// Condiciones que detienen todo en cualquier momento.
    pub fn check(&self, s: &Sample) -> Result<(), StopReason> {
        if s.t_ms.saturating_sub(self.started_ms) >= self.limits.timeout_ms {
            return Err(StopReason::Timeout);
        }
        let (Some(_), Some(ram), Some(commit)) = (s.adapter, s.ram_available, s.commit_available) else {
            return Err(StopReason::TelemetryLost);
        };
        if ram < self.limits.min_ram_available {
            return Err(StopReason::RamLow);
        }
        if commit < self.limits.min_commit_available {
            return Err(StopReason::CommitLow);
        }
        if let (Some(before), Some(after)) = (self.baseline.others_dedicated(), s.others_dedicated()) {
            if before.saturating_sub(after) > self.limits.max_collateral {
                return Err(StopReason::Collateral);
            }
        }
        Ok(())
    }

    /// ¿Se puede pedir `step` más?
    pub fn before_step(&self, s: &Sample, step: u64) -> Result<(), StopReason> {
        self.check(s)?;
        if s.experimental + step > self.limits.max_bytes {
            return Err(StopReason::MaxReached);
        }
        // Memoria del laboratorio que Windows ya sacó de la tarjeta (con holgura de una reserva:
        // el contador puede ir una lectura por detrás).
        if let Some(lab) = s.lab {
            if s.experimental > lab.dedicated + 2 * self.limits.step_bytes {
                return Err(StopReason::LabDisplaced);
            }
        }
        let (Some(b), Some(a), Some(ram)) = (s.budget, s.adapter, s.ram_available) else {
            return Err(StopReason::TelemetryLost);
        };
        let free = self.vram_total.saturating_sub(a.dedicated);
        if !self.limits.allow_full_vram {
            if free < step + self.limits.min_free_vram {
                return Err(StopReason::VramFloor);
            }
            if b.local.current_usage + step + self.limits.budget_margin > b.local.budget {
                return Err(StopReason::BudgetMargin);
            }
            return Ok(());
        }
        let free_at_start = self.vram_total.saturating_sub(self.baseline.adapter.map_or(0, |a| a.dedicated));
        if s.experimental + step > free_at_start + self.limits.max_over_free {
            return Err(StopReason::OverFree);
        }
        // Lo que no quepa en la tarjeta irá a la RAM: se cuenta antes de pedirlo.
        if ram < self.limits.min_ram_available + step.saturating_sub(free) {
            return Err(StopReason::RamLow);
        }
        Ok(())
    }
}
