//! Reproducción con datos reales: muestras de `nova-qr-lab suspend-diag` tomadas en Windows con
//! Marvel's Spider-Man: Miles Morales (2 intentos). No ejecuta el juego: aplica el evaluador de la
//! excepción a lo que Windows informó en esas pruebas. Que esto pase **no** prueba que el juego sea
//! compatible; prueba que el evaluador acepta el patrón medido y rechaza sus variaciones.

use std::collections::HashMap;

use nova_restore::kernel_wait::{evaluate, PreThread, Sample};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    source: String,
    tree: Vec<u32>,
    pre: Vec<PreThread>,
    samples: Vec<Sample>,
}

fn cases() -> Vec<Case> {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/spiderman-kernel-wait.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn pre_map(c: &Case) -> HashMap<u32, PreThread> {
    c.pre.iter().map(|p| (p.tid, p.clone())).collect()
}

#[test]
fn real_spiderman_pattern_is_accepted_with_exactly_the_two_crs_handler_threads() {
    for c in cases() {
        let pending = evaluate(&pre_map(&c), &c.tree, &c.samples).unwrap_or_else(|e| panic!("{}: {e:?}", c.source));
        let mut tids: Vec<u32> = pending.iter().map(|p| p.tid).collect();
        tids.sort();
        assert_eq!(tids, vec![16056, 23652], "{}", c.source);
        assert!(pending
            .iter()
            .all(|p| p.pid == 4868 && p.wait_reason_name == "Executive" && p.suspend_count == 1 && p.suspend_count_before == 0));
    }
}

#[test]
fn real_pattern_with_any_activity_is_rejected() {
    for c in cases() {
        let pre = pre_map(&c);
        for (i, expect) in ["USER_CPU", "KERNEL_CPU", "CONTEXT_SWITCHES"].iter().enumerate() {
            let mut s = c.samples.clone();
            let t = &mut s.last_mut().unwrap().threads.iter_mut().find(|t| t.detail.tid == 23652).unwrap().detail;
            match i {
                0 => t.user_time += 1,
                1 => t.kernel_time += 1,
                _ => t.context_switches += 1,
            }
            assert_eq!(evaluate(&pre, &c.tree, &s).unwrap_err().code, *expect, "{}", c.source);
        }
    }
}

#[test]
fn real_pattern_without_the_counter_or_with_one_reading_is_rejected() {
    for c in cases() {
        let pre = pre_map(&c);
        let mut s = c.samples.clone();
        for x in s.iter_mut() {
            x.threads.iter_mut().filter(|t| t.detail.tid == 16056).for_each(|t| t.suspend_count = None);
        }
        let e = evaluate(&pre, &c.tree, &s).unwrap_err();
        assert!(e.inconclusive && e.code == "COUNT_UNREADABLE");
        assert_eq!(evaluate(&pre, &c.tree, &c.samples[..1]).unwrap_err().code, "TOO_FEW_SAMPLES");
    }
}
