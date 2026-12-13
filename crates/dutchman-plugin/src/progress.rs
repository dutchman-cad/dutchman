//! What the importer tells SolidCraft's operations panel while it converts. The bar only moves
//! forward, each report is a small step (a job has a budget of host calls), and the numbers are
//! the same on every SolidCraft: `control.progress` exists in `craft:plugin@0.1.0` and 0.2.0, and a host
//! that does not draw it ignores it.
use dutchman_core::{ProgressEvent, Stage};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Where the work starts and ends: reading the first file, then the parts, decoding, mapping the
/// history feature by feature, then the checks of the rebuilt history in SolidCraft. Whatever the
/// stage, the bar only moves on by 1% steps, so a whole import is at most about a hundred reports.
const PARTS_FROM: f32 = 0.05;
const PARTS_TO: f32 = 0.35;
/// Decoding the native file starts here; mapping the history takes the range after it.
const DECODE_AT: f32 = 0.08;
const MAP_FROM: f32 = 0.10;
const MAP_TO: f32 = 0.40;
const CHECKS_FROM: f32 = 0.40;
const CHECKS_TO: f32 = 0.90;
/// After this many parts (or checks) the bar is halfway through its range.
const PARTS_HALF: f32 = 8.0;
const CHECKS_HALF: f32 = 4.0;

#[derive(Debug, Default)]
pub(crate) struct Progress {
    parts: AtomicU32,
    checks: AtomicU32,
    /// A history timeline with a real feature count is running, so its own "feature k of n"
    /// reports stand in for the open-ended estimate per host check.
    timeline: AtomicBool,
    /// The last fraction sent, as bits; the bar never goes back.
    last: AtomicU32,
}

fn along(from: f32, to: f32, count: u32, half: f32) -> f32 {
    from + (to - from) * (1.0 - 1.0 / (1.0 + count as f32 / half))
}

/// `from` to `to`, `index` features of `total` in.
fn within(from: f32, to: f32, index: u64, total: u64) -> f32 {
    let done = (index.min(total) as f64 / total.max(1) as f64) as f32;
    (from + (to - from) * done).min(to)
}

impl Progress {
    /// A report to send, or none when it would not move the bar by a visible step (1%).
    fn step(&self, fraction: f32, message: String) -> Option<(f32, String)> {
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // One atomic step, so two callers can never report out of order. Non-negative floats
        // order the same as their bit patterns.
        let mut seen = self.last.load(Ordering::Relaxed);
        loop {
            if fraction < f32::from_bits(seen) + 0.01 {
                return None;
            }
            match self.last.compare_exchange_weak(
                seen,
                fraction.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some((fraction, message)),
                Err(now) => seen = now,
            }
        }
    }

    /// The main file is read; the parts of an assembly come next.
    pub(crate) fn file_read(&self) -> Option<(f32, String)> {
        self.step(PARTS_FROM, "Reading the design".into())
    }

    /// One more part of an assembly was read.
    pub(crate) fn part_read(&self) -> Option<(f32, String)> {
        let n = self.parts.fetch_add(1, Ordering::Relaxed) + 1;
        self.step(
            along(PARTS_FROM, PARTS_TO, n, PARTS_HALF),
            format!("Reading part {}", n + 1),
        )
    }

    /// Decoding of a native file starts.
    pub(crate) fn decoding(&self) -> Option<(f32, String)> {
        self.step(DECODE_AT, "Decoding the design".into())
    }

    /// History feature `index` (from 1) of `total` is being mapped to SolidCraft features.
    pub(crate) fn mapping(&self, index: u64, total: u64) -> Option<(f32, String)> {
        self.step(
            within(MAP_FROM, MAP_TO, index, total),
            format!("Mapping feature {index} of {total}"),
        )
    }

    /// History feature `index` (from 1) of `total` is being checked in SolidCraft.
    pub(crate) fn checking(&self, index: u64, total: u64) -> Option<(f32, String)> {
        self.step(
            within(CHECKS_FROM, CHECKS_TO, index, total),
            format!("Checking feature {index} of {total}"),
        )
    }

    /// What a conversion event from the core means for the bar, if anything.
    pub(crate) fn event(&self, event: &ProgressEvent) -> Option<(f32, String)> {
        let feature = event.running.as_ref().and_then(|r| r.feature.as_ref());
        match feature {
            Some(f) if f.index > 0 && f.total > 0 => {
                self.timeline.store(true, Ordering::Relaxed);
                if f.measured {
                    self.checking(f.index, f.total)
                } else {
                    self.mapping(f.index, f.total)
                }
            }
            _ => {
                self.timeline.store(false, Ordering::Relaxed);
                if event.stage == Stage::Decode {
                    self.decoding()
                } else {
                    None
                }
            }
        }
    }

