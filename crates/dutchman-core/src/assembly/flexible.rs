//! The parts that an assembly gives a shape of their own.
//!
//! SolidWorks stores no solid for such a use of a part. It stores the edges of the assembly that
//! the part's sketches convert in this use, the faces that its extrudes end at, and a display
//! mesh of the result. Here the use becomes a part of its own: beside the part as its file holds
//! it goes, under a key of its own, the design with the converted curves moved to those edges and
//! the ends moved to those faces, and the mesh. A writer that can
//! rebuild the solid from its steps does so and compares it with the mesh. Any other writer
//! writes the part as its file holds it, and the report names it.

use std::collections::BTreeMap;
use std::sync::Arc;

use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::CadIr;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::placement::{inverse, rigid, Placement3x4};
use crate::Model;

/// What the keys start with that hold the shape of a flexible part in
/// [`Model::configuration_geometry`]. No configuration name can look like one: the rest is JSON.
const FLEXED: &str = "dutchman:flexed:";
/// The native arena that holds the flexible parts of an assembly.
const ARENA: &str = "assembly_flexible_parts";
/// The relation of a sketch curve that was converted from an edge outside the sketch.
const CONVERTED: &str = "sldprt:sketch-relation:32";
/// The kind of the sketch relation that holds a point on a line.
const ON_LINE: &str = "sldprt:sketch-relation:9";
/// How far, in millimeters, two readings of one length in the same file can differ.
const SAME_MM: f64 = 1e-6;

/// Which use of a part a flexible shape belongs to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FlexibleUse {
    /// The name of the placed component.
    pub name: String,
    /// The assembly file that holds it.
    file: String,
    /// The component's id in that file.
    occurrence: String,
    /// The part and what its steps follow: the same text for two uses of one shape, which are
    /// one component placed twice.
    pub shape: String,
}

/// What a flexible use of a part changes in its steps, in the coordinates of the part, in
/// millimeters. `from` is what the part's own file states, and `to` what holds in this use.
#[derive(Clone, Debug, PartialEq)]
pub enum Moved {
    /// A circle of a sketch, by its center and radius.
    Circle {
        sketch: String,
        from: ([f64; 3], f64),
        to: ([f64; 3], f64),
    },
    /// A line of a sketch, by its two ends.
    Line {
        sketch: String,
        from: [[f64; 3]; 2],
        to: [[f64; 3]; 2],
    },
    /// The length of the one extrude of a sketch that ends at a face of another part.
    End { sketch: String, from: f64, to: f64 },
}

/// The shape of a flexible part that `part` still has to get: which use it is of, and the design
/// and display mesh of that use.
pub fn flexible_use(part: &Model) -> Option<(FlexibleUse, &Arc<CadIr>)> {
    part.configuration_geometry.iter().find_map(|(key, ir)| {
        let found = serde_json::from_str(key.strip_prefix(FLEXED)?).ok()?;
        Some((found, ir))
    })
}

/// Whether `key` of [`Model::configuration_geometry`] holds something for a writer, not the
/// geometry of a configuration.
pub fn is_writer_key(key: &str) -> bool {
    key == crate::WITH_VISITING_STEPS || key.starts_with(FLEXED)
}

/// Takes the shape of a flexible use away from `part`, which is then as its own file holds it.
pub fn forget_flexible_use(part: &mut Model) {
    part.configuration_geometry
        .retain(|key, _| !key.starts_with(FLEXED));
}

