//! Host boundary for evaluating designs. Parsing and proof policy stay in the writer.
use std::time::Duration;

use serde_json::Value;

/// Evaluates isolated SolidCraft design archives without changing the user's open design.
///
/// Results use SolidCraft's existing eval and engine-command JSON schemas, unchanged.
/// `Err` means no answer (for example a timeout); an evaluated refusal is returned as
/// `{"evaluation_failed": "reason"}`, and timeline and body errors remain in the result JSON.
/// Implementations must respect `timeout`, bound output sizes, and isolate concurrent calls.
/// `Duration::MAX` denotes counted construction work with no verification deadline.
/// Finite deadlines are used for report-only verification of the finished archive.
/// `label` identifies the request for diagnostics; it is not a path supplied by the user.
/// Hosts that serialize engine access may use a lock. On wasm calls run serially.
/// Keep the engine version and evaluation options fixed during a conversion: final
/// checks may reuse successful evaluation fields for byte-identical archives.
pub trait SolidCraftEvaluator: std::fmt::Debug + Send + Sync {
    /// Whether ordered timeline rollbacks support `document.inspect` with `measure: true`.
    /// Hosts opt in only when these results describe the bodies at each requested marker.
    fn supports_measured_rollbacks(&self) -> bool {
        false
    }

    /// Whether [`run_more`](Self::run_more) answers from the opening of the last
    /// [`run`](Self::run), so that asking one after the other costs less than asking side by
    /// side, where each opens the design.
    fn keeps_openings(&self) -> bool {
        false
    }

    /// Whether opening `design` again, also on a computer that never opened it, can only give the
    /// answer of its last opening here, so that the check of the finished design may take that
    /// one. A host that can't say so stays with `false` and is asked again.
    fn answers_alike(&self, _design: &[u8]) -> bool {
        false
    }

    /// Whether this host refused an imported body before, and may show it now without saying so.
    fn saw_refusal(&self) -> bool {
        false
    }

    /// Open and evaluate the archive, returning the complete eval JSON: bodies with
    /// volume, area and bounding box, and timeline errors and warnings. This combines
    /// inspect.measure with document.inspect, just as CLI eval does.
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String>;

    /// Body measurements and timeline diagnostics for verification, without requiring
    /// rendering data or other full-evaluation fields. Hosts may provide a cheaper
    /// measured inspection; the default retains the complete evaluation path.
    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluate(design, timeout, label)
    }

    /// Like [`measure`](Self::measure), as a computer that never opened the design answers.
    /// SolidCraft stores a body it imported even when its own check then refuses it, and later
    /// openings take the stored body without that check. A host with such a store starts from
    /// an empty one for each opening.
    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        self.measure(design, timeout, label)
    }

    /// Every warning SolidCraft gives for reading the STEP file `step`. A feature of a design
    /// keeps only the first few of them. `None` when the host can't list them.
    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        let _ = (step, timeout, label);
        None
    }

    /// The solids of `design`, rebuilt from its steps, as the text of a STEP file. `None` when a
    /// step fails, or when the host can't write one.
    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        let _ = (design, timeout, label);
        None
    }

    /// Open the archive and execute ordered engine commands, returning one raw result
    /// per command, including failures. The writer requests timeline.roll_to,
    /// document.inspect, model.edges and model.faces, plus inspect.measure for closed
    /// circular edge carriers and inspect.classify_points and
    /// inspect.distance_to_body for the check of a rebuilt body.
    /// State persists within this call only; each call starts from the supplied archive.
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String>;

    /// More questions about a design that [`run`](Self::run) just answered for: `commands` that
    /// only roll the timeline and list or measure what is there. A host that still has the
    /// design open may answer from that opening. An opening of its own gives the same answers.
    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.run(design, commands, timeout, label)
    }
}

/// The native SolidCraft CLI transport, retaining launch retries, deadlines and memory watch.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug)]
pub struct CliEvaluator {
    path: std::path::PathBuf,
    /// Start each run with an empty store of imported bodies.
    unstored: bool,
    /// The store of imported bodies that belongs to this conversion alone.
    pub(crate) own_store: Option<std::path::PathBuf>,
    /// The design of the last script, as SolidCraft keeps it opened.
    opened: std::sync::Arc<std::sync::Mutex<Option<crate::import_store::Opened>>>,
}

