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
fn an_outline_from_the_finished_shape_is_kept_only_when_a_stored_body_confirms_the_step() {
    let kept = |stored: bool, compared: bool| -> Vec<u64> {
        let (model, step, mut history) = stated_fixture();
        if !stored {
            history.stored_states.remove(&1);
        }
        history.outlines.insert(3, "its sketch is gone");
        let (found, _) = walk(&model, &history, &step, false, Fault::None);
        let mut mapping =
            history::map(&model, &mut Report::default(), SolidCraftVersion::default());
        mapping.result = Ok(history);
        let cut = stop_unproven_outlines(&mut mapping, compared.then_some(&found));
        assert_eq!(cut, !(stored && compared));
        let history = mapping.result.unwrap();
        let ids = history.features.iter();
        ids.filter_map(|feature| feature["id"].as_u64()).collect()
    };
    assert_eq!(kept(true, true), [1, 2, 3, 4]);
    assert_eq!(kept(false, true), [1, 2]);
    assert_eq!(kept(true, false), [1, 2]);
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
        choices: Default::default(),
        clock: Default::default(),
        remedies: Default::default(),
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

/// A cup 30 mm wide and 20 mm high with a wall of 0.4 mm, whose last step rounds an outer and
/// an inner upright edge of one corner at 7.5 mm in one fillet.
fn cup() -> (Model, String, history::History) {
    let (model, step, _) = fixture();
    let block = |id: u64, name: &str, width: &str, height: &str, z: f64| {
        json!({"id": id, "name": name, "type": "box", "centred": true, "corner": [0.0, 0.0, z],
            "length": width, "width": width, "height": height, "suppressed": false,
            "operation": if id == 1 { "new_body" } else { "cut" }})
    };
    let mut outer = block(1, "Block", "30 mm", "20 mm", 10.0);
    outer["body_names"] = json!(["Cup"]);
    let history = history::History {
        next_id: 4,
        features: vec![
            outer,
            block(2, "Hollow", "29.2 mm", "19 mm", 10.5),
            json!({"id": 3, "name": "Corner", "type": "fillet", "suppressed": false,
                "body": "Cup", "edges": [CUP_OUTER, CUP_INNER], "radius": "7.5 mm",
                "style": {"type": "constant"}}),
        ],
        sources: [(1, 0), (2, 1), (3, 2)].into_iter().collect(),
        marker: Some(3),
        ..Default::default()
    };
    (model, step, history)
}

const CUP_OUTER: [f64; 3] = [-15.0, -15.0, 10.0];
const CUP_INNER: [f64; 3] = [-14.6, -14.6, 10.5];

/// Answers for [`cup`] as SolidCraft does: it refuses the outer round until the inner one has
/// filled the corner behind it, and with `always` even then.
#[derive(Debug)]
struct CupHost {
    always: bool,
}

impl CupHost {
    fn refusal(&self, design: &[u8]) -> Option<Value> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let mut filled = false;
        for fillet in doc["features"].as_array().unwrap() {
            if fillet["type"] != "fillet" {
                continue;
            }
            let picks = fillet["edges"].as_array().unwrap();
            if picks.contains(&json!(CUP_OUTER)) && (self.always || !filled) {
                return Some(json!([{"name": fillet["name"], "error": CUP_REFUSED}]));
            }
            filled |= picks.contains(&json!(CUP_INNER));
        }
        None
    }
}

const CUP_REFUSED: &str = "not supported yet: the fillet is larger than the faces beside its \
    edges allow, at the edge at (-15.000, -15.000, 10.000): the blend would break through a wall \
    into the hollow behind it; it builds at a radius of 1.355702 mm";

impl SolidCraftEvaluator for CupHost {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(match self.refusal(design) {
            Some(timeline) => json!({"bodies": [], "timeline": timeline}),
            None => json!({"bodies": [{"volume_mm3": 1.0, "center_of_mass": [0, 0, 0],
                "bbox": {"min": [0, 0, 0], "max": [1, 1, 1]}}], "timeline": []}),
        })
    }

    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        let mut edges = Vec::new();
        let mut faces = vec!["top".to_owned(), "bottom".to_owned(), "floor".to_owned()];
        for (side, half, low) in [("out", 15.0, 0.0), ("in", 14.6, 1.0)] {
            let corner = |k: usize, z: f64| {
                let (x, y) = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)][k % 4];
                [x * half, y * half, z]
            };
            let mut edge = |a: [f64; 3], b: [f64; 3], name: String| {
                let mid = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
                let length = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
                edges.push(
                    json!({"start": a, "end": b, "mid": mid, "length": length, "name": name}),
                );
            };
            for k in 0..4 {
                faces.push(format!("{side}{k}"));
                let before = (k + 3) % 4;
                edge(
                    corner(k, low),
                    corner(k, 20.0),
                    format!("{side}{before}|{side}{k}"),
                );
                let base = if side == "in" { "floor" } else { "bottom" };
                for (z, cap) in [(low, base), (20.0, "top")] {
                    edge(corner(k, z), corner(k + 1, z), format!("{cap}|{side}{k}"));
                }
            }
        }
        let faces: Vec<Value> = faces
            .iter()
            .map(|name| json!({"name": name, "area": 1.0, "point": [0, 0, 0]}))
            .collect();
        Ok(commands
            .iter()
            .map(|command| match command["command"].as_str().unwrap() {
                "document.inspect" => json!({"bodies": [{"name": "Cup"}], "timeline": []}),
                "model.edges" => json!({"body": "Cup", "edges": edges}),
                "model.faces" => json!({"body": "Cup", "faces": faces}),
                _ => json!({}),
            })
            .collect())
    }
}

