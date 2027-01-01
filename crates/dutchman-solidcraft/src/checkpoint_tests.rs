//! Synthetic checkpoint states over the public generated-cube fixture. The evaluator
//! returns the same measurements through isolated prefixes and measured rollbacks.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use serde_json::json;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    Difference,
    MissingBox,
    RefusedBatch,
    MissingResult,
    RollError,
    TimelineError,
    BodyError,
    PersistentBodyError,
    Timeout,
}

#[derive(Debug)]
struct Host {
    batch: bool,
    fault: Fault,
    calls: Mutex<(usize, usize)>,
}

impl Host {
    fn measured(&self, id: u64) -> Value {
        let z = if id == 4 && matches!(self.fault, Fault::Difference) {
            12.0
        } else {
            5.0
        };
        let mut body = json!({"volume_mm3":1000.0,"faces":6,"center_of_mass":[5,5,z],"bbox":{"min":[0,0,z-5.0],"max":[10,10,z+5.0]}});
        if id == 3 && matches!(self.fault, Fault::MissingBox) {
            body.as_object_mut().unwrap().remove("bbox");
        }
        let mut bodies = vec![body];
        if (id == 2 && matches!(self.fault, Fault::BodyError))
            || matches!(self.fault, Fault::PersistentBodyError)
        {
            bodies.push(json!({"name":"Stored shell","error":"nonpositive mass or volume"}));
        }
        json!({"bodies":bodies,"timeline":[]})
    }
}

impl SolidCraftEvaluator for Host {
    fn supports_measured_rollbacks(&self) -> bool {
        self.batch
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, _: &str) -> Result<Value, String> {
        assert!(!timeout.is_zero());
        self.calls.lock().unwrap().0 += 1;
        if matches!(self.fault, Fault::Timeout) {
            std::thread::sleep(timeout);
            return Err("Synthetic timeout".into());
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let id = doc["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["type"] == "extrude" || f["name"] == "Stored base")
            .filter_map(|f| f["id"].as_u64())
            .next_back()
            .unwrap();
        Ok(self.measured(id))
    }
    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        assert!(self.batch);
        assert_eq!(label, "checkpoints");
        assert!(!timeout.is_zero());
        self.calls.lock().unwrap().1 += 1;
        if matches!(self.fault, Fault::RefusedBatch | Fault::Timeout) {
            return Err("Synthetic unsupported host".into());
        }
        let mut results = Vec::new();
        let mut ids = Vec::new();
        for pair in commands.as_chunks::<2>().0 {
            assert_eq!(pair[0]["command"], "timeline.roll_to");
            assert_eq!(
                pair[1],
                json!({"command":"document.inspect","params":{"measure":true}})
            );
            let id = pair[0]["params"]["feature"].as_u64().unwrap();
            ids.push(id);
            results.push(if matches!(self.fault, Fault::RollError) {
                json!({"error":"Synthetic rollback refusal"})
            } else {
                json!({"marker":id})
            });
            let mut measured = self.measured(id);
            if matches!(self.fault, Fault::TimelineError) {
                measured["timeline"] =
                    json!([{"name":"Synthetic feature","error":"Synthetic refusal"}]);
            }
            results.push(measured);
        }
        assert_eq!(ids, [2, 3, 4]); // The import helper at 1 is not a source checkpoint.
        if matches!(self.fault, Fault::MissingResult) {
            results.pop();
        }
        Ok(results)
    }
}

fn fixture() -> (Model, String, history::History) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let model = dutchman_core::read(
        dutchman_core::Format::FusionArchive,
        &path,
        &mut Report::default(),
    )
    .unwrap();
    let step = step::restate(&model, &mut Report::default()).unwrap();
    let mut history = history::History {
        next_id: 5,
        ..Default::default()
    };
    for id in 1..=4 {
        history
            .features
            .push(json!({"id":id,"type":"extrude","name":format!("Synthetic edit {id}")}));
        history
            .sources
            .insert(id, if id <= 2 { 0 } else { id as usize - 2 });
        if id != 1 {
            history.stored_bodies.insert(
                id,
                vec![verify::StoredBody {
                    lengths: None,
                    center: [5.0; 3],
                    exact: true,
                    volume: None,
                    faces: None,
                }],
            );
        }
    }
    (model, step, history)
}

/// What the mapping says of a feature with this name.
fn outcome(
    (name, status, reason): (&str, dutchman_core::FeatureStatus, Option<&str>),
) -> dutchman_core::FeatureOutcome {
    dutchman_core::FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: Default::default(),
        name: Some(name.to_owned()),
        kind: "synthetic".to_owned(),
        status,
        reason: reason.map(str::to_owned),
        ordinal: None,
        variant: None,
        profile_unverified: false,
        body_unchecked: false,
        reapplied: false,
        final_body: false,
        inferred: None,
        stated: None,
    }
}

/// A base, an extrude, a thread with its resize, and a step no history can carry: the full
/// replay never runs, and nothing compares the kept steps.
#[test]
fn a_thread_resize_nobody_confirmed_ends_the_history_before_it() {
    use dutchman_core::FeatureStatus::{Blocked, Mapped};
    let (model, step, _) = fixture();
    let writer = SolidCraftWriter::default()
        .verification(Verification::Off)
        .replay(Verification::Off)
        .target_version(Some(SolidCraftVersion::default()));
    for from_input in [false, true] {
        let mut mapping = history::map_with_sketches(
            &model,
            &mut Report::default(),
            SolidCraftVersion::default(),
            true,
        );
        mapping.features = [
            ("Base", Mapped, None),
            ("Extrude1", Mapped, None),
            ("Thread1", Mapped, None),
            ("Chamfer1", Blocked, Some("not supported yet")),
        ]
        .map(outcome)
        .into();
        mapping.result = Ok(history::History {
            features: vec![
                json!({"id": 1, "type": "import", "name": "Base"}),
                json!({"id": 2, "type": "extrude", "name": "Extrude1"}),
                json!({"id": 3, "type": "offset_face", "name": "Thread1 size"}),
                json!({"id": 4, "type": "thread", "name": "Thread1"}),
            ],
            sources: [(1, 0), (2, 1), (3, 2), (4, 2)].into(),
            input_resizes: if from_input { [3].into() } else { [].into() },
            next_id: 5,
            total: 4,
            stop: Some("Chamfer1: not supported yet".to_owned()),
            ..Default::default()
        });
        let check = writer
            .partial(
                &model,
                &mut mapping,
                &step,
                None,
                &mut Report::default(),
                None,
                None,
            )
            .unwrap();
        assert!(matches!(check, Check::Partial(_)), "{check:?}");
        let history = mapping.result.as_ref().unwrap();
        let ids: Vec<_> = history.features.iter().map(|f| f["id"].clone()).collect();
        let thread = &mapping.features[2];
        if from_input {
            assert_eq!(ids, [1, 2]);
            assert_eq!(thread.status, Blocked);
            for said in [thread.reason.as_ref(), history.stop.as_ref()] {
                assert!(said.unwrap().contains("\"Thread1\""), "{said:?}");
            }
        } else {
            assert_eq!(ids, [1, 2, 3, 4]);
            assert_eq!(thread.status, Mapped);
        }
        assert_eq!(mapping.features[1].status, Mapped);
        assert_eq!(
            mapping.features[3].reason.as_deref(),
            Some("not supported yet")
        );
    }
}

#[test]
fn checkpoint_batches_preserve_fixture_stops_and_skip_helper_states() {
    let (model, step, history) = fixture();
    let writer = SolidCraftWriter::default().target_version(Some(SolidCraftVersion::default()));
    for fault in [
        Fault::None,
        Fault::Difference,
        Fault::MissingBox,
        Fault::RefusedBatch,
        Fault::MissingResult,
        Fault::RollError,
        Fault::TimelineError,
    ] {
        let mut outcomes = Vec::new();
        for batch in [false, true] {
            let host = Host {
                batch,
                fault,
                calls: Mutex::new((0, 0)),
            };
            outcomes.push(writer.checkpoint_stop(
                &model,
                &history,
                &step,
                &host,
                Duration::from_secs(120),
                &mut Report::default(),
            ));
            let (evals, runs) = *host.calls.lock().unwrap();
            if batch && matches!(fault, Fault::None | Fault::Difference) {
                assert_eq!((evals, runs), (0, 1));
            } else if batch {
                assert_eq!(runs, 1);
                assert!(evals > 0);
            } else {
                assert_eq!(runs, 0);
            }
        }
        assert_eq!(outcomes[0], outcomes[1], "{fault:?}");
        match fault {
            Fault::None => assert_eq!(outcomes[0], Some(None)),
            Fault::Difference => assert_eq!(outcomes[0].as_ref().unwrap().as_ref().unwrap().0, 2),
            Fault::MissingBox => {
                assert_eq!(outcomes[0], Some(Some((1, CHECKPOINT_UNVERIFIED.into()))))
            }
            _ => {}
        }
    }
}