#[cfg(not(target_family = "wasm"))]
impl CliEvaluator {
    /// Use an already selected CLI. Discovery/version checks are owned by the writer.
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        Self {
            own_store: crate::import_store::own(&path),
            path,
            unstored: false,
            opened: std::sync::Arc::default(),
        }
    }
    fn cached_version(&self) -> Option<crate::SolidCraftVersion> {
        crate::verify::cached_solidcraft_version(&crate::Verification::With(self.path.clone()))
            .and_then(|line| crate::verify::solidcraft_minor(&line))
            .and_then(|minor| {
                format!("{minor}.0")
                    .parse::<crate::SolidCraftVersion>()
                    .ok()
            })
    }

    /// The empty store of a run in `dir`, a folder that no other run uses.
    fn empty_store(&self, dir: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
        if !self.unstored {
            return Ok(None);
        }
        let imports = dir.join("imports");
        std::fs::create_dir(&imports)
            .map_err(|err| format!("no folder for imported bodies: {err}"))?;
        Ok(Some(imports))
    }

    /// This run's view of the conversion's own store.
    fn shelf(&self) -> Result<Option<crate::import_store::Shelf>, String> {
        self.own_store
            .clone()
            .filter(|_| !self.unstored)
            .map(crate::import_store::Shelf::new)
            .transpose()
            .map_err(|err| format!("no folder for imported bodies: {err}"))
    }

    /// Whether this conversion saw SolidCraft take every body it has stored without an error, so
    /// that opening `design` with them says what a first opening would.
    pub(crate) fn knows_first_opening(&self, design: &[u8]) -> bool {
        self.own_store
            .as_deref()
            .is_some_and(|store| crate::import_store::all_taken(store, design))
    }

    /// Runs `commands` on `design`. With `more`, SolidCraft may take the design as its last
    /// script left it opened, which saves computing every step again.
    fn script(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
        more: bool,
    ) -> Result<Vec<Value>, String> {
        let deadline = dutchman_core::time::Instant::now().checked_add(timeout);
        let shelf = self.shelf()?;
        let kept = self.opened.lock().ok().and_then(|mut last| last.take());
        let staged = match (more, &shelf, kept) {
            (true, Some(shelf), Some(kept)) => kept.show(design, shelf),
            _ => None,
        };
        let extension = crate::verify::evaluator_extension(design);
        let name = format!("history.{extension}");
        let dir = if let Some(dir) = staged {
            dir
        } else {
            let dir = match &shelf {
                Some(shelf) => shelf.scratch(),
                None => crate::verify::scratch_folder(&self.path),
            }
            .map_err(|err| format!("no scratch folder: {err}"))?;
            std::fs::write(dir.path().join(&name), design)
                .map_err(|err| format!("cannot stage the design: {err}"))?;
            dir
        };
        let input = dir.path().join(name);
        let empty = self.empty_store(dir.path())?;
        let results = crate::verify::run_script_until(
            &self.path,
            deadline,
            dir.path(),
            label,
            &input,
            commands,
            shelf
                .as_ref()
                .map(crate::import_store::Shelf::folder)
                .or(empty.as_deref()),
        )?;
        if let Some(shelf) = shelf {
            if let Ok(mut last) = self.opened.lock() {
                *last = crate::import_store::Opened::of(design, &shelf, dir);
            }
            shelf.answered(&results);
        }
        Ok(results)
    }

    /// The plain answer of `run`, when this SolidCraft answers no measured inspection.
    fn uninspected(
        &self,
        run: &Self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Option<Result<Value, String>> {
        if !self
            .cached_version()
            .is_some_and(|version| version >= crate::SolidCraftVersion::V0_53_0)
        {
            return Some(run.evaluate(design, timeout, label));
        }
        None
    }
}

#[cfg(not(target_family = "wasm"))]
impl SolidCraftEvaluator for CliEvaluator {
    /// Each call starts the same program anew on a file of its own, so only an imported body can
    /// make the answers differ.
    fn answers_alike(&self, design: &[u8]) -> bool {
        !crate::import_store::may_import(design) || self.knows_first_opening(design)
    }

    fn saw_refusal(&self) -> bool {
        self.own_store
            .as_deref()
            .is_some_and(crate::import_store::saw_refusal)
    }

    fn supports_measured_rollbacks(&self) -> bool {
        self.cached_version()
            .is_some_and(|version| version >= crate::SolidCraftVersion::V0_52_0)
    }

