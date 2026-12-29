//! Which point a sketch's coordinates start from, as the bodies its steps made show it.
//!
//! An older Fusion design can hold a sketch whose stored position is neither the design origin's
//! foot on its plane nor known to be a point of its own. The reader then keeps the stored position
//! and states no kind of origin. A step that took its profile from the sketch shows it: the faces
//! the step made lie along the curves where the sketch was.
//!
//! Where the reader does state that the sketch starts at its stored position, the same faces can
//! contradict it. The stated origin stays, and the row says so.
//!
//! Only a sketch that starts at the anchor of a datum plane is asked about: any other is written
//! at its stored position in either case.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::json::{rows, text, vector};
use super::states::StateIndex;
use crate::assembly::profile_frame::{profile_sketch, Drawn, Evidence, Shape};
use crate::placement::Placement3x4;

/// The most steps whose stored states are read for this, over the whole design. With more, none
/// is read: the ones left out could show another place.
const MAX_STEPS: usize = 256;

/// The most faces a model can have for its states to be read for this.
const MAX_FACES: usize = 20_000;

/// The most bodies a step can change for them to be compared with its sketch.
const MAX_BODIES: usize = 64;

/// The least distance, in millimeters, between two places the faces can tell apart.
const APART: f64 = 1e-3;

/// What the faces that steps made show about where the coordinates of their sketches start.
#[derive(Default)]
pub(super) struct Origins {
    /// The sketches that state no kind of origin and are shown to start at their stored one.
    pub shown: BTreeSet<String>,
    /// The sketches that are stated to start at their stored origin, while the faces lie where
    /// they would start at the foot of the design origin.
    pub contradicted: BTreeSet<String>,
}

/// What the steps of one sketch show together.
#[derive(Default)]
struct Shown {
    stored: bool,
    foot: bool,
    /// Perhaps at the foot, see [`Drawn::PerhapsMoved`].
    perhaps_foot: bool,
}

/// Reads where the Fusion sketches of `design` start that lie on the anchor of one of the datum
/// planes `datums` gives, from the faces that their steps among the timeline's `members` made.
pub(super) fn read(
    ir: &CadIr,
    design: &Value,
    members: &[String],
    datums: impl FnOnce() -> Vec<Value>,
    states: &StateIndex<'_>,
) -> Origins {
    // Each with whether the design states its origin, and its move to the design origin's foot.
    let mut asked: BTreeMap<&str, (bool, Placement3x4)> = BTreeMap::new();
    let mut frames: BTreeMap<&str, &Value> = BTreeMap::new();
    for sketch in rows(design, "sketches") {
        let stated = match text(sketch, "origin") {
            None => false,
            Some("stored") => true,
            Some(_) => continue,
        };
        let Some(id) = text(sketch, "id").filter(|id| id.starts_with("f3d:")) else {
            continue;
        };
        let Some(frame) = sketch.pointer("/plane/resolved") else {
            continue;
        };
        if let Some(by) = to_foot(frame) {
            asked.insert(id, (stated, by));
            frames.insert(id, frame);
        }
    }
    if asked.is_empty() {
        return Origins::default();
    }
    let anchors: Vec<([f64; 3], [f64; 3])> = datums()
        .iter()
        .filter_map(|frame| Some((vector(frame.get("origin")?)?, vector(frame.get("normal")?)?)))
        .collect();
    asked.retain(|id, _| {
        frames
            .get(id)
            .is_some_and(|frame| anchored(frame, &anchors))
    });
    if asked.is_empty() {
        return Origins::default();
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
            let sketch = profile_sketch(feature).filter(|id| asked.contains_key(id.as_str()))?;
            Some((id.as_str(), feature, sketch))
        })
        .take(MAX_STEPS + 1)
        .collect();
    if steps.len() > MAX_STEPS {
        return Origins::default();
    }
    // In the order the stored states build on each other, so that each is composed once.
    steps.sort_by_cached_key(|(id, _, _)| states.step_visit(id));
    let mut found: BTreeMap<String, Shown> = BTreeMap::new();
    for (_, feature, sketch) in steps {
        let Some((_, by)) = asked.get(sketch.as_str()) else {
            continue;
        };
        let drawn = drawn(ir, feature, by, states);
        let shown = found.entry(sketch).or_default();
        match drawn {
            Drawn::Unmoved => shown.stored = true,
            Drawn::Moved => shown.foot = true,
            Drawn::PerhapsMoved => shown.perhaps_foot = true,
            Drawn::Unknown => {}
        }
    }
    let mut origins = Origins::default();
    for (sketch, shown) in found {
        let stated = asked
            .get(sketch.as_str())
            .is_some_and(|(stated, _)| *stated);
        if stated && shown.foot && !shown.stored {
            origins.contradicted.insert(sketch);
        } else if !stated && shown.stored && !shown.foot && !shown.perhaps_foot {
            origins.shown.insert(sketch);
        }
    }
    origins
}

