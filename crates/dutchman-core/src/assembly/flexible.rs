//! The parts that an assembly gives a shape of their own.
//!
//! SolidWorks stores no solid for such a use of a part. It stores the edges of the assembly that
//! the part's sketches convert in this use, and a display mesh of the result. Here the use
//! becomes a part of its own: beside the part as its file holds it goes, under a key of its own,
//! the design with the converted circles moved to those edges, and the mesh. A writer that can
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
    /// The part and what its circles follow: the same text for two uses of one shape, which are
    /// one component placed twice.
    pub shape: String,
}

/// One circle of a sketch that follows another edge in a flexible use, in the coordinates of the
/// part, in millimeters.
#[derive(Clone, Debug, PartialEq)]
pub struct MovedCircle {
    /// The id of the sketch.
    pub sketch: String,
    /// The center and radius that the part's own file states.
    pub from: ([f64; 3], f64),
    /// The center and radius in this use.
    pub to: ([f64; 3], f64),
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

/// The circles whose place or size in `flexed` differs from the one in `part`.
pub fn moved_circles(part: &CadIr, flexed: &CadIr) -> Option<Vec<MovedCircle>> {
    let before = serde_json::to_value(&part.design).ok()?;
    let after = serde_json::to_value(&flexed.design).ok()?;
    let rows = |design: &Value| -> Option<BTreeMap<String, Value>> {
        rows(design, "sketch_entities")
            .iter()
            .map(|row| Some((text(row, "id")?.to_owned(), row.clone())))
            .collect()
    };
    let (old, new) = (rows(&before)?, rows(&after)?);
    let mut moved = Vec::new();
    for (id, row) in &new {
        let was = old.get(id)?;
        if was == row {
            continue;
        }
        let sketch = text(row, "sketch")?;
        let frame = Frame::of(&after, sketch)?;
        let (from, to) = (circle(was)?, circle(row)?);
        moved.push(MovedCircle {
            sketch: sketch.to_owned(),
            from: (frame.out(from.0), from.1),
            to: (frame.out(to.0), to.1),
        });
    }
    (!moved.is_empty() && old.len() == new.len()).then_some(moved)
}

/// The flexible parts of one assembly file, by the id of the component.
pub(super) struct Uses {
    file: String,
    records: BTreeMap<String, Value>,
    /// The shapes met so far, and how many uses got a part of their own.
    shapes: Vec<String>,
    built: usize,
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
        let Some((id, record)) = text(row, "id").and_then(|id| self.records.get_key_value(id))
        else {
            return part;
        };
        let Some((design, ir)) = super::transform(row)
            .ok()
            .and_then(|at| flexed(record, &at, &part.1))
        else {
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
        (key, std::rc::Rc::new(own))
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
    let mut followed = Vec::new();
    for reference in references {
        let edge = reference.get("circle")?;
        let center = turn(&into_part, point(edge.get("center")?)?, true);
        let axis = turn(&into_part, point(edge.get("axis")?)?, false);
        let radius = edge.get("radius")?.as_f64()?;
        let sketch = converting_sketch(part, &design, reference)?;
        let entity = converted_circle(&design, &sketch)?;
        // One sketch converts one edge here: a second reference to it is not told apart.
        if followed.iter().any(|(known, _)| *known == entity) {
            return None;
        }
        let frame = Frame::of(&design, &sketch)?;
        if frame.across(axis) > SAME_MM {
            return None;
        }
        let [u, v] = frame.coordinates(center);
        let row = design
            .get_mut("sketch_entities")?
            .as_array_mut()?
            .iter_mut()
            .find(|row| text(row, "id") == Some(entity.as_str()))?;
        let value = row.pointer_mut("/definition/value/value")?;
        *value = json!({"center": {"u": u, "v": v}, "radius": radius});
        followed.push((
            entity,
            [u, v, radius].map(|value| (value / SAME_MM).round()),
        ));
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

/// The sketch of the feature that holds `reference`, by the source's number and name of it.
fn converting_sketch(part: &Model, design: &Value, reference: &Value) -> Option<String> {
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
    if features.next().is_some() {
        return None;
    }
    let operation = feature.pointer("/definition/operation")?;
    (text(operation, "kind") == Some("sketch"))
        .then(|| text(operation, "value").map(str::to_owned))
        .flatten()
}

/// The only curve of `sketch` that was converted from an edge outside it, where it is a circle.
fn converted_circle(design: &Value, sketch: &str) -> Option<String> {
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
    if curves.next().is_some() {
        return None;
    }
    let row = rows(design, "sketch_entities")
        .iter()
        .find(|row| text(row, "id") == Some(id))?;
    circle(row).map(|_| id.to_owned())
}

/// The center and radius of a sketch entity that is a free circle.
fn circle(entity: &Value) -> Option<([f64; 2], f64)> {
    let definition = entity.get("definition")?;
    let curve = definition.get("value")?;
    if text(definition, "kind") != Some("free") || text(curve, "kind") != Some("circle") {
        return None;
    }
    let circle = curve.get("value")?;
    let center = circle.get("center")?;
    Some((
        [center.get("u")?.as_f64()?, center.get("v")?.as_f64()?],
        circle.get("radius")?.as_f64()?,
    ))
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
