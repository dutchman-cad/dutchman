//! A Fusion round wider than the face beside its edge that ends on the face's far edge. Whole
//! conversions against a scripted SolidCraft whose fillet removes less when it keeps that edge.

use super::*;
use std::time::Duration;

/// The volumes of the 10 mm cube with its round running past the narrower face, and keeping it.
/// The second is that of [`stored_shape`].
const PAST: f64 = 970.0;
const KEPT: f64 = 985.0;

/// Answers as SolidCraft does for a cube with one round. `source` is the volume of the
/// original's final body.
#[derive(Debug)]
struct Rounds {
    source: f64,
}

impl dutchman_solidcraft::SolidCraftEvaluator for Rounds {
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
                "faces": faces, "closed": true,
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

/// What the live fillet of the written design says, if it has one.
fn overflow(model: &Model, source: f64) -> (Option<String>, Report) {
    let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Rounds { source }));
    let (document, report) = convert(model, &writer);
    let said = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["type"] == "fillet" && feature["suppressed"] != true)
        .map(|fillet| fillet["overflow"].as_str().unwrap().to_owned());
    (said, report)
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
    }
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
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let features = wire["design"]["features"].as_array().unwrap();
    let round = features
        .iter()
        .find(|feature| feature["name"] == "Edge treatment")
        .unwrap()["id"]
        .clone();
    let position = json!({"kind": "after", "value": {"kind": "feature", "value": round}});
    let records = serde_json::to_value(&stored_shape().ir.geometry).unwrap();
    let evaluations = wire["design"]["evaluations"].as_array_mut().unwrap();
    evaluations.retain(|evaluation| evaluation["of"]["value"] != position);
    evaluations.push(
        json!({"id": "test:kept:evaluation#0", "scope": scope, "status": "current",
            "of": {"kind": "state", "value": position},
            "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}}),
    );
    evaluations.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    from_fusion(model)
}

#[test]
fn a_round_before_an_unread_step_keeps_the_far_edge_when_its_stored_body_shows_it() {
    let _integration_test = crate::parallel_test();
    let (said, report) = overflow(&stopped_after_the_round(), 1000.0);
    assert_eq!(said.as_deref(), Some("keep_edges"), "{report:?}");
}