/// Whether the sketch frame `frame` starts at the origin of a plane it is parallel to, one of
/// `anchors`, each an origin and a normal.
fn anchored(frame: &Value, anchors: &[([f64; 3], [f64; 3])]) -> bool {
    let (Some([x, y, z]), Some(normal)) = (
        frame.get("origin").and_then(vector),
        frame.get("z_axis").and_then(vector),
    ) else {
        return false;
    };
    let dot = |[a, b, c]: [f64; 3], [d, e, f]: [f64; 3]| a * d + b * e + c * f;
    anchors.iter().any(|([a, b, c], up)| {
        let gap = [a - x, b - y, c - z];
        let along = dot(normal, *up);
        dot(gap, gap).sqrt() <= APART
            && along * along >= (1.0 - 1e-6) * dot(normal, normal) * dot(*up, *up)
    })
}

/// Where the bodies that `feature` made faces of show its sketch: at its stored position, or
/// moved `by`.
fn drawn(ir: &CadIr, feature: &Feature, by: &Placement3x4, states: &StateIndex<'_>) -> Drawn {
    let id = feature.id.as_str();
    if sides_off_the_curves(feature) || !states.few_faces_around(id, MAX_FACES) {
        return Drawn::Unknown;
    }
    let (Some(before), Some(after)) = (states.faces_before(id), states.resolved_after(id)) else {
        return Drawn::Unknown;
    };
    let after = after.records();
    // Bodies the reader only assumed around the step don't show which faces it made.
    if before.len() > MAX_FACES || after.faces.len() > MAX_FACES || states.rests_on_assumed(id) {
        return Drawn::Unknown;
    }
    let shape = Shape::of(after);
    let changed = shape.changed(&before);
    if changed.len() > MAX_BODIES {
        return Drawn::Unknown;
    }
    let (mut stored, mut foot, mut perhaps) = (false, false, false);
    for body in changed {
        let evidence = Evidence::of(feature, &ir.design, body, &shape, Some(&before));
        match evidence.map_or(Drawn::Unknown, |evidence| evidence.drawn(by)) {
            Drawn::Unmoved => stored = true,
            Drawn::Moved => foot = true,
            Drawn::PerhapsMoved => perhaps = true,
            Drawn::Unknown => {}
        }
    }
    match (stored, foot, perhaps) {
        (false, true, _) => Drawn::Moved,
        (true, false, false) => Drawn::Unmoved,
        (false, false, false) => Drawn::Unknown,
        // Faces at both places show neither for certain.
        _ => Drawn::PerhapsMoved,
    }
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

    use super::{read, MAX_STEPS};
    use crate::design_history::project;
    use crate::design_history::states::{StateIndex, STATE_WORK};
    use crate::design_history::stored_profile::tests::{block, state};
    use crate::design_history::tests::{
        blind, construction, datum, design_only, extrude, feature, feature_id, new_body,
        square_sketch, xyz,
    };
    use crate::Report;

    /// A datum plane 3 mm off the design origin and a sketch that starts there, whose design
    /// states `origin`. Each extrude of its square left the bodies of one of `steps` beside the
    /// older `old`.
    fn design(old: &Value, steps: &[&[Value]], origin: Option<&str>) -> cadmpeg_ir::CadIr {
        let (mut sketch, entities) = square_sketch(1, 2);
        sketch["plane"]["resolved"]["origin"]["y"] = json!(3.0);
        if let Some(origin) = origin {
            sketch["origin"] = json!(origin);
        }
        let plane = json!({"origin": xyz([0.0, 3.0, 0.0]), "normal": xyz([0.0, 0.0, 1.0]),
            "x_axis": xyz([1.0, 0.0, 0.0])});
        let mut features = vec![
            datum(100, "Work plane", "plane", construction(plane)),
            feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
        ];
        let mut bodies = vec![old.clone()];
        let mut states = vec![state(1, 1, &bodies)];
        for (n, made) in (2..).zip(steps) {
            let step = extrude(1, Some(blind(5.)), new_body());
            features.push(feature(n, &format!("Step {n}"), step));
            bodies.extend(made.iter().cloned());
            states.push(state(n, n, &bodies));
        }
        let sketches = vec![square_sketch(2, 1), (sketch, entities)];
        let ir = design_only(features, sketches, None);
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["evaluations"] = json!(states);
        let wire = wire.to_string().replace("test:design:", "f3d:design:");
        crate::ir_wire::from_str(&wire).unwrap()
    }

    /// How the row of the sketch of [`design`] places it.
    fn placement(old: &Value, steps: &[&[Value]], origin: Option<&str>) -> Value {
        let ir = design(old, steps, origin);
        let (model, _) = project(&ir, &mut Report::default()).unwrap();
        let sketches = model["sketches"].as_array().unwrap();
        let row = sketches
            .iter()
            .find(|row| row["id"] == "f3d:design:sketch#1");
        row.unwrap()["placement"].clone()
    }

    /// What the row says the origin is, where the design states none and one step left `made`.
    fn origin(old: &Value, made: &[Value]) -> Value {
        placement(old, &[made], None)["origin"].clone()
    }

    fn at(y: f64) -> Value {
        block(&format!("new{y}"), [0., y, 0.], [10., y + 10., 5.])
    }

    fn old() -> Value {
        block("old", [40., 50., 0.], [50., 60., 5.])
    }

    #[test]
    fn the_faces_a_step_made_show_where_its_sketch_starts() {
        // At its stored origin, at the foot of the design origin, and at neither.
        assert_eq!(origin(&old(), &[at(3.)]), "stored");
        assert_eq!(origin(&old(), &[at(0.)]), json!(null));
        assert_eq!(origin(&old(), &[at(20.)]), json!(null));
        // Faces at both places tell nothing.
        assert_eq!(origin(&old(), &[at(3.), at(0.)]), json!(null));
    }

    #[test]
    fn a_body_the_step_left_alone_shows_nothing() {
        // One along the sketch at its stored origin, while the step made a body elsewhere.
        assert_eq!(origin(&at(3.), &[at(20.)]), json!(null));
        // One at the foot of the design origin doesn't hide what the step made.
        assert_eq!(origin(&at(0.), &[at(3.)]), "stored");
    }

    #[test]
    fn another_step_of_the_sketch_can_rule_its_stored_origin_out() {
        // The sides at the foot of the design origin, with no face on the plane of the sketch.
        let raised = block("raised", [0., 0., 1.], [10., 10., 5.]);
        let shown = |second: Value| {
            let steps: [&[Value]; 2] = [&[at(3.)], &[second]];
            placement(&old(), &steps, None)["origin"].clone()
        };
        assert_eq!(shown(at(20.)), "stored");
        assert_eq!(shown(raised), json!(null));
        assert_eq!(shown(at(0.)), json!(null));
    }

    #[test]
    fn a_stated_origin_stays_and_faces_elsewhere_are_reported() {
        let stated = |made: &[Value], origin: &str| placement(&old(), &[made], Some(origin));
        let found = stated(&[at(0.)], "stored");
        assert_eq!(found["origin"], "stored");
        assert_eq!(found["origin_contradicted"], true);
        for made in [vec![at(3.)], vec![at(20.)], vec![at(3.), at(0.)]] {
            let found = stated(&made, "stored");
            assert_eq!(found["origin"], "stored");
            assert!(found.get("origin_contradicted").is_none(), "{found}");
        }
        let found = stated(&[at(3.)], "design_origin_foot");
        assert_eq!(found["origin"], "design_origin_foot");
        assert!(found.get("origin_contradicted").is_none(), "{found}");
    }

    #[test]
    fn states_are_composed_only_for_a_sketch_on_a_datum_plane() {
        let ir = design(&old(), &[&[at(3.)]], None);
        let design = crate::ir_wire::to_value(&ir).unwrap()["design"].clone();
        let step = feature_id(2).replace("test:", "f3d:");
        let frame = |y: f64, normal: [f64; 3]| json!({"origin": [0.0, y, 0.0], "normal": normal});
        let shown = |members: &[String], datums: Vec<Value>| {
            let index = StateIndex::new(&ir);
            STATE_WORK.take();
            let origins = read(&ir, &design, members, || datums, &index);
            assert!(origins.contradicted.is_empty());
            (origins.shown.len(), STATE_WORK.take().composed.len())
        };
        let up = [0.0, 0.0, 1.0];
        let once = [step.clone()];
        assert_eq!(shown(&once, vec![frame(3.0, up)]), (1, 2));
        assert_eq!(shown(&once, Vec::new()), (0, 0));
        assert_eq!(shown(&once, vec![frame(4.0, up)]), (0, 0));
        assert_eq!(shown(&once, vec![frame(3.0, [0.0, 1.0, 0.0])]), (0, 0));
        // Past the limit, the steps that are left out could show another place.
        let many = vec![step; MAX_STEPS + 1];
        assert_eq!(shown(&many[1..], vec![frame(3.0, up)]).0, 1);
        assert_eq!(shown(&many, vec![frame(3.0, up)]), (0, 0));
    }

    #[test]
    fn a_large_model_is_told_by_its_stored_differences() {
        let ir = design(&old(), &[&[at(3.)]], None);
        let index = StateIndex::new(&ir);
        let step = feature_id(2).replace("test:", "f3d:");
        STATE_WORK.take();
        // The state after the step has twelve faces.
        assert!(index.few_faces_around(&step, 12));
        assert!(!index.few_faces_around(&step, 11));
        assert!(STATE_WORK.take().composed.is_empty());
    }
}
