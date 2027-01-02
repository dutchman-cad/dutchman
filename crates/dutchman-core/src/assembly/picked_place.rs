//! Where the sketch of an extrude's or revolve's profile lay when the profile was picked, where the
//! source states it.
//!
//! Such a step can take its profile from a sketch of another component, and either component can
//! have moved since. cadmpeg then states the frame of the sketch's component in the step's
//! component at the pick. Where none has moved it only names the occurrences, and
//! [`super::standing_pick`] states the same frame from them. The frame holds for every pick of the
//! profile and takes the place of the components' current positions. The sketch curves that split
//! a body have one of their own.
//!
//! The frame ends in the step's component. It places the sketch in the part only when that is
//! the part's own component, or when the faces the step made show where it was then
//! ([`proven`]): the part can have moved since as well. A sketch of the part's own component
//! that a step of another one takes never moved in the part. In every other case the step counts
//! as one that states no frame.
//!
//! For a revolve the frame holds for the axis too, a line of a sketch in the same component. The
//! solved axis is in that component's coordinates, with a frame and without one, and nothing
//! else moves it. So where the frame counts, [`settle`] moves it exactly as the part moves the
//! sketch, and everywhere else it stays as stated.
//!
//! Nothing after the slice needs the frame, or the component each pick names beside it
//! ([`forget`]).
//!
//! All of this is for a profile taken from a sketch. A profile on faces of another component can
//! state such a frame too. Nothing here moves those faces, so their step keeps all it states.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::poses::close;
use super::primitive_frame::{field, Vector};
use super::profile_frame::{moved, turned, Evidence};
use crate::placement::{compose, rigid, Placement3x4, IDENTITY};

/// The name cadmpeg gives the frame.
pub(super) const OPTION: &str = "f3d:ProfilePlacement";

/// The name cadmpeg gives the same frame for the sketch curves that split a body.
pub(super) const TOOL_OPTION: &str = "f3d:ToolPlacement";

/// Where the picks of a split name what cuts.
pub(super) const TOOLS: &str = "/mode/tools/tools";

/// [`TOOLS`] in the definition of a step.
pub(super) const TOOLS_OF_STEP: &str = "/operation/value/mode/tools/tools";

/// The most steps a note names.
const NAMED: usize = 3;

/// Why a step stops whose sketch the part holds at another place.
pub(super) const ELSEWHERE: &str = "it needs a sketch at another place than the one where this part holds it; one sketch at two places in a part is not supported yet";

/// Why a step stops whose sketch another step places, while nothing places it for this one.
pub(super) const UNPLACED: &str = "it uses a sketch of another component, and the design doesn't state where that sketch lay in this part when the step was made";

/// The movement from the coordinates of the sketch's component into those of the component of
/// `feature`, as they were at the pick, or why the stated one can't be used. `None` where the
/// step states none, or takes its profile from something else than a sketch.
pub(super) fn stated(feature: &Feature) -> Option<Result<Placement3x4, &'static str>> {
    let sketched =
        |profile: Result<Value, serde_json::Error>| profile.ok().filter(takes_sketches).map(|_| ());
    match &feature.definition.operation {
        FeatureOperation::Extrude(extrude) => {
            let option = extrude.native_options.get(OPTION)?;
            sketched(serde_json::to_value(&extrude.profile))?;
            Some(read(option))
        }
        FeatureOperation::Revolve(revolve) => {
            let option = revolve.native_options.get(OPTION)?;
            sketched(serde_json::to_value(&revolve.profile))?;
            let axis = serde_json::to_value(&revolve.axis).unwrap_or(Value::Null);
            Some(if names_component(&axis) {
                read(option)
            } else {
                Err("it does not hold for the axis")
            })
        }
        FeatureOperation::Split(split) => {
            let option = split.native_options.get(TOOL_OPTION)?;
            let tools = serde_json::to_value(split).ok()?;
            takes_sketches(tools.pointer(TOOLS)?).then(|| read(option))
        }
        _ => None,
    }
}

