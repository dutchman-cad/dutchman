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
    // A host's words for running out of time are replaced: they can name a file.
    for (reason, said) in [
        ("SolidCraft timed out", "SolidCraft ran out of time after "),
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
        // Two processes check at once, so the order of the calls says nothing: the second batch
        // is the one that isn't full. It rolls to each step and inspects the design there.
        if self.slow && commands.len() < 2 * 64 {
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
    *model.ir = crate::testing::design::legacy::from_value(wire).unwrap();
    model
}

#[test]
fn a_deadline_mid_verification_preserves_bytes_and_previously_checked_features() {
    let model = many_steps();
    let mut baseline = None;
    for slow in [false, true] {
        let host = Arc::new(DeadlineHost { slow });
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
    // Whatever the proofs would have decided was left open for time, and says so.
    let late: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("verification/out-of-time"))
        .collect();
    assert_eq!(late.len(), 1);
    assert!(late[0].detail.contains("SolidCraft ran out of time after "));
    assert!(!matches!(
        report.outcome().unwrap().check,
        Check::Verified | Check::Differs(_)
    ));
}

/// Answers construction at once, and never the check of the saved design, whose starts it counts.
#[derive(Debug, Default)]
struct SlowOpening(std::sync::atomic::AtomicUsize);
impl SolidCraftEvaluator for SlowOpening {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if timeout != Duration::MAX {
            self.0.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(timeout);
            return Err(evaluator::ran_out(timeout));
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
    let said = report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some("verification/incomplete"))
        .unwrap();
    assert!(
        said.detail.contains("SolidCraft ran out of time after ")
            && said
                .detail
                .contains("on a faster or less busy computer it may convert")
            && !said.detail.contains("not supported"),
        "{}",
        said.detail
    );
    assert!(!matches!(
        report.outcome().unwrap().check,
        Check::Verified | Check::Differs(_)
    ));
}

#[test]
fn a_part_left_closed_for_memory_is_not_reported_as_out_of_time() {
    let budget = Duration::from_secs(120);
    assert_eq!(
        part_left_closed(true, budget, "no memory left"),
        "no memory left"
    );
    assert_eq!(
        part_left_closed(false, budget, "no memory left"),
        evaluator::ran_out(budget)
    );
}

/// Opens every design whole and notes what it was asked for.
#[derive(Debug)]
struct NotesOpenings {
    alike: bool,
    asked: std::sync::Mutex<Vec<String>>,
}
impl SolidCraftEvaluator for NotesOpenings {
    fn answers_alike(&self, _: &[u8]) -> bool {
        self.alike
    }
    fn evaluate(&self, design: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        self.asked.lock().unwrap().push(label.to_owned());
        if design == b"changed" {
            return Err("no design".to_owned());
        }
        Ok(serde_json::json!({
            "bodies": [{"volume_mm3": 1000.0, "area_mm2": 600.0, "faces": 6,
                "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}],
            "timeline": [],
            "total": {"faces": 6}
        }))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("synthetic host has no script transport".to_owned())
    }
}

#[test]
fn a_finished_design_is_opened_once_where_the_same_bytes_give_the_same_answer() {
    let model = historical_profiles::tests::model();
    let mut checks = Vec::new();
    for alike in [false, true] {
        let (design, again): (&[u8], _) = (b"history", !alike);
        let host = Arc::new(NotesOpenings {
            alike,
            asked: std::sync::Mutex::default(),
        });
        let writer = SolidCraftWriter::new().evaluator(host.clone());
        let answer = host.evaluate(design, DEFAULT_TIMEOUT, "opening").unwrap();
        let built = written_verification::LastOpening::default();
        built.keep(design, answer);
        let mut report = Report::default();
        writer.verify_written(&model, design, &built, &mut report, None);
        let asked = host.asked.lock().unwrap().clone();
        assert_eq!(
            asked.iter().any(|label| label == "saved design opening"),
            again,
            "{asked:?}"
        );
        let mut check = report.verification_checks().last().unwrap().clone();
        let opening = check.as_object_mut().unwrap().remove("opening").unwrap();
        assert_eq!(opening, if again { "own" } else { "from_build" });
        checks.push(check);
        // A file that holds other bytes than the ones given out is opened anew.
        writer.check_again(&model, b"changed", &mut Report::default(), None);
        let asked = host.asked.lock().unwrap();
        assert_eq!(asked.last().unwrap(), "saved design opening");
    }
    // The evidence stays the same.
    assert!(checks.iter().all(|check| check == &checks[0]), "{checks:?}");
}

#[test]
fn an_opening_answers_only_for_its_own_bytes_and_only_once() {
    let last = written_verification::LastOpening::default();
    last.keep(b"design", serde_json::json!({"bodies": []}));
    assert_eq!(last.of(b"other design"), None);
    last.keep(b"design", serde_json::json!({"bodies": []}));
    assert!(last.of(b"design").is_some());
    assert_eq!(last.of(b"design"), None);
}

#[test]
fn the_picture_changes_nothing_of_an_answer_for_the_same_design() {
    let answer = || serde_json::json!({"bodies": []});
    let built = |same| {
        Some(written_verification::Built {
            answer: answer(),
            same,
            took: Duration::ZERO,
        })
    };
    let last = written_verification::LastOpening::default();
    last.keep(b"design", answer());
    last.picture_added(b"design", b"pictured");
    assert_eq!(last.of(b"pictured"), built(false));
    last.keep(b"design", answer());
    last.picture_added(b"design", b"pictured");
    assert_eq!(last.of(b"design"), built(true));
    // The picture of another design, and one from before the last answer, say nothing.
    last.keep(b"design", answer());
    last.picture_added(b"other", b"pictured");
    assert_eq!(last.of(b"pictured"), None);
}

/// What another computer sees when it opens the finished design.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Elsewhere {
    TooSlow,
    Same,
    Empty,
}

/// Opens every design whole while it is built, and answers about single steps. It notes the
/// time it was given for each check of the finished design.
#[derive(Debug)]
struct OpensElsewhere {
    alike: bool,
    elsewhere: Elsewhere,
    given: std::sync::Mutex<Vec<(String, Duration)>>,
}
impl OpensElsewhere {
    fn new(alike: bool, elsewhere: Elsewhere) -> Arc<Self> {
        Arc::new(Self {
            alike,
            elsewhere,
            given: std::sync::Mutex::default(),
        })
    }
    fn given(&self, label: &str) -> Vec<Duration> {
        let given = self.given.lock().unwrap();
        let rows = given.iter().filter(|(asked, _)| asked == label);
        rows.map(|(_, time)| *time).collect()
    }
}
impl SolidCraftEvaluator for OpensElsewhere {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn answers_alike(&self, _: &[u8]) -> bool {
        self.alike
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if label == "saved design opening" {
            let mut given = self.given.lock().unwrap();
            given.push((label.to_owned(), timeout));
            match self.elsewhere {
                Elsewhere::TooSlow => {
                    std::thread::sleep(timeout);
                    return Err("SolidCraft timed out".to_owned());
                }
                Elsewhere::Empty => return Ok(serde_json::json!({"bodies":[],"timeline":[]})),
                Elsewhere::Same if design == b"pictured" => {
                    return Ok(serde_json::json!({"bodies":[{"name":"Body"}],"timeline":[]}));
                }
                Elsewhere::Same => {}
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
        let answer = serde_json::json!({"bodies":[],"timeline":[]});
        Ok(vec![answer; commands.len()])
    }
}

#[test]
fn an_opening_for_another_computer_takes_no_time_from_the_check_of_the_steps() {
    let model = many_steps();
    let allowance = Duration::from_secs(4);
    let mut written = Vec::new();
    for elsewhere in [Elsewhere::Same, Elsewhere::TooSlow, Elsewhere::Empty] {
        let host = OpensElsewhere::new(false, elsewhere);
        let writer = SolidCraftWriter::new()
            .evaluator(host.clone())
            .opening_timeout(allowance);
        let mut bytes = Vec::new();
        let mut report = Report::default();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        written.push(bytes);
        let opening = host.given("saved design opening");
        assert!(
            opening.len() == 1 && opening[0] * 4 <= allowance,
            "{opening:?}"
        );
        // With one shared time, an opening that ran out would have left less than this.
        let steps = host.given("saved design checkpoints");
        assert!(steps[0] * 8 > allowance * 7, "{elsewhere:?}: {steps:?}");

        let evidence = report.verification_checks().last().unwrap();
        assert_eq!(evidence["not_checked"], 0, "{evidence}");
        assert!(evidence["checked"].as_u64().unwrap() > 0);
        assert_eq!(report.unchecked_steps(), None);
        assert!(report.failed_steps().is_empty());
        let slow = elsewhere == Elsewhere::TooSlow;
        let (opening, status) = if slow {
            ("not_confirmed", "incomplete")
        } else {
            ("own", "complete")
        };
        assert_eq!(evidence["opening"], opening);
        assert_eq!(evidence["status"], status);
        let code = Some("verification/opening-not-confirmed");
        let mut losses = report.losses().iter();
        assert_eq!(losses.any(|loss| loss.code.as_deref() == code), slow);
        if slow {
            let why = evidence["reason"].as_str().unwrap();
            assert!(
                why.contains("opens the same on another computer")
                    && why.contains("SolidCraft ran out of time after "),
                "{why}"
            );
            assert!(!matches!(report.outcome().unwrap().check, Check::Verified));
        }
        let empty = report
            .missing_geometry_message()
            .is_some_and(|said| said.contains("opens without any body"));
        assert_eq!(empty, elsewhere == Elsewhere::Empty);
    }
    assert!(written.iter().all(|bytes| bytes == &written[0]));
}

#[test]
fn an_opening_without_an_answer_of_the_build_takes_no_time_from_the_steps() {
    let model = many_steps();
    let allowance = Duration::from_secs(1);
    let host = OpensElsewhere::new(false, Elsewhere::TooSlow);
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .opening_timeout(allowance);
    let mut report = Report::default();
    writer.write(&model, &mut Vec::new(), &mut report).unwrap();
    let before = host.given("saved design checkpoints").len();
    // The build says nothing of these bytes, so the opening gets all of the time and uses it up.
    let unknown = written_verification::LastOpening::default();
    writer.verify_written(&model, b"design", &unknown, &mut report, None);
    let opening = host.given("saved design opening");
    assert!(*opening.last().unwrap() * 8 > allowance * 7, "{opening:?}");
    let steps = host.given("saved design checkpoints");
    assert!(steps.len() > before, "{steps:?}");
    assert!(steps[before] * 8 > allowance * 7, "{steps:?}");

    let evidence = report.verification_checks().last().unwrap();
    assert_eq!(evidence["opening"], "not_confirmed", "{evidence}");
    assert_eq!(evidence["status"], "incomplete");
    assert_eq!(evidence["not_checked"], 0, "{evidence}");
    assert!(evidence["checked"].as_u64().unwrap() > 0);
    assert!(!matches!(report.outcome().unwrap().check, Check::Verified));
}

#[test]
fn a_design_with_its_picture_is_opened_by_the_check_of_its_steps() {
    let model = many_steps();
    let host = OpensElsewhere::new(true, Elsewhere::Same);
    let writer = SolidCraftWriter::new().evaluator(host.clone());
    let mut report = Report::default();
    writer.write(&model, &mut Vec::new(), &mut report).unwrap();
    assert!(host.given("saved design opening").is_empty());
    let built = written_verification::LastOpening::default();
    // Without a step to check, nothing else would open the file as it is given out.
    for (mut report, openings) in [(report, 0), (Report::default(), 1)] {
        built.keep(b"design", serde_json::json!({"bodies":[],"timeline":[]}));
        built.picture_added(b"design", b"pictured");
        writer.verify_written(&model, b"pictured", &built, &mut report, None);
        assert_eq!(host.given("saved design opening").len(), openings);
    }
}

#[test]
fn a_design_that_opened_too_slowly_while_built_is_not_opened_again_for_another_computer() {
    let model = many_steps();
    let allowance = Duration::from_secs(120);
    // This opening may take 60 s.
    for (seconds, openings) in [(1, 1), (60, 1), (61, 0)] {
        let host = OpensElsewhere::new(false, Elsewhere::Same);
        let writer = SolidCraftWriter::new()
            .evaluator(host.clone())
            .opening_timeout(allowance);
        let mut bytes = Vec::new();
        let mut report = Report::default();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        let before = host.given("saved design opening").len();
        let steps = host.given("saved design checkpoints").len();
        let built = written_verification::LastOpening::default();
        // The last opening finds its bodies in the store, so the slow one before it counts.
        built.took(Duration::from_secs(seconds));
        built.took(Duration::from_millis(100));
        built.keep(
            &bytes,
            serde_json::json!({"bodies": [{"name": "Body"}], "timeline": []}),
        );
        writer.verify_written(&model, &bytes, &built, &mut report, None);
        let opened = host.given("saved design opening").len() - before;
        assert_eq!(opened, openings, "{seconds} s");
        // The steps are checked in both cases.
        assert!(host.given("saved design checkpoints").len() > steps);
        let evidence = report.verification_checks().last().unwrap();
        assert_eq!(evidence["not_checked"], 0, "{evidence}");
        if openings == 1 {
            assert_eq!(evidence["opening"], "own");
            assert_eq!(evidence["status"], "complete");
        } else {
            assert_eq!(evidence["opening"], "not_confirmed");
            let why = evidence["reason"].as_str().unwrap();
            assert!(
                why.contains("opens the same on another computer")
                    && why.contains("while it was built, SolidCraft took up to 61 s to open it")
                    && why.contains("may take 60 s, so it was not started")
                    && why.contains("its steps were checked as they open here"),
                "{why}"
            );
            assert!(!matches!(report.outcome().unwrap().check, Check::Verified));
        }
    }
}

/// Takes long for the first opening only.
#[derive(Debug)]
struct SlowOnce(std::sync::atomic::AtomicBool);
impl SolidCraftEvaluator for SlowOnce {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        if !self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(serde_json::json!({
            "bodies": [{"volume_mm3": 1000.0, "area_mm2": 600.0, "faces": 6,
                "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}],
            "timeline": [],
            "total": {"faces": 6}
        }))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("synthetic host has no script transport".to_owned())
    }
}

#[test]
fn the_longest_opening_counts_over_every_opening_check_of_a_conversion() {
    let design = |id: u64| {
        crate::container::Container::empty()
            .finish(&serde_json::json!({"features": [{"id": id, "type": "extrude", "name": "A"}]}))
            .unwrap()
    };
    let writer = SolidCraftWriter::new().evaluator(Arc::new(SlowOnce(false.into())));
    let mut last = Vec::new();
    for id in [1, 2] {
        last = writer
            .check_opening(design(id), &mut Report::default(), None)
            .unwrap();
    }
    let built = writer.last_opening.of(&last).unwrap();
    assert!(built.took >= Duration::from_millis(300), "{:?}", built.took);
}

/// Takes longer for the first opening of the build than the last one of the check may take.
#[derive(Debug)]
struct SlowBuild(Arc<OpensElsewhere>, std::sync::atomic::AtomicBool);
impl SolidCraftEvaluator for SlowBuild {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn answers_alike(&self, _: &[u8]) -> bool {
        false
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if label == "opening" && !self.1.swap(true, std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2200));
        }
        self.0.evaluate(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.0.run(design, commands, timeout, label)
    }
}

#[test]
fn a_slow_design_takes_no_opening_from_the_next_one_of_the_same_writer() {
    let model = many_steps();
    let host = OpensElsewhere::new(false, Elsewhere::Same);
    let writer = SolidCraftWriter::new()
        .evaluator(Arc::new(SlowBuild(host.clone(), false.into())))
        .opening_timeout(Duration::from_secs(4));
    // The last opening may take 2 s here.
    for (openings, said) in [(0, "not_confirmed"), (1, "own")] {
        let mut report = Report::default();
        writer.write(&model, &mut Vec::new(), &mut report).unwrap();
        assert_eq!(host.given("saved design opening").len(), openings);
        let evidence = report.verification_checks().last().unwrap();
        assert_eq!(evidence["opening"], said, "{evidence}");
    }
}

/// Runs out of time on every check of the finished design.
#[derive(Debug)]
struct NeverInTime(Arc<OpensElsewhere>);
impl SolidCraftEvaluator for NeverInTime {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn answers_alike(&self, _: &[u8]) -> bool {
        false
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.0.evaluate(design, timeout, label)
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, label: &str) -> Result<Vec<Value>, String> {
        Err(if label == "saved design checkpoints" {
            "SolidCraft timed out".to_owned()
        } else {
            "no construction scripts expected".to_owned()
        })
    }
}

#[test]
fn a_check_that_runs_out_twice_doesnt_say_that_its_steps_were_checked() {
    let host = NeverInTime(OpensElsewhere::new(false, Elsewhere::TooSlow));
    let writer = SolidCraftWriter::new()
        .evaluator(Arc::new(host))
        .opening_timeout(Duration::from_millis(200));
    let mut report = Report::default();
    let model = many_steps();
    writer.write(&model, &mut Vec::new(), &mut report).unwrap();
    let evidence = report.verification_checks().last().unwrap();
    assert_eq!(evidence["opening"], "not_confirmed");
    assert_eq!(evidence["checked"], 0);
    let why = evidence["reason"].as_str().unwrap();
    assert!(
        why.contains("opens the same on another computer")
            && why.contains("Incomplete verification at checkpoint batch")
            && !why.contains("its steps were checked"),
        "{why}"
    );
    assert!(report.unchecked_steps().is_some());
}

/// Answers the checks of the finished design's steps only once `together` of them run, and refuses
/// the batch that holds the last step when `refuses` is set.
#[derive(Debug)]
struct Batches {
    host: Arc<OpensElsewhere>,
    together: usize,
    refuses: bool,
    running: std::sync::Mutex<(usize, usize)>,
    changed: std::sync::Condvar,
}
impl SolidCraftEvaluator for Batches {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn answers_alike(&self, _: &[u8]) -> bool {
        true
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.host.evaluate(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        let results = self.host.run(design, commands, timeout, label)?;
        let mut running = self.running.lock().unwrap();
        running.0 += 1;
        running.1 = running.1.max(running.0);
        self.changed.notify_all();
        let wait = Duration::from_secs(20);
        let (mut running, _) = self
            .changed
            .wait_timeout_while(running, wait, |running| running.1 < self.together)
            .unwrap();
        running.0 -= 1;
        if self.refuses && commands.len() < 128 {
            return Err("the last batch is refused".to_owned());
        }
        Ok(results)
    }
}

#[test]
fn batches_of_steps_are_checked_together_and_count_in_their_order() {
    let model = many_steps();
    for (threads, refuses) in [(1, false), (2, false), (1, true), (2, true)] {
        let together = threads.min(std::thread::available_parallelism().map_or(1, usize::from));
        let host = Arc::new(Batches {
            host: OpensElsewhere::new(true, Elsewhere::Same),
            together,
            refuses,
            running: std::sync::Mutex::default(),
            changed: std::sync::Condvar::new(),
        });
        let mut writer = SolidCraftWriter::new()
            .evaluator(host.clone())
            .threads(threads);
        writer.prepare_available = Some(64 << 30);
        let mut report = Report::default();
        writer.write(&model, &mut Vec::new(), &mut report).unwrap();
        assert_eq!(host.running.lock().unwrap().1, together, "{threads}");
        let evidence = report.verification_checks().last().unwrap();
        let checked = evidence["checked"].as_u64().unwrap();
        let left = evidence["not_checked"].as_u64().unwrap();
        if refuses {
            assert_eq!(checked, 64, "{evidence}");
            assert!(left > 0, "{evidence}");
            let why = evidence["reason"].as_str().unwrap();
            assert!(why.contains("the last batch is refused"), "{why}");
        } else {
            assert!(checked > 64 && left == 0, "{evidence}");
        }
    }
}

/// Keeps the design open, and notes which scripts of the last check asked for that opening.
#[derive(Debug)]
struct KeepsOpenings {
    host: Arc<OpensElsewhere>,
    more: std::sync::Mutex<Vec<bool>>,
}
impl SolidCraftEvaluator for KeepsOpenings {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn keeps_openings(&self) -> bool {
        true
    }
    fn answers_alike(&self, _: &[u8]) -> bool {
        true
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.host.evaluate(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        if label == "saved design checkpoints" {
            self.more.lock().unwrap().push(false);
        }
        self.host.run(design, commands, timeout, label)
    }
    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        if label == "saved design checkpoints" {
            self.more.lock().unwrap().push(true);
        }
        self.host.run(design, commands, timeout, label)
    }
}

/// The last check opens the written design itself once. The batches after the first take that
/// opening where SolidCraft keeps it, also when there is room to run them side by side.
#[test]
fn later_batches_of_steps_take_the_opening_of_the_first() {
    let model = many_steps();
    let host = Arc::new(KeepsOpenings {
        host: OpensElsewhere::new(true, Elsewhere::Same),
        more: std::sync::Mutex::default(),
    });
    let mut writer = SolidCraftWriter::new().evaluator(host.clone()).threads(2);
    writer.prepare_available = Some(64 << 30);
    let mut report = Report::default();
    writer.write(&model, &mut Vec::new(), &mut report).unwrap();
    let evidence = report.verification_checks().last().unwrap();
    assert!(evidence["checked"].as_u64().unwrap() > 64, "{evidence}");
    assert_eq!(evidence["not_checked"], 0, "{evidence}");
    assert_eq!(*host.more.lock().unwrap(), [false, true]);
}

/// SolidCraft's own check refuses an imported body on its first opening only: by then the body
/// is in the store, and the next opening takes it from there.
#[cfg(unix)]
#[test]
fn a_refused_import_counts_although_solidcraft_has_stored_it() {
    use std::os::unix::fs::PermissionsExt;
    const DESIGN: &[u8] = b"blobs/body.step";
    let _turn = crate::testing::scripts();
    let model = historical_profiles::tests::model();
    // Both kinds of start, and a first start that gives nothing usable: the second one must
    // not find what the first one stored.
    for first in ["", "[ \"$1\" = run ] && exit 1"] {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("solidcraft-cli");
        let script = format!(
            r#"#!/bin/sh
[ "$1" = --version ] && {{ echo 'solidcraft-cli 0.69.2'; exit 0; }}
for last; do :; done
store="${{SOLIDCRAFT_IMPORT_CACHE_DIR:-{store}}}"
mkdir -p "$store"
error='"the check refuses the result"'
bodies=
if [ -e "$store/body" ]; then
    error=null
    bodies='{{"name":"Body","volume_mm3":1000,"area_mm2":600,"bbox":{{"min":[0,0,0],"max":[10,10,10]}}}}'
fi
: > "$store/body"
{first}
answer="{{\"bodies\":[$bodies],\"timeline\":[{{\"name\":\"Body\",\"error\":$error}}]}}"
case "$1" in
    run) echo "[$answer]" ;;
    *) echo "$answer" ;;
esac > "$last"
"#,
            store = dir.path().join("store").display(),
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Only a known version is asked for a measured inspection first.
        crate::solidcraft_version(&Verification::With(cli.clone())).unwrap();
        let evaluator = crate::CliEvaluator::new(&cli);
        let limit = Duration::from_secs(60);
        assert!(evaluator.supports_measured_rollbacks());
        let refused =
            |answer: &Value| answer["timeline"][0]["error"] == "the check refuses the result";
        evaluator.evaluate(DESIGN, limit, "build").unwrap();
        let stored = evaluator.evaluate(DESIGN, limit, "build").unwrap();
        assert!(!refused(&stored), "{stored}");
        for _ in 0..2 {
            let answer = evaluator.first_opening(DESIGN, limit, "first").unwrap();
            assert!(refused(&answer), "{first}: {answer}");
        }

        let writer = SolidCraftWriter::new().verification(Verification::With(cli));
        let mut report = Report::default();
        writer.verify_written(
            &model,
            DESIGN,
            &written_verification::LastOpening::default(),
            &mut report,
            None,
        );
        assert_eq!(report.failed_steps().len(), 1, "{first}");
        let said = report.missing_geometry_message().unwrap();
        assert!(said.contains("opens without any body"), "{said}");
        // An answer kept from the build is not a first opening of a design with such a body.
        let kept = written_verification::LastOpening::default();
        kept.keep(DESIGN, stored);
        let mut report = Report::default();
        writer.verify_written(&model, DESIGN, &kept, &mut report, None);
        assert_eq!(report.failed_steps().len(), 1, "{first}");
    }
}

/// A conversion that saw SolidCraft take every imported body doesn't compute them once more, also
/// when a run before gave no answer; one that saw a body refused still opens the design as for the
/// first time.
#[cfg(unix)]
#[test]
fn a_last_look_computes_imports_again_only_after_a_refusal() {
    use std::os::unix::fs::PermissionsExt;
    const DESIGN: &[u8] = b"blobs/body.step";
    let _turn = crate::testing::scripts();
    for (refuses, answers, computed) in [(false, true, 1), (true, true, 2), (false, false, 2)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solidcraft-cli");
        let count = dir.path().join("count");
        let error = if refuses { "'\"refused\"'" } else { "null" };
        let lost = if answers {
            ""
        } else {
            "[ $new = 1 ] && [ \"$1\" = run ] && exit 1"
        };
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
[ "$1" = --version ] && {{ echo 'solidcraft-cli 0.69.2'; exit 0; }}
for last; do :; done
error=null
new=0
if [ ! -e "$SOLIDCRAFT_IMPORT_CACHE_DIR/body.step-import" ]; then
    new=1
    error={error}
    echo import >> "{count}"
    : > "$SOLIDCRAFT_IMPORT_CACHE_DIR/body.step-import"
fi
{lost}
answer="{{\"bodies\":[{{\"name\":\"Body\",\"volume_mm3\":1000,\"area_mm2\":600,\"bbox\":{{\"min\":[0,0,0],\"max\":[10,10,10]}}}}],\"timeline\":[{{\"name\":\"Body\",\"type\":\"BaseFeature\",\"error\":$error}}]}}"
case "$1" in
    run) echo "[$answer]" ;;
    *) echo "$answer" ;;
esac > "$last"
"#,
                count = count.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::solidcraft_version(&Verification::With(path.clone())).unwrap();
        let store = dir.path().join("imports");
        std::fs::create_dir(&store).unwrap();
        let mut cli = crate::CliEvaluator::new(&path);
        cli.own_store = Some(store);
        let limit = Duration::from_secs(60);
        let _ = cli.measure(DESIGN, limit, "build");
        assert_eq!(cli.answers_alike(DESIGN), !refuses);
        assert!(cli.answers_alike(b"a design without imported bodies"));
        let last = cli.first_opening(DESIGN, limit, "last").unwrap();
        assert_eq!(last["timeline"][0]["error"].is_string(), refuses, "{last}");
        let computations = std::fs::read_to_string(&count).unwrap().lines().count();
        assert_eq!(computations, computed);
    }
}

/// SolidCraft keeps a design it opened, by its path and its bytes. More questions about the same
/// bytes get that copy; every other script, and one about other bytes, opens the design itself.
#[cfg(unix)]
#[test]
fn only_more_questions_about_the_same_design_get_its_opened_copy() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen");
    let path = dir.path().join("solidcraft-cli");
    std::fs::write(
        &path,
        format!(
            r#"#!/bin/sh
if [ "$1" = --version ]; then echo "solidcraft-cli 0.75.0"; exit 0; fi
while [ $# -gt 0 ]; do
  if [ "$1" = --in ]; then design=$2; fi
  if [ "$1" = --json-out ]; then echo "[]" > "$2"; fi
  shift
done
opened="$SOLIDCRAFT_IMPORT_CACHE_DIR/opened-designs"
key=$( (echo "$design"; cat "$design") | cksum | tr ' ' - )
if [ -f "$opened/$key.sc" ]; then echo kept >> "{0}"; else echo opened >> "{0}"; fi
mkdir -p "$opened"
echo design > "$opened/$key.sc"
"#,
            seen.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = dir.path().join("imports");
    std::fs::create_dir(&store).unwrap();
    let mut cli = crate::CliEvaluator::new(&path);
    cli.own_store = Some(store);
    let limit = Duration::from_secs(60);
    cli.run(b"one", &[], limit, "bodies").unwrap();
    cli.run_more(b"one", &[], limit, "edges").unwrap();
    cli.run_more(b"one", &[], limit, "circles").unwrap();
    cli.run_more(b"one", &[], limit, "circles").unwrap();
    cli.run(b"one", &[], limit, "bodies").unwrap();
    cli.run_more(b"two", &[], limit, "edges").unwrap();
    let seen = std::fs::read_to_string(&seen).unwrap();
    let seen: Vec<&str> = seen.lines().collect();
    assert_eq!(seen, ["opened", "kept", "kept", "kept", "opened", "opened"]);
}

/// Opens every design without a body and without an error.
#[derive(Debug)]
struct ShowsNothing;
impl SolidCraftEvaluator for ShowsNothing {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(serde_json::json!({"bodies": [], "timeline": []}))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("synthetic host has no script transport".to_owned())
    }
}

#[test]
fn a_finished_design_that_opens_empty_is_partial_although_no_step_fails() {
    let writer = SolidCraftWriter::new().evaluator(Arc::new(ShowsNothing));
    let mut report = Report::default();
    let model = historical_profiles::tests::model();
    writer.check_again(&model, b"design", &mut report, None);
    assert!(report.failed_steps().is_empty());
    assert_eq!(report.missing_geometry().count(), 1);
    let said = report.missing_geometry_message().unwrap();
    assert!(said.contains("opens without any body"), "{said}");
    // A model without geometry has nothing to show.
    let mut bare = model.clone();
    bare.ir.geometry = Default::default();
    let mut report = Report::default();
    writer.check_again(&bare, b"design", &mut report, None);
    assert_eq!(report.missing_geometry_message(), None);
}

#[test]
fn a_design_of_sketches_alone_may_open_without_a_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/design_sketch_constraints.f3d");
    let format = dutchman_core::Format::FusionArchive;
    let model = dutchman_core::read(format, &path, &mut Report::default()).unwrap();
    // It stores a sheet that no STEP file can hold either.
    assert!(!model.ir.geometry.bodies.is_empty() && !model.ir.geometry.faces.is_empty());
    let writer = SolidCraftWriter::new().evaluator(Arc::new(ShowsNothing));
    let mut report = Report::default();
    writer.check_again(&model, b"design", &mut report, None);
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn an_assembly_that_opens_empty_names_the_parts_it_should_show() {
    let part = |name: &str| Model {
        name: name.to_owned(),
        ..historical_profiles::tests::model()
    };
    // Holds the parts, each placed once and hidden or not, and no body of its own.
    let holding = |parts: Vec<(Model, bool)>| {
        let mut model = part("Whole");
        model.ir.geometry = Default::default();
        let placements = parts.iter().enumerate();
        let placements = placements.map(|(part, (_, hidden))| dutchman_core::Placement {
            unproven: false,
            name: None,
            part,
            transform: dutchman_core::placement::IDENTITY,
            hidden: *hidden,
        });
        model.assembly = Some(dutchman_core::Assembly {
            own_part: None,
            placements: placements.collect(),
            definitions: Vec::new(),
            identities: Vec::new(),
            joints: Vec::new(),
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            stored_placements: Vec::new(),
            parts: parts.into_iter().map(|(part, _)| part).collect(),
        });
        model
    };
    let writer = SolidCraftWriter::new().evaluator(Arc::new(ShowsNothing));
    let nested = holding(vec![(part("Inner"), false)]);
    let shown = holding(vec![(nested, false), (part("Hidden"), true)]);
    let mut report = Report::default();
    writer.check_again(&shown, b"design", &mut report, None);
    let said = report.missing_geometry_message().unwrap();
    assert!(said.contains("opens without any body"), "{said}");
    let names = report.missing_geometry().map(|part| part.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Inner"]);
    // Nothing of it is shown in the source either.
    let hidden = holding(vec![(part("Hidden"), true)]);
    let mut report = Report::default();
    writer.check_again(&hidden, b"design", &mut report, None);
    assert_eq!(report.missing_geometry_message(), None);
}
