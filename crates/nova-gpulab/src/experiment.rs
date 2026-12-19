//! Orden del experimento: antes (A), suspendido (B), presión (C), liberado (D) y reanudado (E).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{LabInfo, Mode, Phase, Sample};
use crate::pressure::{Control, GpuMemory, Observer, Op, Pressure, PressureOutcome, Telemetry};
use crate::protocol::{LabRequest, Target};
use crate::report::{Recovery, Report};
use crate::verify::{phases, verify, Evidence};

/// Proceso observado que **pertenece al laboratorio** (el juego de prueba). Los procesos ajenos no
/// tienen `Subject`: solo se leen sus contadores.
pub trait Subject {
    fn suspend(&mut self) -> Result<(), String>;
    /// Milisegundos que tardó.
    fn resume(&mut self) -> Result<u64, String>;
    /// Lo que el propio proceso cuenta tras reanudarse (tiempos, contenido, dispositivo).
    fn self_check(&mut self) -> Option<Recovery>;
}

/// Duración de las fases sin presión.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub baseline_ms: u64,
    pub settle_ms: u64,
    pub recovery_ms: u64,
    pub interval_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        // La tarjeta tarda unos segundos en asentar su frecuencia: con una referencia más corta, los
        // fotogramas de antes salen hasta 20 veces más rápidos que los de después sin que pase nada.
        Self { baseline_ms: 6_000, settle_ms: 1_500, recovery_ms: 8_000, interval_ms: 200 }
    }
}

pub struct Lab<'a> {
    pub info: &'a LabInfo,
    pub request: &'a LabRequest,
    pub timing: Timing,
    pub simulated: bool,
}

/// Lo que el experimento usa de fuera.
pub struct Rig<'a> {
    pub gpu: &'a mut dyn GpuMemory,
    pub telemetry: &'a mut dyn Telemetry,
    pub control: &'a mut dyn Control,
}

struct Recorder<'a> {
    out: &'a mut dyn Observer,
    samples: Vec<Sample>,
    ops: Vec<Op>,
}

impl Observer for Recorder<'_> {
    fn sample(&mut self, s: &Sample) {
        self.out.sample(s);
        self.samples.push(s.clone());
    }
    fn op(&mut self, op: Op) {
        self.out.op(op.clone());
        self.ops.push(op);
    }
}

#[derive(Default)]
struct Findings {
    errors: Vec<String>,
    pressure: Option<PressureOutcome>,
    recovery: Option<Recovery>,
}

/// Mide durante `ms`. `false`: hay que terminar ya.
fn watch(rec: &mut Recorder, rig: &mut Rig, phase: Phase, ms: u64, every: u64) -> bool {
    let from = rig.control.now_ms();
    loop {
        if rig.control.interrupted().is_some() {
            return false;
        }
        rec.sample(&rig.telemetry.sample(phase, 0));
        if rig.control.now_ms().saturating_sub(from) >= ms {
            return true;
        }
        rig.control.sleep(every);
    }
}