/// What differs in the steps of `flexed` from those of `part`. `None` where nothing does, or
/// where something does that is none of [`Moved`].
pub fn moved_steps(part: &CadIr, flexed: &CadIr) -> Option<Vec<Moved>> {
    let before = serde_json::to_value(&part.design).ok()?;
    let after = serde_json::to_value(&flexed.design).ok()?;
    let mut moved = Vec::new();
    for (was, row) in changed(&before, &after, "sketch_entities")? {
        let sketch = text(row, "sketch")?;
        let frame = Frame::of(&after, sketch)?;
        let sketch = sketch.to_owned();
        if let (Some(from), Some(to)) = (circle(was), circle(row)) {
            moved.push(Moved::Circle {
                sketch,
                from: (frame.out(from.0), from.1),
                to: (frame.out(to.0), to.1),
            });
        } else if let (Some(from), Some(to)) = (line(was), line(row)) {
            moved.push(Moved::Line {
                sketch,
                from: from.map(|end| frame.out(end)),
                to: to.map(|end| frame.out(end)),
            });
        } else if !(is_point(was) && is_point(row)) {
            // The points at the ends of a line go with it.
            return None;
        }
    }
    for (was, row) in changed(&before, &after, "features")? {
        let (sketch, from) = end_height(&before, was)?;
        let (_, to) = end_height(&after, row)?;
        // An end on the other side of the sketch would turn the extrude round.
        if from * to <= 0.0 {
            return None;
        }
        moved.push(Moved::End {
            sketch,
            from: from.abs(),
            to: to.abs(),
        });
    }
    (!moved.is_empty()).then_some(moved)
}

/// The rows of `arena` that differ, before and after. `None` where the arenas do not hold the
/// same rows.
fn changed<'v>(
    before: &'v Value,
    after: &'v Value,
    arena: &str,
) -> Option<Vec<(&'v Value, &'v Value)>> {
    fn by_id<'v>(design: &'v Value, arena: &str) -> Option<BTreeMap<&'v str, &'v Value>> {
        let named = |row: &'v Value| Some((text(row, "id")?, row));
        rows(design, arena).iter().map(named).collect()
    }
    let (old, new) = (by_id(before, arena)?, by_id(after, arena)?);
    if old.len() != new.len() {
        return None;
    }
    let mut differ = Vec::new();
    for (id, row) in new {
        let was = *old.get(id)?;
        if was != row {
            differ.push((was, row));
        }
    }
    Some(differ)
}

/// The flexible parts of one assembly file, by the id of the component.
pub(super) struct Uses {
    file: String,
    records: BTreeMap<String, Value>,
    /// The shapes met so far, and how many uses got a part of their own.
    shapes: Vec<String>,
    built: usize,
    /// The part made for each component, by its id in the file and its placement: the copies of
    /// a sub-assembly that holds it share it.
    made: Vec<(String, Placement3x4, (usize, std::rc::Rc<Model>))>,
}

impl Uses {
    pub(super) fn of(model: &Model, file: &std::path::Path) -> Self {
        let records = model
            .ir
            .native
            .namespace("sldprt")
            .and_then(|native| native.arenas().get(ARENA))
            .into_iter()
            .flatten()
            .filter_map(|record| serde_json::to_value(record).ok())
            .filter_map(|record| Some((text(&record, "occurrence")?.to_owned(), record)))
            .collect();
        Self {
            file: file.to_string_lossy().into_owned(),
            records,
            shapes: Vec::new(),
            built: 0,
            made: Vec::new(),
        }
    }

    /// The part for the component `row`, whose own file is read as `part`: one of its own where
    /// the assembly bends it and says how, and else the same. `first_key` is above every key a
    /// file was given.
    pub(super) fn part(
        &mut self,
        row: &Value,
        part: (usize, std::rc::Rc<Model>),
        first_key: usize,
    ) -> (usize, std::rc::Rc<Model>) {
        // The file states this once for a component of a sub-assembly, however often the
        // sub-assembly is placed.
        let Some((id, record)) = text(row, "id").and_then(|id| {
            let id = super::products::source_occurrence_id(id);
            self.records.get_key_value(id.as_ref())
        }) else {
            return part;
        };
        let Ok(at) = super::transform(row) else {
            return part;
        };
        let known = self
            .made
            .iter()
            .find(|(other, place, _)| other == id && *place == at);
        if let Some((_, _, own)) = known {
            return own.clone();
        }
        let Some((design, ir)) = flexed(record, &at, &part.1) else {
            return part;
        };
        let shape = format!("{:?}: {}: {design}", part.1.source_file, part.1.name);
        let known = self.shapes.iter().position(|known| *known == shape);
        let number = known.unwrap_or(self.shapes.len()) + 1;
        if known.is_none() {
            self.shapes.push(shape.clone());
        }
        let using = FlexibleUse {
            name: text(row, "name").unwrap_or_default().to_owned(),
            file: self.file.clone(),
            occurrence: id.clone(),
            shape,
        };
        let Ok(key) = serde_json::to_string(&using) else {
            return part;
        };
        let mut own = part.1.as_ref().clone();
        own.name = format!("{} (flexible {})", own.name, number);
        own.configuration_geometry
            .insert(format!("{FLEXED}{key}"), Arc::new(ir));
        let key = first_key + self.built;
        self.built += 1;
        let own = (key, std::rc::Rc::new(own));
        self.made.push((id.clone(), at, own.clone()));
        own
    }
}