#[test]
fn checkpoint_batches_do_not_jump_over_missing_source_measurements() {
    let (model, step, mut history) = fixture();
    history.stored_bodies.remove(&3);
    let host = Host {
        batch: true,
        fault: Fault::None,
        calls: Mutex::new((0, 0)),
    };
    assert_eq!(
        SolidCraftWriter::default()
            .target_version(Some(SolidCraftVersion::default()))
            .checkpoint_stop(
                &model,
                &history,
                &step,
                &host,
                Duration::from_secs(120),
                &mut Report::default()
            ),
        Some(Some((1, CHECKPOINT_UNVERIFIED.into())))
    );
    assert_eq!(*host.calls.lock().unwrap(), (1, 0));
}

#[cfg(all(unix, not(target_family = "wasm")))]
#[test]
fn checkpoint_cli_capability_uses_the_discovered_version_line() {
    use std::os::unix::fs::PermissionsExt;
    for (version, supported) in [("0.18.2", false), ("0.52.0", true), ("0.53.0", true)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solidcraft-cli");
        std::fs::write(
            &path,
            format!("#!/bin/sh\nprintf 'solidcraft-cli {version}\\n'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cli = CliEvaluator::new(&path);
        assert!(!cli.supports_measured_rollbacks()); // No discovery is performed here.
        assert_eq!(
            verify::solidcraft_version(&Verification::With(path)),
            Some(format!("solidcraft-cli {version}"))
        );
        assert_eq!(cli.supports_measured_rollbacks(), supported);
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
fn measurement_cli(version: &str, measured: &Value) -> (tempfile::TempDir, CliEvaluator, Value) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("solidcraft-cli");
    let full = json!({"bodies":[{"name":"Synthetic cube","volume_mm3":1000.0,
        "area_mm2":600.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}}],
        "timeline":[],"full_eval":true});
    let program = r#"#!/bin/sh
kind=$1
if [ "$kind" = --version ]; then printf 'solidcraft-cli @VERSION@\n'; exit 0; fi
if [ "$kind" = run ]; then
    case "$(cat "$2")" in
        *'"command":"document.inspect"'*'"measure":true'*) ;;
        *) exit 78 ;;
    esac
fi
while [ "$#" -gt 0 ]; do
    if [ "$1" = --json-out ]; then shift; out=$1; break; fi
    shift
done
if [ "$kind" = run ]; then printf '%s\n' '[@MEASURED@]' > "$out";
elif [ "$kind" = eval ]; then printf '%s\n' '@FULL@' > "$out";
else exit 79; fi
"#
    .replace("@VERSION@", version)
    .replace("@MEASURED@", &measured.to_string())
    .replace("@FULL@", &full.to_string());
    std::fs::write(&path, program).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    verify::solidcraft_version(&Verification::With(path.clone())).unwrap();
    (dir, CliEvaluator::new(path), full)
}

#[cfg(all(unix, not(target_family = "wasm")))]
#[test]
fn checkpoint_measurements_keep_full_evaluation_api_and_older_cli_checks() {
    let measured = json!({"bodies":[{"name":"Synthetic cube","volume_mm3":1000.0,
        "area_mm2":600.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}}],"timeline":[]});
    for version in ["0.18.2", "0.52.0", "0.53.0"] {
        let (_dir, cli, full) = measurement_cli(version, &measured);
        assert_eq!(
            cli.evaluate(b"synthetic", Duration::from_secs(5), "original")
                .unwrap(),
            full
        );
        assert_eq!(
            cli.measure(b"synthetic", Duration::from_secs(5), "original")
                .unwrap(),
            if version == "0.53.0" {
                measured.clone()
            } else {
                full
            }
        );
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
#[test]
fn checkpoint_measurements_fall_back_for_incomplete_answers_and_body_free_designs() {
    let complete = json!({"bodies":[{"name":"Synthetic cube","volume_mm3":1000.0,
        "area_mm2":600.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}}],"timeline":[]});
    let mut no_area = complete.clone();
    no_area["bodies"][0]
        .as_object_mut()
        .unwrap()
        .remove("area_mm2");
    let mut no_box = complete.clone();
    no_box["bodies"][0].as_object_mut().unwrap().remove("bbox");
    for measured in [
        no_area,
        no_box,
        json!({"bodies":[],"timeline":[]}),
        json!({"bodies":[],"timeline":[{"error":{"message":"Synthetic unknown error shape"}}]}),
    ] {
        let (_dir, cli, full) = measurement_cli("0.53.0", &measured);
        assert_eq!(
            cli.measure(b"synthetic", Duration::from_secs(5), "original")
                .unwrap(),
            full
        );
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
#[test]
fn checkpoint_measurements_preserve_named_timeline_refusals() {
    let measured = json!({"bodies":[],"timeline":[{"name":"Synthetic refused feature","error":"Synthetic refusal"}]});
    let (_dir, cli, _) = measurement_cli("0.53.0", &measured);
    assert_eq!(
        cli.measure(b"synthetic", Duration::from_secs(5), "prefix")
            .unwrap(),
        measured
    );
}

#[test]
fn checkpoint_measurement_reuse_forwards_the_verification_request() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Debug, Default)]
    struct Measured(AtomicUsize);
    impl SolidCraftEvaluator for Measured {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Err("Synthetic full evaluation was not requested".into())
        }
        fn measure(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(
                json!({"bodies":[{"name":"Synthetic cube","volume_mm3":1000.0,
                "area_mm2":600.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}}],"timeline":[]}),
            )
        }
        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            Err("Synthetic commands were not requested".into())
        }
    }
    let host = std::sync::Arc::new(Measured::default());
    let reuse = evaluator::Reusing::new(host.clone());
    let first = reuse
        .measure(b"same synthetic design", Duration::from_secs(1), "import")
        .unwrap();
    assert_eq!(
        reuse
            .measure(b"same synthetic design", Duration::from_secs(1), "opening")
            .unwrap(),
        first
    );
    assert_eq!(host.0.load(Ordering::SeqCst), 1);
}

#[test]
fn source_import_body_error_keeps_checkpoint_but_rebuilt_body_error_stops_it() {
    let (model, step, mut history) = fixture();
    history
        .stored_bodies
        .get_mut(&2)
        .unwrap()
        .push(verify::StoredBody {
            lengths: None,
            center: [25.0; 3],
            exact: true,
            volume: None,
            faces: None,
        });
    let host = Host {
        batch: false,
        fault: Fault::BodyError,
        calls: Mutex::default(),
    };
    let writer = SolidCraftWriter::default().target_version(Some(SolidCraftVersion::default()));
    let mut report = Report::default();
    // A body created by a replayed feature still stops the checkpoint.
    assert_eq!(
        writer.checkpoint_stop(
            &model,
            &history,
            &step,
            &host,
            Duration::from_secs(120),
            &mut report
        ),
        Some(Some((0, CHECKPOINT_UNVERIFIED.into())))
    );
    assert!(report.losses().is_empty());
    history.features[1] = json!({"id":2,"type":"import","name":"Stored base",
        "body_names":["Stored shell"]});
    assert_eq!(
        writer.checkpoint_stop(
            &model,
            &history,
            &step,
            &host,
            Duration::from_secs(120),
            &mut report
        ),
        Some(None)
    );
    let notes = format!("{:?}", report.losses());
    assert!(notes.contains("Stored shell"), "{notes}");
    assert!(notes.contains("nonpositive mass or volume"), "{notes}");
    // The exception does not hide a mismatch in a measured source body.
    history.stored_bodies.get_mut(&2).unwrap()[0].center = [50.0; 3];
    assert!(writer
        .checkpoint_stop(
            &model,
            &history,
            &step,
            &host,
            Duration::from_secs(120),
            &mut report
        )
        .unwrap()
        .is_some());
}

#[test]
fn earlier_source_import_body_error_is_unchecked_at_later_checkpoints() {
    for batch in [false, true] {
        let (model, step, mut history) = fixture();
        // The base import survives into checkpoints after replayed edits.
        history.features[1] = json!({"id":2,"type":"import","name":"Stored base",
            "body_names":["Stored shell"]});
        for stored in history.stored_bodies.values_mut() {
            stored.push(verify::StoredBody {
                lengths: None,
                center: [25.0; 3],
                exact: true,
                volume: None,
                faces: None,
            });
        }
        let host = Host {
            batch,
            fault: Fault::PersistentBodyError,
            calls: Mutex::default(),
        };
        let writer = SolidCraftWriter::default().target_version(Some(SolidCraftVersion::default()));
        let mut report = Report::default();
        assert_eq!(
            writer.checkpoint_stop(
                &model,
                &history,
                &step,
                &host,
                Duration::from_secs(120),
                &mut report
            ),
            Some(None)
        );
        assert!(format!("{:?}", report.losses()).contains("Stored shell"));
        // Naming a different imported body cannot excuse a replay-side error.
        history.features[1]["body_names"] = json!(["Other stored body"]);
        assert_eq!(
            writer.checkpoint_stop(
                &model,
                &history,
                &step,
                &host,
                Duration::from_secs(120),
                &mut Report::default()
            ),
            Some(Some((0, CHECKPOINT_UNVERIFIED.into())))
        );
        history.features[1]["body_names"] = json!(["Stored shell"]);
        history.stored_bodies.get_mut(&2).unwrap()[0].center = [50.0; 3];
        assert!(writer
            .checkpoint_stop(
                &model,
                &history,
                &step,
                &host,
                Duration::from_secs(120),
                &mut Report::default()
            )
            .unwrap()
            .is_some());
    }
}