/// Runs the repair of a refused fillet on [`cup`] with `host`.
fn round_cup(host: std::sync::Arc<dyn SolidCraftEvaluator>, why: &str) -> (bool, history::History) {
    let (model, step, history) = cup();
    let version = SolidCraftVersion::default();
    let writer = SolidCraftWriter::new()
        .evaluator(host)
        .target_version(Some(version));
    let mut mapping = history::map(&model, &mut Report::default(), version);
    mapping.result = Ok(history);
    let turned = writer
        .round_wall_in_turn(&model, &mut mapping, &step, why)
        .unwrap();
    (turned, mapping.result.unwrap())
}

fn assert_inner_first(history: &history::History) {
    let [_, _, inner, outer] = history.features.as_slice() else {
        panic!("{:?}", history.features);
    };
    assert_eq!(inner["edges"], json!([CUP_INNER]));
    assert_eq!(outer["edges"], json!([CUP_OUTER]));
    for step in [inner, outer] {
        assert_eq!(step["radius"], "7.5 mm");
        assert_eq!(step["body"], "Cup");
        assert_eq!(history.sources[&step["id"].as_u64().unwrap()], 2);
    }
    assert_eq!(
        (&inner["name"], &outer["name"]),
        (&json!("Corner"), &json!("Corner (2)"))
    );
    assert_eq!(outer["id"], 3, "the last step keeps the source step's id");
    assert_eq!(history.marker, Some(4));
}

#[test]
fn a_fillet_on_both_sides_of_a_thin_wall_is_written_inner_round_first() {
    let why = format!("feature \"Corner\" failed: {CUP_REFUSED}");
    let host = |always| std::sync::Arc::new(CupHost { always });
    let (turned, history) = round_cup(host(false), &why);
    assert!(turned);
    assert_inner_first(&history);

    // Another refusal, another step, or a wall SolidCraft can't round either way: as it was.
    let (_, _, before) = cup();
    let narrow = why.replace(
        "would break through a wall into the hollow behind it",
        "runs off a face into the material",
    );
    for (always, why) in [
        (true, why.clone()),
        (false, narrow),
        (false, why.replace("\"Corner\"", "\"Other\"")),
    ] {
        let (turned, history) = round_cup(host(always), &why);
        assert!(!turned, "{why}");
        assert_eq!(history.features, before.features, "{why}");
        assert_eq!(history.marker, before.marker);
    }
}

/// The same with SolidCraft itself, where `SOLIDCRAFT_CLI` names one.
#[cfg(all(unix, not(target_family = "wasm")))]
#[test]
fn solidcraft_builds_both_rounds_of_a_thin_wall_in_turn() {
    let Some(path) = std::env::var_os(CLI_ENV) else {
        return;
    };
    let cli = std::sync::Arc::new(CliEvaluator::new(path.into()));
    let writer = SolidCraftWriter::new()
        .evaluator(cli.clone())
        .target_version(Some(SolidCraftVersion::default()));
    let (model, step, history) = cup();
    let design = writer
        .history_design(&model, &history, &step, Live::History, false)
        .unwrap();
    let verify::Outcome::Differs(why) =
        verify::replay(cli.as_ref(), Duration::from_secs(120), &design).0
    else {
        return; // This SolidCraft rounds both edges in one step.
    };
    let (turned, history) = round_cup(cli.clone(), &why);
    assert!(turned, "{why}");
    assert_inner_first(&history);
    let design = writer
        .history_design(&model, &history, &step, Live::History, false)
        .unwrap();
    let measured = cli
        .measure(&design, Duration::from_secs(120), "cup")
        .unwrap();
    // Each round takes (1 - π/4) r² off a corner: the outer one off the cup, the inner one off
    // the hollow.
    let corner = (1.0 - std::f64::consts::FRAC_PI_4) * 7.5 * 7.5;
    let expected = (900.0 - corner) * 20.0 - (29.2 * 29.2 - corner) * 19.0;
    let volume = measured["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(
        (volume - expected).abs() < 1e-5 * expected,
        "{volume} is not {expected}"
    );
}
