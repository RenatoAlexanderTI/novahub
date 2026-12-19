//! Pruebas con la tarjeta **simulada**: comprueban decisiones, no lo que hace Windows.

use crate::experiment::{Lab, Rig, Timing};
use crate::model::*;
use crate::protocol::{LabMessage, LabRequest, Target};
use crate::report::{self, Report};
use crate::safety::{Limits, StopReason};
use crate::sim::{Evicts, Log, Sim};
use crate::verify::{Confidence, Outcome};
use crate::{GB, MB};

/// Límites que obligan a desplazar: piden más de los 5 GB libres de la tarjeta simulada.
fn full() -> Limits {
    Limits { max_bytes: 6 * GB + 512 * MB, step_bytes: 512 * MB, allow_full_vram: true, max_over_free: 2 * GB, ..Default::default() }
}

fn run_with(sim: &Sim, mode: Mode, limits: Limits) -> Report {
    let info = sim.info();
    let request = LabRequest { mode, target: Target::TestGame { bytes: 2 * GB }, limits, observe_ms: 1_000 };
    // Presión a partir de los 3 segundos: las pruebas de cancelación dependen de ello.
    let timing = Timing { baseline_ms: 1_500, ..Default::default() };
    let lab = Lab { info: &info, request: &request, timing, simulated: true };
    let (mut subject, mut gpu, mut tel, mut ctl) = (sim.clone(), sim.clone(), sim.clone(), sim.clone());
    let rig = Rig { gpu: &mut gpu, telemetry: &mut tel, control: &mut ctl };
    let mut log = Log::default();
    let r = lab.run(Some(&mut subject), rig, &mut log);
    assert_eq!((log.0.len(), log.1), (r.ops.len(), r.samples.len()), "todo lo observado está en el informe");
    r
}

fn run(sim: &Sim, limits: Limits) -> Report {
    run_with(sim, Mode::Controlled, limits)
}

fn stop(r: &Report) -> &StopReason {
    &r.pressure.as_ref().unwrap().stop
}

/// Lo que debe cumplirse siempre: nada reservado y el juego de prueba en marcha.
fn clean(sim: &Sim) {
    let w = sim.0.borrow();
    assert_eq!(w.held, 0, "quedó memoria experimental reservada");
    assert!(w.running, "el juego de prueba quedó suspendido");
}

#[test]
fn default_limits_stop_with_free_vram() {
    let sim = Sim::new(Evicts::Target).set(|w| w.others = 4 * GB);
    let r = run(&sim, Limits::default());
    assert_eq!(stop(&r), &StopReason::VramFloor);
    for s in &r.samples {
        assert!(8 * GB - s.adapter.unwrap().dedicated >= 768 * MB, "se pasó del mínimo libre");
    }
    assert_eq!(r.verdict.outcome, Outcome::NoEffect);
    assert!(!r.verdict.demand_exceeded_free);
    clean(&sim);
}

#[test]
fn never_goes_over_the_maximum() {
    let sim = Sim::new(Evicts::Target);
    let r = run(&sim, Limits { max_bytes: 300 * MB, ..Default::default() });
    assert_eq!(stop(&r), &StopReason::MaxReached);
    assert_eq!(r.pressure.unwrap().peak_bytes, 256 * MB);
    clean(&sim);
}

#[test]
fn most_of_the_target_displaced_is_success() {
    let sim = Sim::new(Evicts::Target);
    // 6,625 GB pedidos con 5 libres: salen de la tarjeta 1,625 de los 2 del proceso (81 %).
    let r = run(&sim, Limits { max_bytes: 6 * GB + 640 * MB, step_bytes: 128 * MB, ..full() });
    assert_eq!(r.verdict.outcome, Outcome::Success, "{:?}", r.verdict);
    assert_eq!(r.verdict.confidence, Confidence::High);
    assert!(r.verdict.gained_bytes.unwrap() > GB);
    assert!(r.verdict.still_displaced_bytes.unwrap() > GB);
    assert!(r.verdict.reclaim_ms.is_some());
    assert!(r.recovery.unwrap().vram_back_ms.is_some());
    clean(&sim);
}

#[test]
fn part_of_the_target_is_partial() {
    let sim = Sim::new(Evicts::TargetUpTo(512 * MB));
    let r = run(&sim, full());
    assert_eq!(r.verdict.outcome, Outcome::Partial);
    assert_eq!(r.verdict.displaced_bytes, Some(512 * MB));
    clean(&sim);
}