#[derive(Debug)]
struct DelayedHost {
    host: Host,
    delay: Duration,
}
impl SolidCraftEvaluator for DelayedHost {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        std::thread::sleep(self.delay);
        self.host.evaluate(design, timeout, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        std::thread::sleep(self.delay);
        self.host.run(design, commands, timeout, label)
    }
}

#[test]
fn checkpoint_and_prefix_work_stops_do_not_depend_on_host_speed() {
    let (model, step, history) = fixture();
    let mut baseline = None;
    for delay in [Duration::ZERO, Duration::from_millis(2)] {
        for _ in 0..4 {
            let host = std::sync::Arc::new(DelayedHost {
                host: Host {
                    batch: false,
                    fault: Fault::None,
                    calls: Mutex::default(),
                },
                delay,
            });
            let writer = SolidCraftWriter::new().evaluator(host.clone());
            let checkpoint = writer.checkpoint_stop(
                &model,
                &history,
                &step,
                host.as_ref(),
                Duration::from_secs(120),
                &mut Report::default(),
            );
            if let Some(expected) = &baseline {
                assert_eq!(&checkpoint, expected);
            } else {
                baseline = Some(checkpoint);
            }
            let stopped = work::with_limit("checkpoint localization", 1, || {
                writer.checkpoint_stop(
                    &model,
                    &history,
                    &step,
                    host.as_ref(),
                    Duration::from_secs(120),
                    &mut Report::default(),
                )
            })
            .unwrap()
            .unwrap();
            assert!(
                stopped
                    .1
                    .contains("checkpoint localization exhausted its work budget of 1 proof steps"),
                "{stopped:?}"
            );
            let mut mapping =
                history::map(&model, &mut Report::default(), writer.resolved_version());
            mapping.result = Ok(history.clone());
            let calls_check = work::with_limit("partial-prefix evaluator calls", 0, || {
                writer.partial(
                    &model,
                    &mut mapping,
                    &step,
                    None,
                    &mut Report::default(),
                    None,
                    None,
                )
            })
            .unwrap();
            assert!(
                matches!(calls_check, Check::Flattened(ref why) if why.contains("partial-prefix evaluator calls exhausted its work budget of 0 proof steps")),
                "{calls_check:?}"
            );
            mapping.result = Ok(history.clone());
            let check = work::with_limit("partial-prefix verification", 0, || {
                writer.partial(
                    &model,
                    &mut mapping,
                    &step,
                    None,
                    &mut Report::default(),
                    None,
                    None,
                )
            })
            .unwrap();
            assert!(
                matches!(check, Check::Flattened(ref why) if why.contains("partial-prefix verification exhausted its work budget of 0 proof steps")),
                "{check:?}"
            );
        }
    }
}

/// The fixture with the source's own cube stored after each source row, volume included.
fn stated_fixture() -> (Model, String, history::History) {
    use dutchman_core::design_history::states::measures::{MeasuredBody, StoredBox, StoredStep};
    let (model, step, mut history) = fixture();
    history.stored_bodies.clear();
    let cube = ([0.0; 3], [10.0; 3]);
    for row in 0..3 {
        history.stored_states.insert(
            row,
            StoredStep {
                bodies: vec![MeasuredBody {
                    id: "synthetic:body#1".into(),
                    bounds: Some(StoredBox {
                        outer: cube,
                        inner: Some(cube),
                    }),
                    faces: None,
                    volume: Some((1000.0, 0.0)),
                    centroid: Some(([5.0; 3], 0.0)),
                    area: None,
                    pieces: 1,
                    as_it_ends: false,
                }],
                counted: true,
                complete: true,
                may_be_short: false,
            },
        );
    }
    (model, step, history)
}

fn set_volume(history: &mut history::History, row: usize, volume: Option<f64>) {
    let step = history.stored_states.get_mut(&row).unwrap();
    step.bodies[0].volume = volume.map(|volume| (volume, 0.0));
}

fn walk(
    model: &Model,
    history: &history::History,
    step: &str,
    batch: bool,
    fault: Fault,
) -> (StateWalk, (usize, usize)) {
    let host = std::sync::Arc::new(Host {
        batch,
        fault,
        calls: Mutex::default(),
    });
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .target_version(Some(SolidCraftVersion::default()));
    let walk = writer.state_walk(model, history, step);
    let calls = *host.calls.lock().unwrap();
    (walk, calls)
}

fn confirmed(walk: &StateWalk) -> Vec<usize> {
    walk.confirmed.iter().copied().collect()
}

#[test]
fn a_step_that_may_fill_a_hole_is_kept_only_when_a_stored_volume_proves_it() {
    // The replay holds 1000 mm3 and six faces, the filled shape. A source with a hole there
    // stores less volume, or more faces: a small hole in a large plate changes only the faces.
    for (volume, faces, kept) in [
        (Some(1000.0), Some((6, 6)), true),
        (Some(900.0), Some((7, 7)), false),
        (Some(999.95), Some((7, 7)), false),
        (Some(1000.0), Some((7, 7)), false),
        (Some(1000.0), None, false),
        (None, Some((6, 6)), false),
    ] {
        let (model, step, mut history) = stated_fixture();
        set_volume(&mut history, 1, volume);
        history.stored_states.get_mut(&1).unwrap().bodies[0].faces = faces;
        history.holes_unknown.insert(3);
        let (found, _) = walk(&model, &history, &step, false, Fault::None);
        let mut mapping =
            history::map(&model, &mut Report::default(), SolidCraftVersion::default());
        mapping.result = Ok(history);
        assert_eq!(stop_unproven_holes(&mut mapping, Some(&found)), !kept);
        let left: Vec<u64> = mapping
            .result
            .unwrap()
            .features
            .iter()
            .filter_map(|feature| feature["id"].as_u64())
            .collect();
        let expected: &[u64] = if kept { &[1, 2, 3, 4] } else { &[1, 2] };
        assert_eq!(left, expected, "{volume:?} {faces:?}");
    }
}

#[test]
fn a_replay_is_compared_with_the_states_the_source_stores() {
    let (model, step, history) = stated_fixture();
    for batch in [false, true] {
        let (same, calls) = walk(&model, &history, &step, batch, Fault::None);
        assert_eq!(same.stop, None);
        assert_eq!(confirmed(&same), [0, 1, 2]);
        // One launch for all the steps where the host can roll its timeline.
        assert_eq!(calls, if batch { (0, 1) } else { (3, 0) });

        let (moved, calls) = walk(&model, &history, &step, batch, Fault::Difference);
        // Single launches stop at the last step that agrees before the one that differs.
        assert_eq!(confirmed(&moved), if batch { vec![0, 1] } else { vec![1] });
        assert_eq!(calls, if batch { (0, 1) } else { (2, 0) });
        let (source, reason) = moved.stop.unwrap();
        assert_eq!(source, 2);
        assert!(
            reason.contains("Synthetic edit 4: body differs from the source after this feature")
                && reason.contains("box is 7.0 mm off")
                && !reason.contains("could not be checked"),
            "{reason}"
        );
    }
}

#[test]
fn one_step_that_cannot_be_measured_costs_the_others_nothing() {
    let (model, step, history) = stated_fixture();
    for batch in [false, true] {
        let (found, calls) = walk(&model, &history, &step, batch, Fault::MissingBox);
        assert_eq!(found.stop, None);
        assert_eq!(confirmed(&found), [0, 2]);
        assert_eq!(calls, if batch { (0, 1) } else { (3, 0) });
    }
    // A launch without a usable answer is replaced by single ones.
    for fault in [Fault::RefusedBatch, Fault::MissingResult] {
        let (found, calls) = walk(&model, &history, &step, true, fault);
        assert_eq!(confirmed(&found), [0, 1, 2], "{fault:?}");
        assert_eq!(calls, (3, 1));
    }
    // One that runs out of time ends them: the others would take as long.
    for (batch, calls) in [(false, (1, 0)), (true, (1, 1))] {
        let host = std::sync::Arc::new(Host {
            batch,
            fault: Fault::Timeout,
            calls: Mutex::default(),
        });
        let writer = SolidCraftWriter::new()
            .evaluator(host.clone())
            .timeout(Duration::from_millis(5))
            .target_version(Some(SolidCraftVersion::default()));
        // So short a timeout would allow no launch at all.
        let found = work::with_limit("stored state checks", 8, || {
            writer.state_walk(&model, &history, &step)
        });
        assert!(found.stop.is_none() && found.confirmed.is_empty());
        assert_eq!(*host.calls.lock().unwrap(), calls);
    }
    // After a failed roll the measurement is of another step.
    let (found, _) = walk(&model, &history, &step, true, Fault::RollError);
    assert!(found.stop.is_none() && found.confirmed.is_empty());
}

