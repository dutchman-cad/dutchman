//! A Fusion round wider than the face beside its edge that ends on the face's far edge. Whole
//! conversions against a scripted SolidCraft whose fillet removes less when it keeps that edge.

use super::*;
use dutchman_solidcraft::SolidCraftEvaluator;
use std::time::Duration;

/// The volumes of the 10 mm cube with its round running past the narrower face, and keeping it.
/// The second is that of [`stored_shape`].
const PAST: f64 = 970.0;
const KEPT: f64 = 985.0;

/// The center of mass of the 10 mm cube once its rounds took `taken` mm³ each: the first off the
/// edge at Y = 0 and Z = 10, the second off the one at Y = 10 and Z = 0. Each takes a wedge 10 mm
/// long and 3 mm wide. A stored body only confirms a shape whose center is the same.
fn center(taken: &[f64]) -> [f64; 3] {
    let mut mass = 1000.0;
    let mut moment = [5000.0; 3];
    for (volume, first) in taken.iter().zip([true, false]) {
        let (near, far) = (1.0, 10.0 - volume / 45.0);
        let wedge = if first {
            [5.0, near, far]
        } else {
            [5.0, 10.0 - near, 10.0 - far]
        };
        mass -= volume;
        for (sum, at) in moment.iter_mut().zip(wedge) {
            *sum -= volume * at;
        }
    }
    moment.map(|sum| sum / mass)
}

/// Answers as SolidCraft does for a cube with one round. `source` is the volume of the
/// original's final body.
#[derive(Debug)]
struct Rounds {
    source: f64,
}

impl SolidCraftEvaluator for Rounds {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
        let document: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let features = document["features"].as_array().unwrap();
        let live = |kind: &str| {
            features
                .iter()
                .find(|feature| feature["type"] == kind && feature["suppressed"] != true)
        };
        let (volume, faces) = match (live("import"), live("extrude"), live("fillet")) {
            (None, Some(_), None) => (1000.0, 6),
            (None, Some(_), Some(round)) if round["overflow"] == "keep_edges" => (KEPT, 7),
            (None, Some(_), Some(_)) => (PAST, 7),
            _ => (self.source, if self.source == 1000.0 { 6 } else { 7 }),
        };
        Ok(
            json!({"bodies": [{"name": "unit cube", "volume_mm3": volume, "area_mm2": 600.0,
                "faces": faces, "closed": true, "center_of_mass": center(&[1000.0 - volume]),
                "bbox": {"min": [0.0, 0.0, 0.0], "max": [10.0, 10.0, 10.0]}}],
                "timeline": [], "total": {"faces": faces}}),
        )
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
            .map(|command| match command["command"].as_str().unwrap() {
                "timeline.roll_to" => Ok(json!({"features": 3, "marker": 2})),
                "document.inspect" => {
                    Ok(json!({"bodies": [{"name": "unit cube"}], "timeline": []}))
                }
                "model.edges" => Ok(json!({"body": command["params"]["body"],
                    "edges": prism_edges(&SQUARE, 0.0, 10.0)})),
                other => Err(format!("no answer to {other}")),
            })
            .collect()
    }
}

/// The cube with 15 mm³ taken off one edge.
fn stored_shape() -> Model {
    chamfered_cube(
        json!({"kind": "two_distances", "first": 1.0, "second": 3.0}),
        Some((3.0, 1.0)),
    )
}

fn round() -> Model {
    input_blend("fillet", json!({"kind": "constant", "radius": 4.0}), false)
}

/// `model` as read from a Fusion file.
fn from_fusion(mut model: Model) -> Model {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let format = dutchman_core::Format::FusionArchive;
    let source = dutchman_core::read(format, &fixture, &mut Report::default()).unwrap();
    model.ir.source.clone_from(&source.ir.source);
    model
}

/// What the live fillets of the written design say, in order.
fn overflows(
    model: &Model,
    host: std::sync::Arc<dyn SolidCraftEvaluator>,
) -> (Vec<String>, Report) {
    let (document, report) = convert(model, &SolidCraftWriter::new().evaluator(host));
    let said = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["type"] == "fillet" && feature["suppressed"] != true)
        .map(|fillet| fillet["overflow"].as_str().unwrap().to_owned())
        .collect();
    (said, report)
}

/// What the one live fillet of the written design says, if it has one.
fn overflow(model: &Model, source: f64) -> (Option<String>, Report) {
    let (mut said, report) = overflows(model, std::sync::Arc::new(Rounds { source }));
    (said.pop(), report)
}

