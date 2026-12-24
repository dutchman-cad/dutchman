//! Synthetic histories and hosts: transport speed must never choose a prefix.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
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
        if self.stop.load(Ordering::Relaxed) && timeout != Duration::MAX {
            return Err(self.reason.to_owned());
        }
        historical_profiles::tests::Measurement {
            tie: false,
            unavailable: false,
        }
        .evaluate(design, timeout, label)
    }
    fn run(&self, _: &[u8], _: &[Value], timeout: Duration, _: &str) -> Result<Vec<Value>, String> {
        std::thread::sleep(self.delay);
        if self.stop.load(Ordering::Relaxed) && timeout != Duration::MAX {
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
fn verification_limits_keep_the_design_and_do_not_poison_the_next_conversion() {
    let model = historical_profiles::tests::model();
    for (reason, said) in [
        ("SolidCraft timed out", "time limit: SolidCraft timed out"),
        (
            "History check stopped: the computer was running low on memory",
            "History check stopped: the computer was running low on memory",
        ),
    ] {
        let host = Arc::new(Host {
            delay: Duration::ZERO,
            stop: AtomicBool::new(true),
            reason,
        });
        let writer = SolidCraftWriter::new().evaluator(host.clone());
        for _ in 0..4 {
            let mut bytes = Vec::new();
            let mut report = Report::default();
            writer.write(&model, &mut bytes, &mut report).unwrap();
            assert!(!bytes.is_empty());
            assert!(report.verification_checks().last().unwrap()["reason"]
                .as_str()
                .unwrap()
                .contains(said));
            let previous = bytes.clone();
            bytes.clear();
            host.stop.store(false, Ordering::Relaxed);
            writer
                .write(&model, &mut bytes, &mut Report::default())
                .unwrap();
            assert_eq!(bytes, previous);
            host.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[test]
fn verification_timeout_settings_do_not_change_the_built_archive() {
    let model = historical_profiles::tests::model();
    let mut baseline = None;
    for timeout in [DEFAULT_TIMEOUT, Duration::ZERO] {
        let writer = SolidCraftWriter::new()
            .timeout(timeout)
            .evaluator(Arc::new(Host {
                delay: Duration::ZERO,
                stop: AtomicBool::new(false),
                reason: "unused",
            }));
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

#[derive(Debug)]
struct DeadlineHost {
    calls: std::sync::atomic::AtomicUsize,
    slow: bool,
}
impl SolidCraftEvaluator for DeadlineHost {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        historical_profiles::tests::Measurement {
            tie: true,
            unavailable: false,
        }
        .evaluate(design, timeout, label)
    }
    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        if timeout == Duration::MAX {
            return Err("no construction scripts expected".to_owned());
        }
        assert_eq!(label, "saved design checkpoints");
        let index = self.calls.fetch_add(1, Ordering::Relaxed);
        if self.slow && index == 1 {
            std::thread::sleep(timeout + Duration::from_millis(1));
            return Err("SolidCraft timed out during a checkpoint".to_owned());
        }
        Ok(commands
            .iter()
            .map(|_| serde_json::json!({"bodies":[],"timeline":[]}))
            .collect())
    }
}

/// A history of 70 steps that build bodies: more than one batch of checks holds.
fn many_steps() -> Model {
    let mut model = historical_profiles::tests::model();
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    // Repeated joins of the same square leave one 10 mm cube throughout.
    // Remove the historical-profile fixture's unused concentric circles.
    wire["model"]["sketches"][0]["profiles"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    wire["model"]["sketch_entities"]
        .as_array_mut()
        .unwrap()
        .retain(|entity| entity["geometry"]["kind"] != "circle");
    let base = wire["model"]["features"][1].clone();
    wire["model"]["features"]
        .as_array_mut()
        .unwrap()
        .truncate(2);
    for i in 3..=70 {
        let mut feature = base.clone();
        feature["definition"]["value"]["value"]["op"] = serde_json::json!("join");
        feature["id"] = serde_json::json!(format!("synthetic:model:feature#{i}"));
        feature["ordinal"] = serde_json::json!(i - 1);
        feature["name"] = serde_json::json!(format!("Synthetic block {i}"));
        wire["model"]["features"]
            .as_array_mut()
            .unwrap()
            .push(feature);
    }
    model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model
}

#[test]
fn a_deadline_mid_verification_preserves_bytes_and_previously_checked_features() {
    let model = many_steps();
    let mut baseline = None;
    for slow in [false, true] {
        let host = Arc::new(DeadlineHost {
            calls: std::sync::atomic::AtomicUsize::new(0),
            slow,
        });
        let writer = SolidCraftWriter::new()
            .evaluator(host)
            .opening_timeout(Duration::from_millis(500));
        let mut bytes = Vec::new();
        let mut report = Report::default();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        assert!(!bytes.is_empty());
        if let Some(expected) = &baseline {
            assert_eq!(&bytes, expected);
        } else {
            baseline = Some(bytes);
        }
        let evidence = report.verification_checks().last().unwrap();
        assert_eq!(evidence["kind"], "saved_design_replay");
        if slow {
            assert_eq!(evidence["status"], "incomplete");
            assert!(evidence["reason"].as_str().unwrap().contains("time limit"));
            let rows = evidence["features"].as_array().unwrap();
            assert!(rows.iter().take(64).all(|row| row["status"] == "checked"));
            assert!(rows
                .iter()
                .skip(64)
                .all(|row| row["status"] == "not_checked"));
            let unchecked = report.unchecked_steps().unwrap();
            assert_eq!(unchecked.count, rows.len() - 64);
            assert_eq!(unchecked.total, rows.len());
            assert_eq!(unchecked.limit, dutchman_core::CheckLimit::Time);
            assert!(report
                .outcome()
                .unwrap()
                .features
                .iter()
                .all(|f| f.status == FeatureStatus::Mapped));
        } else {
            assert_eq!(evidence["status"], "complete");
            assert_eq!(report.unchecked_steps(), None);
        }
    }
}

/// Opens every design whole, except the finished one, where one step fails. It never answers
/// about single steps in time.
#[derive(Debug)]
struct FailsWhenSaved {
    fails: bool,
}
impl SolidCraftEvaluator for FailsWhenSaved {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        let mut answer = historical_profiles::tests::Measurement {
            tie: true,
            unavailable: false,
        }
        .evaluate(design, timeout, label)?;
        if self.fails && label == "saved design opening" {
            answer["timeline"] = serde_json::json!([
                {"name": "Step 1"},
                {"name": "Step 2", "error": "no face there"},
                {"name": "Step 3", "error": "no body there", "suppressed": true},
            ]);
        }
        Ok(answer)
    }
    fn run(
        &self,
        _: &[u8],
        _: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        if label == "saved design checkpoints" {
            std::thread::sleep(timeout + Duration::from_millis(1));
        }
        Err("SolidCraft timed out during a checkpoint".to_owned())
    }
}

#[test]
fn a_step_that_fails_in_the_finished_design_makes_the_result_partial() {
    let model = historical_profiles::tests::model();
    let mut written = Vec::new();
    for fails in [false, true] {
        let writer = SolidCraftWriter::new()
            .evaluator(Arc::new(FailsWhenSaved { fails }))
            .opening_timeout(Duration::from_millis(500));
        let mut bytes = Vec::new();
        let mut report = Report::default();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        written.push(bytes);
        let found = report.failed_steps();
        let losses = report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some("verification/step-failed"))
            .count();
        if fails {
            // The suppressed step doesn't count, and running out of time on the single steps
            // can't hide the one that fails.
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].name, "Step 2");
            assert_eq!(found[0].reason, "no face there");
            assert_eq!(losses, 1);
            let why = report.incomplete_message().unwrap();
            assert_eq!(report.outcome().unwrap().check, Check::Partial(why));
        } else {
            assert!(found.is_empty(), "{found:?}");
            assert_eq!(losses, 0);
            assert_eq!(report.incomplete_message(), None);
        }
    }
    // Checking never changes what was written.
    assert_eq!(written[0], written[1]);
}

#[derive(Debug)]
struct UnavailableProof;
impl SolidCraftEvaluator for UnavailableProof {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Err("SolidCraft timed out while resolving a profile".to_owned())
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("SolidCraft timed out while resolving a profile".to_owned())
    }
}

#[test]
fn unavailable_proofs_do_not_discard_a_completed_fallback_archive() {
    let writer = SolidCraftWriter::new().evaluator(Arc::new(UnavailableProof));
    let mut bytes = Vec::new();
    let mut report = Report::default();
    writer
        .write(
            &historical_profiles::tests::model(),
            &mut bytes,
            &mut report,
        )
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    assert!(document["features"].is_array());
    let evidence = report.verification_checks().last().unwrap();
    assert_eq!(evidence["status"], "incomplete");
    assert!(evidence["reason"].as_str().unwrap().contains("time limit"));
}

/// Answers construction at once, and never the check of the saved design, whose starts it counts.
#[derive(Debug, Default)]
struct SlowOpening(std::sync::atomic::AtomicUsize);
impl SolidCraftEvaluator for SlowOpening {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if timeout != Duration::MAX {
            self.0.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(timeout);
            return Err("SolidCraft timed out".to_owned());
        }
        historical_profiles::tests::Measurement {
            tie: false,
            unavailable: false,
        }
        .evaluate(design, timeout, label)
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("synthetic host has no script transport".to_owned())
    }
}

