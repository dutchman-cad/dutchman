//! The shape after each step, for a module that asks for it: `shapes/<number>.step` for each step
//! whose stored state is current and complete, and the reason in the step for every other one.
//!
//! A state is handed over only as the file stores it. It is never made up from the final shape,
//! and it goes through the same writer as `shape.step`, so both have the same units and axes.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use dutchman_core::design_history::states::{solid, ResultGap, ShapeAfter, StateIndex};
use dutchman_core::{Loss, Model, Report, Severity};
use serde_json::{json, Value};

use super::write;
use crate::module_shape;

/// The folder of the step shapes, inside the handover folder.
const SHAPES: &str = "shapes";

/// The most step shapes one export writes, over all its parts.
const MAX_FILES: usize = 500;

/// The most bytes they have together.
const MAX_BYTES: usize = 512 << 20;

const SAME: &str = "the shape is the same as before this step";

const MOVED: &str = "the design places its bodies or components apart from their own coordinates, and we can't show that the stored state is placed like shape.step";

const STILL_CHANGING: &str = "a body of the state stored right after it has the finished shape's faces, but a later step changes that body, or doesn't say which bodies it changes. So the state may not show what this step did. The finished shape is in shape.step";

/// What an export may still write.
#[derive(Clone, Copy, Debug)]
struct Room {
    files: usize,
    bytes: usize,
    /// The limit that was reached. No step after it gets a file.
    reached: Option<Limit>,
}

#[derive(Clone, Copy, Debug)]
enum Limit {
    Files,
    Bytes,
}

impl Room {
    const fn new() -> Self {
        Self {
            files: MAX_FILES,
            bytes: MAX_BYTES,
            reached: None,
        }
    }
}

impl Limit {
    fn reason(self) -> String {
        match self {
            Self::Files => format!(
                "the export is limited to {MAX_FILES} step shapes, and it reached that limit before this step"
            ),
            Self::Bytes => format!(
                "the export is limited to {} MiB of step shapes, and it reached that limit at or before this step",
                MAX_BYTES >> 20
            ),
        }
    }
}

thread_local! {
    /// What the export running on this thread may still write, or `None` when it wasn't asked for
    /// step shapes. An assembly's parts are handed over one after the other on the same thread, so
    /// they share it.
    static ROOM: Cell<Option<Room>> = const { Cell::new(None) };
}

/// Runs an export, with step shapes when `asked`. The setting ends with it, also on unwind.
pub(super) fn asked<T>(asked: bool, run: impl FnOnce() -> T) -> T {
    within(asked.then(Room::new), run)
}

fn within<T>(room: Option<Room>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Room>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ROOM.set(self.0);
        }
    }
    let _restore = Restore(ROOM.replace(room));
    run()
}

/// Writes the step shapes of `model` below `out`, and says in each step of `history` where its
/// shape is or why it has none. Returns how many were written, or `None` when the export wasn't
/// asked for them, and then nothing is changed.
pub(super) fn add(model: &Model, history: &mut Value, out: &Path) -> Option<usize> {
    let mut room = ROOM.get()?;
    let mut written = 0_usize;
    if let Some(steps) = history.get_mut("steps").and_then(Value::as_array_mut) {
        let later = Later::of(steps);
        let index = StateIndex::new(&model.ir);
        let moved = moved(model);
        for (at, step) in steps.iter_mut().enumerate() {
            let shape = match room.reached {
                // A sketch the source keeps inside a step has no state of its own to look up.
                _ if step.get("part_of").is_some() => Err(SAME.to_owned()),
                Some(limit) => Err(limit.reason()),
                None => shape_of(model, &index, step, at, &later, moved)
                    .and_then(|shape| keep(shape, at, out, &mut room)),
            };
            let Some(fields) = step.as_object_mut() else {
                continue;
            };
            match shape {
                Ok((path, bodies)) => {
                    written = written.saturating_add(1);
                    fields.insert("shape_after".to_owned(), json!(path));
                    fields.insert("shape_after_bodies".to_owned(), bodies);
                }
                Err(reason) => {
                    fields.insert("shape_after".to_owned(), Value::Null);
                    fields.insert("shape_after_reason".to_owned(), json!(reason));
                }
            }
        }
    }
    ROOM.set(Some(room));
    Some(written)
}

