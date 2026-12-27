//! Which point a sketch's coordinates start from, where the design does not say.
//!
//! An older Fusion design can hold a sketch whose stored position is neither the design origin's
//! foot on its plane nor known to be a point of its own. The reader then keeps the stored position
//! and states no kind of origin. A step that took its profile from the sketch shows it: the faces
//! the step made lie along the curves where the sketch was.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::json::{rows, text, vector};
use super::states::StateIndex;
use crate::assembly::profile_frame::{profile_sketch, Drawn, Evidence};
use crate::placement::Placement3x4;

/// The most steps whose stored states are read for this, over the whole design.
const MAX_STEPS: usize = 256;

/// The least distance, in millimeters, between two places the faces can tell apart.
const APART: f64 = 1e-3;

/// The Fusion sketches of `design` that state no kind of origin and whose steps, among the
/// timeline's `members`, made faces along them at their stored position. A sketch is left out when
/// one of the steps read here shows it at the foot of the design origin too.
pub(super) fn shown(
    ir: &CadIr,
    design: &Value,
    members: &[String],
    states: &StateIndex<'_>,
) -> BTreeSet<String> {
    let open: BTreeMap<&str, Placement3x4> = rows(design, "sketches")
        .filter(|sketch| text(sketch, "origin").is_none())
        .filter_map(|sketch| {
            let id = text(sketch, "id").filter(|id| id.starts_with("f3d:"))?;
            Some((id, to_foot(sketch.pointer("/plane/resolved")?)?))
        })
        .collect();
    if open.is_empty() {
        return BTreeSet::new();
    }
    let features: BTreeMap<&str, &Feature> = ir
        .design
        .features
        .iter()
        .map(|feature| (feature.id.as_str(), feature))
        .collect();
    let mut steps: Vec<(&str, &Feature, String)> = members
        .iter()
        .filter_map(|id| {
            let feature = *features.get(id.as_str())?;
            let operation = &feature.definition.operation;
            if !matches!(
                operation,
                FeatureOperation::Extrude(_) | FeatureOperation::Revolve(_)
            ) {
                return None;
            }
            let sketch = profile_sketch(feature).filter(|id| open.contains_key(id.as_str()))?;
            Some((id.as_str(), feature, sketch))
        })
        .take(MAX_STEPS)
        .collect();
    // In the order the stored states build on each other, so that each is composed once.
    steps.sort_by_cached_key(|(id, _, _)| states.step_visit(id));
    let mut shown = BTreeSet::new();
    let mut elsewhere = BTreeSet::new();
    for (_, feature, sketch) in steps {
        let Some(by) = open.get(sketch.as_str()) else {
            continue;
        };
        match drawn(ir, feature, by, states) {
            Drawn::Unmoved => {
                shown.insert(sketch);
            }
            Drawn::Moved => {
                elsewhere.insert(sketch);
            }
            Drawn::Unknown => {}
        }
    }
    shown.retain(|sketch| !elsewhere.contains(sketch));
    shown
}

/// Where the bodies that `feature` made faces of show its sketch: at its stored position, or
/// moved `by`.
fn drawn(ir: &CadIr, feature: &Feature, by: &Placement3x4, states: &StateIndex<'_>) -> Drawn {
    let id = feature.id.as_str();
    // Bodies the reader only assumed around the step don't show which faces it made.
    if sides_off_the_curves(feature) || states.rests_on_assumed(id) {
        return Drawn::Unknown;
    }
    let (Some(before), Some(after)) = (states.faces_before(id), states.records_after(id)) else {
        return Drawn::Unknown;
    };
    let mut found = Drawn::Unknown;
    for body in changed(&after, &before) {
        let evidence = Evidence::of(feature, &ir.design, body, &after, Some(&before));
        match evidence.map_or(Drawn::Unknown, |evidence| evidence.drawn(by)) {
            Drawn::Moved => return Drawn::Moved,
            Drawn::Unmoved => found = Drawn::Unmoved,
            Drawn::Unknown => {}
        }
    }
    found
}

/// Whether the sides of the step can stand beside the curves of its sketch: a taper, an offset of
/// the profile, or a wall.
fn sides_off_the_curves(feature: &Feature) -> bool {
    let Ok(definition) = serde_json::to_value(&feature.definition) else {
        return true;
    };
    let operation = definition.pointer("/operation/value");
    let stated = |key: &str| {
        operation
            .and_then(|operation| operation.get(key))
            .is_some_and(|value| !value.is_null())
    };
    let body = operation.and_then(|operation| operation.pointer("/output/body/kind"));
    stated("draft") || stated("fit") || body.and_then(Value::as_str) == Some("thin")
}