/// The fillets the report says keep an edge.
fn noted(report: &Report) -> Vec<&str> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("history/fillet-far-edge-kept"))
        .map(|loss| loss.subject.as_str())
        .collect()
}

#[test]
fn a_last_round_keeps_the_far_edge_when_the_final_body_shows_it() {
    let _integration_test = crate::parallel_test();
    // One edge cut by 3 mm on the top, and by `cut` on the front.
    for (source, cut, expected) in [(KEPT, 1.0, "keep_edges"), (PAST, 2.0, "roll_past")] {
        let ring = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [3.0, 10.0],
            [0.0, 10.0 - cut],
        ];
        let shown = with_prism_body(round(), &ring, 0.0, 10.0, |[u, v, w]| [w, u, v]);
        let (said, report) = overflow(&from_fusion(shown), source);
        assert_eq!(said.as_deref(), Some(expected), "{report:?}");
        let kept = usize::from(expected == "keep_edges");
        assert_eq!(noted(&report).len(), kept, "{report:?}");
    }
}

/// Stores the body of `shape` as the one after the feature `name` of `wire`. `key`: a number of
/// its own.
fn store_after(wire: &mut Value, key: usize, name: &str, shape: &Model) {
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let feature = wire["design"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == name)
        .unwrap()["id"]
        .clone();
    let position = json!({"kind": "after", "value": {"kind": "feature", "value": feature}});
    let records = serde_json::to_value(&shape.ir.geometry).unwrap();
    let evaluations = wire["design"]["evaluations"].as_array_mut().unwrap();
    evaluations.retain(|evaluation| evaluation["of"]["value"] != position);
    evaluations.push(
        json!({"id": format!("test:kept:evaluation#{key}"), "scope": scope,
            "status": "current", "of": {"kind": "state", "value": position},
            "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}}),
    );
    evaluations.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
}

/// The cube with its round, the body stored after that, and a later step that no history holds.
fn stopped_after_the_round() -> Model {
    let base = round();
    let mut wire = unshared_value(&base.ir).unwrap();
    wire["model"]["features"].as_array_mut().unwrap().push(
        json!({"id": "f3d:model:feature#4", "ordinal": 3, "name": "Later", "suppressed": false,
            "dependencies": ["f3d:model:feature#3"], "outputs": [], "source_properties": {},
            "source_content": [], "definition": {"kind": "operation", "value":
                {"kind": "native", "value": {"kind": "Unread", "parameters": {}}}}}),
    );
    let mut model = Model {
        ir: common::legacy::from_str(&wire.to_string()).unwrap().into(),
        ..base
    };
    let mut wire = serde_json::to_value(&model.ir).unwrap();
    store_after(&mut wire, 0, "Edge treatment", &stored_shape());
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    from_fusion(model)
}

#[test]
fn a_round_before_an_unread_step_keeps_the_far_edge_when_its_stored_body_shows_it() {
    let _integration_test = crate::parallel_test();
    let (said, report) = overflow(&stopped_after_the_round(), 1000.0);
    assert_eq!(said.as_deref(), Some("keep_edges"), "{report:?}");
}

/// How SolidCraft fails the second of two rounds once the first keeps its edge.
#[derive(Clone, Copy, Debug)]
enum Trouble {
    /// The edge the second one picks is no longer there.
    SecondEdge,
    /// The first one is refused beside a second that keeps its edge, after one answer.
    Both,
}

/// As [`Rounds`], for a cube with two rounds, each of which takes 30 mm³, or 15 when it keeps
/// the far edge.
#[derive(Debug)]
struct TwoRounds {
    trouble: Trouble,
    both: std::sync::Mutex<usize>,
}

/// Whether each live fillet of `design` keeps an edge, and whether a step builds its body.
fn live_rounds(design: &[u8]) -> (Vec<bool>, bool) {
    let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    let live: Vec<&Value> = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["suppressed"] != true)
        .collect();
    let has = |kind: &str| live.iter().any(|feature| feature["type"] == kind);
    let rounds = live
        .iter()
        .filter(|feature| feature["type"] == "fillet")
        .map(|feature| feature["overflow"] == "keep_edges")
        .collect();
    (rounds, has("extrude") && !has("import"))
}

impl SolidCraftEvaluator for TwoRounds {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let (rounds, built) = live_rounds(design);
        let rounds = if built { rounds } else { Vec::new() };
        let mut timeline = Vec::new();
        if matches!(self.trouble, Trouble::Both) && rounds == [true, true] {
            let mut both = self.both.lock().unwrap();
            *both += 1;
            if *both > 1 {
                timeline.push(json!({"name": "Edge treatment", "error": "Synthetic refusal"}));
            }
        }
        let taken: Vec<f64> = rounds
            .iter()
            .map(|keeps| if *keeps { 15.0 } else { 30.0 })
            .collect();
        let faces = 6 + rounds.len();
        Ok(
            json!({"bodies": [{"name": "unit cube", "volume_mm3": 1000.0 - taken.iter().sum::<f64>(),
                "area_mm2": 600.0, "center_of_mass": center(&taken), "faces": faces, "closed": true,
                "bbox": {"min": [0.0, 0.0, 0.0], "max": [10.0, 10.0, 10.0]}}],
                "timeline": timeline, "total": {"faces": faces}}),
        )
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        let mut answers = Rounds { source: 1000.0 }.run(design, commands, timeout, label)?;
        let (rounds, _) = live_rounds(design);
        if matches!(self.trouble, Trouble::SecondEdge) && rounds.contains(&true) {
            for answer in &mut answers {
                if let Some(edges) = answer.get_mut("edges").and_then(Value::as_array_mut) {
                    edges.retain(|edge| edge["mid"] != json!([5.0, 10.0, 0.0]));
                }
            }
        }
        Ok(answers)
    }
}