/// The text of a step's shape, and what it says about each body.
struct Shape {
    text: String,
    bodies: Value,
}

/// The shape after `step`, the one at `at` in the list, or why there is none.
fn shape_of(
    model: &Model,
    index: &StateIndex<'_>,
    step: &Value,
    at: usize,
    later: &Later,
    moved: bool,
) -> Result<Shape, String> {
    let id = step
        .get("id")
        .and_then(Value::as_str)
        .ok_or("the step has no id to look its shape up by")?;
    let ShapeAfter {
        model: mut part,
        as_final,
    } = index.shape_after(id).map_err(said)?;
    // A body that a later step changes can't have its final faces here yet.
    if as_final.iter().any(|body| later.may_change(body, at)) {
        return Err(STILL_CHANGING.to_owned());
    }
    if moved {
        return Err(MOVED.to_owned());
    }
    let incomplete =
        |why: String| format!("the body state stored right after it is incomplete: {why}");
    whole(&mut part).map_err(incomplete)?;
    // As the final shape's model has them, so the writer names and checks both alike.
    part.name.clone_from(&model.name);
    part.source_file.clone_from(&model.source_file);
    let mut report = Report::default();
    let text = dutchman_solidcraft::restate_step(&part, &mut report)
        .map_err(|err| format!("the shape after it could not be written: {err}"))?;
    if let Some(loss) = report.losses().iter().find(|loss| leaves_out(loss)) {
        return Err(format!(
            "the shape after it could not be written whole: {}",
            loss.detail
        ));
    }
    let bodies = describe(&part, &text);
    if left_out(&bodies) {
        return Err(
            "the shape after it could not be written whole: one of its bodies is not in the file"
                .to_owned(),
        );
    }
    Ok(Shape { text, bodies })
}

/// Why a step has no shape, for a person.
fn said(gap: ResultGap) -> String {
    match gap {
        ResultGap::Unchanged => SAME.to_owned(),
        ResultGap::FinalShape => format!(
            "{}, so it does not show what this step did. The finished shape is in shape.step",
            gap.reason()
        ),
        _ => gap.reason(),
    }
}

/// Puts a step's shape in its file, when there is room for it. Returns its path and bodies.
fn keep(shape: Shape, at: usize, out: &Path, room: &mut Room) -> Result<(String, Value), String> {
    let left = room.bytes.checked_sub(shape.text.len());
    let limit = match left {
        _ if room.files == 0 => Some(Limit::Files),
        None => Some(Limit::Bytes),
        Some(_) => None,
    };
    if let Some(limit) = limit {
        room.reached = Some(limit);
        return Err(limit.reason());
    }
    let name = format!("{}.step", at.saturating_add(1));
    let folder = out.join(SHAPES);
    std::fs::create_dir_all(&folder)
        .map_err(|err| err.to_string())
        .and_then(|()| write(&folder.join(&name), shape.text.as_bytes()))
        .map_err(|err| format!("the shape after it could not be saved: {err}"))?;
    room.files = room.files.saturating_sub(1);
    room.bytes = left.unwrap_or(0);
    Ok((format!("{SHAPES}/{name}"), shape.bodies))
}

/// What the steps say about the bodies they make or change.
#[derive(Debug, Default)]
struct Later {
    /// The place in the list of the last step that says it makes or changes each body.
    made: BTreeMap<String, usize>,
    /// The place of the last step that can change a body and doesn't say which.
    unsaid: Option<usize>,
}

impl Later {
    fn of(steps: &[Value]) -> Self {
        let mut later = Self::default();
        for (at, step) in steps.iter().enumerate() {
            match step.get("makes").and_then(Value::as_array) {
                Some(makes) => {
                    for body in makes.iter().filter_map(Value::as_str) {
                        later.made.insert(body.to_owned(), at);
                    }
                }
                None if can_change_a_body(step) => later.unsaid = Some(at),
                None => {}
            }
        }
        later
    }

    /// Whether a step after the one at `at` changes `body`, or may do so.
    fn may_change(&self, body: &str, at: usize) -> bool {
        self.unsaid.is_some_and(|last| last > at)
            || self.made.get(body).is_some_and(|last| *last > at)
    }
}