impl Lab<'_> {
    /// Ejecuta el experimento completo. Pase lo que pase, al volver el laboratorio no tiene VRAM
    /// reservada y el juego de prueba no queda suspendido.
    pub fn run(&self, subject: Option<&mut dyn Subject>, mut rig: Rig, out: &mut dyn Observer) -> Report {
        let started_at_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let from = rig.control.now_ms();
        let mut rec = Recorder { out, samples: vec![], ops: vec![] };
        let mut f = Findings::default();
        let own_target = subject.is_some();

        match self.request.mode {
            Mode::Disabled => f.errors.push("El laboratorio está desactivado.".into()),
            Mode::Passive => {
                watch(&mut rec, &mut rig, Phase::Observe, self.request.observe_ms, self.timing.interval_ms);
            }
            Mode::Controlled => match self.request.limits.validate(self.info.adapter()) {
                Err(e) => f.errors.push(e),
                Ok(()) => self.controlled(subject, &mut rig, &mut rec, &mut f),
            },
        }

        let verdict = verify(&Evidence {
            mode: self.request.mode,
            samples: &rec.samples,
            pressure: f.pressure.as_ref(),
            vram_total: self.info.adapter().map_or(0, |a| a.dedicated_video_memory),
            own_target,
            has_target: self.request.target != Target::None,
            errors: &f.errors,
        });
        Report {
            schema: 1,
            id: format!("gpu-{started_at_ms}"),
            started_at_ms,
            duration_ms: rig.control.now_ms().saturating_sub(from),
            simulated: self.simulated,
            mode: self.request.mode,
            target: match &self.request.target {
                Target::None => "Ninguno".into(),
                Target::TestGame { .. } => "Juego de prueba del laboratorio".into(),
                Target::External { label, .. } => label.clone(),
            },
            os: self.info.os.clone(),
            adapter: self.info.adapter().cloned(),
            sources: self.info.sources.clone(),
            limits: self.request.limits.clone(),
            phases: phases(&rec.samples),
            pressure: f.pressure,
            recovery: f.recovery,
            verdict,
            errors: f.errors,
            ops: rec.ops,
            samples: rec.samples,
        }
    }

    fn controlled(&self, mut subject: Option<&mut dyn Subject>, rig: &mut Rig, rec: &mut Recorder, f: &mut Findings) {
        let t = self.timing;
        let note = |rec: &mut Recorder, at: u64, what: &str, took: Option<u64>, error: Option<String>| {
            rec.op(Op { t_ms: at, what: what.into(), bytes: None, took_ms: took, error });
        };
        if let Some(s) = subject.as_deref_mut() {
            if !watch(rec, rig, Phase::Before, t.baseline_ms, t.interval_ms) {
                return;
            }
            let at = rig.control.now_ms();
            let r = s.suspend();
            let took = rig.control.now_ms().saturating_sub(at);
            note(rec, at, "SUSPEND_TEST_GAME", Some(took), r.as_ref().err().cloned());
            if let Err(e) = r {
                f.errors.push(format!("No se pudo suspender el juego de prueba: {e}"));
                return;
            }
        }
        if watch(rec, rig, Phase::Suspended, t.settle_ms, t.interval_ms) {
            let baseline = rec.samples.last().cloned().unwrap_or_else(|| rig.telemetry.sample(Phase::Suspended, 0));
            let vram_total = self.info.adapter().map_or(0, |a| a.dedicated_video_memory);
            let p = Pressure { limits: &self.request.limits, vram_total };
            f.pressure = Some(p.run(baseline, rig.gpu, rig.telemetry, rig.control, rec));
            watch(rec, rig, Phase::Released, t.settle_ms, t.interval_ms);
        }
        // El juego de prueba se reanuda siempre, también tras cancelar.
        let Some(s) = subject else { return };
        let before = phases(&rec.samples).iter().find(|p| p.phase == Phase::Before).and_then(|p| p.target_dedicated);
        let now = rec.samples.iter().rev().find_map(|x| x.target).map(|x| x.dedicated);
        let missing = before.zip(now).map(|(b, n)| b.saturating_sub(n));
        let left = before.zip(missing).is_some_and(|(b, m)| m > b / 10);
        let at = rig.control.now_ms();
        let resumed = s.resume();
        note(rec, at, "RESUME_TEST_GAME", resumed.as_ref().ok().copied(), resumed.as_ref().err().cloned());
        let resume_ms = match resumed {
            Ok(ms) => ms,
            Err(e) => {
                f.errors.push(format!("No se pudo reanudar el juego de prueba: {e}"));
                return;
            }
        };
        let mut back = None;
        while rig.control.now_ms().saturating_sub(at) < t.recovery_ms {
            let x = rig.telemetry.sample(Phase::Resumed, 0);
            rec.sample(&x);
            if left && back.is_none() && before.zip(x.target).is_some_and(|(b, now)| now.dedicated >= b / 10 * 9) {
                back = Some(x.t_ms.saturating_sub(at));
            }
            // Con la VRAM de vuelta bastan dos segundos y medio para medir cómo rinde.
            let enough = (back.is_some() || !left) && rig.control.now_ms().saturating_sub(at) >= 2_500;
            if enough || rig.control.interrupted().is_some() {
                break;
            }
            rig.control.sleep(t.interval_ms);
        }
        let mut r = s.self_check().unwrap_or_default();
        r.resume_ms = Some(resume_ms);
        r.vram_back_ms = back;
        r.missing_at_resume = missing;
        if r.content_intact == Some(false) {
            f.errors.push("El contenido de la VRAM del juego de prueba cambió.".into());
        }
        if r.device_ok == Some(false) {
            f.errors.push("El juego de prueba perdió su dispositivo gráfico.".into());
        }
        f.recovery = Some(r);
    }
}
