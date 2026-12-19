//! Tarjeta simulada para las pruebas. **No** modela WDDM con fidelidad: ofrece los casos que el
//! controlador y el verificador deben distinguir. Sus informes llevan `simulated: true`.

use std::cell::RefCell;
use std::rc::Rc;

use nova_memory::gpu::{AdapterMem, Luid, ProcessAdapterMem};

use crate::experiment::Subject;
use crate::model::*;
use crate::pressure::{Control, GpuMemory, Observer, Op, Telemetry};
use crate::report::Recovery;
use crate::safety::StopReason;
use crate::{GB, MB};

/// A quién quita memoria la tarjeta cuando se llena.
#[derive(Clone, Copy, PartialEq)]
pub enum Evicts {
    Target,
    /// Solo una parte del proceso suspendido; el resto, del laboratorio.
    TargetUpTo(u64),
    Lab,
    Others,
}

pub struct World {
    pub now: u64,
    pub vram: u64,
    pub budget: u64,
    pub evicts: Evicts,
    pub target: ProcessAdapterMem,
    pub target_full: u64,
    pub others: u64,
    pub held: u64,
    pub lab_out: u64,
    pub ram: u64,
    pub running: bool,
    pub fail_at: Option<(u64, StopReason)>,
    pub release_fails: bool,
    pub blind_at: Option<u64>,
    pub interrupt_at: Option<(u64, StopReason)>,
    /// El proceso «libera» en vez de ser desplazado.
    pub target_frees: bool,
    pub hide_target: bool,
    pub suspend_fails: bool,
    pub corrupt: bool,
    pub releases: u32,
    pub resumes: u32,
}

#[derive(Clone)]
pub struct Sim(pub Rc<RefCell<World>>);

impl Sim {
    /// 8 GB de VRAM, 1 GB de otros programas y 2 GB del juego de prueba.
    pub fn new(evicts: Evicts) -> Self {
        Self(Rc::new(RefCell::new(World {
            now: 0,
            vram: 8 * GB,
            budget: 7 * GB,
            evicts,
            target: ProcessAdapterMem { dedicated: 2 * GB, shared: 10 * MB, committed: Some(2 * GB + 10 * MB) },
            target_full: 2 * GB,
            others: GB,
            held: 0,
            lab_out: 0,
            ram: 9 * GB,
            running: true,
            fail_at: None,
            release_fails: false,
            blind_at: None,
            interrupt_at: None,
            target_frees: false,
            hide_target: false,
            suspend_fails: false,
            corrupt: false,
            releases: 0,
            resumes: 0,
        })))
    }
    pub fn set(self, f: impl FnOnce(&mut World)) -> Self {
        f(&mut self.0.borrow_mut());
        self
    }
    pub fn info(&self) -> LabInfo {
        LabInfo {
            adapters: vec![AdapterInfo {
                index: 0,
                name: "GPU simulada".into(),
                luid: Luid { high: 0, low: 1 },
                vendor_id: 0,
                device_id: 0,
                dedicated_video_memory: self.0.borrow().vram,
                shared_system_memory: 8 * GB,
                driver: None,
                software: false,
            }],
            selected: Some(0),
            budget: None,
            memory: None,
            os: "simulado".into(),
            sources: Sources::default(),
        }
    }
}

impl World {
    /// Saca de la tarjeta hasta `n` bytes del proceso suspendido.
    fn evict_target(&mut self, n: u64) -> u64 {
        let n = n.min(self.target.dedicated);
        self.target.dedicated -= n;
        if self.target_frees {
            self.target.committed = self.target.committed.map(|c| c - n);
        } else {
            self.target.shared += n;
            self.ram -= n;
        }
        n
    }
}

