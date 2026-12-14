//! Synthetic histories and hosts: transport speed must never choose a prefix.
#![allow(clippy::unwrap_used)]
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Debug)]
struct Host {
    delay: Duration,
    stop: AtomicBool,
    reason: &'static str,
}
impl SolidCraftEvaluator for Host {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        std::thread::sleep(self.delay);
        if self.stop.load(Ordering::Relaxed) {
            return Err(self.reason.to_owned());
        }
        historical_profiles::tests::Measurement {
            tie: false,
            unavailable: false,
        }
        .evaluate(design, timeout, label)
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        std::thread::sleep(self.delay);
        if self.stop.load(Ordering::Relaxed) {
            return Err(self.reason.to_owned());
        }
        Err("synthetic host has no script transport".to_owned())
    }
}

#[test]
fn complete_design_bytes_do_not_depend_on_evaluator_speed() {
    let model = historical_profiles::tests::model();
    let mut baseline = None;
    for delay in [Duration::ZERO, Duration::from_millis(2)] {
        let writer = SolidCraftWriter::new().evaluator(Arc::new(Host {
            delay,
            stop: AtomicBool::new(false),
            reason: "unused",
        }));
        for _ in 0..8 {
            let mut bytes = Vec::new();
            writer
                .write(&model, &mut bytes, &mut Report::default())
                .unwrap();
            if let Some(expected) = &baseline {
                assert_eq!(&bytes, expected);
            } else {
                baseline = Some(bytes);
            }
        }
    }
}

#[test]
fn transport_and_memory_stops_write_nothing_and_do_not_poison_the_next_conversion() {
    let model = historical_profiles::tests::model();
    for reason in [
        "SolidCraft timed out",
        "History check stopped: the computer was running low on memory",
    ] {
        let host = Arc::new(Host {
            delay: Duration::ZERO,
            stop: AtomicBool::new(true),
            reason,
        });
        let writer = SolidCraftWriter::new().evaluator(host.clone());
        for _ in 0..4 {
            let mut bytes = Vec::new();
            let err = writer
                .write(&model, &mut bytes, &mut Report::default())
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
            assert!(bytes.is_empty());
            host.stop.store(false, Ordering::Relaxed);
            writer
                .write(&model, &mut bytes, &mut Report::default())
                .unwrap();
            assert!(!bytes.is_empty());
            host.stop.store(true, Ordering::Relaxed);
        }
    }
}