    fn keeps_openings(&self) -> bool {
        self.own_store.is_some()
            && !self.unstored
            && self
                .cached_version()
                .is_some_and(|version| version >= crate::import_store::KEEPS_OPENINGS)
    }

    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        let dir = crate::verify::scratch_folder(&self.path)
            .map_err(|err| format!("no scratch folder: {err}"))?;
        let empty = self.empty_store(dir.path())?;
        let shelf = self.shelf()?;
        let result = crate::verify::evaluate_json_with(
            &self.path,
            timeout,
            dir.path(),
            label,
            design,
            shelf
                .as_ref()
                .map(crate::import_store::Shelf::folder)
                .or(empty.as_deref()),
        )?;
        if let Some(shelf) = shelf {
            shelf.answered(std::slice::from_ref(&result));
        }
        Ok(result)
    }

    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if let Some(answer) = self.uninspected(self, design, timeout, label) {
            return answer;
        }
        measure_within(
            self,
            design,
            timeout,
            label,
            crate::verify::measured_evaluation,
        )
    }

    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        let fresh = Self {
            path: self.path.clone(),
            unstored: true,
            own_store: None,
            opened: std::sync::Arc::default(),
        };
        if let Some(answer) = self.uninspected(&fresh, design, timeout, label) {
            return answer;
        }
        // Whether it opens doesn't depend on sizes, which an open body has none of.
        let usable = crate::verify::opened_evaluation;
        let mut left = timeout;
        // Only one start may use the store: it can keep a body that this start is the first to
        // see, and a second start would take that one without its error.
        if self.knows_first_opening(design) {
            let started = dutchman_core::time::Instant::now();
            let limit = timeout.saturating_add(timeout.min(INSPECTION_TIME));
            let inspected = inspect(self, design, limit, label, usable)
                .map_err(|why| whole_check(why, started.elapsed()))?;
            if let Some(result) = inspected {
                return Ok(result);
            }
            if timeout != Duration::MAX {
                left = timeout.saturating_sub(started.elapsed());
            }
            if left.is_zero() {
                return Err(ran_out(started.elapsed()));
            }
        }
        measure_within(&fresh, design, left, label, usable)
    }

    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        let dir = crate::verify::scratch_folder(&self.path).ok()?;
        // This run says nothing of the bodies as a design holds them, so none of its own stay.
        let shelf = self.shelf().ok()?;
        let folder = shelf.as_ref().map(crate::import_store::Shelf::folder);
        crate::verify::step_warnings(&self.path, timeout, dir.path(), label, step, folder)
    }

    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        let dir = crate::verify::scratch_folder(&self.path).ok()?;
        let shelf = self.shelf().ok()?;
        let folder = shelf.as_ref().map(crate::import_store::Shelf::folder);
        crate::verify::step_of_design(&self.path, timeout, dir.path(), label, design, folder)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.script(design, commands, timeout, label, false)
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.script(design, commands, timeout, label, true)
    }
}

/// The part of a check's time that its measured inspection adds to the full evaluation's.
pub(crate) const INSPECTION_TIME: Duration = Duration::from_secs(30);

/// The answer of one measured inspection. `None` when it isn't `usable`.
#[cfg(not(target_family = "wasm"))]
fn inspect(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    design: &[u8],
    timeout: Duration,
    label: &str,
    usable: fn(&Value) -> bool,
) -> Result<Option<Value>, String> {
    let command = serde_json::json!({"command":"document.inspect","params":{"measure":true}});
    let measured = match cli.run(design, &[command], timeout, label) {
        Err(why) if transport_stop(&why) => return Err(why),
        result => result.ok(),
    };
    Ok(measured
        .filter(|results| results.len() == 1)
        .and_then(|mut results| results.pop())
        .filter(usable))
}

/// Measures `design` with one inspection, and with a full evaluation only when the inspection
/// gave no `usable` answer. Both starts share one deadline, so a slow first start may use
/// the time of both, and one that ran out of time is never followed by a second.
#[cfg(not(target_family = "wasm"))]
fn measure_within(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    design: &[u8],
    timeout: Duration,
    label: &str,
    usable: fn(&Value) -> bool,
) -> Result<Value, String> {
    let started = dutchman_core::time::Instant::now();
    let shared = timeout.saturating_add(timeout.min(INSPECTION_TIME));
    // The time of the whole check, not only what was left for its last start.
    let whole = |why: String| whole_check(why, started.elapsed());
    if let Some(result) = inspect(cli, design, shared, label, usable).map_err(whole)? {
        return Ok(result);
    }
    let left = if timeout == Duration::MAX {
        timeout
    } else {
        shared.saturating_sub(started.elapsed())
    };
    if left.is_zero() {
        return Err(ran_out(started.elapsed()));
    }
    cli.evaluate(design, left, label).map_err(whole)
}