/// Whether every pick of `profile` names a sketch or a part of one.
pub(super) fn takes_sketches(profile: &Value) -> bool {
    let picks = profile.pointer("/picks/value").and_then(Value::as_array);
    picks.is_some_and(|picks| {
        !picks.is_empty()
            && picks.iter().all(|pick| {
                matches!(
                    pick.pointer("/target/kind").and_then(Value::as_str),
                    Some(
                        "sketch"
                            | "sketch_region"
                            | "sketch_loop_region"
                            | "sketch_entity"
                            | "feature_result"
                    )
                ) || pick
                    .pointer("/target/value/within/kind")
                    .and_then(Value::as_str)
                    == Some("sketch")
            })
    })
}

/// Whether every pick that `axis` is made from names the component it lies in.
fn names_component(axis: &Value) -> bool {
    let inputs = axis.get("inputs").and_then(Value::as_array);
    inputs.is_some_and(|inputs| {
        !inputs.is_empty()
            && inputs.iter().all(|input| {
                input
                    .pointer("/reference/value/picks/value")
                    .and_then(Value::as_array)
                    .is_some_and(|picks| {
                        !picks.is_empty()
                            && picks
                                .iter()
                                .all(|pick| pick.get("context").is_some_and(|v| !v.is_null()))
                    })
            })
    })
}

pub(super) fn read(option: &NativeOption) -> Result<Placement3x4, &'static str> {
    let NativeOption::Frame(frame) = option else {
        return Err("it is not a frame");
    };
    let origin = frame.origin.get();
    let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis].map(cadmpeg_ir::math::Vector3::from);
    match rigid(&[
        [x.x, y.x, z.x, origin.x],
        [x.y, y.y, z.y, origin.y],
        [x.z, y.z, z.z, origin.z],
    ])? {
        (placement, false) => Ok(placement),
        (_, true) => Err("mirrored placement"),
    }
}

/// Takes the frame out of a step's `definition`, and the component that the picks of its profile
/// and its axis name with it. Without the frame, or with a profile that is no sketch,
/// `definition` stays as it is.
pub(crate) fn forget(definition: &mut Value) {
    let Some(operation) = definition.pointer_mut("/operation/value") else {
        return;
    };
    if operation.pointer(TOOLS).is_some_and(takes_sketches) {
        let options = operation
            .get_mut("native_options")
            .and_then(Value::as_object_mut);
        if options.is_some_and(|options| options.remove(TOOL_OPTION).is_some()) {
            if let Some(tools) = operation.pointer_mut(TOOLS) {
                forget_component(tools);
            }
        }
        return;
    }
    if !operation.get("profile").is_some_and(takes_sketches) {
        return;
    }
    let stated = operation
        .get_mut("native_options")
        .and_then(Value::as_object_mut)
        .is_some_and(|options| options.remove(OPTION).is_some());
    if !stated {
        return;
    }
    if let Some(profile) = operation.get_mut("profile") {
        forget_component(profile);
    }
    let inputs = operation
        .pointer_mut("/axis/inputs")
        .and_then(Value::as_array_mut);
    for input in inputs.into_iter().flatten() {
        if let Some(selection) = input.pointer_mut("/reference/value") {
            forget_component(selection);
        }
    }
}

fn forget_component(selection: &mut Value) {
    let picks = selection
        .pointer_mut("/picks/value")
        .and_then(Value::as_array_mut);
    for pick in picks.into_iter().flatten() {
        if let Some(fields) = pick.as_object_mut() {
            fields.remove("context");
        }
    }
}

/// [`forget`] for a step of a part's slice. `drawn` is how the part moved the step's sketches by
/// the frame, `None` where the frame did not count: the axis of a revolve moves with them.
pub(super) fn settle(feature: &mut Feature, drawn: Option<&Placement3x4>) -> Result<(), String> {
    if stated(feature).is_none() {
        return Ok(());
    }
    let mut definition =
        serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
    forget(&mut definition);
    if let Some(by) = drawn {
        move_axis(&mut definition, by).ok_or("a revolve's axis is malformed")?;
    }
    feature.definition = serde_json::from_value(definition).map_err(|err| err.to_string())?;
    Ok(())
}

