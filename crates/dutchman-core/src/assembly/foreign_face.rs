//! The faces of other components that an extrude of a part starts or ends at.
//!
//! The reader states such a face by the occurrence that holds it, with its surface in the
//! coordinates of its own component. It moves into the part like the planes in
//! [`super::solved_plane`], but its coordinates are never in question, and its occurrence is one
//! place even where the component has several. So:
//!
//! - where the file states how the two components lay at the pick, that places it;
//! - otherwise the places they have now do. The reader has compared them with those at the pick,
//!   and says so when they differ or can't be compared. Then the step keeps the place they have
//!   now, and the report names it, unless the faces the step made show that it was there;
//! - a step stops when neither gives a place.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::Design;
use serde_json::{json, Value};

use super::foreign::{between, SCALED};
use super::primitive_frame::{field, unit, Vector};
use super::profile_frame::{moved, turned};
use super::solved_plane::{Faces, Plane};
use super::{transform, MAX_DEPTH};
use crate::design_history::chained_ends;
use crate::design_history::foreign_limits::{self, END_PLACEMENTS, START_PLACEMENT};
use crate::placement::{compose, rigid, Placement3x4, IDENTITY};

/// Where the component of the profile's sketch was in the extrude's at the pick, when that is not
/// where it is now.
const PROFILE_PLACEMENT: &str = "f3d:ProfilePlacement";

const NOT_FLAT: &str = "it isn't flat, which is not supported yet";
const BOTH_ENDS: &str =
    "the file states where a component was at the pick, but not for which end of the step";
const NOT_RIGID: &str =
    "the place that the file states for its component at the pick isn't a plain move and turn";
const NO_OWN_PLACE: &str = "the design doesn't state one place for the step's own component";
const NO_PLACE: &str = "the design doesn't state where its component is";
const UNCONFIRMED: &str =
    "the file doesn't show that the two components were where they are now when it was picked";
const UNOWNED: &str =
    "the file doesn't show that the place it states for the pick is one in the step's component";
const OPEN: &str = "the file doesn't settle which face it is, or which way the step runs to it";

/// A face of another component that a step starts or ends at.
#[derive(Clone, Debug)]
pub(super) struct Limit {
    /// Where the step's definition states the selection.
    at: &'static str,
    pub start: bool,
    /// Whether the step starts on its sketch.
    on_sketch: bool,
    context: Value,
    surface: Value,
}

const LIMITS: [(&str, &str, bool); 3] = [
    (
        "/operation/value/origin",
        "/operation/value/origin/value/faces",
        true,
    ),
    (
        "/operation/value/span/start",
        "/operation/value/span/start/value/target",
        false,
    ),
    (
        "/operation/value/span/end",
        "/operation/value/span/end/value/target",
        false,
    ),
];

/// The faces of other components that the extrude `definition` starts or ends at.
pub(super) fn limits(definition: &Value) -> Vec<Limit> {
    faces(definition)
        .into_iter()
        .filter_map(|face| {
            Some(Limit {
                at: face.at,
                start: face.start,
                on_sketch: face.on_sketch,
                context: face.stated("context")?.clone(),
                surface: face.surface()?.clone(),
            })
        })
        .collect()
}

/// The one face of another component that the extrude `definition` starts or ends at, when it ends
/// there and the file states where that component was at the pick. Otherwise none. A step that
/// states such a place for its sketch too was drawn in another component, so it has none either.
pub(super) fn stated_end(definition: &Value) -> Vec<Limit> {
    let options = definition.pointer("/operation/value/native_options");
    let states = |key: &str| options.is_some_and(|options| options.get(key).is_some());
    let stated = END_PLACEMENTS.iter().filter(|key| states(key)).count();
    let limits = limits(definition);
    if stated == 1
        && !states(PROFILE_PLACEMENT)
        && matches!(limits.as_slice(), [limit] if !limit.start)
    {
        limits
    } else {
        Vec::new()
    }
}

/// A face an extrude starts or ends at, of its own component or of another one.
struct Face<'a> {
    /// Where the step's definition states the selection.
    at: &'static str,
    start: bool,
    /// Whether the step starts on its sketch.
    on_sketch: bool,
    pick: &'a Value,
}

