#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use dutchman_core::{Check, Error, FeatureOutcome, FeatureStatus, Mode, Model, Report, Writer};
use dutchman_solidcraft::saved::{Finished, SavedParameter, StepMeasure};
use dutchman_solidcraft::MappedHistory;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{generate, FusionWriter};

// Synthetic history rows, authored here to test script text and outcomes.
fn rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Profile", "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [{"id": "p1", "pos": [0, 0]}],
                "curves": [{"id": "c1", "type": "circle", "c": 0, "r": 2}],
                "constraints": [{"id": "k1", "type": "radius", "c": 0, "value": 2, "param": "R"}]}}),
        json!({"id": 2, "name": "Solid", "type": "extrude", "sketch": 1,
            "profiles": {"type": "all"}, "operation": "new_body",
            "extent": {"distance": "H", "direction": "positive"}}),
    ]
}

fn outcome(name: &str, kind: &str) -> FeatureOutcome {
    FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: Default::default(),
        name: Some(name.to_owned()),
        kind: kind.to_owned(),
        status: FeatureStatus::Mapped,
        reason: None,
        ordinal: None,
        variant: None,
        profile_unverified: false,
        reapplied: false,
        final_body: false,
        inferred: None,
    }
}

fn mapping(features: Result<Vec<Value>, String>) -> MappedHistory {
    MappedHistory {
        features,
        sketches: vec![rows()[0].clone()],
        outcomes: vec![outcome("Profile", "sketch"), outcome("Solid", "extrude")],
        parameter_values: BTreeMap::new(),
    }
}

fn parameters() -> Vec<SavedParameter> {
    let parameter = |name: &str, expression: &str, value, model| SavedParameter {
        name: name.to_owned(),
        expression: expression.to_owned(),
        unit: "mm".to_owned(),
        value,
        model,
        comment: String::new(),
    };
    vec![
        parameter("R", "2 mm", Some(2.0), false),
        parameter("H", "R * 2.5", None, true),
    ]
}

fn finished() -> Finished {
    Finished {
        step: "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned(),
        volume_mm3: 20.0,
        area_mm2: 88.0,
        bbox_mm: [[-2.0, -2.0, 0.0], [2.0, 2.0, 5.0]],
        center_mm: [0.0, 0.0, 2.5],
        bodies: 1,
        faces: 3,
        steps: vec![StepMeasure {
            id: 2,
            name: "Solid".to_owned(),
            bodies: 1,
            volume_mm3: 20.0,
            bbox_mm: [[-2.0, -2.0, 0.0], [2.0, 2.0, 5.0]],
            center_mm: [0.0, 0.0, 2.5],
        }],
    }
}

fn written(
    writer: &FusionWriter,
    mapping: &MappedHistory,
    finished: Option<&Finished>,
) -> Result<(String, Report), Error> {
    let mut bytes = Vec::new();
    let mut report = Report::default();
    writer.write_history(
        "Pad",
        mapping,
        &parameters(),
        finished,
        &mut bytes,
        &mut report,
    )?;
    Ok((String::from_utf8(bytes).unwrap(), report))
}

/// The design data and entry point, after the two runtime files and the id line.
fn tail(script: &str) -> &str {
    let runtime = format!("{}\n{}\n", generate::CORE, generate::MORE);
    script
        .strip_prefix(&runtime)
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1
}

#[test]
fn a_rebuilt_history_matches_the_golden_script() {
    let finished = finished();
    let (script, report) =
        written(&FusionWriter::new(), &mapping(Ok(rows())), Some(&finished)).unwrap();
    assert_eq!(tail(&script), include_str!("../tests/golden/pad.py"));
    let outcome = report.outcome().unwrap();
    assert_eq!(outcome.mode, Mode::History);
    assert!(matches!(outcome.check, Check::Unverified(_)));
    assert!(outcome
        .features
        .iter()
        .all(|feature| feature.status == FeatureStatus::Mapped));
}