/// The design and mesh of `part` in the use that `record` describes, placed `at`, with a text
/// that is the same for the same shape. `None` where something of it is not read or not known.
fn flexed(record: &Value, at: &Placement3x4, part: &Model) -> Option<(String, CadIr)> {
    if part.assembly.is_some() || part.ir.geometry.bodies.len() != 1 {
        return None;
    }
    let references = record.get("references")?.as_array()?;
    let (at, reflected) = rigid(at).ok()?;
    if reflected {
        return None;
    }
    let into_part = inverse(&at);
    let mut design = serde_json::to_value(&part.ir.design).ok()?;
    if references.is_empty() {
        return None;
    }
    let mut followed: Vec<(String, Vec<f64>)> = Vec::new();
    for (index, reference) in references.iter().enumerate() {
        let (changed, values) = if let Some(edge) = reference.get("circle") {
            follow_circle(part, &mut design, reference, edge, &into_part)?
        } else if let Some(edge) = reference.get("line") {
            let sketch = converting_sketch(part, &design, reference)?;
            if converts(&design, &sketch) {
                follow_line(part, &mut design, reference, edge, &into_part)?
            } else {
                let holder = |other: &Value| {
                    ["feature_source_id", "feature"].map(|key| other.get(key).cloned())
                };
                let same = |other: &&Value| holder(other) == holder(reference);
                if references.iter().take(index).any(|other| same(&other)) {
                    // The first reference of the sketch moved the ends of all of them.
                    continue;
                }
                let edges: Vec<_> = references.iter().filter(same).collect();
                follow_ends(&mut design, &sketch, &edges, &into_part)?
            }
        } else {
            follow_plane(part, &mut design, reference, &into_part)?
        };
        // A second reference to the same row is not told apart.
        if followed.iter().any(|(known, _)| *known == changed) {
            return None;
        }
        // Without the sum, a negative zero would be another shape.
        let values = values.iter().map(|value| (value / SAME_MM).round() + 0.0);
        followed.push((changed, values.collect()));
    }
    // What the part's file stores of its states shows the part as it is there.
    *design.get_mut("evaluations")? = json!([]);
    for scope in design.get_mut("scopes")?.as_array_mut()? {
        scope
            .as_object_mut()?
            .insert("current".to_owned(), json!([]));
    }
    let mut ir: CadIr = (*part.ir).clone();
    ir.design = serde_json::from_value(design).ok()?;
    ir.model.tessellations = meshes(record)?;
    Some((format!("{followed:?}"), ir))
}

/// Moves the converted circle of the sketch that holds `reference` to the edge, and gives its id
/// and where it is now.
fn follow_circle(
    part: &Model,
    design: &mut Value,
    reference: &Value,
    edge: &Value,
    into_part: &Placement3x4,
) -> Option<(String, Vec<f64>)> {
    let center = turn(into_part, point(edge.get("center")?)?, true);
    let axis = turn(into_part, point(edge.get("axis")?)?, false);
    let radius = edge.get("radius")?.as_f64()?;
    let sketch = converting_sketch(part, design, reference)?;
    let entity = converted_curve(design, &sketch)?;
    let frame = Frame::of(design, &sketch)?;
    if frame.across(axis) > SAME_MM {
        return None;
    }
    let row = entity_row(design, &entity)?;
    circle(row)?;
    let [u, v] = frame.coordinates(center);
    *row.pointer_mut("/definition/value/value")? =
        json!({"center": {"u": u, "v": v}, "radius": radius});
    Some((entity, vec![u, v, radius]))
}