#[test]
fn moving_the_labs_own_memory_is_not_success() {
    let sim = Sim::new(Evicts::Lab);
    let r = run(&sim, Limits { step_bytes: 128 * MB, ..full() });
    assert_eq!(stop(&r), &StopReason::LabDisplaced);
    assert_eq!(r.verdict.outcome, Outcome::NoEffect);
    assert!(r.verdict.demand_exceeded_free);
    clean(&sim);
}

#[test]
fn taking_it_from_other_programs_stops_and_is_not_success() {
    let sim = Sim::new(Evicts::Others);
    let r = run(&sim, full());
    assert_eq!(stop(&r), &StopReason::Collateral);
    assert_eq!(r.verdict.outcome, Outcome::NoEffect);
    clean(&sim);
}

#[test]
fn memory_freed_by_the_process_is_inconclusive() {
    let sim = Sim::new(Evicts::Target).set(|w| w.target_frees = true);
    assert_eq!(run(&sim, full()).verdict.outcome, Outcome::Inconclusive);
    clean(&sim);
}

#[test]
fn unknown_owner_is_inconclusive() {
    let sim = Sim::new(Evicts::Target).set(|w| w.hide_target = true);
    assert_eq!(run(&sim, full()).verdict.outcome, Outcome::Inconclusive);
    clean(&sim);
}

#[test]
fn cancel_and_lost_agent_release_everything() {
    let cases =
        [(3_600, StopReason::Cancelled), (3_600, StopReason::ControlLost), (200, StopReason::Cancelled), (1_900, StopReason::Cancelled)];
    for (at, why) in cases {
        let sim = Sim::new(Evicts::Target).set(|w| w.interrupt_at = Some((at, why.clone())));
        let r = run(&sim, full());
        if at > 3_000 {
            assert_eq!(stop(&r), &why);
            assert!(r.pressure.as_ref().unwrap().released);
            assert!(r.pressure.as_ref().unwrap().peak_bytes > 0);
        } else {
            assert!(r.pressure.is_none(), "cancelado antes de presionar");
            assert_eq!(r.verdict.outcome, Outcome::Inconclusive);
        }
        clean(&sim);
    }
}

#[test]
fn errors_release_everything_and_are_not_retried() {
    for e in [StopReason::AllocationFailed("sin memoria".into()), StopReason::DeviceLost("reinicio".into())] {
        let sim = Sim::new(Evicts::Target).set(|w| w.fail_at = Some((GB, e.clone())));
        let r = run(&sim, full());
        assert_eq!(stop(&r), &e);
        assert_eq!(r.verdict.outcome, Outcome::Error);
        assert_eq!(r.ops.iter().filter(|o| o.what == "ALLOCATE" && o.error.is_some()).count(), 1);
        assert_eq!(sim.0.borrow().releases, 1);
        clean(&sim);
    }
}

#[test]
fn failing_to_release_is_an_error() {
    let sim = Sim::new(Evicts::Target).set(|w| w.release_fails = true);
    let r = run(&sim, full());
    assert!(!r.pressure.as_ref().unwrap().released);
    assert_eq!(r.verdict.outcome, Outcome::Error);
    assert!(sim.0.borrow().running);
}

#[test]
fn low_ram_lost_telemetry_and_timeout_stop() {
    let sim = Sim::new(Evicts::Target).set(|w| w.ram = 3 * GB);
    assert_eq!(stop(&run(&sim, full())), &StopReason::RamLow);
    assert!(sim.0.borrow().ram >= 2 * GB, "se pasó del mínimo de RAM");
    clean(&sim);
    let sim = Sim::new(Evicts::Target).set(|w| w.blind_at = Some(3_800));
    assert_eq!(stop(&run(&sim, full())), &StopReason::TelemetryLost);
    clean(&sim);
    let sim = Sim::new(Evicts::Target);
    let r = run(&sim, Limits { timeout_ms: 1_000, hold_ms: 1_000, step_interval_ms: 400, ..full() });
    assert_eq!(stop(&r), &StopReason::Timeout);
    clean(&sim);
}

#[test]
fn budget_margin_is_respected() {
    // Windows recorta el presupuesto: se respeta aunque quede VRAM libre.
    let sim = Sim::new(Evicts::Target).set(|w| w.budget = 2 * GB);
    let r = run(&sim, Limits { max_bytes: 4 * GB, ..Default::default() });
    assert_eq!(stop(&r), &StopReason::BudgetMargin);
    assert!(r.pressure.unwrap().peak_bytes + 256 * MB <= 2 * GB);
}