impl GpuMemory for Sim {
    fn allocate(&mut self, bytes: u64) -> Result<(), StopReason> {
        let mut w = self.0.borrow_mut();
        if let Some((at, e)) = w.fail_at.clone() {
            if w.held + bytes > at {
                return Err(e);
            }
        }
        w.held += bytes;
        let used = w.target.dedicated + w.others + w.held - w.lab_out;
        let mut over = used.saturating_sub(w.vram);
        match w.evicts {
            Evicts::Target => over -= w.evict_target(over),
            Evicts::TargetUpTo(max) => {
                let left = max.saturating_sub(w.target_full - w.target.dedicated);
                over -= w.evict_target(over.min(left));
            }
            Evicts::Others => {
                let n = over.min(w.others);
                w.others -= n;
                over -= n;
            }
            Evicts::Lab => {}
        }
        w.lab_out += over;
        w.ram -= over;
        Ok(())
    }
    fn touch(&mut self) -> Result<(), StopReason> {
        Ok(())
    }
    fn release_all(&mut self) -> Result<(), StopReason> {
        let mut w = self.0.borrow_mut();
        w.releases += 1;
        if w.release_fails {
            return Err(StopReason::DeviceLost("prueba".into()));
        }
        w.ram += w.lab_out;
        (w.held, w.lab_out) = (0, 0);
        Ok(())
    }
    fn held(&self) -> u64 {
        self.0.borrow().held
    }
}

impl Telemetry for Sim {
    fn sample(&mut self, phase: Phase, experimental: u64) -> Sample {
        let mut w = self.0.borrow_mut();
        if w.running && w.resumes > 0 {
            let n = (w.target_full - w.target.dedicated).min(512 * MB);
            w.target.dedicated += n;
            w.target.shared = w.target.shared.saturating_sub(n);
        }
        let lab = ProcessAdapterMem { dedicated: w.held - w.lab_out, shared: w.lab_out, committed: Some(w.held) };
        let blind = w.blind_at.is_some_and(|t| w.now >= t);
        let seg = SegmentBudget { budget: w.budget, current_usage: w.held, ..Default::default() };
        Sample {
            t_ms: w.now,
            phase,
            adapter: (!blind).then(|| AdapterMem {
                dedicated: w.target.dedicated + w.others + lab.dedicated,
                shared: w.target.shared + lab.shared,
                committed: None,
            }),
            target: (!w.hide_target && !blind).then_some(w.target),
            lab: (!blind).then_some(lab),
            budget: Some(Budget { local: seg, non_local: SegmentBudget::default() }),
            experimental,
            ram_available: Some(w.ram),
            ram_total: Some(16 * GB),
            commit_available: Some(10 * GB),
            nvml_used: None,
        }
    }
}

impl Control for Sim {
    fn now_ms(&self) -> u64 {
        self.0.borrow().now
    }
    fn sleep(&mut self, ms: u64) {
        self.0.borrow_mut().now += ms;
    }
    fn interrupted(&self) -> Option<StopReason> {
        let w = self.0.borrow();
        w.interrupt_at.as_ref().filter(|(t, _)| w.now >= *t).map(|(_, r)| r.clone())
    }
}

impl Subject for Sim {
    fn suspend(&mut self) -> Result<(), String> {
        let mut w = self.0.borrow_mut();
        if w.suspend_fails {
            return Err("denegado".into());
        }
        w.running = false;
        Ok(())
    }
    fn resume(&mut self) -> Result<u64, String> {
        let mut w = self.0.borrow_mut();
        w.running = true;
        w.resumes += 1;
        Ok(3)
    }
    fn self_check(&mut self) -> Option<Recovery> {
        Some(Recovery { content_intact: Some(!self.0.borrow().corrupt), device_ok: Some(true), ..Default::default() })
    }
}

#[derive(Default)]
pub struct Log(pub Vec<Op>, pub usize);

impl Observer for Log {
    fn sample(&mut self, _: &Sample) {
        self.1 += 1;
    }
    fn op(&mut self, op: Op) {
        self.0.push(op);
    }
}