impl<'a> Face<'a> {
    fn stated(&self, key: &str) -> Option<&'a Value> {
        self.pick.get(key).filter(|value| !value.is_null())
    }

    fn surface(&self) -> Option<&'a Value> {
        self.stated("witness")?.get("surface")
    }
}

/// The faces that the extrude `definition` starts or ends at, where a limit is one face.
fn faces(definition: &Value) -> Vec<Face<'_>> {
    let text = |at: &str| definition.pointer(at).and_then(Value::as_str);
    if text("/operation/kind") != Some("extrude") {
        return Vec::new();
    }
    let on_sketch = matches!(
        text("/operation/value/origin/kind"),
        None | Some("profile_plane")
    ) && text("/operation/value/span/start/kind") == Some("at_origin");
    LIMITS
        .into_iter()
        .filter(|(limit, _, start)| {
            let kind = definition
                .pointer(limit)
                .and_then(|limit| limit.get("kind"));
            kind.and_then(Value::as_str) == Some(if *start { "faces" } else { "to_geometry" })
        })
        .filter_map(|(_, at, start)| {
            let picks = chained_ends::named(definition.pointer(at)?.get("picks")?)?;
            let [pick] = picks.as_slice() else {
                return None;
            };
            Some(Face {
                at,
                start,
                on_sketch,
                pick,
            })
        })
        .collect()
}

/// The plane a flat `surface` lies in.
fn plane_of(surface: &Value) -> Option<Plane> {
    if surface.get("kind")?.as_str()? != "plane" {
        return None;
    }
    Plane::new(field(surface, "origin")?, field(surface, "normal")?)
}

impl Limit {
    /// What the report calls it.
    pub fn name(&self) -> &'static str {
        if self.start {
            "starts at a face of another component"
        } else {
            "ends at a face of another component"
        }
    }
}

/// What becomes of a limit.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Verdict {
    /// It moves into the part this way, and why that isn't certain, when it isn't.
    Moves(Placement3x4, Option<String>),
    Stops(String),
}

/// What becomes of each of the `limits` of `feature`, a step in the part's own coordinates.
/// `occurrence` gives the design's own row of an occurrence. `drawn` is the plane of the step's
/// sketch in the part, and `faces` are those of its result, when stored.
pub(super) fn place(
    feature: &Feature,
    definition: &Value,
    limits: &[Limit],
    occurrence: &dyn Fn(&str) -> Option<Value>,
    drawn: Option<Plane>,
    faces: Option<&Faces>,
) -> Vec<Verdict> {
    let operation = definition.pointer("/operation/value");
    // Before any limit is placed: what is stated of a face without a place of its own would be
    // lost with the rest, and that face read in the wrong coordinates.
    if let Some(why) = operation.and_then(foreign_limits::unmatched) {
        return vec![Verdict::Stops(why.to_owned()); limits.len()];
    }
    let doubts = operation.map(foreign_limits::doubts).unwrap_or_default();
    limits
        .iter()
        .map(|limit| {
            let Some(plane) = plane_of(&limit.surface) else {
                return Verdict::Stops(NOT_FLAT.to_owned());
            };
            let (unplaced, unnamed, unowned) = if limit.start {
                (doubts.start_place, doubts.start_face, doubts.start_owner)
            } else {
                (doubts.end_place, doubts.end_face, doubts.end_owner)
            };
            // A place the file states settles where the component was, but not in whose
            // coordinates that is.
            let (by, unplaced) = match at_pick(feature, definition, limits, limit) {
                Err(why) => return Verdict::Stops(why.to_owned()),
                Ok(Some(by)) => (by, false),
                Ok(None) => match now(&limit.context, occurrence) {
                    Err(why) => return Verdict::Stops(why.to_owned()),
                    Ok(by) => (by, unplaced),
                },
            };
            let why: Vec<&str> = [(unplaced, UNCONFIRMED), (unowned, UNOWNED), (unnamed, OPEN)]
                .into_iter()
                .filter_map(|(held, why)| held.then_some(why))
                .collect();
            // A cap the step made there settles all: which plane, and where.
            let why = Some(why.join(", and ")).filter(|why| {
                !why.is_empty()
                    && !plane.by(&by).zip(faces).is_some_and(|(there, faces)| {
                        faces.show_limit(limit.on_sketch, &there, drawn.as_ref())
                    })
            });
            Verdict::Moves(by, why)
        })
        .collect()
}