/// Moves the converted line of the sketch that holds `reference` to the edge, with the points at
/// its ends, and gives its id and where it is now.
fn follow_line(
    part: &Model,
    design: &mut Value,
    reference: &Value,
    edge: &Value,
    into_part: &Placement3x4,
) -> Option<(String, Vec<f64>)> {
    let sketch = converting_sketch(part, design, reference)?;
    let entity = converted_curve(design, &sketch)?;
    let frame = Frame::of(design, &sketch)?;
    let end = |name| Some(frame.coordinates(turn(into_part, point(edge.get(name)?)?, true)));
    let mut ends = [end("start")?, end("end")?];
    let was = line(entity_row(design, &entity)?)?;
    let along = |[[a, b], [c, d]]: [[f64; 2]; 2]| [c - a, d - b];
    let ([x, y], [was_x, was_y]) = (along(ends), along(was));
    // The edge has no sense of its own: the line keeps the one it has.
    if x * was_x + y * was_y < 0.0 {
        ends.reverse();
    }
    if x.hypot(y) <= SAME_MM {
        return None;
    }
    set_line(design, &entity, ends)?;
    Some((entity, ends.concat()))
}

/// Gives the line `entity` and the points at its ends the place `ends`.
fn set_line(design: &mut Value, entity: &str, ends: [[f64; 2]; 2]) -> Option<()> {
    let [start, stop] = ends.map(|[u, v]| json!({"u": u, "v": v}));
    *entity_row(design, entity)?.pointer_mut("/definition/value/value")? =
        json!({"start": start, "end": stop});
    for (role, at) in [("start", start), ("end", stop)] {
        let ends_line = json!({"of": entity, "role": {"kind": role}});
        let points = design.get_mut("sketch_entities")?.as_array_mut()?;
        for row in points.iter_mut().filter(|row| is_point(row)) {
            let roles = row.get("roles").and_then(Value::as_array);
            if roles.is_some_and(|roles| roles.contains(&ends_line)) {
                *row.pointer_mut("/definition/value/value")? = at.clone();
            }
        }
    }
    Some(())
}

/// Moves the ends of the one line of `sketch` that lie on the straight `edges` of other parts,
/// and gives its id and where it is now. The line keeps its direction, and each end goes along it
/// to its edge.
fn follow_ends(
    design: &mut Value,
    sketch: &str,
    edges: &[&Value],
    into_part: &Placement3x4,
) -> Option<(String, Vec<f64>)> {
    let frame = Frame::of(design, sketch)?;
    let held = points_on_edges(design, sketch)?;
    // The relations number the edges in the order in which the assembly keeps them.
    if held.len() != edges.len() {
        return None;
    }
    let mut line_at: Option<(String, [[f64; 2]; 2])> = None;
    let mut moved = [false; 2];
    for (point_id, reference) in held.iter().zip(edges) {
        let (entity, side) = line_end(design, point_id)?;
        let edge = reference.get("line")?;
        let end = |name| Some(frame.coordinates(turn(into_part, point(edge.get(name)?)?, true)));
        let edge = [end("start")?, end("end")?];
        let (known, ends) = match &mut line_at {
            Some(known) => known,
            None => line_at.insert((entity.clone(), line(entity_row(design, &entity)?)?)),
        };
        let side_moved = moved.get_mut(side)?;
        if *known != entity || *side_moved {
            return None;
        }
        *side_moved = true;
        let target = crossing(*ends, edge)?;
        *ends.get_mut(side)? = target;
    }
    let (entity, ends) = line_at?;
    let along = |[[a, b], [c, d]]: [[f64; 2]; 2]| [c - a, d - b];
    let ([x, y], [was_x, was_y]) = (along(ends), along(line(entity_row(design, &entity)?)?));
    // A line that is gone or turned round says that the ends are not told apart.
    if x.hypot(y) <= SAME_MM || x * was_x + y * was_y <= 0.0 {
        return None;
    }
    set_line(design, &entity, ends)?;
    Some((entity, ends.concat()))
}