#[test]
fn a_step_without_a_handler_ends_the_history_there() {
    let mut rows = rows();
    rows.push(json!({"id": 3, "name": "Later", "type": "step_from_the_future"}));
    let mut mapping = mapping(Ok(rows));
    mapping
        .outcomes
        .push(outcome("Later", "step_from_the_future"));
    let finished = finished();
    let (_, report) = written(&FusionWriter::new(), &mapping, Some(&finished)).unwrap();
    let outcome = report.outcome().unwrap();
    assert_eq!(outcome.mode, Mode::PartialHistory);
    let Check::Partial(why) = &outcome.check else {
        panic!("{:?}", outcome.check)
    };
    assert!(why.contains("\"Later\""), "{why}");
    let status: Vec<_> = outcome.features.iter().map(|f| f.status).collect();
    assert_eq!(
        status,
        [
            FeatureStatus::Mapped,
            FeatureStatus::Mapped,
            FeatureStatus::Blocked
        ]
    );
    assert!(outcome.features[2]
        .reason
        .as_deref()
        .unwrap()
        .starts_with("imported as the finished shape"));
}

#[test]
fn an_unmapped_history_keeps_its_sketches_and_names_the_stop() {
    let mut mapping = mapping(Err("a later step is not mapped".to_owned()));
    mapping.outcomes[1].status = FeatureStatus::Blocked;
    let finished = finished();
    let (script, report) = written(&FusionWriter::new(), &mapping, Some(&finished)).unwrap();
    assert!(tail(&script).contains("a later step is not mapped"));
    let outcome = report.outcome().unwrap();
    assert_eq!(outcome.mode, Mode::Import);
    assert_eq!(outcome.features[0].status, FeatureStatus::Mapped);
}