/// Whether a step is of a kind that can change a body, and takes part in the finished shape.
fn can_change_a_body(step: &Value) -> bool {
    let is = |key: &str| step.get(key).and_then(Value::as_bool) == Some(true);
    !is("suppressed")
        && !is("rolled_back")
        && !matches!(
            step.pointer("/operation/kind").and_then(Value::as_str),
            Some("sketch" | "sketch_3d" | "plane" | "axis" | "point" | "no_shape")
        )
}

/// Checks that every body of a state is there with all its faces and boundaries. A body whose
/// kind the source leaves open becomes a solid when its faces prove it.
fn whole(part: &mut Model) -> Result<(), String> {
    let unstated: BTreeSet<String> = part
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| kind(&body.kind) == "mixed")
        .map(|body| body.id.as_str().to_owned())
        .collect();
    for id in &unstated {
        solid::prove(&mut part.ir.geometry, id)?;
    }
    let records = &part.ir.geometry;
    if records.regions.iter().any(|row| row.unstated.is_some())
        || records.shells.iter().any(|row| row.unstated.is_some())
        || records.faces.iter().any(|row| row.loops.is_partial())
        || records
            .bodies
            .iter()
            .any(|row| row.unstated.is_some() && !unstated.contains(row.id.as_str()))
    {
        return Err("not all of its faces and boundaries are stored".to_owned());
    }
    let regions: BTreeMap<&str, &str> = records
        .regions
        .iter()
        .map(|row| (row.id.as_str(), row.body.as_str()))
        .collect();
    let shells: BTreeMap<&str, &str> = records
        .shells
        .iter()
        .filter_map(|row| Some((row.id.as_str(), *regions.get(row.region.as_str())?)))
        .collect();
    let with_faces: BTreeSet<&str> = records
        .faces
        .iter()
        .filter_map(|row| shells.get(row.shell.as_str()).copied())
        .collect();
    // The bodies with loose edges or points, which is all a wire body has.
    let with_loose: BTreeSet<&str> = records
        .shells
        .iter()
        .filter(|row| !row.members.is_empty())
        .filter_map(|row| shells.get(row.id.as_str()).copied())
        .collect();
    for body in &records.bodies {
        let id = body.id.as_str();
        if with_faces.contains(id) {
            continue;
        }
        if kind(&body.kind) != "wire" {
            return Err("one of its bodies has no faces".to_owned());
        }
        if !with_loose.contains(id) {
            return Err("one of its wire bodies has no edges".to_owned());
        }
    }
    Ok(())
}

/// The kind of a body, in the words of `bodies` in `history.json`.
fn kind(stored: &impl serde::Serialize) -> &'static str {
    match serde_json::to_value(stored)
        .ok()
        .as_ref()
        .and_then(Value::as_str)
    {
        Some("solid") => "solid",
        Some("sheet") => "surface",
        Some("wire") => "wire",
        _ => "mixed",
    }
}

/// Each body of a step's shape, with the items of its file that are that body, found as those of
/// `shape.step` are.
fn describe(part: &Model, text: &str) -> Value {
    let bodies: Vec<Value> = part
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| {
            let mut row = json!({"id": body.id.as_str(), "kind": kind(&body.kind)});
            if let (Some(name), Some(fields)) = (&body.name, row.as_object_mut()) {
                fields.insert("name".to_owned(), json!(name));
            }
            row
        })
        .collect();
    let mut said = json!({"bodies": bodies});
    module_shape::describe_bodies(&mut said, Some(text));
    let mut bodies = said.get_mut("bodies").map(Value::take).unwrap_or_default();
    // Its reasons name the file they are usually about.
    for body in bodies.as_array_mut().into_iter().flatten() {
        if let Some(reason) = body.pointer_mut("/shape_items/reason") {
            if let Some(text) = reason.as_str() {
                *reason = json!(text.replace("shape.step", "this file"));
            }
        }
    }
    bodies
}

/// Whether the file of a step's shape lacks one of the bodies.
fn left_out(bodies: &Value) -> bool {
    bodies
        .as_array()
        .into_iter()
        .flatten()
        .any(|body| body.pointer("/shape_items/state").and_then(Value::as_str) == Some("left_out"))
}