#[test]
fn a_difference_after_unknown_steps_stops_after_the_last_step_compared() {
    let (model, step, mut history) = stated_fixture();
    history.stored_states.remove(&1);
    let (found, _) = walk(&model, &history, &step, false, Fault::Difference);
    let (source, reason) = found.stop.unwrap();
    // The difference shows after the fourth edit, and may have come in with the third.
    assert_eq!(source, 1);
    assert!(
        reason.contains("the steps from Synthetic edit 3 on could not be checked"),
        "{reason}"
    );
    history.stored_states.clear();
    let (nothing, calls) = walk(&model, &history, &step, false, Fault::Difference);
    assert_eq!((nothing.stop, calls), (None, (0, 0)));
}

#[test]
fn a_whole_replay_that_differs_keeps_the_steps_that_were_confirmed() {
    let (model, _, history) = stated_fixture();
    let stopped = |rows: &[usize]| {
        let version = SolidCraftVersion::default();
        let mut mapping = history::map(&model, &mut Report::default(), version);
        mapping.result = Ok(history.clone());
        let walk = StateWalk {
            confirmed: rows.iter().copied().collect(),
            ..StateWalk::default()
        };
        let stopped = SolidCraftWriter::stop_after_confirmed(&mut mapping, Some(&walk), "Whole");
        let history = mapping.result.unwrap();
        let left: Vec<usize> = history::stored_states::steps(&history)
            .iter()
            .map(|(_, row)| *row)
            .collect();
        (stopped, left, history.stop)
    };
    let (stops, left, why) = stopped(&[0, 1]);
    assert!(stops);
    assert_eq!(left, [0, 1]);
    assert!(
        why.as_deref()
            .is_some_and(|why| why
                .contains("Whole; Synthetic edit 3 is the last step that matches the bodies")),
        "{why:?}"
    );
    // A step between that nothing confirmed stays before a later one that was.
    assert_eq!(stopped(&[1]).1, [0, 1]);
    // Nothing to go by, or nothing after the last confirmed step: the caller decides.
    for rows in [&[][..], &[2], &[0, 1, 2]] {
        let (stops, left, _) = stopped(rows);
        assert!(!stops);
        assert_eq!(left, [0, 1, 2]);
    }
}

#[test]
fn a_whole_replay_that_differs_gives_up_its_confirmed_last_step_only() {
    let (model, _, history) = stated_fixture();
    let stopped = |rows: &[usize]| {
        let version = SolidCraftVersion::default();
        let mut mapping = history::map(&model, &mut Report::default(), version);
        mapping.result = Ok(history.clone());
        let walk = StateWalk {
            confirmed: rows.iter().copied().collect(),
            ..StateWalk::default()
        };
        let stops = SolidCraftWriter::stop_before_last(&mut mapping, Some(&walk), "Whole");
        let history = mapping.result.unwrap();
        let left: Vec<usize> = history::stored_states::steps(&history)
            .iter()
            .map(|(_, row)| *row)
            .collect();
        (stops, left, history.stop)
    };
    let (stops, left, why) = stopped(&[0, 1, 2]);
    assert!(stops);
    assert_eq!(left, [0, 1]);
    let why = why.unwrap();
    assert!(
        why.contains("Synthetic edit 4 matches the bodies the source stores")
            && why.contains("stops after Synthetic edit 3"),
        "{why}"
    );
    // What nothing confirmed just before the last step goes with it.
    assert_eq!(stopped(&[0, 2]).1, [0]);
    // Nothing confirmed before it, or the last step isn't confirmed: the caller decides.
    for rows in [&[][..], &[2], &[0, 1]] {
        let (stops, left, _) = stopped(rows);
        assert!(!stops);
        assert_eq!(left, [0, 1, 2]);
    }
}

/// Answers every design with one box, lighter by what each of its edits takes away.
#[derive(Debug)]
struct Lighter;
impl SolidCraftEvaluator for Lighter {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let features = doc["features"].as_array().unwrap().iter();
        let taken: f64 = features
            .filter_map(|feature| feature["taken"].as_f64())
            .sum();
        Ok(
            json!({"bodies":[{"volume_mm3":1000.0 - taken,"faces":6,"center_of_mass":[5,5,5],
            "bbox":{"min":[0,0,0],"max":[10,10,10]}}],"timeline":[]}),
        )
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands are needed".into())
    }
}

#[test]
fn a_whole_replay_that_differs_ends_at_the_last_step_the_source_shows_the_same() {
    let (model, step, history) = stated_fixture();
    let why = "replay differs (a body's area is 600.100000 mm², the original's 600.000000 mm² \
               (difference 0.100000 mm²))";
    let checked = |volumes: [Option<f64>; 3], change: &dyn Fn(&mut history::History)| {
        let mut history = history.clone();
        for (row, volume) in volumes.into_iter().enumerate() {
            set_volume(&mut history, row, volume);
            let stored = history.stored_states.get_mut(&row).unwrap();
            // Nothing says that the source shows every body here.
            stored.counted = false;
            stored.complete = false;
        }
        // The second and the third step each take 10 mm³ away.
        for feature in &mut history.features[2..] {
            feature["taken"] = json!(10.0);
        }
        change(&mut history);
        let writer = SolidCraftWriter::new()
            .evaluator(std::sync::Arc::new(Lighter))
            .target_version(Some(SolidCraftVersion::default()));
        let mut mapping = history::map(&model, &mut Report::default(), writer.resolved_version());
        mapping.result = Ok(history);
        mapping.features = ["Synthetic edit 2", "Synthetic edit 3", "Synthetic edit 4"]
            .map(|name| outcome((name, dutchman_core::FeatureStatus::Mapped, None)))
            .into();
        let check = writer
            .partial(
                &model,
                &mut mapping,
                &step,
                Some(why.to_owned()),
                &mut Report::default(),
                None,
                None,
            )
            .unwrap();
        let rows = mapping.result.map(|history| {
            let steps = history::stored_states::steps(&history);
            steps.iter().map(|(_, row)| *row).collect::<Vec<_>>()
        });
        let unchecked = mapping.features.iter().enumerate();
        let unchecked = unchecked.filter(|(_, feature)| feature.body_unchecked);
        let unchecked: Vec<usize> = unchecked.map(|(row, _)| row).collect();
        (check, rows.unwrap_or_default(), unchecked)
    };
    let message = |check: Check| match check {
        Check::Partial(message) => message,
        other => panic!("{other:?}"),
    };
    let [first, second, third] = [Some(1000.0), Some(990.0), Some(980.0)];
    let compared = "the bodies they make match the ones the original stores at that point";
    // The last step's volume isn't known closely enough to say that it is right.
    let (check, rows, unchecked) = checked([first, second, None], &|_| ());
    assert_eq!(rows, [0, 1]);
    assert!(unchecked.is_empty(), "{unchecked:?}");
    let message_kept = message(check);
    for part in [
        why,
        "Synthetic edit 3 is the last step that matches the bodies the source shows there",
        compared,
    ] {
        assert!(message_kept.contains(part), "{message_kept}");
    }
    // A step whose volume isn't known isn't kept either.
    assert_eq!(checked([first, None, None], &|_| ()).1, [0]);
    // The last step is right by its own state, and the whole still differs.
    assert_eq!(checked([first, second, third], &|_| ()).1, [0, 1]);
    // A step that changes nothing stays, but nothing says that it is right.
    let (check, rows, unchecked) = checked([first, first, None], &|history| {
        history.features[2]["taken"] = json!(0.0);
    });
    assert_eq!((rows, unchecked), (vec![0, 1], vec![1]));
    let idle = message(check);
    assert!(!idle.contains(compared), "{idle}");
    // The third step wrote into the second, which matched only with that.
    let (_, rows, _) = checked([first, second, None], &|history| {
        let after = history.features.clone();
        let mut before = after.clone();
        before[2]["taken"] = json!(200.0);
        let edits = history::Edit::between(&before, &after);
        history.consumed.insert(2, edits);
    });
    assert_eq!(rows, [0]);
    // Nothing the source shows confirms a step, or it shows a body the replay doesn't have.
    let twice = |history: &mut history::History| {
        for stored in history.stored_states.values_mut() {
            stored.bodies.push(stored.bodies[0].clone());
        }
    };
    for (check, rows, _) in [
        checked([None; 3], &|_| ()),
        checked([first, second, third], &twice),
    ] {
        assert!(matches!(check, Check::Flattened(_)), "{check:?}");
        assert!(rows.is_empty(), "{rows:?}");
    }
}