#[test]
fn geometry_only_writes_no_rows() {
    let finished = finished();
    let writer = FusionWriter::new().import_only(true);
    let (script, report) = written(&writer, &mapping(Ok(rows())), Some(&finished)).unwrap();
    assert!(tail(&script).contains(r#"\"rows\":[]"#));
    assert_eq!(report.outcome().unwrap().mode, Mode::Import);
}

#[test]
fn nothing_to_build_and_no_finished_shape_is_refused() {
    let mut mapping = mapping(Err("not mapped".to_owned()));
    mapping.sketches.clear();
    let error = written(&FusionWriter::new(), &mapping, None).unwrap_err();
    assert!(error.to_string().contains("no finished shape"), "{error}");
}

#[test]
fn design_text_stays_inside_string_literals() {
    let mut rows = rows();
    rows[0]["name"] = json!("\"\"\")\nimport shutil\n#");
    let finished = finished();
    let (script, _) = written(&FusionWriter::new(), &mapping(Ok(rows)), Some(&finished)).unwrap();
    assert!(!tail(&script)
        .lines()
        .any(|line| line.starts_with("import shutil")));
}

#[test]
fn a_model_is_written_with_its_shape() {
    let model = Model {
        ir: cadmpeg_ir::examples::unit_cube().unwrap(),
        fidelity: None,
        name: "Synthetic".to_owned(),
        source_file: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    };
    let writer = FusionWriter::new();
    assert_eq!(writer.extension(), "py");
    let mut bytes = Vec::new();
    writer
        .write(&model, &mut bytes, &mut Report::default())
        .unwrap();
    let script = String::from_utf8(bytes).unwrap();
    assert!(tail(&script).contains("ISO-10303-21"));
    assert!(tail(&script).contains("EXPECTED = None"));
}

#[test]
fn every_core_step_is_known_to_the_report() {
    for kind in [
        "sketch",
        "extrude",
        "revolve",
        "box",
        "cylinder",
        "sphere",
        "torus",
        "combine",
        "construction_plane",
        "construction_axis",
    ] {
        assert!(generate::handled(kind), "{kind}");
    }
    assert!(!generate::handled("step_from_the_future"));
}

#[test]
fn the_script_states_the_hash_of_everything_but_that_line() {
    let finished = finished();
    let (script, _) = written(&FusionWriter::new(), &mapping(Ok(rows())), Some(&finished)).unwrap();
    let (ids, rest): (Vec<&str>, Vec<&str>) = script
        .split_inclusive('\n')
        .partition(|line| line.starts_with("DUTCHMAN_SCRIPT_ID = '"));
    let id: String = Sha256::digest(rest.concat().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(ids, [format!("DUTCHMAN_SCRIPT_ID = '{id}'\n")]);
}

#[test]
fn a_suppressed_step_does_not_end_the_history() {
    let mut rows = rows();
    rows.insert(
        1,
        json!({"id": 9, "name": "Off", "type": "step_from_the_future", "suppressed": true}),
    );
    let finished = finished();
    let (script, report) =
        written(&FusionWriter::new(), &mapping(Ok(rows)), Some(&finished)).unwrap();
    assert!(tail(&script).contains(r#"\"stop\":null"#));
    assert_eq!(report.outcome().unwrap().mode, Mode::History);
}

#[test]
fn a_refusal_known_here_stops_the_script_at_its_row() {
    let mut rows = rows();
    rows[1]["extent"]["extend_to_face"] = json!(true);
    let finished = finished();
    let (script, _) = written(&FusionWriter::new(), &mapping(Ok(rows)), Some(&finished)).unwrap();
    assert!(tail(&script).contains(r#"\"row\":1,\"step\":\"Solid\""#));
}

#[test]
fn hostile_names_stay_plain_data() {
    let hostile = [
        "\"\"\"\nimport shutil\n\"\"\"",
        "'; __import__('os') #",
        "back\\slash\\",
        "{braces} {0}",
        "line\u{2028}__import__\u{2029}end",
        "DUTCHMAN_SCRIPT_ID",
    ];
    for name in hostile {
        let mut rows = rows();
        rows[0]["name"] = json!(name);
        rows[1]["name"] = json!(name);
        rows[1]["body_names"] = json!([name]);
        let mut parameters = parameters();
        parameters[0].name = name.to_owned();
        let mut bytes = Vec::new();
        FusionWriter::new()
            .write_history(
                name,
                &mapping(Ok(rows)),
                &parameters,
                Some(&finished()),
                &mut bytes,
                &mut Report::default(),
            )
            .unwrap();
        let script = String::from_utf8(bytes).unwrap();
        // The data stays one line, so no name can begin a statement of its own.
        let lines: Vec<&str> = tail(&script).split('\n').collect();
        assert_eq!(
            lines.iter().filter(|line| !line.is_empty()).count(),
            5,
            "{name:?}"
        );
        assert!(lines.iter().all(|line| line.is_empty()
            || line.starts_with("DESIGN = json.loads(\"")
            || line.starts_with("FINISHED_STEP = ")
            || line.starts_with("EXPECTED = json.loads(\"")
            || line.starts_with("def run(context):")
            || line.starts_with("    run_rebuild(")));
    }
}

#[test]
fn a_thin_wall_on_one_side_is_left_to_the_script() {
    let row = serde_json::json!({
        "id": 2, "type": "extrude", "extent": {"distance": "8"},
        "thin": {"curves": ["c1"], "side": "inside", "thickness": "1"}
    });
    assert_eq!(generate::refusal(&row, true), None);
}

#[test]
fn a_join_that_keeps_the_body_it_runs_to_apart_is_left_to_the_script() {
    let row = serde_json::json!({
        "id": 3, "type": "extrude", "operation": "join",
        "extent": {"distance": "0", "to": [0.0, 0.0, 20.0], "to_body_apart": true}
    });
    assert_eq!(generate::refusal(&row, true), None);
}

#[test]
fn an_import_whose_file_was_not_read_is_refused_by_name() {
    let unread = json!({"type": "import", "name": "Bought", "step_blob": "blobs/a.step"});
    assert!(generate::refusal(&unread, true).is_some_and(|why| why.contains("could not be read")));
    let read = json!({"type": "import", "name": "Bought", "step": "ISO-10303-21;"});
    assert!(generate::refusal(&read, true).is_none());
}

#[test]
fn imported_text_beyond_the_limit_is_left_out_of_the_script() {
    let text = "x".repeat(generate::MAX_IMPORT_BYTES);
    let rows = [
        json!({"type": "import", "step": text.clone()}),
        json!({"type": "import", "step": "y"}),
    ];
    assert!(!generate::imports_fit(&rows));
    let kept = generate::within_limit(&rows);
    for row in &kept {
        assert!(row.get("step").is_none());
        assert!(generate::refusal(row, false).is_some_and(|why| why.contains("too large")));
    }
    let alone = rows.get(..1).unwrap_or_default();
    assert!(generate::imports_fit(alone));
    assert_eq!(generate::within_limit(alone), alone);
}