/// The cube with a round, a second one on an edge of the body stored after the first, the body
/// stored after that, and a later step that no history holds.
fn stopped_after_two_rounds() -> Model {
    // An edge of `stored_shape`, along X at Y = 10 and Z = 0.
    const SECOND: &str = "synthetic:prism0:edge#v1";
    let base = round();
    let mut wire = unshared_value(&base.ir).unwrap();
    let features = wire["model"]["features"].as_array_mut().unwrap();
    let mut second = features.last().unwrap().clone();
    second["id"] = json!("f3d:model:feature#4");
    second["ordinal"] = json!(3);
    second["name"] = json!("Second treatment");
    second["dependencies"] = json!(["f3d:model:feature#3"]);
    let edges = &mut second["definition"]["value"]["value"]["groups"][0]["edges"]["value"];
    edges["state"] = json!("f3d:model:feature-input-topology#2");
    edges["edges"] = json!([SECOND]);
    features.push(second);
    features.push(
        json!({"id": "f3d:model:feature#5", "ordinal": 4, "name": "Later", "suppressed": false,
            "dependencies": ["f3d:model:feature#4"], "outputs": [], "source_properties": {},
            "source_content": [], "definition": {"kind": "operation", "value":
                {"kind": "native", "value": {"kind": "Unread", "parameters": {}}}}}),
    );
    let inputs = wire["model"]["feature_input_topologies"]
        .as_array_mut()
        .unwrap();
    let mut input = inputs[0].clone();
    input["id"] = json!("f3d:model:feature-input-topology#2");
    input["input_of"] = json!("f3d:model:feature#4");
    input["edges"] = json!([SECOND]);
    input["faces"] = json!(["under", "behind"]);
    input["edge_geometry"] = json!([{"edge": SECOND, "supports": [], "faces": ["under", "behind"],
        "interior": {"x": 5.0, "y": 10.0, "z": 0.0}, "tangent": {"x": 1.0, "y": 0.0, "z": 0.0},
        "start": {"x": 0.0, "y": 10.0, "z": 0.0}, "end": {"x": 10.0, "y": 10.0, "z": 0.0}}]);
    inputs.push(input);
    let mut model = Model {
        ir: common::legacy::from_str(&wire.to_string()).unwrap().into(),
        ..base
    };
    // 15 mm³ taken off that edge too.
    let ring = [
        [0.0, 0.0],
        [7.0, 0.0],
        [10.0, 1.0],
        [10.0, 10.0],
        [3.0, 10.0],
        [0.0, 9.0],
    ];
    let both = with_prism_body(stored_shape(), &ring, 0.0, 10.0, |[u, v, w]| [w, u, v]);
    let mut wire = serde_json::to_value(&model.ir).unwrap();
    store_after(&mut wire, 0, "Edge treatment", &stored_shape());
    store_after(&mut wire, 1, "Second treatment", &both);
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    from_fusion(model)
}

#[test]
fn a_round_proven_to_keep_its_edge_stays_when_the_next_one_fails() {
    let _integration_test = crate::parallel_test();
    for trouble in [Trouble::SecondEdge, Trouble::Both] {
        let host = std::sync::Arc::new(TwoRounds {
            trouble,
            both: Default::default(),
        });
        let (said, report) = overflows(&stopped_after_two_rounds(), host);
        assert_eq!(said, ["keep_edges"], "{trouble:?}: {report:?}");
        assert_eq!(noted(&report).len(), 1, "{trouble:?}: {report:?}");
    }
}