#[test]
fn material_lost_in_the_middle_of_a_history_stops_it_there() {
    let (model, step, mut history) = stated_fixture();
    // The replay keeps the box and loses material in the third edit, as a fillet that deletes
    // part of its body does. The last step agrees in place.
    set_volume(&mut history, 1, Some(1200.0));
    set_volume(&mut history, 2, None);
    for batch in [false, true] {
        let (found, _) = walk(&model, &history, &step, batch, Fault::None);
        let (source, reason) = found.stop.unwrap();
        assert_eq!(source, 1);
        assert!(reason.contains("volume is 1000.000000 mm³"), "{reason}");
    }
    // Agreeing again at the last step doesn't excuse it.
    set_volume(&mut history, 2, Some(1000.0));
    for batch in [false, true] {
        let (found, _) = walk(&model, &history, &step, batch, Fault::None);
        assert_eq!(found.stop.unwrap().0, 1);
    }
    // Unless the state in between may be short of the step's last changes.
    history.stored_states.get_mut(&1).unwrap().may_be_short = true;
    for batch in [false, true] {
        let (short, _) = walk(&model, &history, &step, batch, Fault::None);
        assert_eq!(short.stop, None);
        assert_eq!(confirmed(&short), [0, 2]);
    }
}

/// Answers every step with the same bodies, so no step after the first changes anything.
#[derive(Debug)]
struct Unchanging {
    bodies: Value,
    batch: bool,
}
impl SolidCraftEvaluator for Unchanging {
    fn supports_measured_rollbacks(&self) -> bool {
        self.batch
    }
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(json!({"bodies": self.bodies, "timeline": []}))
    }
    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        assert!(self.batch);
        Ok(commands
            .iter()
            .map(|_| json!({"bodies": self.bodies, "timeline": []}))
            .collect())
    }
}