/// Whether a loss means that the file lacks something of the shape. The writer still writes the
/// file then, and says so only in its report.
fn leaves_out(loss: &Loss) -> bool {
    const LOST: [&str; 11] = [
        "step/topology.region-solid-reduced-to-sheet",
        "step/topology.region-no-writable-outer-shell",
        "step/topology.region-omitted-void-shell",
        "step/topology.shell-omitted-outer-face",
        "step/topology.shell-omitted-unclassified-face",
        "step/topology.face-omitted-outer-loop",
        "step/topology.face-omitted-unclassified-loop",
        "step/topology.face-no-writable-bounds",
        "step/geometry.unknown-surface-face-omitted",
        "geometry/faces-not-read",
        "geometry/edges-not-read",
    ];
    match loss.code.as_deref() {
        Some(code) => LOST.contains(&code) || loss.severity == Severity::Dropped,
        // Our own writer reports shells that don't close, and helix surfaces it can't write,
        // without a code and at different stages.
        None => loss.severity != Severity::Info,
    }
}

/// Whether the design places a body or a component apart from its own coordinates, or doesn't say.
/// The stored states are in those coordinates. The final shape may not be.
fn moved(model: &Model) -> bool {
    let stated = |row: &Value, key: &str| row.get(key).filter(|value| !value.is_null()).cloned();
    model.ir.design.containers.iter().any(|container| {
        serde_json::to_value(container).map_or(true, |row| {
            row.get("value")
                .is_none_or(|fields| stated(fields, "placement").is_some())
        })
    }) || model.ir.model.occurrences.iter().any(|occurrence| {
        serde_json::to_value(occurrence).map_or(true, |row| {
            stated(&row, "transform").is_none_or(|value| !identity(&value))
                || stated(&row, "scale").is_some_and(|value| value != json!([1.0, 1.0, 1.0]))
        })
    })
}