// Keep the existing CLI-focused tests calling the shared proof functions.
#[cfg(all(test, not(target_family = "wasm")))]
impl SolidCraftEvaluator for std::path::Path {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        CliEvaluator::new(self).evaluate(design, timeout, label)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        CliEvaluator::new(self).run(design, commands, timeout, label)
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
impl SolidCraftEvaluator for std::path::PathBuf {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.as_path().evaluate(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.as_path().run(design, commands, timeout, label)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Debug)]
    struct Host;
    impl SolidCraftEvaluator for Host {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Ok(json!({"evaluation_failed": "host refused the design"}))
        }
        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            commands
                .iter()
                .map(|command| {
                    Ok(match command["command"].as_str().unwrap() {
                        "timeline.roll_to" => json!({}),
                        "document.inspect" => json!({"bodies": [{"name": "Cube"}], "timeline": []}),
                        "model.edges" => json!({"body": "Cube", "edges": [{"name": "a|b",
                    "start": [0, 0, 0], "end": [0, 0, 10], "mid": [0, 0, 5], "length": 10, "index": 0}]}),
                        "model.faces" => json!({"faces": [{"name": "a", "area": 100,
                    "plane_normal": [1, 0, 0], "point": [0, 5, 5]}]}),
                        _ => return Err("unknown command".to_owned()),
                    })
                })
                .collect()
        }
    }

    #[test]
    fn unavailable_circle_measurements_keep_existing_edge_and_face_results() {
        let steps =
            crate::verify::replay_edges(&Host, DEFAULT_TIMEOUT, b"design", &[2, 4], true, true)
                .unwrap();
        for step in steps {
            let step = step.unwrap();
            assert_eq!(step.bodies[0].1[0].length, 10.0);
            assert!(step.bodies[0].1[0].circle.is_none());
            assert_eq!(step.faces[0][0].area, 100.0);
        }
    }

    #[test]
    fn circular_carriers_attach_to_the_requested_replay_steps() {
        #[derive(Debug)]
        struct RoundHost;
        impl SolidCraftEvaluator for RoundHost {
            fn evaluate(
                &self,
                design: &[u8],
                timeout: Duration,
                label: &str,
            ) -> Result<Value, String> {
                Host.evaluate(design, timeout, label)
            }
            fn run(
                &self,
                design: &[u8],
                commands: &[Value],
                timeout: Duration,
                label: &str,
            ) -> Result<Vec<Value>, String> {
                commands.iter().map(|command| {
                    if command["command"] == "inspect.measure" {
                        let length = std::f64::consts::TAU * 5.0;
                        Ok(json!({"items": [{"type": "edge", "round": "circle", "center": [0,0,0],
                            "axis": [0,0,1], "radius": 5, "length_mm": length, "circumference": length}]}))
                    } else {
                        Host.run(design, std::slice::from_ref(command), timeout, label)?
                            .into_iter().next().ok_or_else(|| "missing reply".to_owned())
                    }
                }).collect()
            }
        }
        let steps = crate::verify::replay_edges(
            &RoundHost,
            DEFAULT_TIMEOUT,
            b"design",
            &[2, 4],
            false,
            true,
        )
        .unwrap();
        for step in steps {
            let step = step.unwrap();
            let carrier = step.bodies[0].1[0].circle.as_ref().unwrap();
            assert_eq!(carrier.center, [0.0; 3]);
            assert_eq!(carrier.axis, [0.0, 0.0, 1.0]);
            assert_eq!(carrier.radius, 5.0);
        }
    }

    #[test]
    fn host_command_results_use_the_shared_edge_and_face_parsers() {
        let host: &dyn SolidCraftEvaluator = &Host;
        let steps =
            crate::verify::replay_edges(host, DEFAULT_TIMEOUT, b"design", &[2, 4], true, false)
                .unwrap();
        assert_eq!(steps.len(), 2);
        for step in steps {
            let step = step.unwrap();
            assert_eq!(step.bodies[0].0, "Cube");
            assert_eq!(step.bodies[0].1[0].length, 10.0);
            assert_eq!(step.faces[0][0].normal, Some([1.0, 0.0, 0.0]));
            assert_eq!(step.faces[0][0].area, 100.0);
        }
        assert!(
            matches!(crate::verify::check_import(host, DEFAULT_TIMEOUT, b"design",
            crate::verify::Expected::default()).0, crate::verify::Shown::Unchecked(why) if why.contains("host refused"))
        );
    }

    use crate::DEFAULT_TIMEOUT;
}

/// One inference candidate's counted work, shared across its evaluator calls.
#[derive(Debug)]
pub(crate) struct Budgeted {
    evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
    work: crate::work::Budget,
    budget: Duration,
    exhausted: std::sync::OnceLock<String>,
}

impl Budgeted {
    pub(crate) fn new(
        evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
        budget: Duration,
    ) -> Self {
        Self {
            evaluator,
            work: crate::work::Budget::calls(budget, "inference measurement"),
            budget,
            exhausted: std::sync::OnceLock::new(),
        }
    }

    fn remaining(&self, timeout: Duration) -> Result<Duration, String> {
        self.work.charge().inspect_err(|why| {
            let _ = self.exhausted.set(why.clone());
        })?;
        Ok(timeout.min(self.budget))
    }

    pub(crate) fn refusal(&self) -> Option<String> {
        self.exhausted.get().cloned()
    }
}