/// The first two steps are stored with a face whose direction nothing confirms, so they have an
/// area and neither a volume nor a box. The third is stored with a volume the replay misses.
#[test]
fn steps_that_agree_only_in_area_stay_before_a_later_difference() {
    use dutchman_core::design_history::states::measures::StoredArea;
    let (model, step, mut history) = stated_fixture();
    // As SolidCraft reports a body with one torus among its faces.
    let bodies = json!([{"volume_mm3": 1000.0, "area_mm2": 600.0, "faces": 6,
        "face_types": {"plane": 5, "other": 1}, "center_of_mass": [5, 5, 5],
        "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}]);
    set_volume(&mut history, 2, Some(900.0));
    let mut found = |area: f64, batch: bool| {
        for row in 0..2 {
            let stored = &mut history.stored_states.get_mut(&row).unwrap().bodies[0];
            (stored.bounds, stored.volume, stored.centroid) = (None, None, None);
            stored.area = Some(StoredArea {
                value: area,
                declared: true,
                bounds: Some(([0.0; 3], [10.0; 3])),
                faces: Some((6, 6)),
            });
        }
        SolidCraftWriter::new()
            .evaluator(std::sync::Arc::new(Unchanging {
                bodies: bodies.clone(),
                batch,
            }))
            .target_version(Some(SolidCraftVersion::default()))
            .state_walk(&model, &history, &step)
    };
    for batch in [false, true] {
        let kept = found(600.0, batch);
        assert!(confirmed(&kept).is_empty(), "nothing checked their shape");
        let (source, reason) = kept.stop.unwrap();
        assert_eq!(source, 2, "batch {batch}: {reason}");
        assert!(
            reason.contains("Synthetic edit 4: body differs from the source after this feature")
                && reason.contains("the source's 900.000000 mm³")
                && !reason.contains("could not be checked"),
            "{reason}"
        );
        // An area that is off says nothing: no difference there, and nothing to keep them by.
        let (source, reason) = found(600.06, batch).stop.unwrap();
        assert_eq!(source, 0, "batch {batch}: {reason}");
        assert!(
            reason.contains("Synthetic edit 4: body differs")
                && reason.contains("the steps from Synthetic edit 2 on could not be checked"),
            "{reason}"
        );
    }
}

/// Two 10 mm cubes, 50 mm apart, of which the replay changes neither: its third edit, a
/// Boolean of the kind `operation`, was given the wrong one. `volumes`: the first cube's in the
/// source after each step.
fn wrong_body_walk(operation: &str, volumes: [f64; 3], batch: bool) -> StateWalk {
    use dutchman_core::design_history::states::measures::StoredBox;
    let (model, step, mut history) = stated_fixture();
    history.features[2]["operation"] = json!(operation);
    for (row, volume) in volumes.into_iter().enumerate() {
        set_volume(&mut history, row, Some(volume));
        let state = history.stored_states.get_mut(&row).unwrap();
        let mut second = state.bodies[0].clone();
        let bounds = ([50.0, 0.0, 0.0], [60.0, 10.0, 10.0]);
        second.id = "synthetic:body#2".into();
        second.bounds = Some(StoredBox {
            outer: bounds,
            inner: Some(bounds),
        });
        second.volume = Some((1000.0, 0.0));
        second.centroid = Some(([55.0, 5.0, 5.0], 0.0));
        state.bodies.push(second);
    }
    let cube = |x: f64| {
        json!({"volume_mm3": 1000.0, "center_of_mass": [x + 5.0, 5.0, 5.0],
            "bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]}})
    };
    SolidCraftWriter::new()
        .evaluator(std::sync::Arc::new(Unchanging {
            bodies: json!([cube(0.0), cube(50.0)]),
            batch,
        }))
        .target_version(Some(SolidCraftVersion::default()))
        .state_walk(&model, &history, &step)
}

#[test]
fn a_cut_on_the_wrong_body_stops_the_history_at_the_cut() {
    for batch in [false, true] {
        for (operation, what, after) in [
            // Too small a change for the state after the cut alone to show it: without the state
            // before it, the history stopped only at the next step.
            ("cut", "cut", 999.95),
            ("cut", "cut", 800.0),
            ("join", "join", 1000.05),
            ("intersect", "intersection", 800.0),
        ] {
            let found = wrong_body_walk(operation, [1000.0, after, 700.0], batch);
            let (source, reason) = found.stop.unwrap();
            assert_eq!(source, 1, "{operation} {after}, batch {batch}: {reason}");
            assert!(
                reason.contains(&format!(
                    "Synthetic edit 3: this {what} changes nothing in the rebuilt design, but in \
                     the source it changes a body's volume from 1000.000000 mm³ to {after:.6} mm³"
                )),
                "{reason}"
            );
        }
        // Nothing after the cut differs enough to be noticed either.
        let found = wrong_body_walk("cut", [1000.0, 999.95, 999.95], batch);
        assert_eq!(found.stop.unwrap().0, 1);
    }
}

#[test]
fn a_cut_that_removes_nothing_in_the_source_either_stays() {
    for batch in [false, true] {
        let found = wrong_body_walk("cut", [1000.0; 3], batch);
        assert_eq!(found.stop, None);
        assert_eq!(confirmed(&found), [0, 1, 2]);
        // A later difference is the later step's.
        let found = wrong_body_walk("cut", [1000.0, 1000.0, 700.0], batch);
        let (source, reason) = found.stop.unwrap();
        assert_eq!(source, 2);
        assert!(
            reason.contains("Synthetic edit 4: body differs"),
            "{reason}"
        );
        // An edit that is no Boolean is judged by the state after it alone.
        let found = wrong_body_walk("new_body", [1000.0, 999.95, 999.95], batch);
        assert_eq!(found.stop, None);
    }
}

#[test]
fn an_outside_cut_whose_stored_state_disagrees_is_proved_without_it() {
    use history::infer::{Fit, Measure};
    let inside = || {
        Ok(Fit::Matches(Measure {
            against: dutchman_core::InferredAgainst::OriginalShape,
            deviation: None,
        }))
    };
    let unused = || -> Result<Fit, String> { panic!("the state decided") };
    let refused = || Err("material lies outside".to_owned());
    let differs = || Some(Err("the box differs".to_owned()));
    // A state that agrees settles it.
    assert!(matches!(
        result_proof(Some(Ok(())), true, unused),
        Ok(Fit::Matches(Measure {
            against: dutchman_core::InferredAgainst::StoredBodies,
            ..
        }))
    ));
    // One that disagrees, or none, leaves the proof the cut had before.
    for agrees in [differs(), None] {
        assert!(matches!(
            result_proof(agrees.clone(), true, inside),
            Ok(Fit::Matches(_))
        ));
        assert_eq!(
            result_proof(agrees, true, refused).unwrap_err(),
            "material lies outside"
        );
    }
    // Other proofs have only the state.
    assert_eq!(
        result_proof(differs(), false, unused).unwrap_err(),
        "the box differs"
    );
    assert!(result_proof(None, false, unused).is_err());
}

#[test]
fn a_result_agrees_with_a_stored_state_in_box_volume_and_number() {
    let (model, step, history) = fixture();
    let host = std::sync::Arc::new(Host {
        batch: false,
        fault: Fault::None,
        calls: Mutex::default(),
    });
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .target_version(Some(SolidCraftVersion::default()));
    let cube = verify::StoredBody {
        lengths: Some([10.0; 3]),
        center: [5.0; 3],
        exact: true,
        volume: Some(1000.0),
        faces: None,
    };
    let agrees = |stored: &[verify::StoredBody]| {
        writer
            .agrees_with_result(&model, &history, &step, host.as_ref(), stored)
            .is_ok()
    };
    assert!(agrees(&[cube]));
    let mut taller = cube;
    taller.lengths = Some([10.0, 10.0, 20.0]);
    assert!(!agrees(&[taller]));
    let mut lighter = cube;
    lighter.volume = Some(900.0);
    assert!(!agrees(&[lighter]));
    assert!(!agrees(&[cube, cube]));
}

#[test]
fn a_step_that_differs_from_a_state_that_may_be_short_stays_unchecked() {
    let history = history::History {
        features: [1, 2, 3].map(|id| json!({"id": id})).into(),
        // The fourth feature was cut off.
        sources: [(1, 10), (2, 11), (3, 12), (4, 13)].into(),
        ..Default::default()
    };
    let walk = StateWalk {
        stop: None,
        confirmed: [10, 13].into(),
        shown: Default::default(),
        idle: Default::default(),
        holes_proven: Default::default(),
        unsure: vec![(12, "Mirror".to_owned()), (13, "Cut off".to_owned())],
    };
    for (walk, end, confirmed) in [
        (Some(&walk), false, vec![10]),
        // The bodies at the end agree: only the step that differs from its own state is left.
        (Some(&walk), true, vec![10, 11]),
        (None, true, vec![10, 11, 12]),
        (None, false, vec![]),
    ] {
        let compared = Compared::of(&history, walk, end);
        assert_eq!(compared.confirmed, confirmed.into_iter().collect());
        let unsure: &[&str] = if walk.is_some() { &["Mirror"] } else { &[] };
        assert_eq!(compared.unsure, unsure);
    }
}

/// Answers every design with this many equal boxes.
#[derive(Debug)]
struct Boxes(usize);
impl SolidCraftEvaluator for Boxes {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let body = json!({"volume_mm3":1000.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}});
        Ok(json!({"bodies":vec![body; self.0],"timeline":[]}))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands are needed".into())
    }
}

#[test]
fn the_last_of_several_cuts_without_a_region_must_leave_a_body() {
    let (model, step, history) = fixture();
    let writer = SolidCraftWriter::default().target_version(Some(SolidCraftVersion::default()));
    let check = |several: bool, bodies: usize| {
        let mut history = history.clone();
        if several {
            history.features[3][history::SEVERAL_RESULT] = json!(true);
        }
        writer.outside_contained(
            &model,
            &mut history,
            4,
            &step,
            std::sync::Arc::new(Boxes(bodies)),
            &work::Budget::calls(Duration::from_secs(120), "test"),
        )
    };
    assert!(matches!(
        check(true, 1),
        Ok(history::infer::Fit::Matches(_))
    ));
    assert!(check(true, 0).unwrap_err().contains("leave no body"));
    // Any other cut without a region still needs a recorded result.
    assert!(check(false, 1).unwrap_err().contains("no recorded result"));
}

/// Answers every design with one body above the line v = 0 and one below it.
#[derive(Debug)]
struct Above([&'static str; 2]);
impl SolidCraftEvaluator for Above {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let body = |name: &str, low: f64| {
            json!({"name":name,"volume_mm3":8.0,
                "bbox":{"min":[-1.0,low,-1.0],"max":[1.0,low + 2.0,1.0]}})
        };
        let [above, below] = self.0;
        Ok(json!({"bodies":[body(above, 2.0), body(below, -4.0)],"timeline":[]}))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands are needed".into())
    }
}

#[test]
fn the_cuts_of_one_open_cut_must_meet_the_same_body() {
    let (model, step, history) = fixture();
    let writer = SolidCraftWriter::default().target_version(Some(SolidCraftVersion::default()));
    let bodies = ["Upper", "Lower"];
    let check = |sides: [&str; 2], one_step: bool, named: [[&'static str; 2]; 2]| {
        let mut history = history.clone();
        for (feature, side) in history.features.iter_mut().skip(2).zip(sides) {
            feature["operation"] = json!("cut");
            feature[history::OUTSIDE_BOUNDS] = json!({"origin":[0,0,0],"x":[1,0,0],"y":[0,1,0],
                "low":[-9,-9],"high":[9,9],"open_side":side,
                "entities":[{"geometry":{"kind":"line",
                    "start":{"u":-1.0,"v":0.0},"end":{"u":1.0,"v":0.0}}}]});
        }
        if one_step {
            history.sources.insert(4, 1);
        }
        let mut prove = |id: u64, names: [&'static str; 2]| {
            writer.outside_contained(
                &model,
                &mut history,
                id,
                &step,
                std::sync::Arc::new(Above(names)),
                &work::Budget::calls(Duration::from_secs(120), "test"),
            )
        };
        let [before, after] = named;
        prove(3, before).unwrap();
        prove(4, after).map(|_| ())
    };
    // One side of the source's cut meets the upper body and the other one the lower body.
    assert_eq!(
        check(["left", "right"], true, [bodies, bodies]),
        Err(format!("{} (Upper, Lower)", verify::PARTS_DIFFER))
    );
    assert_eq!(check(["left", "left"], true, [bodies, bodies]), Ok(()));
    // Two source cuts can take from two bodies.
    assert_eq!(check(["left", "right"], false, [bodies, bodies]), Ok(()));
    // The first side divided the upper body, and the second one meets the new piece.
    assert_eq!(
        check(["left", "right"], true, [bodies, ["Upper", "Upper (1)"]]),
        Ok(())
    );
    // Bodies that share a name cannot be told apart.
    assert_eq!(
        check(["left", "left"], true, [bodies, ["Upper", "Upper"]]),
        Err(verify::PARTS_DIFFER.to_owned())
    );
}

#[test]
fn a_flange_search_evaluates_the_original_once() {
    use crate::history::infer::Host as _;
    #[derive(Debug, Default)]
    struct Labelled(Mutex<Vec<String>>);
    impl SolidCraftEvaluator for Labelled {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Err("Synthetic full evaluation was not requested".into())
        }
        fn measure(&self, _: &[u8], _: Duration, label: &str) -> Result<Value, String> {
            self.0.lock().unwrap().push(label.to_owned());
            Ok(
                json!({"bodies":[{"name":"Synthetic cube","volume_mm3":1000.0,
                "area_mm2":600.0,"bbox":{"min":[0,0,0],"max":[10,10,10]}}],"timeline":[]}),
            )
        }
        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            Err("Synthetic commands were not requested".into())
        }
    }
    let (model, step, history) = fixture();
    let host = std::sync::Arc::new(Labelled::default());
    let writer = SolidCraftWriter::new()
        .target_version(Some(SolidCraftVersion::default()))
        .evaluator(host.clone());
    let stored = DesignStates::new(&model, &[], true);
    let mut measuring = Measuring {
        writer: &writer,
        model: &model,
        step: &step,
        progress: None,
        stored: &stored,
        search: None,
        rejected: None,
        refuted_copies: None,
        choices: Default::default(),
        clock: Default::default(),
        kept: Default::default(),
    };
    // With no time left for sketch profiles, nothing more is measured.
    measuring.clock.budget = Duration::ZERO;
    assert_eq!(
        measuring.state_fit(&history, &[]),
        crate::history::infer::Fit::Unknown
    );
    assert_eq!(measuring.same_solids(&history, &history), None);
    assert!(measuring.start_search(Duration::from_secs(60)));
    measuring.search_fit(&history);
    measuring.search_fit(&history);
    let labels = host.0.lock().unwrap();
    let originals = labels.iter().filter(|label| *label == "original").count();
    assert_eq!(originals, 1, "{labels:?}");
    assert!(labels.len() > 2, "{labels:?}");
}

/// A volume or face count missing on either side leaves the shape unconfirmed.
#[test]
fn a_whole_shape_needs_every_measure_on_both_sides() {
    let stored = verify::StoredBody {
        lengths: Some([10.0; 3]),
        center: [5.0; 3],
        exact: true,
        volume: Some(1000.0),
        faces: Some(6),
    };
    let replayed = verify::Placed {
        lengths: Some([10.0; 3]),
        center: Some([5.0; 3]),
        size: Some(300.0_f64.sqrt()),
        volume: Some(1000.0),
        faces: Some(6),
    };
    let whole = |stored, replayed| verify::whole_shape_matches(Some(&[stored]), Some(&[replayed]));
    assert!(whole(stored, replayed));
    for (volume, faces) in [(None, Some(6)), (Some(1000.0), None)] {
        let short = verify::Placed {
            volume,
            faces,
            ..replayed
        };
        assert!(!whole(stored, short), "replayed {volume:?} {faces:?}");
        let short = verify::StoredBody {
            volume,
            faces,
            ..stored
        };
        assert!(!whole(short, replayed), "stored {volume:?} {faces:?}");
    }
}

/// Answers every design with this one body.
#[derive(Debug)]
struct OneBody(Value);
impl SolidCraftEvaluator for OneBody {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(json!({"bodies": [self.0], "timeline": []}))
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands are needed".into())
    }
}

/// A 10 mm square face with round holes of 1 mm radius, extruded by 10 mm or turned once about
/// an axis 5 mm beside it. The holes lie symmetrically, so a filled one moves no center and
/// changes no box: only the volume and the face count tell.
#[test]
fn a_partial_history_with_a_filled_hole_never_says_that_its_bodies_match() {
    use std::f64::consts::PI;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Known {
        Shape,
        VolumeAtTheSteps,
        VolumeAtTheEnd,
        PlaceAtTheSteps,
        PlaceAtTheEnd,
    }
    let said = |revolve: bool, holes: u32, filled: bool, known: Known, unmeasured: &str| {
        let (model, step, mut history) = stated_fixture();
        // The volume one square millimeter of the face makes, and the faces of a full body.
        let (kind, high, sweep, sides, area) = if revolve {
            ("revolve", [10.0, 15.0, 15.0], 20.0 * PI, 4, 800.0 * PI)
        } else {
            ("extrude", [10.0; 3], 10.0, 6, 600.0)
        };
        let low = if revolve {
            [0.0, -15.0, -15.0]
        } else {
            [0.0; 3]
        };
        let center = [0, 1, 2].map(|k: usize| f64::midpoint(low[k], high[k]));
        let volume = |holes: u32| (100.0 - PI * f64::from(holes)) * sweep;
        let made = if filled { 0 } else { holes };
        let mut body = json!({"volume_mm3": volume(made), "center_of_mass": center,
            "faces": sides + made, "area_mm2": area, "bbox": {"min": low, "max": high}});
        body.as_object_mut().unwrap().remove(unmeasured);
        for feature in &mut history.features {
            feature["type"] = json!(kind);
        }
        let shape = known == Known::Shape;
        for state in history.stored_states.values_mut() {
            let stored = &mut state.bodies[0];
            let bounds = stored.bounds.as_mut().unwrap();
            (bounds.outer, bounds.inner) = ((low, high), Some((low, high)));
            let measured = shape || known == Known::VolumeAtTheSteps;
            stored.volume = measured.then_some((volume(holes), 0.0));
            stored.centroid = measured.then_some((center, 0.0));
            let sides = u64::from(sides + holes);
            stored.faces = shape.then_some((sides, sides));
        }
        if matches!(known, Known::VolumeAtTheEnd | Known::PlaceAtTheEnd) {
            history.stored_states.clear();
        }
        let measured = shape || known == Known::VolumeAtTheEnd;
        history.stored_bodies.insert(
            4,
            vec![verify::StoredBody {
                lengths: Some([0, 1, 2].map(|k: usize| high[k] - low[k])),
                center,
                exact: true,
                volume: measured.then(|| volume(holes)),
                faces: measured.then(|| u64::from(sides + holes)),
            }],
        );
        let writer = SolidCraftWriter::new()
            .evaluator(std::sync::Arc::new(OneBody(body)))
            .target_version(Some(SolidCraftVersion::default()));
        let mut mapping = history::map(&model, &mut Report::default(), writer.resolved_version());
        mapping.result = Ok(history);
        let check = writer
            .partial(
                &model,
                &mut mapping,
                &step,
                None,
                &mut Report::default(),
                None,
                None,
            )
            .unwrap();
        format!("{check:?}")
    };
    let says_match = |said: &str| said.contains("the bodies they make match");
    for revolve in [false, true] {
        for holes in [1, 2] {
            for known in [
                Known::Shape,
                Known::VolumeAtTheSteps,
                Known::VolumeAtTheEnd,
                Known::PlaceAtTheSteps,
                Known::PlaceAtTheEnd,
            ] {
                let filled = said(revolve, holes, true, known, "");
                assert!(
                    !says_match(&filled),
                    "revolve {revolve}, {holes} holes, {known:?}: {filled}"
                );
                // The right body is said to match where its shape is known, and only there.
                let right = said(revolve, holes, false, known, "");
                assert_eq!(
                    says_match(&right),
                    !matches!(known, Known::PlaceAtTheSteps | Known::PlaceAtTheEnd),
                    "revolve {revolve}, {holes} holes, {known:?}: {right}"
                );
            }
            // A measure SolidCraft does not give of the rebuilt body was not compared.
            for unmeasured in ["volume_mm3", "faces"] {
                for filled in [true, false] {
                    let known = Known::VolumeAtTheEnd;
                    let said = said(revolve, holes, filled, known, unmeasured);
                    assert!(
                        !says_match(&said),
                        "revolve {revolve}, {holes} holes, no {unmeasured}: {said}"
                    );
                }
            }
        }
    }
}

/// Answers a 10 mm cube of 1000 mm3, or of `past` while a live fillet runs past the face beside
/// it, and counts the designs it is asked for.
#[derive(Debug)]
struct Narrow {
    past: f64,
    calls: Mutex<usize>,
}

impl SolidCraftEvaluator for Narrow {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        *self.calls.lock().unwrap() += 1;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let past = doc["features"].as_array().unwrap().iter().any(|feature| {
            feature["type"] == "fillet"
                && feature["suppressed"] != true
                && feature["overflow"] == "roll_past"
        });
        let volume = if past { self.past } else { 1000.0 };
        Ok(
            json!({"bodies": [{"name": "Body1", "volume_mm3": volume, "area_mm2": 600.0,
                "faces": 6, "closed": true, "center_of_mass": [5, 5, 5],
                "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}], "timeline": []}),
        )
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".into())
    }
}

/// [`stated_fixture`] with each feature of `rounds`, by id, as a fillet of one edge.
fn rounded_fixture(rounds: &[u64]) -> (Model, String, history::History) {
    let (model, step, mut history) = stated_fixture();
    for feature in &mut history.features {
        let id = feature["id"].as_u64().unwrap();
        if rounds.contains(&id) {
            *feature = json!({"id": id, "type": "fillet", "name": format!("Round {id}"),
                "suppressed": false, "radius": "12 mm", "style": {"type": "constant"},
                "edges": [[5.0, 0.0, 10.0]], "overflow": "roll_past"});
        }
    }
    (model, step, history)
}

/// The rows whose fillets keep an edge after the check left the first `kept` features, and how
/// many replays that took.
fn edges_kept(
    (model, step, history): &(Model, String, history::History),
    past: f64,
    kept: usize,
) -> (Vec<usize>, usize) {
    let host = std::sync::Arc::new(Narrow {
        past,
        calls: Mutex::default(),
    });
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .target_version(Some(SolidCraftVersion::default()));
    let mut left = history.clone();
    left.features.truncate(kept);
    let rows = writer.edges_to_keep(model, history, Some(&left), step);
    let calls = *host.calls.lock().unwrap();
    (rows.into_iter().collect(), calls)
}

#[test]
fn a_round_keeps_the_far_edge_only_when_the_stored_body_then_matches() {
    let fixture = rounded_fixture(&[4]);
    assert_eq!(edges_kept(&fixture, 900.0, 3), (vec![2], 2));
    // The history did not end at the fillet.
    assert_eq!(edges_kept(&fixture, 900.0, 4), (vec![], 0));
    assert_eq!(edges_kept(&fixture, 900.0, 2), (vec![], 1));
    // The step before it differs already.
    let mut earlier = rounded_fixture(&[4]);
    set_volume(&mut earlier.2, 1, Some(950.0));
    assert_eq!(edges_kept(&earlier, 900.0, 2), (vec![], 1));
    // The stored body has the round that runs past: nothing else is tried.
    assert_eq!(edges_kept(&fixture, 1000.0, 3), (vec![], 1));
    // Neither round makes the stored body.
    let mut neither = rounded_fixture(&[4]);
    set_volume(&mut neither.2, 2, Some(950.0));
    assert_eq!(edges_kept(&neither, 900.0, 3), (vec![], 2));
    // The steps before the fillet have no stored body, so the history was cut before them.
    let mut unchecked = rounded_fixture(&[4]);
    unchecked.2.stored_states.remove(&1);
    assert_eq!(edges_kept(&unchecked, 900.0, 2), (vec![2], 2));
    unchecked.2.stored_states.remove(&0);
    assert_eq!(edges_kept(&unchecked, 900.0, 0), (vec![2], 2));
    // No stored body to compare with.
    let mut unstated = rounded_fixture(&[4]);
    unstated.2.stored_states.remove(&2);
    assert_eq!(edges_kept(&unstated, 900.0, 3), (vec![], 0));
}

#[test]
fn later_rounds_that_keep_an_edge_are_found_in_the_same_pass() {
    assert_eq!(
        edges_kept(&rounded_fixture(&[3, 4]), 900.0, 2),
        (vec![1, 2], 4)
    );
}

#[test]
fn only_a_lone_constant_round_of_a_fusion_design_is_tried_again() {
    for (key, value) in [
        ("edges", json!([[5.0, 0.0, 10.0], [0.0, 5.0, 10.0]])),
        ("style", json!({"type": "chord"})),
        ("type", json!("chamfer")),
        ("suppressed", json!(true)),
        // A target without the field.
        ("overflow", Value::Null),
    ] {
        let mut fixture = rounded_fixture(&[4]);
        fixture.2.features[3][key] = value;
        assert_eq!(edges_kept(&fixture, 900.0, 3), (vec![], 0), "{key}");
    }
    let (_, step, history) = rounded_fixture(&[4]);
    let other = crate::testing::from_format("inventor");
    assert_eq!(edges_kept(&(other, step, history), 900.0, 3), (vec![], 0));
}

#[test]
fn a_whole_history_keeps_the_far_edge_when_only_that_matches_the_final_body() {
    // The round that runs past is kept wherever it matches.
    for (past, overflow) in [(900.0, "keep_edges"), (1000.0, "roll_past")] {
        let (model, step, mut history) = rounded_fixture(&[4]);
        let writer = SolidCraftWriter::new()
            .evaluator(std::sync::Arc::new(Narrow {
                past,
                calls: Mutex::default(),
            }))
            .target_version(Some(SolidCraftVersion::default()));
        let written = writer
            .history_design(&model, &history, &step, Live::History, false)
            .unwrap();
        let mut report = Report::default();
        let outcome = writer
            .check_forms(&model, &mut history, &step, &written, None, &mut report)
            .unwrap();
        assert_eq!(outcome, verify::Outcome::Matches);
        assert_eq!(history.features[3]["overflow"], overflow);
    }
}

const ROLLED_PAST: &str = "Couldn't keep the edge here, so the round rolls past it.";

/// Answers a cube of 1000 mm3, less 50 for each live fillet of `needs` that runs past the face
/// beside it. A live fillet of `warns` that is to keep an edge says that it ran past it. With
/// `silent`, a design with a fillet of `needs` that runs past gets no answer.
#[derive(Debug, Default)]
struct Several {
    needs: Vec<u64>,
    warns: Vec<u64>,
    silent: bool,
    calls: Mutex<usize>,
}

impl SolidCraftEvaluator for Several {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        *self.calls.lock().unwrap() += 1;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let mut past = 0.0;
        let mut timeline = Vec::new();
        for feature in doc["features"].as_array().unwrap() {
            if feature["type"] != "fillet" || feature["suppressed"] == true {
                continue;
            }
            let id = feature["id"].as_u64().unwrap();
            let keeps = feature["overflow"] == "keep_edges";
            if self.needs.contains(&id) && !keeps {
                past += 1.0;
            }
            if self.warns.contains(&id) && keeps {
                // SolidCraft joins the warnings of one feature.
                timeline.push(json!({"name": feature["name"], "error": null,
                    "warning": format!("Synthetic note; {ROLLED_PAST}")}));
            }
        }
        if self.silent && past > 0.0 {
            return Err("Synthetic silence".into());
        }
        Ok(
            json!({"bodies": [{"name": "Body1", "volume_mm3": 1000.0 - 50.0 * past,
                "area_mm2": 600.0, "faces": 6, "closed": true, "center_of_mass": [5, 5, 5],
                "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}], "timeline": timeline}),
        )
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".into())
    }
}

/// [`fixture`] followed by `count` fillets of one edge, with the ids from 5 on.
fn rounds_fixture(count: u64) -> (Model, String, history::History) {
    let (model, step, mut history) = fixture();
    history.stored_bodies.clear();
    for id in 5..5 + count {
        history.features.push(
            json!({"id": id, "type": "fillet", "name": format!("Round {id}"),
            "suppressed": false, "radius": "12 mm", "style": {"type": "constant"},
            "edges": [[5.0, 0.0, 10.0]], "overflow": "roll_past"}),
        );
        history.sources.insert(id, id as usize - 2);
    }
    history.next_id = 5 + count;
    (model, step, history)
}

/// The fillets that keep an edge after the check of a whole history, its outcome, and how many
/// designs SolidCraft was asked for.
fn whole_check(
    (model, step, mut history): (Model, String, history::History),
    host: Several,
) -> (Vec<u64>, verify::Outcome, usize) {
    let host = std::sync::Arc::new(host);
    let writer = SolidCraftWriter::new()
        .evaluator(host.clone())
        .target_version(Some(SolidCraftVersion::default()));
    let written = writer
        .history_design(&model, &history, &step, Live::History, false)
        .unwrap();
    let outcome = writer
        .check_forms(
            &model,
            &mut history,
            &step,
            &written,
            None,
            &mut Report::default(),
        )
        .unwrap();
    let kept = history
        .features
        .iter()
        .filter(|feature| feature["overflow"] == "keep_edges")
        .map(|feature| feature["id"].as_u64().unwrap())
        .collect();
    let calls = *host.calls.lock().unwrap();
    (kept, outcome, calls)
}

#[test]
fn only_the_rounds_of_a_whole_history_that_need_it_keep_an_edge() {
    for needs in [vec![5], vec![6], vec![5, 6]] {
        let host = Several {
            needs: needs.clone(),
            ..Default::default()
        };
        let (kept, outcome, _) = whole_check(rounds_fixture(2), host);
        assert_eq!(outcome, verify::Outcome::Matches);
        assert_eq!(kept, needs);
    }
}

#[test]
fn rounds_that_solidcraft_says_ran_past_the_edge_are_put_back_together() {
    // Without the warnings, telling three of eight apart takes more replays than there are.
    let host = Several {
        needs: vec![6, 9, 12],
        warns: vec![5, 7, 8, 10, 11],
        ..Default::default()
    };
    let (kept, outcome, _) = whole_check(rounds_fixture(8), host);
    assert_eq!(outcome, verify::Outcome::Matches);
    assert_eq!(kept, [6, 9, 12]);
}

#[test]
fn no_round_keeps_an_edge_when_the_replays_do_not_settle_which_ones_need_it() {
    let host = Several {
        needs: (5..21).collect(),
        ..Default::default()
    };
    let (kept, outcome, calls) = whole_check(rounds_fixture(16), host);
    assert!(matches!(outcome, verify::Outcome::Differs(_)));
    assert!(kept.is_empty(), "{kept:?}");
    // The first check and the one with all of them, and the limit; each opens two designs.
    assert!(calls <= 2 * (2 + MAX_KEPT_REPLAYS), "{calls}");
}

#[test]
fn an_unverified_pattern_or_an_older_target_gives_no_reason_to_keep_an_edge() {
    let host = |silent| Several {
        needs: vec![5],
        silent,
        ..Default::default()
    };
    let mut pattern = rounds_fixture(1);
    pattern.2.pattern_replay_required = true;
    let (kept, outcome, calls) = whole_check(pattern, host(true));
    assert!(
        matches!(&outcome, verify::Outcome::Differs(why) if why.starts_with(PATTERN_UNVERIFIED)),
        "{outcome:?}"
    );
    assert_eq!((kept, calls), (vec![], 2));

    let mut older = rounds_fixture(1);
    for feature in &mut older.2.features {
        feature.as_object_mut().unwrap().remove("overflow");
    }
    let (kept, outcome, calls) = whole_check(older, host(false));
    assert!(matches!(outcome, verify::Outcome::Differs(_)));
    assert_eq!((kept, calls), (vec![], 2));
}

#[test]
fn a_stored_body_that_could_not_be_compared_is_no_reason_to_keep_an_edge() {
    let (model, step, history) = rounded_fixture(&[4]);
    let mut left = history.clone();
    left.features.truncate(3);
    for (silent, found) in [(false, vec![2]), (true, vec![])] {
        let writer = SolidCraftWriter::new()
            .evaluator(std::sync::Arc::new(Several {
                needs: vec![4],
                silent,
                ..Default::default()
            }))
            .target_version(Some(SolidCraftVersion::default()));
        let rows = writer.edges_to_keep(&model, &history, Some(&left), &step);
        assert_eq!(rows.into_iter().collect::<Vec<_>>(), found);
    }
}

#[test]
fn a_rebuild_for_kept_edges_stands_only_when_it_gains_steps_and_loses_none() {
    use dutchman_core::FeatureStatus::{Blocked, Mapped};
    let (model, _, history) = fixture();
    let built = |statuses: [dutchman_core::FeatureStatus; 4]| {
        let mut mapping =
            history::map(&model, &mut Report::default(), SolidCraftVersion::default());
        mapping.result = Ok(history.clone());
        mapping.features = ["base", "first", "second", "later"]
            .into_iter()
            .zip(statuses)
            .map(|(name, status)| {
                let mut row = outcome((name, status, None));
                row.source_id = Some(name.to_owned());
                row
            })
            .collect();
        mapping
    };
    let before = built([Mapped, Blocked, Blocked, Blocked]);
    let further = |after: &history::Mapping| goes_further(&before, after, "first");
    // The second fillet failed for a reason of its own.
    assert!(further(&built([Mapped, Mapped, Blocked, Blocked])));
    assert!(further(&built([Mapped, Mapped, Mapped, Mapped])));
    assert!(!further(&built([Mapped, Blocked, Blocked, Blocked])));
    assert!(!further(&built([Mapped, Blocked, Mapped, Mapped])));
    assert!(!further(&built([Blocked, Mapped, Mapped, Mapped])));
    let mut refused = built([Mapped; 4]);
    refused.result = Err("Synthetic refusal".to_owned());
    assert!(!further(&refused));
}