/// How the component of the face lay in the step's at the pick, where the file states it.
fn at_pick(
    feature: &Feature,
    definition: &Value,
    limits: &[Limit],
    limit: &Limit,
) -> Result<Option<Placement3x4>, &'static str> {
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        return Ok(None);
    };
    let read = |key: &str| extrude.native_options.get(key).map(placement).transpose();
    if limit.start {
        return read(START_PLACEMENT);
    }
    let stated: Vec<Placement3x4> = END_PLACEMENTS
        .into_iter()
        .filter_map(|key| read(key).transpose())
        .collect::<Result<_, _>>()?;
    let foreign = limits.iter().filter(|limit| !limit.start).count();
    // A side counts from the stored record, and the span is stated along the travel. So with two
    // faces nothing says which of them a side is.
    let faces = LIMITS
        .into_iter()
        .filter(|(at, _, start)| {
            let kind = definition.pointer(at).and_then(|limit| limit.get("kind"));
            !start && kind.and_then(Value::as_str) == Some("to_geometry")
        })
        .count();
    match stated.as_slice() {
        [] => Ok(None),
        [by] if foreign == 1 && faces == 1 => Ok(Some(*by)),
        [by, other] if foreign == 2 && super::poses::close(by, other) => Ok(Some(*by)),
        _ => Err(BOTH_ENDS),
    }
}

/// The placement that `option` states as a frame.
fn placement(option: &NativeOption) -> Result<Placement3x4, &'static str> {
    let NativeOption::Frame(frame) = option else {
        return Err(NOT_RIGID);
    };
    let origin = frame.origin.get();
    let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis].map(cadmpeg_ir::math::Vector3::from);
    match rigid(&[
        [x.x, y.x, z.x, origin.x],
        [x.y, y.y, z.y, origin.y],
        [x.z, y.z, z.z, origin.z],
    ]) {
        Ok((placement, false)) => Ok(placement),
        _ => Err(NOT_RIGID),
    }
}

/// How the component a pick's `context` names lies in the component of the step now.
fn now(
    context: &Value,
    occurrence: &dyn Fn(&str) -> Option<Value>,
) -> Result<Placement3x4, &'static str> {
    let kind = context.get("kind").and_then(Value::as_str);
    let value = context.get("value").unwrap_or(&Value::Null);
    let (own, target) = match kind {
        Some("occurrence") => (IDENTITY, down(value, occurrence)?),
        Some("in_context") => {
            let path = |key: &str| value.get(key).filter(|path| !path.is_null());
            // Both paths start at one assembly. Without the second, the face is in the assembly.
            let own = path("own").ok_or(NO_OWN_PLACE)?;
            (
                down(own, occurrence)?,
                path("target").map_or(Ok(IDENTITY), |path| down(path, occurrence))?,
            )
        }
        _ => return Err(NO_PLACE),
    };
    between(&own, &target).ok_or(SCALED)
}

/// Where the last occurrence of a path lies in the component the path starts at.
fn down(
    path: &Value,
    occurrence: &dyn Fn(&str) -> Option<Value>,
) -> Result<Placement3x4, &'static str> {
    let steps = path.as_array().filter(|steps| steps.len() <= MAX_DEPTH);
    let steps = steps.ok_or(NO_PLACE)?;
    let mut at = IDENTITY;
    for (n, step) in steps.iter().enumerate() {
        let named = step.get("occurrence").ok_or(NO_PLACE)?;
        if step
            .get("configuration")
            .is_some_and(|value| !value.is_null())
            || named.get("kind").and_then(Value::as_str) != Some("occurrence")
        {
            return Err(NO_PLACE);
        }
        let row = named
            .get("value")
            .and_then(Value::as_str)
            .and_then(occurrence)
            .ok_or(NO_PLACE)?;
        // An occurrence can hold those inside it at other places than their own component does.
        let overrides = row.get("overrides").and_then(Value::as_array);
        let inside = steps.get(n.saturating_add(1)..).unwrap_or_default();
        if overrides.is_some_and(|rows| rows.iter().any(|held| moves(held, inside))) {
            return Err(NO_PLACE);
        }
        at = compose(&at, &transform(&row).map_err(|_| NO_PLACE)?);
    }
    Ok(at)
}