#[test]
fn a_saved_design_that_opens_too_slowly_is_opened_once_and_stays_not_checked() {
    let host = Arc::new(SlowOpening::default());
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .opening_timeout(Duration::from_millis(30));
    let mut bytes = Vec::new();
    let mut report = Report::default();
    writer
        .write(
            &historical_profiles::tests::model(),
            &mut bytes,
            &mut report,
        )
        .unwrap();
    assert!(!bytes.is_empty());
    assert_eq!(host.0.load(Ordering::Relaxed), 1);
    let evidence = report.verification_checks().last().unwrap();
    assert_eq!(evidence["status"], "incomplete");
    assert_eq!(evidence["checked"], 0);
    let rows = evidence["features"].as_array().unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|row| row["status"] == "not_checked"));
    let steps = rows.len();
    assert_eq!(
        report.unchecked_step_message().unwrap(),
        format!(
            "{steps} of {steps} {} not checked: time limit.",
            if steps == 1 { "step" } else { "steps" }
        )
    );
    // The design may well be right: that isn't a partial result.
    assert_eq!(report.incomplete_message(), None);
    assert!(!matches!(
        report.outcome().unwrap().check,
        Check::Verified | Check::Differs(_)
    ));
}
/// What happens to the opening of the finished design.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Opening {
    InTime,
    TooSlow,
    Empty,
    /// The checks of the steps run out of time as well.
    AllTooSlow,
}