/// The points of `sketch` that relations hold on edges outside it, in the order of the numbers
/// that the relations give the edges.
fn points_on_edges(design: &Value, sketch: &str) -> Option<Vec<String>> {
    let mut held = BTreeMap::new();
    for row in rows(design, "sketch_constraints") {
        let relation = row.pointer("/relation/value");
        let kind = relation.and_then(|relation| text(relation, "kind"));
        if text(row, "sketch") != Some(sketch) || kind != Some(ON_LINE) {
            continue;
        }
        let operands = relation?.get("operands")?.as_array()?;
        let of_kind = |wanted: &'static str| {
            let mut found = operands
                .iter()
                .filter(move |operand| text(operand, "kind") == Some(wanted));
            let operand = found.next()?.get("value")?;
            found.next().is_none().then_some(operand)
        };
        // A point on a line of the sketch itself moves with nothing outside it.
        let Some(outside) = of_kind("model") else {
            continue;
        };
        let [pick] = outside.pointer("/picks/value")?.as_array()?.as_slice() else {
            return None;
        };
        let [number] = pick.pointer("/native/value/value")?.as_array()?.as_slice() else {
            return None;
        };
        let point = of_kind("entity")?.as_str()?.to_owned();
        if held.insert(number.as_u64()?, point).is_some() {
            return None;
        }
    }
    Some(held.into_values().collect())
}

/// The line that the point `id` ends, and which end of it: `0` for its start and `1` for its end.
/// `None` where the point belongs to anything else too.
fn line_end(design: &mut Value, id: &str) -> Option<(String, usize)> {
    let row = entity_row(design, id)?;
    if !is_point(row) {
        return None;
    }
    let [role] = row.get("roles")?.as_array()?.as_slice() else {
        return None;
    };
    let side = match text(role.get("role")?, "kind")? {
        "start" => 0,
        "end" => 1,
        _ => return None,
    };
    Some((text(role, "of")?.to_owned(), side))
}

/// Where the straight line through `line` crosses the one through `edge`. `None` where they run
/// side by side, or where the edge is a point in the plane of the sketch.
fn crossing(line: [[f64; 2]; 2], edge: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let direction = |[[a, b], [c, d]]: [[f64; 2]; 2]| {
        let (x, y) = (c - a, d - b);
        let length = x.hypot(y);
        (length > SAME_MM).then_some([x / length, y / length])
    };
    let ([x, y], [edge_x, edge_y]) = (direction(line)?, direction(edge)?);
    let across = x * edge_y - y * edge_x;
    if across.abs() <= SAME_MM {
        return None;
    }
    let ([[u, v], _], [[edge_u, edge_v], _]) = (line, edge);
    let far = ((edge_u - u) * edge_y - (edge_v - v) * edge_x) / across;
    Some([u + far * x, v + far * y])
}

/// Moves the face that the extrude of `reference` ends at, and gives the id of the extrude and
/// the height of its end.
fn follow_plane(
    part: &Model,
    design: &mut Value,
    reference: &Value,
    into_part: &Placement3x4,
) -> Option<(String, Vec<f64>)> {
    let plane = reference.get("plane")?;
    let turned = |name: &str, moved: bool| {
        let [x, y, z] = turn(into_part, point(plane.get(name)?)?, moved);
        Some(json!({"x": x, "y": y, "z": z}))
    };
    let origin = turned("origin", true)?;
    let (normal, axis) = (turned("normal", false)?, turned("u_axis", false)?);
    let feature = text(holder(part, design, reference)?, "id")?.to_owned();
    let row = design
        .get_mut("features")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| text(row, "id") == Some(feature.as_str()))?;
    // An extrude without such an end follows the face in another way.
    end_plane(row)?;
    let surface = row.pointer_mut(END_PLANE)?.as_object_mut()?;
    surface.insert("origin".to_owned(), origin);
    surface.insert("normal".to_owned(), normal);
    surface.insert("u_axis".to_owned(), axis);
    let row = rows(design, "features")
        .iter()
        .find(|row| text(row, "id") == Some(feature.as_str()))?;
    let (_, height) = end_height(design, row)?;
    Some((feature, vec![height]))
}

/// The stored plane that the end of an extrude picks.
const END_PLANE: &str =
    "/definition/operation/value/span/end/value/target/picks/value/0/witness/surface";