/// The bodies of `after` with a face that is not among those of `before`.
fn changed<'a>(after: &'a Topology, before: &BTreeSet<String>) -> BTreeSet<&'a str> {
    let shells: BTreeSet<&str> = after
        .faces
        .iter()
        .filter(|face| !before.contains(face.id.as_str()))
        .map(|face| face.shell.as_str())
        .collect();
    let regions: BTreeSet<&str> = after
        .shells
        .iter()
        .filter(|shell| shells.contains(shell.id.as_str()))
        .map(|shell| shell.region.as_str())
        .collect();
    after
        .regions
        .iter()
        .filter(|region| regions.contains(region.id.as_str()))
        .map(|region| region.body.as_str())
        .collect()
}

/// The move of a plane's `frame` from its own origin to the foot of the design origin on it.
/// `None` when they are the same point.
fn to_foot(frame: &Value) -> Option<Placement3x4> {
    let [x, y, z] = vector(frame.get("origin")?)?;
    let [a, b, c] = vector(frame.get("z_axis")?)?;
    let size = a * a + b * b + c * c;
    let height = (x * a + y * b + z * c) / size;
    let [u, v, w] = [height * a - x, height * b - y, height * c - z];
    let far = (u * u + v * v + w * w).sqrt();
    (far.is_finite() && far > APART).then_some([
        [1.0, 0.0, 0.0, u],
        [0.0, 1.0, 0.0, v],
        [0.0, 0.0, 1.0, w],
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use crate::design_history::project;
    use crate::design_history::stored_profile::tests::{block, state};
    use crate::design_history::tests::{
        blind, design_only, extrude, feature, new_body, square_sketch,
    };
    use crate::Report;

    /// What the row of a sketch 3 mm off the design origin says its origin is, when the extrude of
    /// its square left the bodies `made` beside the older `old`, and the design states `origin`.
    fn origin(old: Value, made: &[Value], origin: Option<&str>) -> Value {
        let (mut sketch, entities) = square_sketch(1, 2);
        sketch["plane"]["resolved"]["origin"]["y"] = json!(3.0);
        if let Some(origin) = origin {
            sketch["origin"] = json!(origin);
        }
        let ir = design_only(
            vec![
                feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
                feature(2, "Step", extrude(1, Some(blind(5.)), new_body())),
            ],
            vec![square_sketch(2, 1), (sketch, entities)],
            None,
        );
        let after: Vec<Value> = std::iter::once(&old).chain(made).cloned().collect();
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["evaluations"] =
            json!([state(1, 1, std::slice::from_ref(&old)), state(2, 2, &after)]);
        let wire = wire.to_string().replace("test:design:", "f3d:design:");
        let ir = crate::ir_wire::from_str(&wire).unwrap();
        let (model, _) = project(&ir, &mut Report::default()).unwrap();
        let sketches = model["sketches"].as_array().unwrap();
        let row = sketches
            .iter()
            .find(|row| row["id"] == "f3d:design:sketch#1");
        row.unwrap()["placement"]["origin"].clone()
    }

    fn at(y: f64) -> Value {
        block(&format!("new{y}"), [0., y, 0.], [10., y + 10., 5.])
    }

    #[test]
    fn the_faces_a_step_made_show_where_its_sketch_starts() {
        let old = || block("old", [40., 50., 0.], [50., 60., 5.]);
        // At its stored origin, at the foot of the design origin, and at neither.
        assert_eq!(origin(old(), &[at(3.)], None), "stored");
        assert_eq!(origin(old(), &[at(0.)], None), json!(null));
        assert_eq!(origin(old(), &[at(20.)], None), json!(null));
        // Faces at both places tell nothing.
        assert_eq!(origin(old(), &[at(3.), at(0.)], None), json!(null));
        // What the design states stays.
        let stated = "design_origin_foot";
        assert_eq!(origin(old(), &[at(3.)], Some(stated)), stated);
    }

    #[test]
    fn a_body_the_step_left_alone_shows_nothing() {
        // One along the sketch at its stored origin, while the step made a body elsewhere.
        assert_eq!(origin(at(3.), &[at(20.)], None), json!(null));
        // One at the foot of the design origin doesn't hide what the step made.
        assert_eq!(origin(at(0.), &[at(3.)], None), "stored");
    }
}