impl SolidCraftEvaluator for Budgeted {
    fn saw_refusal(&self) -> bool {
        self.evaluator.saw_refusal()
    }

    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn keeps_openings(&self) -> bool {
        self.evaluator.keeps_openings()
    }

    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluator
            .evaluate(design, self.remaining(timeout)?, label)
    }

    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluator
            .measure(design, self.remaining(timeout)?, label)
    }

    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        self.evaluator
            .first_opening(design, self.remaining(timeout)?, label)
    }

    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        self.evaluator
            .import_warnings(step, self.remaining(timeout).ok()?, label)
    }

    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        self.evaluator
            .rebuilt_step(design, self.remaining(timeout).ok()?, label)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator
            .run(design, commands, self.remaining(timeout)?, label)
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator
            .run_more(design, commands, self.remaining(timeout)?, label)
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Default)]
    struct Recording(Mutex<Vec<Duration>>, Duration);

    impl SolidCraftEvaluator for Recording {
        fn evaluate(&self, _: &[u8], timeout: Duration, _: &str) -> Result<Value, String> {
            std::thread::sleep(self.1);
            self.0.lock().unwrap().push(timeout);
            Ok(Value::Null)
        }

        fn run(
            &self,
            _: &[u8],
            _: &[Value],
            timeout: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            std::thread::sleep(self.1);
            self.0.lock().unwrap().push(timeout);
            Ok(Vec::new())
        }
    }

    #[test]
    fn one_original_is_evaluated_once() {
        let host = Arc::new(Recording::default());
        let budget = Duration::from_millis(1500);
        let limited = Arc::new(Budgeted::new(host.clone(), budget));
        let shared = OneOriginal::new(limited.clone());
        for candidate in [b"a", b"b"] {
            shared.measure(candidate, budget, "original").unwrap();
            shared.measure(candidate, budget, "history").unwrap();
        }
        // The original once and each history: a kept answer costs no work.
        assert_eq!(host.0.lock().unwrap().len(), 3);
        assert_eq!(limited.refusal(), None);
    }

    #[test]
    fn engine_calls_share_counted_work_independent_of_delay() {
        for delay in [Duration::ZERO, Duration::from_millis(2)] {
            for _ in 0..4 {
                let host = Arc::new(Recording(Mutex::default(), delay));
                // 1500 ms / fixed 500 ms call cost = exactly three calls.
                let budget = Duration::from_millis(1500);
                let limited = Budgeted::new(host.clone(), budget);
                limited.evaluate(&[], budget, "original").unwrap();
                limited.measure(&[], budget, "measurements").unwrap();
                limited.run(&[], &[], budget, "distance").unwrap();
                let why = "inference measurement exhausted its work budget of 3 proof steps";
                assert_eq!(
                    limited.evaluate(&[], budget, "one too many"),
                    Err(why.to_owned())
                );
                assert_eq!(limited.refusal().as_deref(), Some(why));
                assert_eq!(*host.0.lock().unwrap(), vec![budget; 3]);
            }
        }
    }
}

/// The evaluator of one search whose candidates share an original: the first answer to a
/// measurement labeled `original` answers the later ones, whose archives differ only in the
/// candidate they carry suppressed.
#[derive(Debug)]
pub(crate) struct OneOriginal {
    evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
    original: std::sync::Mutex<Option<Value>>,
}

impl OneOriginal {
    pub(crate) fn new(evaluator: std::sync::Arc<dyn SolidCraftEvaluator>) -> Self {
        Self {
            evaluator,
            original: std::sync::Mutex::new(None),
        }
    }
}

impl SolidCraftEvaluator for OneOriginal {
    fn saw_refusal(&self) -> bool {
        self.evaluator.saw_refusal()
    }

    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn keeps_openings(&self) -> bool {
        self.evaluator.keeps_openings()
    }

    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluator.evaluate(design, timeout, label)
    }

    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        if label != "original" {
            return self.evaluator.measure(design, timeout, label);
        }
        if let Some(kept) = self.original.lock().ok().and_then(|kept| kept.clone()) {
            return Ok(kept);
        }
        let answer = self.evaluator.measure(design, timeout, label)?;
        if let Ok(mut kept) = self.original.lock() {
            *kept = Some(answer.clone());
        }
        Ok(answer)
    }

    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        self.evaluator.first_opening(design, timeout, label)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator.run(design, commands, timeout, label)
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator.run_more(design, commands, timeout, label)
    }
}

/// One successful plain evaluation, scoped to the final checks of one conversion.
/// Binding the entry to this evaluator instance fixes the binary/version/options;
/// labels and timeout budgets affect diagnostics and waiting, not evaluated geometry.
#[derive(Debug)]
pub(crate) struct Reusing {
    evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
    last: std::sync::Mutex<Option<([u8; 32], Value)>>,
}

impl Reusing {
    pub(crate) fn new(evaluator: std::sync::Arc<dyn SolidCraftEvaluator>) -> Self {
        Self {
            evaluator,
            last: std::sync::Mutex::new(None),
        }
    }
    fn answer(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
        measured: bool,
    ) -> Result<Value, String> {
        use sha2::{Digest, Sha256};
        let hash: [u8; 32] = Sha256::digest(design).into();
        if let Ok(mut last) = self.last.lock() {
            if let Some((previous, result)) = last.as_ref() {
                if previous == &hash {
                    return Ok(result.clone());
                }
            }
            // Do not keep stale success across a failed evaluation of different bytes.
            *last = None;
        }
        let result = if measured {
            self.evaluator.measure(design, timeout, label)
        } else {
            self.evaluator.evaluate(design, timeout, label)
        }?;
        let failed_feature = result
            .get("timeline")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|row| {
                row.get("error")
                    .and_then(Value::as_str)
                    .is_some_and(|why| !why.is_empty())
            });
        if result.get("evaluation_failed").is_none()
            && !failed_feature
            && crate::verify::reusable_evaluation(&result)
        {
            if let Ok(mut last) = self.last.lock() {
                // Only the body measurements and timeline diagnostics are shared.
                // Each consumer still derives its own check result and report lines.
                let fields = serde_json::json!({
                    "bodies": result.get("bodies"),
                    "timeline": result.get("timeline"),
                });
                *last = Some((hash, fields));
            }
        }
        Ok(result)
    }
}