    /// The history is about to be checked in SolidCraft once more. While a timeline with a real
    /// feature count runs, its "Checking feature k of n" says it better, so this stays quiet.
    pub(crate) fn check_started(&self) -> Option<(f32, String)> {
        if self.timeline.load(Ordering::Relaxed) {
            return None;
        }
        let n = self.checks.fetch_add(1, Ordering::Relaxed) + 1;
        self.step(
            along(CHECKS_FROM, CHECKS_TO, n, CHECKS_HALF),
            format!("Checking the history in SolidCraft ({n})"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(
        progress: &Progress,
        calls: usize,
        f: fn(&Progress) -> Option<(f32, String)>,
    ) -> Vec<f32> {
        (0..calls)
            .filter_map(|_| f(progress).map(|(x, _)| x))
            .collect()
    }

    #[test]
    fn parts_move_the_bar_forward_inside_their_range() {
        let progress = Progress::default();
        assert_eq!(progress.file_read().map(|r| r.0), Some(PARTS_FROM));
        let seen = all(&progress, 5000, Progress::part_read);
        assert!(seen.windows(2).all(|w| w[1] >= w[0] + 0.01));
        assert!(seen.iter().all(|f| (PARTS_FROM..=PARTS_TO).contains(f)));
        assert!(seen.len() > 5, "the bar must move per part, not stay put");
        assert!(
            seen.len() < 40,
            "a 5000-part assembly stays a few dozen host calls"
        );
    }

    #[test]
    fn checks_never_send_a_fraction_the_host_rejects_or_go_back() {
        let progress = Progress::default();
        progress.part_read();
        let seen = all(&progress, 100_000, Progress::check_started);
        assert!(seen
            .iter()
            .all(|f| f.is_finite() && (0.0..=1.0).contains(f)));
        assert!(seen.windows(2).all(|w| w[1] > w[0]));
        assert!(seen.iter().all(|f| (CHECKS_FROM..=CHECKS_TO).contains(f)));
        // Later phases never pull an earlier one back.
        assert!(progress.part_read().is_none());
        assert!(progress.file_read().is_none());
    }

    fn event(stage: Stage, feature: Option<(u64, u64, bool)>) -> ProgressEvent {
        ProgressEvent {
            stage,
            elapsed_ms: 0,
            designs_read: 0,
            designs_total: None,
            job: None,
            assembly: None,
            heartbeat: false,
            running: Some(dutchman_core::RunningStep {
                kind: dutchman_core::StepKind::Preparing,
                name: None,
                elapsed_ms: 0,
                usual_ms: 0,
                limit_ms: None,
                consequence: None,
                feature: feature.map(|(index, total, measured)| dutchman_core::FeatureStep {
                    index,
                    total,
                    name: None,
                    measured,
                }),
            }),
        }
    }

    #[test]
    fn decoding_is_reported_once_after_the_file_is_read() {
        let progress = Progress::default();
        assert_eq!(progress.file_read().map(|r| r.0), Some(PARTS_FROM));
        let first = progress.event(&event(Stage::Decode, None));
        assert_eq!(first, Some((DECODE_AT, "Decoding the design".into())));
        assert!(progress.event(&event(Stage::Decode, None)).is_none());
        assert!(progress.event(&event(Stage::Map, None)).is_none());
    }

    #[test]
    fn mapping_counts_features_inside_its_range() {
        let progress = Progress::default();
        progress.decoding();
        let mut seen = Vec::new();
        for k in 1..=10_000u64 {
            if let Some((fraction, message)) =
                progress.event(&event(Stage::Map, Some((k, 10_000, false))))
            {
                assert_eq!(message, format!("Mapping feature {k} of 10000"));
                seen.push(fraction);
            }
        }
        assert!(seen.windows(2).all(|w| w[1] >= w[0] + 0.01));
        assert!(seen.iter().all(|f| (MAP_FROM..=MAP_TO).contains(f)));
        assert!(
            seen.len() > 20 && seen.len() <= 100,
            "{} reports",
            seen.len()
        );
    }

    #[test]
    fn checking_counts_features_inside_its_range_and_hushes_the_estimate() {
        let progress = Progress::default();
        let mut seen = Vec::new();
        for k in 1..=10_000u64 {
            if let Some((fraction, message)) =
                progress.event(&event(Stage::Map, Some((k, 10_000, true))))
            {
                assert_eq!(message, format!("Checking feature {k} of 10000"));
                seen.push(fraction);
            }
            // Each host check inside the timeline adds nothing of its own.
            assert!(progress.check_started().is_none());
        }
        assert!(seen.windows(2).all(|w| w[1] >= w[0] + 0.01));
        assert!(seen.iter().all(|f| (CHECKS_FROM..=CHECKS_TO).contains(f)));
        assert!(
            seen.len() > 20 && seen.len() <= 100,
            "{} reports",
            seen.len()
        );
        // Mapping never pulls the bar back; once the timeline ends the estimate is back.
        assert!(progress.mapping(1, 10).is_none());
        progress.event(&event(Stage::Map, None));
        assert!(!progress.timeline.load(Ordering::Relaxed));
    }

    #[test]
    fn a_whole_part_import_stays_within_a_hundred_host_calls() {
        let progress = Progress::default();
        let mut calls = 0;
        let mut count = |r: Option<(f32, String)>| calls += usize::from(r.is_some());
        count(progress.file_read());
        count(progress.event(&event(Stage::Decode, None)));
        for k in 1..=10_000u64 {
            count(progress.event(&event(Stage::Map, Some((k, 10_000, false)))));
            if k % 10 == 0 {
                count(progress.event(&event(Stage::Map, Some((k, 10_000, true)))));
            }
        }
        count(progress.event(&event(Stage::Map, None)));
        for _ in 0..100 {
            count(progress.check_started());
        }
        // Writing and the last report are sent outside this type: two more, plus the first.
        assert!(calls + 3 <= 100, "{calls} reports");
    }

    #[test]
    fn bad_fractions_are_clamped() {
        let progress = Progress::default();
        assert_eq!(progress.step(f32::NAN, String::new()), None);
        assert_eq!(progress.step(7.0, "x".into()).map(|r| r.0), Some(1.0));
    }
}