/// The plane of the one face of another part that the extrude `feature` ends at.
fn end_plane(feature: &Value) -> Option<&Value> {
    let operation = feature.pointer("/definition/operation")?;
    let end = operation.pointer("/value/span/end")?;
    let one_pick = end
        .pointer("/value/target/picks/value")?
        .as_array()
        .is_some_and(|picks| picks.len() == 1);
    let surface = feature.pointer(END_PLANE)?;
    (text(operation, "kind") == Some("extrude")
        && text(end, "kind") == Some("to_geometry")
        && end.pointer("/value/offset").is_none_or(Value::is_null)
        && one_pick
        && text(surface, "kind") == Some("plane"))
    .then_some(surface)
}

/// The sketch of the extrude `feature`, and how far above it the plane is that the extrude ends
/// at. `None` where the plane is not parallel to the sketch.
fn end_height(design: &Value, feature: &Value) -> Option<(String, f64)> {
    let plane = end_plane(feature)?;
    let picks = feature.pointer("/definition/operation/value/profile/picks/value")?;
    let [pick] = picks.as_array()?.as_slice() else {
        return None;
    };
    let target = pick.get("target")?;
    let sketch = (text(target, "kind") == Some("sketch"))
        .then(|| text(target, "value"))
        .flatten()?;
    let frame = Frame::of(design, sketch)?;
    let normal = point(plane.get("normal")?)?;
    if frame.across(normal) > SAME_MM {
        return None;
    }
    let height = frame.above(point(plane.get("origin")?)?);
    Some((sketch.to_owned(), height))
}

fn entity_row<'v>(design: &'v mut Value, id: &str) -> Option<&'v mut Value> {
    design
        .get_mut("sketch_entities")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| text(row, "id") == Some(id))
}

/// The display mesh of each face, which belongs to the one solid of the part.
fn meshes(record: &Value) -> Option<Vec<Tessellation>> {
    let faces = record.get("mesh")?.as_array()?;
    let made: Option<Vec<_>> = faces
        .iter()
        .enumerate()
        .map(|(index, face)| {
            let id = serde_json::from_value(json!(format!("dutchman:flexed:mesh#{index}"))).ok()?;
            let vertices = serde_json::from_value(face.get("vertices")?.clone()).ok()?;
            let triangles = serde_json::from_value(face.get("triangles")?.clone()).ok()?;
            let normals: Vec<_> = match face.get("normals") {
                Some(normals) => serde_json::from_value(normals.clone()).ok()?,
                None => Vec::new(),
            };
            let normals = (!normals.is_empty()).then_some(normals);
            let mesh = TessellationMesh::from_checked_list_lanes(vertices, triangles, normals);
            Tessellation::from_parts(id, mesh.ok()?, Vec::new()).ok()
        })
        .collect();
    made.filter(|made| !made.is_empty())
}

/// The feature that holds `reference`, by the source's number and name of it.
fn holder<'v>(part: &Model, design: &'v Value, reference: &Value) -> Option<&'v Value> {
    let number = reference.get("feature_source_id")?.as_u64()?.to_string();
    let name = text(reference, "feature")?;
    let native = part.ir.native.namespace("sldprt")?;
    let numbered = |feature: &&Value| {
        text(feature, "native_ref").is_some_and(|id| {
            native.arenas().values().flatten().any(|record| {
                record.id() == id
                    && record.field("source_id").as_ref().and_then(Value::as_str)
                        == Some(number.as_str())
            })
        })
    };
    let mut features = rows(design, "features")
        .iter()
        .filter(|feature| text(feature, "name") == Some(name))
        .filter(numbered);
    let feature = features.next()?;
    features.next().is_none().then_some(feature)
}

/// The sketch of the feature that holds `reference`.
fn converting_sketch(part: &Model, design: &Value, reference: &Value) -> Option<String> {
    let operation = holder(part, design, reference)?.pointer("/definition/operation")?;
    (text(operation, "kind") == Some("sketch"))
        .then(|| text(operation, "value").map(str::to_owned))
        .flatten()
}

/// Whether `sketch` has a curve that was converted from an edge outside it.
fn converts(design: &Value, sketch: &str) -> bool {
    rows(design, "sketch_constraints").iter().any(|row| {
        text(row, "sketch") == Some(sketch)
            && row.pointer("/relation/value/kind").and_then(Value::as_str) == Some(CONVERTED)
    })
}