impl SolidCraftEvaluator for Reusing {
    fn saw_refusal(&self) -> bool {
        self.evaluator.saw_refusal()
    }

    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn keeps_openings(&self) -> bool {
        self.evaluator.keeps_openings()
    }

    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.answer(design, timeout, label, false)
    }

    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.answer(design, timeout, label, true)
    }

    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        // An answer kept from an earlier opening is not one of a first opening.
        self.evaluator.first_opening(design, timeout, label)
    }

    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        self.evaluator.import_warnings(step, timeout, label)
    }

    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        self.evaluator.rebuilt_step(design, timeout, label)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        // Engine scripts change state and are never interchangeable with evaluation.
        self.evaluator.run(design, commands, timeout, label)
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator.run_more(design, commands, timeout, label)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod reuse_tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct Recording {
        calls: Mutex<Vec<String>>,
        answer: Mutex<Result<Value, String>>,
    }
    impl SolidCraftEvaluator for Recording {
        fn evaluate(&self, _: &[u8], _: Duration, label: &str) -> Result<Value, String> {
            self.calls.lock().unwrap().push(label.to_owned());
            self.answer.lock().unwrap().clone()
        }
        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            self.calls.lock().unwrap().push("run".to_owned());
            Ok(vec![])
        }
    }
    fn host(answer: Result<Value, String>) -> Arc<Recording> {
        Arc::new(Recording {
            calls: Mutex::default(),
            answer: Mutex::new(answer),
        })
    }

    #[test]
    fn hashes_exact_archive_bytes_and_retains_all_measurements_and_warnings() {
        let answer = json!({"bodies":[{"volume_mm3":2.0,"area_mm2":3.0,"bbox":{"min":[0,0,0],"max":[1,1,2]}}],"timeline":[{"name":"Body","warning":"Synthetic warning"}]});
        let host = host(Ok(answer.clone()));
        let reuse = Reusing::new(host.clone());
        assert_eq!(
            reuse
                .evaluate(b"archive A", Duration::from_secs(1), "opening")
                .unwrap(),
            answer
        );
        assert_eq!(
            reuse
                .evaluate(b"archive A", Duration::from_secs(900), "import")
                .unwrap(),
            answer
        );
        assert_eq!(host.calls.lock().unwrap().len(), 1);
        reuse
            .evaluate(b"archive B", Duration::from_secs(1), "opening")
            .unwrap();
        assert_eq!(host.calls.lock().unwrap().len(), 2);
        reuse
            .evaluate(b"archive A", Duration::from_secs(1), "opening")
            .unwrap();
        assert_eq!(host.calls.lock().unwrap().len(), 3);
    }

    #[test]
    fn refusals_and_transport_errors_are_never_reused() {
        for answer in [
            Err("timed out".to_owned()),
            Ok(json!({"timeline": []})),
            Ok(json!({"bodies": [{"volume_mm3": "not a measurement"}], "timeline": []})),
            Ok(json!({"evaluation_failed":"Synthetic refusal"})),
            Ok(json!({"bodies":[],"timeline":[{"name":"Edit","error":"Synthetic failure"}]})),
            Ok(json!({"bodies":[],"timeline":[{"error":"Unnamed failure"}]})),
        ] {
            let host = host(answer);
            let reuse = Reusing::new(host.clone());
            for _ in 0..2 {
                let _ = reuse.evaluate(b"same bytes", Duration::from_secs(1), "opening");
            }
            assert_eq!(host.calls.lock().unwrap().len(), 2);
        }
    }

    #[test]
    fn evaluator_instances_and_conversion_scopes_do_not_share_answers_or_scripts() {
        let first = host(Ok(json!({"bodies":[],"timeline":[]})));
        let second = host(Ok(json!({"bodies":[{"volume_mm3":2}],"timeline":[]})));
        let one = Reusing::new(first.clone());
        let two = Reusing::new(second.clone());
        let timeout = Duration::from_secs(1);
        assert_ne!(
            one.evaluate(b"same", timeout, "opening").unwrap(),
            two.evaluate(b"same", timeout, "opening").unwrap()
        );
        let next_conversion = Reusing::new(first.clone());
        next_conversion
            .evaluate(b"same", timeout, "opening")
            .unwrap();
        assert_eq!(first.calls.lock().unwrap().len(), 2);
        for _ in 0..2 {
            one.run(
                b"same",
                &[json!({"command":"document.inspect"})],
                timeout,
                "script",
            )
            .unwrap();
        }
        assert_eq!(first.calls.lock().unwrap().len(), 4);
        assert_eq!(second.calls.lock().unwrap().len(), 1);
    }
}

fn transport_stop(why: &str) -> bool {
    out_of_time(why) || why.to_ascii_lowercase().contains("low on memory")
}

/// The code of a loss that says what was left unchecked because a time limit ran out.
pub(crate) const OUT_OF_TIME: &str = "verification/out-of-time";

/// How [`ran_out`] starts.
const RAN_OUT: &str = "SolidCraft ran out of time after ";