/// Whether `value` is the rows of a transform that moves nothing.
fn identity(value: &Value) -> bool {
    value.as_array().is_some_and(|rows| {
        matches!(rows.len(), 3 | 4)
            && rows.iter().enumerate().all(|(at, row)| {
                row.as_array().is_some_and(|row| {
                    row.len() == 4
                        && row.iter().enumerate().all(|(column, number)| {
                            number.as_f64() == Some(if at == column { 1.0 } else { 0.0 })
                        })
                })
            })
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::{assembly::Share, hand_over, prepare, Action, Command};
    use super::*;

    const SCOPE: &str = "test:design:product-definition#1";
    const TIMELINE: &str = "test:design:container#1";

    fn feature_id(n: u32) -> String {
        format!("test:design:feature#{n}")
    }

    /// The geometry of the synthetic unit cube, which is also the final shape of every design here.
    fn cube() -> Value {
        serde_json::to_value(&cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap()
    }

    /// The cube under ids of its own, so it is a body the final geometry doesn't hold.
    fn named(prefix: &str) -> Value {
        serde_json::from_str(
            &cube()
                .to_string()
                .replace("synthetic:cube:", &format!("synthetic:{prefix}:")),
        )
        .unwrap()
    }

    /// The bodies of both, in one state. `a` must come first in the order of the ids.
    fn both(a: &Value, b: &Value) -> Value {
        let mut out = a.clone();
        for (arena, rows) in b.as_object().unwrap() {
            if let (Some(held), Some(rows)) = (out[arena].as_array_mut(), rows.as_array()) {
                held.extend(rows.iter().cloned());
            }
        }
        out
    }

    /// The state stored after step `n`.
    fn state(n: u32, records: &Value) -> Value {
        json!({
            "id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": feature_id(n)}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
        })
    }

    /// A step on a square sketch of its own, and that sketch with its lines.
    fn step(n: u32, boolean: &Value) -> (Value, Value, Vec<Value>) {
        let sketch = format!("test:design:sketch#{n}");
        let xyz = |v: [f64; 3]| json!({"x": v[0], "y": v[1], "z": v[2]});
        let feature = json!({"id": feature_id(n), "name": format!("Step {n}"),
            "definition": {"operation": {"kind": "extrude", "value": {
                "profile": {"at": {"kind": "input"}, "picks": {"kind": "named",
                    "value": [{"target": {"kind": "sketch", "value": sketch}}]}},
                "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
                "output": {"body": {"kind": "solid"}, "boolean": boolean},
                "span": {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": {"kind": "literal", "value": 5.0}}},
                "native_options": {}, "source_settings": {}}}}});
        let row = json!({"id": sketch, "owner": feature_id(n), "name": format!("Sketch {n}"),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz([0.0; 3]), "x_axis": xyz([1.0, 0.0, 0.0]),
                    "y_axis": xyz([0.0, 1.0, 0.0]), "z_axis": xyz([0.0, 0.0, 1.0])}},
            "solve": {"status": "current"}, "loops": [], "native_options": {},
            "source_settings": {}});
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let lines = (0..4)
            .map(|k: usize| {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                json!({"id": format!("test:design:sketch-entity#{n}{k}"), "sketch": sketch,
                    "definition": {"kind": "free", "value": {"kind": "line", "value": {
                        "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                    "roles": [], "native_options": {}, "source_settings": {}})
            })
            .collect();
        (feature, row, lines)
    }

    /// A design of `count` steps, the first a new body and the others cuts, with these states.
    fn design(count: u32, evaluations: Vec<Value>) -> Model {
        let cut = json!({"kind": "apply", "op": {"kind": "cut"}});
        let steps: Vec<_> = (1..=count)
            .map(|n| {
                if n == 1 {
                    step(n, &json!({"kind": "new_body"}))
                } else {
                    step(n, &cut)
                }
            })
            .collect();
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&ir).unwrap();
        wire["model"]["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(
                json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
                "bodies": [], "occurrences": [], "instance_bodies": []}),
            );
        let members: Vec<Value> = (1..=count)
            .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
            .collect();
        let design = &mut wire["design"];
        design["scopes"] = json!([{"definition": SCOPE, "roots": [TIMELINE],
            "active_arrangements": [], "occurrences": {}, "current": [], "unproduced": []}]);
        design["containers"] = json!([{"kind": "ordered", "value": {"id": TIMELINE,
            "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
        design["features"] = steps
            .iter()
            .map(|(feature, _, _)| feature.clone())
            .collect();
        design["sketches"] = steps.iter().map(|(_, sketch, _)| sketch.clone()).collect();
        design["sketch_entities"] = steps.into_iter().flat_map(|(_, _, lines)| lines).collect();
        design["evaluations"] = Value::Array(evaluations);
        Model {
            ir: dutchman_core::ir_wire::from_str(&wire.to_string())
                .unwrap()
                .into(),
            fidelity: None,
            name: "part".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: BTreeMap::new(),
            preview: None,
            linked_copies: BTreeMap::new(),
            merge_bodies: false,
            openscad: None,
        }
    }

    struct Export {
        dir: tempfile::TempDir,
        manifest: Value,
        history: Value,
    }

    impl Export {
        /// The place in the list of step `n`. The sketch each step keeps is a step before it.
        fn place(&self, n: u32) -> usize {
            let id = feature_id(n);
            let steps = self.history["steps"].as_array().unwrap();
            steps.iter().position(|step| step["id"] == id).unwrap()
        }

        fn step(&self, n: u32) -> &Value {
            &self.history["steps"][self.place(n)]
        }

        /// The path the file of step `n` has when there is one.
        fn path(&self, n: u32) -> String {
            format!("{SHAPES}/{}.step", self.place(n) + 1)
        }

        fn reason(&self, n: u32) -> &str {
            let step = self.step(n);
            assert_eq!(step["shape_after"], Value::Null, "{step}");
            assert!(step.get("shape_after_bodies").is_none(), "{step}");
            step["shape_after_reason"].as_str().unwrap()
        }

        fn text(&self, file: &str) -> String {
            std::fs::read_to_string(self.dir.path().join("out").join(file)).unwrap()
        }

        fn files(&self) -> usize {
            std::fs::read_dir(self.dir.path().join("out").join(SHAPES))
                .map_or(0, |entries| entries.count())
        }
    }

    fn export(model: &Model, room: Option<Room>) -> Export {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let manifest = within(room, || {
            hand_over(
                model,
                "fusion",
                &mut Report::default(),
                &out,
                &mut Share::new(),
            )
        })
        .unwrap();
        let history =
            serde_json::from_slice(&std::fs::read(out.join("history.json")).unwrap()).unwrap();
        Export {
            dir,
            manifest,
            history,
        }
    }

    #[test]
    fn a_stored_state_is_written_and_a_missing_one_says_so() {
        let model = design(2, vec![state(1, &named("earlier"))]);
        let done = export(&model, Some(Room::new()));
        let first = done.step(1);
        assert_eq!(first["shape_after"], done.path(1));
        assert!(first.get("shape_after_reason").is_none());
        let bodies = first["shape_after_bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["id"], "synthetic:earlier:body#0");
        assert_eq!(bodies[0]["kind"], "solid");
        assert_eq!(bodies[0]["shape_items"]["state"], "found");
        let text = done.text(&done.path(1));
        assert!(text.starts_with("ISO-10303-21;"));
        // The same cube through the same writer: the same units, axes, and coordinates.
        let points = |text: &str| -> Vec<String> {
            let mut points: Vec<String> = text
                .lines()
                .filter_map(|line| line.split_once("CARTESIAN_POINT(")?.1.split_once('('))
                .map(|(_, point)| point.to_owned())
                .collect();
            points.sort();
            points
        };
        assert!(!points(&text).is_empty());
        assert_eq!(points(&text), points(&done.text("shape.step")));
        assert!(done.reason(2).contains("stores no body state"));
        assert_eq!(done.manifest["step_shapes"], json!({"written": 1}));
        assert_eq!(done.files(), 1);
    }

    #[test]
    fn a_step_that_changes_nothing_says_that() {
        let earlier = named("earlier");
        let done = export(
            &design(2, vec![state(1, &earlier), state(2, &earlier)]),
            Some(Room::new()),
        );
        assert_eq!(done.step(1)["shape_after"], done.path(1));
        assert_eq!(done.reason(2), SAME);
    }

    #[test]
    fn a_state_that_holds_the_final_geometry_is_never_a_steps_shape() {
        let done = export(&design(2, vec![state(1, &cube())]), Some(Room::new()));
        assert!(done.reason(1).contains("repeats the finished shape"));
        assert_eq!(done.files(), 0);
    }

    #[test]
    fn a_final_body_beside_another_one_counts_only_until_a_later_step_makes_it() {
        let model = design(2, vec![state(1, &both(&cube(), &named("earlier")))]);
        let index = StateIndex::new(&model.ir);
        let step = json!({"id": feature_id(1)});
        let shape = |later: &Later| shape_of(&model, &index, &step, 0, later, false);
        assert!(shape(&Later::default()).is_ok());
        let body = cube()["bodies"][0]["id"].as_str().unwrap().to_owned();
        let made = |at: usize| Later {
            made: BTreeMap::from([(body.clone(), at)]),
            unsaid: None,
        };
        assert!(shape(&made(0)).is_ok());
        assert_eq!(shape(&made(1)).err().as_deref(), Some(STILL_CHANGING));
        // A later step that doesn't say what it changes may have changed that body.
        let unsaid = |at: usize| Later {
            unsaid: Some(at),
            ..made(0)
        };
        assert!(shape(&unsaid(0)).is_ok());
        assert_eq!(shape(&unsaid(1)).err().as_deref(), Some(STILL_CHANGING));
    }

    #[test]
    fn only_a_step_that_can_change_a_body_leaves_it_open() {
        let step = |kind: &str| json!({"operation": {"kind": kind}});
        let mut makes = step("extrude");
        makes["makes"] = json!(["a"]);
        let mut suppressed = step("extrude");
        suppressed["suppressed"] = json!(true);
        let mut rolled_back = step("unread");
        rolled_back["rolled_back"] = json!(true);
        let mut steps = vec![
            makes,
            step("sketch"),
            step("plane"),
            suppressed,
            rolled_back,
        ];
        let later = Later::of(&steps);
        assert_eq!(later.unsaid, None);
        assert_eq!(later.made, BTreeMap::from([("a".to_owned(), 0)]));
        steps.push(step("unread"));
        assert_eq!(Later::of(&steps).unsaid, Some(5));
    }

    #[test]
    fn a_sketch_inside_a_step_changes_nothing() {
        let room = Room {
            files: 0,
            ..Room::new()
        };
        let done = export(&three_states(), Some(room));
        let steps = done.history["steps"].as_array().unwrap();
        let inside: Vec<_> = steps
            .iter()
            .filter(|step| step.get("part_of").is_some())
            .collect();
        assert_eq!(inside.len(), 3);
        // Also after a limit is reached.
        for step in inside {
            assert_eq!(step["shape_after"], Value::Null);
            assert_eq!(step["shape_after_reason"], SAME);
        }
    }

    #[test]
    fn a_loss_of_the_writer_keeps_the_shape_back() {
        fn lost(tell: impl FnOnce(&mut Report)) -> bool {
            let mut report = Report::default();
            tell(&mut report);
            report.losses().iter().any(leaves_out)
        }
        // A helix surface that can't be written is told without a code, and not as a write loss.
        let plain = |severity: Severity| lost(|report| report.push(severity, "geometry", "told"));
        assert!(plain(Severity::Degraded));
        assert!(!plain(Severity::Info));
        let coded = |severity: Severity, code: &str| {
            lost(|report| report.push_coded(severity, "geometry", code, "told"))
        };
        assert!(coded(
            Severity::Degraded,
            "step/topology.face-no-writable-bounds"
        ));
        assert!(coded(Severity::Degraded, "geometry/edges-not-read"));
        assert!(coded(Severity::Dropped, "test/other"));
        assert!(!coded(Severity::Degraded, "test/other"));
    }

    #[test]
    fn a_body_that_is_not_in_the_file_is_noticed() {
        let row = |state: &str| json!({"shape_items": {"state": state}});
        assert!(!left_out(&json!([row("found"), row("not_stated")])));
        assert!(left_out(&json!([row("found"), row("left_out")])));
    }

    #[test]
    fn a_reason_about_the_items_names_the_file_it_is_about() {
        let mut part = design(1, Vec::new());
        part.ir.geometry = serde_json::from_value(both(&cube(), &named("earlier"))).unwrap();
        for (body, name) in part.ir.geometry.bodies.iter_mut().zip(["A", "B"]) {
            body.name = Some(name.to_owned());
        }
        let text = "DATA;\n#1 = GEOMETRIC_SET('', (#2));\nENDSEC;";
        let bodies = describe(&part, text);
        for body in bodies.as_array().unwrap() {
            let reason = body["shape_items"]["reason"].as_str().unwrap();
            assert!(reason.contains("this file"), "{reason}");
            assert!(!reason.contains("shape.step"), "{reason}");
        }
    }

    #[test]
    fn a_body_with_nothing_in_it_is_not_whole() {
        let mut part = design(1, Vec::new());
        assert_eq!(whole(&mut part), Ok(()));
        for kind in ["solid", "sheet", "wire"] {
            let mut records = cube();
            let empty = json!({"id": "synthetic:second:body#0", "kind": kind});
            records["bodies"].as_array_mut().unwrap().push(empty);
            part.ir.geometry = serde_json::from_value(records).unwrap();
            assert!(whole(&mut part).is_err(), "{kind}");
        }
    }

    #[test]
    fn a_state_of_several_bodies_lists_each_of_them() {
        let mut first = named("earlier");
        let mut second = named("second");
        first["bodies"][0]["name"] = json!("Base");
        second["bodies"][0]["name"] = json!("Lid");
        let done = export(
            &design(2, vec![state(1, &both(&first, &second))]),
            Some(Room::new()),
        );
        let step = done.step(1);
        assert_eq!(step["shape_after"], done.path(1));
        let bodies = step["shape_after_bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 2);
        let text = done.text(&done.path(1));
        for (body, name) in bodies.iter().zip(["Base", "Lid"]) {
            assert_eq!(body["name"], name);
            assert_eq!(body["shape_items"]["state"], "found", "{body}");
            let item = body["shape_items"]["items"][0]["entity"].as_str().unwrap();
            let line = text
                .lines()
                .find(|line| line.starts_with(&format!("{item} ")))
                .unwrap();
            assert!(line.contains(name), "{line}");
        }
    }

    #[test]
    fn a_body_without_all_its_faces_keeps_the_state_back() {
        let mut second = named("second");
        for rows in second.as_object_mut().unwrap().values_mut() {
            *rows = json!([]);
        }
        second["bodies"] = json!([{"id": "synthetic:second:body#0", "kind": "solid"}]);
        let done = export(
            &design(2, vec![state(1, &both(&named("earlier"), &second))]),
            Some(Room::new()),
        );
        assert!(!done.reason(1).is_empty());
        assert_eq!(done.files(), 0);
        assert!(!done.text("shape.step").is_empty());
    }

    fn three_states() -> Model {
        design(
            3,
            vec![
                state(1, &named("first")),
                state(2, &named("second")),
                state(3, &named("third")),
            ],
        )
    }

    #[test]
    fn the_number_of_files_is_limited() {
        let room = Room {
            files: 1,
            ..Room::new()
        };
        let done = export(&three_states(), Some(room));
        assert_eq!(done.step(1)["shape_after"], done.path(1));
        for n in [2, 3] {
            assert!(done.reason(n).contains("step shapes"), "{n}");
            assert!(done.reason(n).contains("limited to 500"), "{n}");
        }
        assert_eq!(done.files(), 1);
    }

    #[test]
    fn the_size_of_the_files_is_limited() {
        let whole = export(&three_states(), Some(Room::new()));
        assert_eq!(whole.files(), 3);
        let room = Room {
            bytes: whole.text(&whole.path(1)).len(),
            ..Room::new()
        };
        let done = export(&three_states(), Some(room));
        assert_eq!(done.step(1)["shape_after"], done.path(1));
        for n in [2, 3] {
            assert!(done.reason(n).contains("512 MiB"), "{n}");
        }
        assert_eq!(done.files(), 1);
    }

    #[test]
    fn a_shape_that_cannot_be_saved_does_not_stop_the_export() {
        let model = design(2, vec![state(1, &named("earlier"))]);
        let dir = tempfile::tempdir().unwrap();
        // A file is where the folder should go.
        std::fs::write(dir.path().join(SHAPES), "x").unwrap();
        let mut history = json!({"steps": [{"id": feature_id(1)}]});
        let written = within(Some(Room::new()), || add(&model, &mut history, dir.path()));
        assert_eq!(written, Some(0));
        let step = &history["steps"][0];
        assert_eq!(step["shape_after"], Value::Null);
        assert!(step["shape_after_reason"]
            .as_str()
            .unwrap()
            .contains("could not be saved"));
    }

    #[test]
    fn nothing_changes_when_nobody_asks() {
        let model = three_states();
        let plain = export(&model, None);
        assert_eq!(plain.files(), 0);
        assert!(plain.manifest.get("step_shapes").is_none());
        assert!(!plain.text("history.json").contains("shape_after"));
        // Everything but the new fields is the same as with step shapes.
        let mut asked = export(&model, Some(Room::new()));
        assert_eq!(asked.text("shape.step"), plain.text("shape.step"));
        for step in asked.history["steps"].as_array_mut().unwrap() {
            let fields = step.as_object_mut().unwrap();
            for key in ["shape_after", "shape_after_reason", "shape_after_bodies"] {
                fields.remove(key);
            }
        }
        asked
            .manifest
            .as_object_mut()
            .unwrap()
            .remove("step_shapes");
        assert_eq!(asked.history, plain.history);
        assert_eq!(asked.manifest, plain.manifest);
    }

    #[test]
    fn a_withheld_history_gets_no_step_shapes() {
        let model = design(2, vec![state(1, &named("earlier"))]);
        let dir = tempfile::tempdir().unwrap();
        let mut share = Share::new();
        share.owned = false;
        let manifest = within(Some(Room::new()), || {
            hand_over(
                &model,
                "fusion",
                &mut Report::default(),
                dir.path(),
                &mut share,
            )
        })
        .unwrap();
        assert!(manifest.get("step_shapes").is_none());
        assert!(!dir.path().join(SHAPES).exists());
    }

    #[test]
    fn a_placed_design_is_not_taken_for_an_unplaced_one() {
        let still = json!([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        assert!(identity(&still));
        let mut shifted = still;
        shifted[0][3] = json!(5.0);
        assert!(!identity(&shifted));
        assert!(!identity(&json!({"rows": []})));
        assert!(!moved(&design(1, Vec::new())));
    }

    #[test]
    fn the_setting_ends_with_the_export() {
        asked(true, || assert!(ROOM.get().is_some()));
        assert!(ROOM.get().is_none());
        asked(false, || assert!(ROOM.get().is_none()));
    }

    #[test]
    fn step_shapes_are_off_unless_the_option_is_given() {
        #[derive(clap::Parser)]
        struct Line {
            #[command(flatten)]
            command: Command,
        }
        let given = |more: &[&str]| {
            let words = ["dutchman", "export", "part.f3d", "--out", "handover"];
            let line = <Line as clap::Parser>::try_parse_from(words.iter().chain(more)).unwrap();
            matches!(
                line.command.action,
                Action::Export {
                    step_shapes: true,
                    ..
                }
            )
        };
        assert!(!given(&[]));
        assert!(given(&["--step-shapes"]));
    }
}