/// Whether what an occurrence states of one `held` inside it can change the place of the last of
/// the occurrences `inside` it on a path.
fn moves(held: &Value, inside: &[Value]) -> bool {
    let named = |step: &Value| Some(step.pointer("/occurrence/value")?.as_str()?.to_owned());
    let path = held.get("path").and_then(Value::as_array);
    let path = path.and_then(|path| path.iter().map(named).collect::<Option<Vec<_>>>());
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return !inside.is_empty();
    };
    let on_path = path.len() <= inside.len()
        && path
            .iter()
            .zip(inside)
            .all(|(held, step)| named(step).as_ref() == Some(held));
    let only_shown = held.as_object().is_some_and(|fields| {
        fields.iter().all(|(field, value)| {
            matches!(field.as_str(), "path" | "visible" | "grounded") || value.is_null()
        })
    });
    on_path && !only_shown
}

/// Puts the limits of the steps in `design` into the part whose component is `own`, each with its
/// movement.
pub(super) fn settle(
    design: &mut Design,
    placed: &std::collections::BTreeMap<String, Vec<(Limit, Placement3x4)>>,
    own: &str,
) -> Result<(), String> {
    for feature in &mut design.features {
        let Some(limits) = placed.get(feature.id.as_str()) else {
            continue;
        };
        let mut definition =
            serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
        for (limit, by) in limits {
            put(&mut definition, limit, by, own).ok_or("the face a step ends at is malformed")?;
        }
        if let Some(operation) = definition.pointer_mut("/operation/value") {
            let placed = |start: bool| limits.iter().any(|(limit, _)| limit.start == start);
            foreign_limits::forget(operation, placed(true), placed(false));
        }
        feature.definition = serde_json::from_value(definition).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn put(definition: &mut Value, limit: &Limit, by: &Placement3x4, own: &str) -> Option<()> {
    let xyz = |[x, y, z]: Vector| json!({"x": x, "y": y, "z": z});
    let mut surface = limit.surface.clone();
    let origin = moved(field(&surface, "origin")?, by);
    let normal = unit(turned(field(&surface, "normal")?, by))?;
    let u_axis = field(&surface, "u_axis").and_then(|axis| unit(turned(axis, by)));
    let fields = surface.as_object_mut()?;
    fields.insert("origin".to_owned(), xyz(origin));
    fields.insert("normal".to_owned(), xyz(normal));
    if let Some(axis) = u_axis {
        fields.insert("u_axis".to_owned(), xyz(axis));
    }
    let placed = foreign_limits::placed_pick(&surface, own);
    let selection = definition.pointer_mut(limit.at)?;
    if chained_ends::picked_alone(selection.get("picks")?).is_none() {
        *selection = placed;
        return Some(());
    }
    // The projection still has to see that the faces beside the pick are left out.
    let seeds = selection.pointer_mut("/picks/value/terms/0/seeds")?;
    *seeds = placed.pointer("/picks/value")?.clone();
    *selection.get_mut("at")? = placed.get("at")?.clone();
    Some(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    /// A quarter turn about z, then a move along x.
    fn turned_at(x: f64) -> Value {
        json!([
            [0.0, -1.0, 0.0, x],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    }

    fn at(x: f64) -> Value {
        json!([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    }

    const OCCURRENCE: &str = "test:design:occurrence#";

    fn path(steps: &[&str]) -> Value {
        steps
            .iter()
            .map(|id| format!("{OCCURRENCE}{id}"))
            .map(|id| json!({"occurrence": {"kind": "occurrence", "value": id}}))
            .collect()
    }

    fn row(id: &str) -> Option<Value> {
        let (transform, overrides) = match id.strip_prefix(OCCURRENCE)? {
            "outer" => (turned_at(10.0), json!([])),
            "middle" => (at(5.0), json!([])),
            "inner" => (at(2.0), json!([])),
            "again" => (at(40.0), json!([])),
            "changed" => (at(1.0), json!([{"path": []}])),
            "moving" => (
                at(1.0),
                json!([
                    {"path": path(&["middle", "inner"]), "transform": at(9.0)},
                    {"path": path(&["again"]), "visible": false, "transform": null},
                ]),
            ),
            "scaled" => (
                json!([
                    [2.0, 0.0, 0.0, 0.0],
                    [0.0, 2.0, 0.0, 0.0],
                    [0.0, 0.0, 2.0, 0.0]
                ]),
                json!([]),
            ),
            _ => return None,
        };
        Some(json!({"id": id, "transform": transform, "overrides": overrides}))
    }

    fn origin(context: &Value) -> Result<[f64; 3], &'static str> {
        now(context, &row).map(|by| moved([0.0; 3], &by).map(|v| (v * 1e6).round() / 1e6))
    }

    #[test]
    fn a_path_is_followed_through_every_occurrence_on_it() {
        let within = |steps: &[&str]| json!({"kind": "occurrence", "value": path(steps)});
        assert_eq!(origin(&within(&["outer"])), Ok([10.0, 0.0, 0.0]));
        // The outer one is turned, so what lies along x inside it lies along y.
        assert_eq!(
            origin(&within(&["outer", "middle", "inner"])),
            Ok([10.0, 7.0, 0.0])
        );
        assert_eq!(origin(&within(&["changed"])), Ok([1.0, 0.0, 0.0]));
        for steps in [
            &["outer", "gone"][..],
            &["changed", "inner"],
            &["moving", "middle", "inner"],
            &["moving", "middle", "inner", "again"],
        ] {
            assert_eq!(origin(&within(steps)), Err(NO_PLACE), "{steps:?}");
        }
        // Only an occurrence on the path counts, and only its place.
        for (steps, x) in [
            (&["moving", "middle"][..], 6.0),
            (&["moving", "inner"], 3.0),
            (&["moving", "middle", "again"], 46.0),
            (&["moving", "again"], 41.0),
        ] {
            assert_eq!(origin(&within(steps)), Ok([x, 0.0, 0.0]), "{steps:?}");
        }
        assert_eq!(origin(&within(&["scaled"])), Err(SCALED));
        let native = json!({"kind": "occurrence", "value": [{"occurrence":
            {"kind": "native", "value": {"codec": "f3d", "value": {"kind": "text", "value": "k"}}}}]});
        assert_eq!(origin(&native), Err(NO_PLACE));
        assert_eq!(
            origin(&json!({"kind": "definition", "value": {}})),
            Err(NO_PLACE)
        );
    }

    #[test]
    fn two_paths_from_one_assembly_give_the_place_of_one_component_in_the_other() {
        let between = |own: Value, target: Value| {
            json!({"kind": "in_context", "value": {"assembly": {"definition": "top"},
                "own": own, "target": target}})
        };
        // Each of two occurrences of a component is a place of its own.
        for (target, x) in [("middle", 3.0), ("again", 38.0)] {
            let found = origin(&between(path(&["inner"]), path(&[target])));
            assert_eq!(found, Ok([x, 0.0, 0.0]), "{target}");
        }
        // Seen from the turned component.
        assert_eq!(
            origin(&between(path(&["outer"]), path(&["again"]))),
            Ok([0.0, -30.0, 0.0])
        );
        // The assembly itself.
        assert_eq!(
            origin(&between(path(&["middle"]), Value::Null)),
            Ok([-5.0, 0.0, 0.0])
        );
        assert_eq!(
            origin(&between(Value::Null, path(&["middle"]))),
            Err(NO_OWN_PLACE)
        );
    }

    /// The cube of the examples, whole, as the faces a step made, and one of its flat faces square
    /// to x.
    fn made() -> (Faces, Value) {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let surface = cube
            .geometry
            .surfaces
            .iter()
            .map(|surface| serde_json::to_value(&surface.geometry).unwrap()["value"].clone())
            .find(|surface| {
                surface["kind"] == "plane" && surface["normal"]["x"].as_f64().unwrap().abs() > 0.5
            })
            .unwrap();
        let bodies = std::collections::BTreeSet::from(["synthetic:cube:body#0"]);
        let faces = Faces::of(&bodies, &cube.geometry, &Default::default()).unwrap();
        (faces, surface)
    }

    /// An extrude in the part that ends at `face`, with what the reader left open of it.
    fn up_to(face: Value, doubts: &str) -> (Feature, Value) {
        use crate::design_history::tests as design;
        let mut step = design::extrude(
            1,
            Some(json!({"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": {"at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [face]}}}}})),
            design::new_body(),
        );
        if !doubts.is_empty() {
            step["value"]["source_settings"]["dutchman:limit_doubts"] =
                json!({"kind": "text", "value": {"kind": "literal", "value": doubts}});
        }
        let feature: Feature = serde_json::from_value(design::feature(1, "Step", step)).unwrap();
        let definition = serde_json::to_value(&feature.definition).unwrap();
        (feature, definition)
    }

    #[test]
    fn an_end_at_a_face_and_its_neighbors_moves_and_still_needs_a_proof() {
        use crate::design_history::tests as design;
        let (_, surface) = made();
        let seed = json!({"target": {"kind": "native", "value": {}},
            "context": {"kind": "occurrence", "value": path(&["middle"])},
            "witness": {"curves": [], "surface": surface}});
        let picks = json!({"kind": "rule", "value": {"terms": [{"rule": {"kind": "explicit"},
            "seeds": [seed], "propagation": {"kind": "connected", "value": {}}}]}});
        let step = design::extrude(
            1,
            Some(json!({"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": {"at": {"kind": "input"},
                    "picks": picks}}}})),
            design::new_body(),
        );
        let mut definition = json!({"operation": step});
        let found = limits(&definition);
        let [limit] = found.as_slice() else {
            panic!("{found:?}");
        };
        let by = now(&limit.context, &row).unwrap();
        put(&mut definition, limit, &by, "own").unwrap();
        let mut read = json!({"features": [{"id": "f3d:a", "definition": definition}]});
        chained_ends::settle(&mut read);
        let step = &read["features"][0];
        assert_eq!(step["neighbors_left_out"], true);
        let target = &step["definition"]["operation"]["value"]["span"]["end"]["value"]["target"];
        let x = surface["origin"]["x"].as_f64().unwrap() + 5.0;
        assert_eq!(*target, {
            let mut moved = surface.clone();
            moved["origin"]["x"] = json!(x);
            let mut picked = foreign_limits::placed_pick(&moved, "own");
            // The place is written anew, the same numbers in another form.
            picked["picks"]["value"][0]["witness"]["surface"] =
                target["picks"]["value"][0]["witness"]["surface"].clone();
            picked
        });
        let placed = &target["picks"]["value"][0]["witness"]["surface"]["origin"]["x"];
        assert!((placed.as_f64().unwrap() - x).abs() < 1e-9, "{placed}");
    }

    #[test]
    fn a_cap_on_the_moved_plane_settles_what_the_reader_left_open() {
        let (faces, surface) = made();
        let drawn = Plane::new([-300.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        // The component states the face where it lies in its own coordinates: 5 mm before the cap.
        let mut own = surface.clone();
        own["origin"]["x"] = json!(surface["origin"]["x"].as_f64().unwrap() - 5.0);
        let verdict = |id: &str, doubts: &str, faces: Option<&Faces>| {
            let pick = json!({"target": {"kind": "native", "value": {}},
                "context": {"kind": "occurrence", "value": path(&[id])},
                "witness": {"curves": [], "surface": own}});
            let (feature, definition) = up_to(pick, doubts);
            let limits = limits(&definition);
            let found = place(&feature, &definition, &limits, &row, drawn, faces);
            match found.as_slice() {
                [Verdict::Moves(_, why)] => why.clone(),
                other => panic!("{other:?}"),
            }
        };
        for doubts in ["end place", "end face", "end owner"] {
            // `middle` stands at x = 5, `inner` at x = 2.
            assert_eq!(verdict("middle", doubts, Some(&faces)), None, "{doubts}");
            assert!(verdict("inner", doubts, Some(&faces)).is_some(), "{doubts}");
            assert!(verdict("middle", doubts, None).is_some(), "{doubts}");
        }
        assert_eq!(verdict("inner", "", None), None);
    }
}