/// How [`ran_out`] ends.
const RAN_OUT_END: &str = " s; on a faster or less busy computer it may convert";

/// What a step or check says when its time limit ran out after `time`: nothing was shown about
/// the design, neither that it is right nor that it is wrong or not supported.
pub(crate) fn ran_out(time: Duration) -> String {
    format!("{RAN_OUT}{:.0}{RAN_OUT_END}", time.as_secs_f64())
}

/// Whether `why`, from this program or from a host's evaluator, says that a time limit ran out.
pub(crate) fn out_of_time(why: &str) -> bool {
    let text = why.to_ascii_lowercase();
    [
        "ran out of time",
        "timed out",
        "timeout",
        "time limit",
        "time allowed",
    ]
    .iter()
    .any(|said| text.contains(said))
}

/// `why`, or only [`ran_out`] when it says in other words that a time limit ran out: those
/// words can name a file.
pub(crate) fn in_own_words(why: String, time: Duration) -> String {
    let ours = why
        .strip_prefix(RAN_OUT)
        .and_then(|rest| rest.strip_suffix(RAN_OUT_END))
        .is_some_and(|seconds| seconds.bytes().all(|byte| byte.is_ascii_digit()));
    if ours || !out_of_time(&why) {
        why
    } else {
        ran_out(time)
    }
}

/// As [`in_own_words`], where `time` is that of a whole check with several starts.
pub(crate) fn whole_check(why: String, time: Duration) -> String {
    if out_of_time(&why) {
        ran_out(time)
    } else {
        why
    }
}

/// Geometry decisions are counted construction work, not deadline-limited verification.
/// Finishing these requests is necessary to choose the same profiles and repairs on
/// every machine. The separate saved-archive check owns time and memory limits.
#[derive(Debug)]
pub(crate) struct Proof {
    pub(crate) evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
    pub(crate) failed: std::sync::Arc<std::sync::OnceLock<String>>,
}
impl Proof {
    fn checked<T>(
        &self,
        label: &str,
        run: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(why) = self.failed.get() {
            return Err(why.clone());
        }
        let started = dutchman_core::time::Instant::now();
        let result =
            crate::verify::construction(run).map_err(|why| in_own_words(why, started.elapsed()));
        if let Err(why) = &result {
            if transport_stop(why) || why.contains("signal: 9") {
                let _ = self.failed.set(format!(
                    "Geometry construction proof stopped at {label}: {why}"
                ));
            }
        }
        result
    }
}
impl SolidCraftEvaluator for Proof {
    fn saw_refusal(&self) -> bool {
        self.evaluator.saw_refusal()
    }

    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn keeps_openings(&self) -> bool {
        self.evaluator.keeps_openings()
    }
    fn evaluate(&self, design: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        self.checked(label, || {
            self.evaluator.evaluate(design, Duration::MAX, label)
        })
    }
    fn measure(&self, design: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        self.checked(label, || {
            self.evaluator.measure(design, Duration::MAX, label)
        })
    }

    fn first_opening(&self, design: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        self.checked(label, || {
            self.evaluator.first_opening(design, Duration::MAX, label)
        })
    }
    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        self.evaluator.import_warnings(step, timeout, label)
    }

    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        self.evaluator.rebuilt_step(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.checked(label, || {
            self.evaluator.run(design, commands, Duration::MAX, label)
        })
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.checked(label, || {
            self.evaluator
                .run_more(design, commands, Duration::MAX, label)
        })
    }
}