/// The only curve of `sketch` that was converted from an edge outside it.
fn converted_curve(design: &Value, sketch: &str) -> Option<String> {
    let mut converted = rows(design, "sketch_constraints").iter().filter(|row| {
        text(row, "sketch") == Some(sketch)
            && row.pointer("/relation/value/kind").and_then(Value::as_str) == Some(CONVERTED)
    });
    let relation = converted.next()?;
    if converted.next().is_some() {
        return None;
    }
    let mut curves = relation
        .pointer("/relation/value/operands")?
        .as_array()?
        .iter()
        .filter(|operand| text(operand, "kind") == Some("entity"))
        .filter_map(|operand| text(operand, "value"));
    let id = curves.next()?;
    curves.next().is_none().then(|| id.to_owned())
}

/// The free curve of `entity` of the kind `wanted`.
fn free<'v>(entity: &'v Value, wanted: &str) -> Option<&'v Value> {
    let definition = entity.get("definition")?;
    let curve = definition.get("value")?;
    (text(definition, "kind") == Some("free") && text(curve, "kind") == Some(wanted))
        .then(|| curve.get("value"))
        .flatten()
}

fn place(at: &Value) -> Option<[f64; 2]> {
    Some([at.get("u")?.as_f64()?, at.get("v")?.as_f64()?])
}

/// The center and radius of a sketch entity that is a free circle.
fn circle(entity: &Value) -> Option<([f64; 2], f64)> {
    let circle = free(entity, "circle")?;
    Some((
        place(circle.get("center")?)?,
        circle.get("radius")?.as_f64()?,
    ))
}

/// The ends of a sketch entity that is a free line.
fn line(entity: &Value) -> Option<[[f64; 2]; 2]> {
    let line = free(entity, "line")?;
    Some([place(line.get("start")?)?, place(line.get("end")?)?])
}

fn is_point(entity: &Value) -> bool {
    free(entity, "point").is_some()
}

/// The solved frame of a sketch's plane.
struct Frame {
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
}

impl Frame {
    fn of(design: &Value, sketch: &str) -> Option<Self> {
        let row = rows(design, "sketches")
            .iter()
            .find(|row| text(row, "id") == Some(sketch))?;
        let resolved = row.pointer("/plane/resolved")?;
        Some(Self {
            origin: point(resolved.get("origin")?)?,
            x: point(resolved.get("x_axis")?)?,
            y: point(resolved.get("y_axis")?)?,
        })
    }

    /// The sketch coordinates of a point in the part, seen along the plane's normal.
    fn coordinates(&self, at: [f64; 3]) -> [f64; 2] {
        let [[ax, ay, az], [ox, oy, oz]] = [at, self.origin];
        let from = [ax - ox, ay - oy, az - oz];
        [dot(from, self.x), dot(from, self.y)]
    }

    fn out(&self, [u, v]: [f64; 2]) -> [f64; 3] {
        let [[ox, oy, oz], [ax, ay, az], [bx, by, bz]] = [self.origin, self.x, self.y];
        [
            ox + u * ax + v * bx,
            oy + u * ay + v * by,
            oz + u * az + v * bz,
        ]
    }

    /// How far `at` lies above the plane, on the side of its normal.
    fn above(&self, at: [f64; 3]) -> f64 {
        let [[ax, ay, az], [bx, by, bz]] = [self.x, self.y];
        let normal = [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx];
        dot(at, normal) - dot(self.origin, normal)
    }

    /// How much of the direction `axis` lies in the plane.
    fn across(&self, axis: [f64; 3]) -> f64 {
        dot(axis, self.x).hypot(dot(axis, self.y))
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `at` moved by `by`, or only turned by it.
fn turn(by: &Placement3x4, at: [f64; 3], moved: bool) -> [f64; 3] {
    by.map(|[x, y, z, shift]| dot([x, y, z], at) + if moved { shift } else { 0.0 })
}

fn point(value: &Value) -> Option<[f64; 3]> {
    let axis = |name| value.get(name)?.as_f64();
    Some([axis("x")?, axis("y")?, axis("z")?])
}

fn rows<'v>(design: &'v Value, arena: &str) -> &'v [Value] {
    design
        .get(arena)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name)?.as_str()
}

#[cfg(test)]
#[path = "flexible_tests.rs"]
mod tests;