#[test]
fn full_vram_mode_stops_at_the_agreed_excess() {
    let sim = Sim::new(Evicts::Target).set(|w| w.budget = 2 * GB);
    let r = run(&sim, Limits { max_over_free: 512 * MB, ..full() });
    assert_eq!(stop(&r), &StopReason::OverFree);
    assert_eq!(r.pressure.as_ref().unwrap().peak_bytes, 5 * GB + 512 * MB);
    assert_eq!(r.verdict.displaced_bytes, Some(512 * MB));
    clean(&sim);
}

#[test]
fn passive_and_disabled_reserve_nothing() {
    let sim = Sim::new(Evicts::Target);
    let r = run_with(&sim, Mode::Passive, Limits::default());
    assert!(r.pressure.is_none() && !r.samples.is_empty());
    assert!(r.samples.iter().all(|s| s.experimental == 0 && s.phase == Phase::Observe));
    assert_eq!(r.verdict.outcome, Outcome::Inconclusive);
    let r = run_with(&sim, Mode::Disabled, Limits::default());
    assert!(r.samples.is_empty());
    assert_eq!(r.verdict.outcome, Outcome::Error);
    assert_eq!(sim.0.borrow().releases, 0);
}

#[test]
fn a_test_game_that_cannot_be_suspended_stops_before_any_pressure() {
    let sim = Sim::new(Evicts::Target).set(|w| w.suspend_fails = true);
    let r = run(&sim, full());
    assert!(r.pressure.is_none());
    assert_eq!(r.verdict.outcome, Outcome::Error);
    clean(&sim);
}

#[test]
fn damaged_content_overrides_any_success() {
    let sim = Sim::new(Evicts::Target).set(|w| w.corrupt = true);
    assert_eq!(run(&sim, full()).verdict.outcome, Outcome::Error);
}

#[test]
fn limits_out_of_range_are_rejected() {
    let info = Sim::new(Evicts::Target).info();
    let a = info.adapter();
    assert!(Limits::default().validate(a).is_ok());
    for bad in [
        Limits { max_bytes: 100 * GB, ..Default::default() },
        Limits { step_bytes: GB, ..Default::default() },
        Limits { step_bytes: 0, ..Default::default() },
        Limits { min_free_vram: 0, ..Default::default() },
        Limits { budget_margin: 0, ..Default::default() },
        Limits { min_ram_available: 0, ..Default::default() },
        Limits { timeout_ms: 600_000, ..Default::default() },
        Limits { step_interval_ms: 0, ..Default::default() },
        Limits { max_over_free: 100 * GB, ..Default::default() },
    ] {
        assert!(bad.validate(a).is_err(), "{bad:?}");
    }
    assert!(Limits::full(a.unwrap()).validate(a).is_ok());
    assert!(!Limits::default().allow_full_vram);
    assert_eq!(Mode::default(), Mode::Disabled);
}

#[test]
fn the_adapter_with_most_vram_is_chosen_never_software() {
    let base = Sim::new(Evicts::Target).info().adapters.remove(0);
    let list = vec![
        AdapterInfo { index: 0, dedicated_video_memory: 128 * MB, ..base.clone() },
        AdapterInfo { index: 1, dedicated_video_memory: 8 * GB, ..base.clone() },
        AdapterInfo { index: 2, dedicated_video_memory: 64 * GB, software: true, ..base },
    ];
    assert_eq!(pick_adapter(&list), Some(1));
    assert_eq!(pick_adapter(&list[2..]), None);
}

#[test]
fn reports_round_trip_and_csv_lines_up() {
    let sim = Sim::new(Evicts::Target);
    let r = run(&sim, full());
    assert!(r.simulated);
    let line = serde_json::to_string(&LabMessage::Finished { report: Box::new(r.clone()) }).unwrap();
    assert!(!line.contains('\n'));
    assert_eq!(serde_json::from_str::<LabMessage>(&line).unwrap(), LabMessage::Finished { report: Box::new(r.clone()) });

    let dir = tempfile::tempdir().unwrap();
    let saved = report::save(&r, dir.path()).unwrap();
    report::save(&r, dir.path()).unwrap();
    for (f, rows) in [(&saved.samples, r.samples.len() + 1), (&saved.summary, 3)] {
        let csv = std::fs::read_to_string(f).unwrap();
        let cols: Vec<usize> = csv.lines().map(|l| l.split(',').count()).collect();
        assert_eq!(cols.len(), rows);
        assert!(cols.iter().all(|c| *c == cols[0]), "{}: {cols:?}", f.display());
    }
    assert_eq!(report::latest(dir.path()), Some(r));
}

#[test]
fn unknown_limit_names_are_rejected() {
    assert!(serde_json::from_str::<Limits>(r#"{"max_bytes": 268435456}"#).is_ok());
    assert!(serde_json::from_str::<Limits>(r#"{"max_byte": 1}"#).is_err());
}