/// Builds every design, and notes the time it was given for each check of the finished one.
#[derive(Debug)]
struct NotesTime {
    opening: Opening,
    given: std::sync::Mutex<Vec<(String, Duration)>>,
}
impl SolidCraftEvaluator for NotesTime {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if label == "saved design opening" {
            let mut given = self.given.lock().unwrap();
            given.push((label.to_owned(), timeout));
            match self.opening {
                Opening::TooSlow | Opening::AllTooSlow => {
                    std::thread::sleep(timeout);
                    return Err("SolidCraft timed out".to_owned());
                }
                Opening::Empty => {
                    return Ok(serde_json::json!({"bodies":[],"timeline":[
                        {"name":"Body","error":"the check refuses the result"}]}));
                }
                Opening::InTime => {}
            }
        }
        historical_profiles::tests::Measurement {
            tie: true,
            unavailable: false,
        }
        .evaluate(design, timeout, label)
    }
    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        if label != "saved design checkpoints" {
            return Err("no construction scripts expected".to_owned());
        }
        let mut given = self.given.lock().unwrap();
        given.push((label.to_owned(), timeout));
        if self.opening == Opening::AllTooSlow {
            return Err("SolidCraft timed out".to_owned());
        }
        let answer = serde_json::json!({"bodies":[],"timeline":[]});
        Ok(vec![answer; commands.len()])
    }
}

#[test]
fn a_slow_opening_of_the_finished_design_takes_no_time_from_the_check_of_its_steps() {
    let model = many_steps();
    let allowance = Duration::from_secs(2);
    let mut written = Vec::new();
    for opening in [
        Opening::InTime,
        Opening::TooSlow,
        Opening::Empty,
        Opening::AllTooSlow,
    ] {
        let host = Arc::new(NotesTime {
            opening,
            given: std::sync::Mutex::default(),
        });
        let writer = SolidCraftWriter::new()
            .evaluator(host.clone())
            .opening_timeout(allowance);
        let mut bytes = Vec::new();
        let mut report = Report::default();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        written.push(bytes);
        let given = host.given.lock().unwrap();
        let openings = given
            .iter()
            .filter(|(label, _)| label == "saved design opening");
        assert_eq!(openings.count(), 1, "{given:?}");
        let steps = given
            .iter()
            .find(|(label, _)| label == "saved design checkpoints");
        let evidence = report.verification_checks().last().unwrap();
        let reason = evidence["reason"].as_str().unwrap_or_default();
        let slow = matches!(opening, Opening::TooSlow | Opening::AllTooSlow);
        assert_eq!(reason.contains("opens whole"), slow, "{reason}");
        let code = Some("verification/opening-not-confirmed");
        let mut losses = report.losses().iter();
        assert_eq!(losses.any(|loss| loss.code.as_deref() == code), slow);
        // A step that failed stays what the report says, and stops the check as before.
        assert_eq!(
            report.failed_steps().len(),
            usize::from(opening == Opening::Empty)
        );
        if opening == Opening::Empty {
            assert_eq!(evidence["status"], "incomplete");
            continue;
        }
        // With one shared time, an opening that ran out would have left nothing.
        assert!(steps.unwrap().1 * 4 > allowance * 3, "{given:?}");
        let all = opening != Opening::AllTooSlow;
        assert_eq!(evidence["not_checked"] == 0, all, "{evidence}");
        assert_eq!(report.unchecked_steps().is_none(), all);
        assert_eq!(
            reason.contains("its steps were checked"),
            slow && all,
            "{reason}"
        );
        let complete = opening == Opening::InTime;
        assert_eq!(evidence["status"] == "complete", complete);
        if !complete {
            assert!(!matches!(report.outcome().unwrap().check, Check::Verified));
        }
    }
    assert!(written.iter().all(|bytes| bytes == &written[0]));
}