/// Moves the solved axis of a step's `definition` by `by`. A step without one stays as it is.
fn move_axis(definition: &mut Value, by: &Placement3x4) -> Option<()> {
    let Some(axis) = definition
        .pointer_mut("/operation/value/axis")
        .and_then(Value::as_object_mut)
    else {
        return Some(());
    };
    let xyz = |[x, y, z]: Vector| json!({"x": x, "y": y, "z": z});
    let carry = |axis: &mut Value| {
        let origin = moved(field(axis, "origin")?, by);
        let direction = turned(field(axis, "direction")?, by);
        let fields = axis.as_object_mut()?;
        fields.insert("origin".to_owned(), xyz(origin));
        fields.insert("direction".to_owned(), xyz(direction));
        Some(())
    };
    if let Some(resolved) = axis.get_mut("resolved").filter(|axis| !axis.is_null()) {
        carry(resolved)?;
    }
    let configured = axis.get_mut("resolved_in").and_then(Value::as_object_mut);
    for resolved in configured.into_iter().flat_map(|rows| rows.values_mut()) {
        carry(resolved)?;
    }
    Some(())
}

/// How the component of a step that is not the part's own moved into the part when its profile was
/// picked, and how the sketch of the profile did, `at` in that component: at the coordinates of
/// the part, or as the current positions put it (`between`), whichever alone puts the sketch on
/// the faces the step made. `None` when neither does, or both, or when one of the places that the
/// rules for a step without a frame give the sketch (`usual`) fits as well and is another one.
pub(super) fn proven(
    evidence: &Evidence,
    at: &Placement3x4,
    between: Option<Placement3x4>,
    usual: &[Placement3x4],
) -> Option<(Placement3x4, Placement3x4)> {
    let mut fits = std::iter::once(IDENTITY)
        .chain(between.filter(|by| !close(by, &IDENTITY)))
        .map(|by| (by, compose(&by, at)))
        .filter(|(by, drawn)| evidence.fits_apart(by, drawn));
    let found = fits.next()?;
    let (_, drawn) = &found;
    let contested = usual
        .iter()
        .any(|by| !close(by, drawn) && evidence.fits(by));
    (!contested && fits.next().is_none()).then_some(found)
}

/// Where a part holds a sketch that its steps, in order, need at the places `wanted`, and the
/// steps that need it elsewhere, each with why it stops. The first step with a known place
/// decides, unless the sketch is `fixed`. `None` when no place is known.
pub(super) fn choose<'a>(
    wanted: &[(&'a str, Option<Placement3x4>)],
    fixed: Option<Placement3x4>,
) -> Option<(Placement3x4, Vec<(&'a str, &'static str)>)> {
    let at = fixed.or_else(|| wanted.iter().find_map(|(_, by)| *by))?;
    let stopped = wanted
        .iter()
        .filter_map(|(step, by)| match by {
            Some(by) if close(by, &at) => None,
            Some(_) => Some((*step, ELSEWHERE)),
            None => Some((*step, UNPLACED)),
        })
        .collect();
    Some((at, stopped))
}

/// What the report says of the steps of `ir` that state a frame that can't be used: one that is no
/// placement, or, for the steps `unproven`, one that no part could be shown to share.
pub(super) fn note(ir: &CadIr, unproven: &BTreeSet<String>) -> Option<String> {
    let steps: Vec<&str> = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(stated(feature), Some(Err(_))) || unproven.contains(feature.id.as_str())
        })
        .map(|feature| feature.name.as_deref().unwrap_or(feature.id.as_str()))
        .collect();
    if steps.is_empty() {
        return None;
    }
    let mut names = steps
        .iter()
        .take(NAMED)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let more = steps.len().saturating_sub(NAMED);
    if more > 0 {
        names.push_str(&format!(" and {more} more"));
    }
    Some(format!(
        "{names}: the file states where the component of the profile's sketch was when the profile was picked, but that position can't be used for the part, so the sketch is placed as if the file didn't state it"
    ))
}

