//! Controlador de presión: pide VRAM propia poco a poco, la mantiene y **siempre** la suelta.

use serde::{Deserialize, Serialize};

use crate::model::{Phase, Sample};
use crate::safety::{Limits, SafetyController, StopReason};

/// Memoria de GPU **propia** del laboratorio.
pub trait GpuMemory {
    fn allocate(&mut self, bytes: u64) -> Result<(), StopReason>;
    /// Usa lo reservado, como haría un juego: memoria sin usar no compite por la tarjeta.
    fn touch(&mut self) -> Result<(), StopReason>;
    fn release_all(&mut self) -> Result<(), StopReason>;
    fn held(&self) -> u64;
}

pub trait Telemetry {
    fn sample(&mut self, phase: Phase, experimental: u64) -> Sample;
}

/// Reloj y cancelación, sustituibles en las pruebas.
pub trait Control {
    fn now_ms(&self) -> u64;
    fn sleep(&mut self, ms: u64);
    /// `Some`: hay que terminar ya.
    fn interrupted(&self) -> Option<StopReason>;
}

/// Operación registrada: todo lo que el laboratorio hace queda en el informe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    pub t_ms: u64,
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PressureOutcome {
    pub stop: StopReason,
    pub message: String,
    /// Máximo reservado a la vez.
    pub peak_bytes: u64,
    pub steps: u32,
    pub allocate_ms: u64,
    pub release_ms: u64,
    /// El laboratorio ya no tiene memoria reservada.
    pub released: bool,
}

/// Recibe cada muestra y cada operación según ocurren.
pub trait Observer {
    fn sample(&mut self, s: &Sample);
    fn op(&mut self, op: Op);
}

pub struct Pressure<'a> {
    pub limits: &'a Limits,
    pub vram_total: u64,
}

impl Pressure<'_> {
    /// Rampa → mantener → soltar. La liberación ocurre por cualquier camino de salida; si el
    /// proceso muere, Windows recupera su memoria igualmente.
    pub fn run(
        &self,
        baseline: Sample,
        gpu: &mut dyn GpuMemory,
        tel: &mut dyn Telemetry,
        ctl: &mut dyn Control,
        obs: &mut dyn Observer,
    ) -> PressureOutcome {
        let safety = SafetyController::new(self.limits, self.vram_total, baseline);
        let (mut peak, mut steps, mut allocate_ms) = (0u64, 0u32, 0u64);

        let mut stop = loop {
            if let Some(r) = ctl.interrupted() {
                break r;
            }
            let s = tel.sample(Phase::Ramp, gpu.held());
            obs.sample(&s);
            if let Err(r) = safety.before_step(&s, self.limits.step_bytes) {
                break r;
            }
            let t = ctl.now_ms();
            let r = gpu.allocate(self.limits.step_bytes).and_then(|()| gpu.touch());
            let took = ctl.now_ms().saturating_sub(t);
            obs.op(Op {
                t_ms: t,
                what: "ALLOCATE".into(),
                bytes: Some(self.limits.step_bytes),
                took_ms: Some(took),
                error: r.as_ref().err().map(StopReason::message),
            });
            if let Err(r) = r {
                break r;
            }
            steps += 1;
            allocate_ms += took;
            peak = peak.max(gpu.held());
            ctl.sleep(self.limits.step_interval_ms);
        };
        obs.op(Op { t_ms: ctl.now_ms(), what: "RAMP_END".into(), bytes: Some(gpu.held()), took_ms: None, error: Some(stop.message()) });

        // Solo se mantiene tras un límite previsto, y con las mismas comprobaciones.
        if stop.is_limit() && gpu.held() > 0 {
            let from = ctl.now_ms();
            while ctl.now_ms().saturating_sub(from) < self.limits.hold_ms {
                if let Some(r) = ctl.interrupted() {
                    stop = r;
                    break;
                }
                if let Err(r) = gpu.touch() {
                    stop = r;
                    break;
                }
                let s = tel.sample(Phase::Hold, gpu.held());
                obs.sample(&s);
                if let Err(r) = safety.check(&s) {
                    stop = r;
                    break;
                }
                ctl.sleep(self.limits.step_interval_ms);
            }
        }

        let t = ctl.now_ms();
        let held = gpu.held();
        let r = gpu.release_all();
        let release_ms = ctl.now_ms().saturating_sub(t);
        let released = r.is_ok() && gpu.held() == 0;
        obs.op(Op {
            t_ms: t,
            what: "RELEASE_ALL".into(),
            bytes: Some(held),
            took_ms: Some(release_ms),
            error: r.as_ref().err().map(StopReason::message),
        });
        if let Err(e) = r {
            stop = e;
        }
        PressureOutcome { message: stop.message(), stop, peak_bytes: peak, steps, allocate_ms, release_ms, released }
    }
}