/// Counts actual evaluator calls when a proof borrows its host.
#[derive(Debug)]
pub(crate) struct Counted<'a, E: ?Sized> {
    pub(crate) evaluator: &'a E,
    pub(crate) work: &'a crate::work::Budget,
}
impl<E: SolidCraftEvaluator + ?Sized> SolidCraftEvaluator for Counted<'_, E> {
    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn keeps_openings(&self) -> bool {
        self.evaluator.keeps_openings()
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.work.charge()?;
        self.evaluator.evaluate(design, timeout, label)
    }
    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.work.charge()?;
        self.evaluator.measure(design, timeout, label)
    }

    fn first_opening(
        &self,
        design: &[u8],
        timeout: Duration,
        label: &str,
    ) -> Result<Value, String> {
        self.work.charge()?;
        self.evaluator.first_opening(design, timeout, label)
    }
    fn import_warnings(&self, step: &[u8], timeout: Duration, label: &str) -> Option<Vec<String>> {
        self.work.charge().ok()?;
        self.evaluator.import_warnings(step, timeout, label)
    }

    fn rebuilt_step(&self, design: &[u8], timeout: Duration, label: &str) -> Option<Vec<u8>> {
        self.work.charge().ok()?;
        self.evaluator.rebuilt_step(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.work.charge()?;
        self.evaluator.run(design, commands, timeout, label)
    }

    fn run_more(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.work.charge()?;
        self.evaluator.run_more(design, commands, timeout, label)
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod deadline_tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    /// A made-up SolidCraft that records its starts with the time each was given.
    #[derive(Debug)]
    struct Starts {
        seen: Mutex<Vec<(&'static str, Duration)>>,
        /// How long each start takes.
        takes: Duration,
        inspection: Result<Value, String>,
    }

    impl Starts {
        fn new(takes: Duration, inspection: Result<Value, String>) -> Self {
            Self {
                seen: Mutex::default(),
                takes,
                inspection,
            }
        }

        fn start(&self, command: &'static str, given: Duration) -> Result<(), String> {
            self.seen.lock().unwrap().push((command, given));
            std::thread::sleep(self.takes.min(given));
            if self.takes >= given {
                return Err(ran_out(given));
            }
            Ok(())
        }

        fn commands(&self) -> Vec<&'static str> {
            self.seen.lock().unwrap().iter().map(|s| s.0).collect()
        }
    }

    impl SolidCraftEvaluator for Starts {
        fn evaluate(&self, _: &[u8], given: Duration, _: &str) -> Result<Value, String> {
            self.start("eval", given)?;
            Ok(cube())
        }
        fn run(
            &self,
            _: &[u8],
            _: &[Value],
            given: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            self.start("run", given)?;
            self.inspection.clone().map(|answer| vec![answer])
        }
    }

    fn cube() -> Value {
        json!({"bodies": [{"name": "Cube", "volume_mm3": 1000.0, "area_mm2": 600.0,
            "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}], "timeline": []})
    }

    #[test]
    fn a_design_answered_at_once_is_opened_once() {
        let cli = Starts::new(Duration::ZERO, Ok(cube()));
        let answer = measure_within(
            &cli,
            b"design",
            Duration::from_secs(120),
            "opening",
            crate::verify::measured_evaluation,
        );
        assert_eq!(answer, Ok(cube()));
        // The one start may use the time of both.
        let seen = cli.seen.lock().unwrap().clone();
        assert_eq!(seen, [("run", Duration::from_secs(150))]);
    }

    #[test]
    fn a_slow_first_start_leaves_the_second_what_is_left_of_one_deadline() {
        let takes = Duration::from_millis(50);
        let cli = Starts::new(takes, Err("synthetic refusal".to_owned()));
        let answer = measure_within(
            &cli,
            b"design",
            Duration::from_secs(10),
            "opening",
            crate::verify::measured_evaluation,
        );
        assert_eq!(answer, Ok(cube()));
        let seen = cli.seen.lock().unwrap().clone();
        assert_eq!(cli.commands(), ["run", "eval"]);
        assert_eq!(seen[0].1, Duration::from_secs(20));
        assert!(seen[1].1 <= Duration::from_secs(20) - takes, "{seen:?}");
        assert!(seen[1].1 > Duration::from_secs(10), "{seen:?}");
    }

    #[test]
    fn a_first_start_slower_than_its_old_share_still_answers() {
        // Longer than the evaluation's own limit, within that of both starts.
        let cli = Starts::new(Duration::from_millis(600), Ok(cube()));
        let answer = measure_within(
            &cli,
            b"design",
            Duration::from_millis(500),
            "opening",
            crate::verify::measured_evaluation,
        );
        assert_eq!(answer, Ok(cube()));
        assert_eq!(cli.commands(), ["run"]);
    }

    #[test]
    fn a_design_whose_time_ran_out_is_not_opened_again_and_says_so() {
        let cli = Starts::new(Duration::from_secs(60), Ok(cube()));
        let why = measure_within(
            &cli,
            b"design",
            Duration::from_millis(20),
            "opening",
            crate::verify::measured_evaluation,
        )
        .unwrap_err();
        assert_eq!(cli.commands(), ["run"]);
        assert!(
            why.starts_with("SolidCraft ran out of time after ")
                && why.ends_with(" s; on a faster or less busy computer it may convert"),
            "{why}"
        );
        assert!(out_of_time(&why) && transport_stop(&why));
    }

    #[test]
    fn work_without_a_deadline_stays_without_one() {
        let cli = Starts::new(Duration::ZERO, Err("synthetic refusal".to_owned()));
        measure_within(
            &cli,
            b"design",
            Duration::MAX,
            "opening",
            crate::verify::measured_evaluation,
        )
        .unwrap();
        let seen = cli.seen.lock().unwrap().clone();
        assert_eq!(seen, [("run", Duration::MAX), ("eval", Duration::MAX)]);
    }

    #[test]
    fn a_host_s_own_words_for_its_time_limit_are_replaced_by_ours() {
        let time = Duration::from_secs(90);
        let said = "cannot read /made-up/folder/a.sc: timed out";
        assert_eq!(in_own_words(said.to_owned(), time), ran_out(time));
        assert_eq!(whole_check(said.to_owned(), time), ran_out(time));
        let led = format!("{} (/made-up/folder/a.sc)", ran_out(time));
        assert_eq!(in_own_words(led, time), ran_out(time));
        // Said once, and never of anything else.
        assert_eq!(in_own_words(ran_out(time), Duration::ZERO), ran_out(time));
        let memory = "the computer was running low on memory";
        assert_eq!(in_own_words(memory.to_owned(), time), memory);
    }
}