/// [`note`] for a design that isn't split into parts, where no stated frame is used.
pub(crate) fn note_unsplit(ir: &CadIr) -> Option<String> {
    let steps = ir
        .design
        .features
        .iter()
        .filter(|feature| stated(feature).is_some())
        .map(|feature| feature.id.as_str().to_owned())
        .collect();
    note(ir, &steps)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::design_history::tests as design;

    fn frame(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> Value {
        let xyz = design::xyz;
        json!({"kind": "frame", "value": {"origin": xyz([1.0, 2.0, 3.0]),
            "x_axis": xyz(x), "y_axis": xyz(y), "z_axis": xyz(z)}})
    }

    /// An extrude that states `option`, with a component on its pick.
    fn step(option: &Value) -> Feature {
        let mut operation = design::extrude(3, Some(design::blind(10.0)), design::new_body());
        operation["value"]["native_options"][OPTION] = option.clone();
        operation["value"]["profile"]["picks"]["value"][0]["context"] = json!({"kind": "in_context", "value":
                {"assembly": {"definition": "f3d:model:component#other"}}});
        serde_json::from_value(design::feature(1, "Extrude", operation)).unwrap()
    }

    #[test]
    fn a_stated_frame_is_read_by_its_axes() {
        let turned = frame([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(
            stated(&step(&turned)),
            Some(Ok([
                [0.0, -1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 2.0],
                [0.0, 0.0, 1.0, 3.0],
            ]))
        );
    }

    #[test]
    fn a_frame_that_is_no_placement_is_not_used_and_is_named() {
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        for (option, why) in [
            (frame(x, y, [0.0, 0.0, -1.0]), "mirrored placement"),
            (frame(x, [0.6, 0.8, 0.0], z), "sheared placement"),
            (
                json!({"kind": "vector", "value": design::xyz(x)}),
                "it is not a frame",
            ),
        ] {
            let step = step(&option);
            assert_eq!(stated(&step), Some(Err(why)));
            let mut ir = CadIr::empty();
            let none = BTreeSet::new();
            assert_eq!(note(&ir, &none), None);
            ir.design.features.push(step.clone());
            let one = note(&ir, &none).unwrap();
            assert!(one.starts_with("Extrude: "), "{one}");
            ir.design.features.extend(vec![step; 4]);
            let five = note(&ir, &none).unwrap();
            assert!(
                five.starts_with("Extrude, Extrude, Extrude and 2 more: "),
                "{five}"
            );
        }
    }

    #[test]
    fn a_step_whose_frame_is_not_proven_is_named() {
        let step = step(&frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
        let unproven = BTreeSet::from([step.id.as_str().to_owned()]);
        let mut ir = CadIr::empty();
        ir.design.features.push(step);
        assert_eq!(note(&ir, &BTreeSet::new()), None);
        assert!(note_unsplit(&ir).unwrap().starts_with("Extrude: "));
        assert!(note(&ir, &unproven).unwrap().starts_with("Extrude: "));
    }

    #[test]
    fn a_settled_step_is_the_one_without_a_frame() {
        let plain = design::extrude(3, Some(design::blind(10.0)), design::new_body());
        let plain: Feature = serde_json::from_value(design::feature(1, "Extrude", plain)).unwrap();
        assert_eq!(stated(&plain), None);
        let mut settled = step(&frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
        settle(&mut settled, None).unwrap();
        assert_eq!(settled, plain);
        // A component named without a frame is not this module's to drop.
        let mut row = serde_json::to_value(&plain.definition).unwrap();
        row["operation"]["value"]["profile"]["picks"]["value"][0]["context"] = json!({});
        let before = row.clone();
        forget(&mut row);
        assert_eq!(row, before);
    }

    #[test]
    fn a_profile_on_faces_keeps_its_frame_and_its_component() {
        let mut row = serde_json::to_value(step(&frame(
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        )))
        .unwrap();
        let picks = &mut row["definition"]["operation"]["value"]["profile"]["picks"]["value"];
        picks[0]["target"] = json!({"kind": "native", "value": {}});
        let mut step: Feature = serde_json::from_value(row).unwrap();
        assert_eq!(stated(&step), None);
        let before = step.clone();
        settle(&mut step, Some(&IDENTITY)).unwrap();
        assert_eq!(step, before);
        let mut definition = serde_json::to_value(&step.definition).unwrap();
        forget(&mut definition);
        assert_eq!(
            definition,
            serde_json::to_value(&before.definition).unwrap()
        );
    }

    /// A revolve that states `frame`, about a line whose pick names a component or not.
    fn turn(frame: &Value, names: bool) -> Feature {
        let mut operation = design::revolve(3, design::blind(1.5));
        operation["value"]["native_options"][OPTION] = frame.clone();
        let mut pick = json!({"target": {"kind": "sketch_entity",
            "value": "test:design:sketch-entity#33"}});
        let context = json!({"kind": "in_context", "value":
            {"assembly": {"definition": "f3d:model:component#other"}}});
        operation["value"]["profile"]["picks"]["value"][0]["context"] = context.clone();
        if names {
            pick["context"] = context;
        }
        operation["value"]["axis"]["inputs"] = json!([{
            "role": {"subject": "whole", "relation": {"kind": "coincident"}},
            "reference": {"kind": "picks", "value": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [pick]}}}}]);
        operation["value"]["axis"]["resolved"]["origin"] = design::xyz([4.0, 5.0, 6.0]);
        serde_json::from_value(design::feature(1, "Revolve", operation)).unwrap()
    }

    #[test]
    fn the_axis_of_a_revolve_moves_once_and_only_with_its_sketch() {
        let turned = frame([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let step = turn(&turned, true);
        let by = stated(&step).unwrap().unwrap();
        for (drawn, origin, direction) in [
            // Drawn along y through (4, 5, 6).
            (None, [4.0, 5.0, 6.0], [0.0, 1.0, 0.0]),
            (Some(&by), [-4.0, 6.0, 9.0], [-1.0, 0.0, 0.0]),
        ] {
            let mut settled = step.clone();
            settle(&mut settled, drawn).unwrap();
            // Without the frame nothing moves it a second time.
            settle(&mut settled, drawn).unwrap();
            let row = serde_json::to_value(&settled.definition).unwrap();
            assert!(!row.to_string().contains("context"), "{row}");
            let axis = &row["operation"]["value"]["axis"]["resolved"];
            assert_eq!(field(axis, "origin"), Some(origin));
            assert_eq!(field(axis, "direction"), Some(direction));
        }
    }

    #[test]
    fn the_rows_of_a_step_do_not_depend_on_its_frame() {
        let stated = frame([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut step = serde_json::to_value(turn(&stated, true)).unwrap();
        step["definition"]["operation"]["value"]["axis"]["resolved"]["origin"] =
            design::xyz([0.0; 3]);
        let mut plain = step.clone();
        forget(&mut plain["definition"]);
        let rows = |step: &Value| {
            let sketch = json!({"kind": "sketch", "value": design::sketch_id(3)});
            let ir = design::design_only(
                vec![design::feature(4, "Square", sketch), step.clone()],
                vec![design::square_sketch(3, 4)],
                None,
            );
            let mut report = crate::Report::default();
            let (rows, _) = crate::design_history::project(&ir, &mut report).unwrap();
            (ir, rows)
        };
        let (ir, found) = rows(&step);
        assert_eq!(found, rows(&plain).1);
        let row = &found["features"][1];
        assert_eq!(row["definition"]["value"]["kind"], "revolve", "{row}");
        // The document keeps the frame for the slicing.
        assert!(ir
            .design
            .features
            .iter()
            .any(|row| super::stated(row).is_some()));
    }

    #[test]
    fn a_frame_that_does_not_hold_for_the_axis_is_not_used() {
        let frame = frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(
            stated(&turn(&frame, false)),
            Some(Err("it does not hold for the axis"))
        );
    }

    #[test]
    fn the_first_step_with_a_place_decides_and_the_others_stop() {
        let mut away = IDENTITY;
        away[0][3] = 5.0;
        assert_eq!(choose(&[("a", None)], None), None);
        assert_eq!(
            choose(&[("a", Some(away)), ("b", Some(away))], None),
            Some((away, Vec::new()))
        );
        assert_eq!(
            choose(
                &[("a", None), ("b", Some(away)), ("c", Some(IDENTITY))],
                None
            ),
            Some((away, vec![("a", UNPLACED), ("c", ELSEWHERE)]))
        );
        assert_eq!(
            choose(&[("a", Some(away)), ("b", Some(IDENTITY))], Some(IDENTITY)),
            Some((IDENTITY, vec![("a", ELSEWHERE)]))
        );
    }
}
