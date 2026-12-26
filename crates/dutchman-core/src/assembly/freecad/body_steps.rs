//! The steps of a FreeCAD PartDesign Body that has a Placement of its own.
//!
//! cadmpeg states a Body's steps in the Body's own frame: sketch frames, datums, axes,
//! directions, explicit frames, and the points and carriers a pick was made at. Only the
//! finished shape carries the Placement. A Body that is read as a part gets its Placement back
//! on its geometry, so its steps and the shapes stored after them have to move with it. A Body
//! that is read as a component keeps its steps as stated: the component carries the Placement.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue, PostStep};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{Report, Severity};

/// How deep a step may nest before it is left out.
const MAX_NESTING: usize = 64;

/// The fields and tags that hold a constructed point.
const POINTS: &[&str] = &[
    "at",
    "center",
    "from",
    "near",
    "origin",
    "placed",
    "point",
    "points",
    "spine_point",
    "to",
    "to_point",
];

/// The fields and tags that hold a constructed direction.
const DIRECTIONS: &[&str] = &[
    "along",
    "direction",
    "pull",
    "seed_axis",
    "silhouette",
    "vector",
];

/// A Body with a Placement, and the steps that build it.
struct Placed {
    container: ContainerId,
    name: String,
    placement: Transform,
    steps: BTreeSet<FeatureId>,
}

/// Move the steps of every Body to where `positions`, by body id, puts its finished shape.
///
/// A Body that moves loses the Placement its container states, so nothing applies it again. A
/// step that can't be moved is refused, and the original shape stands in for it.
pub(super) fn place(ir: &mut CadIr, positions: &BTreeMap<String, Transform>, report: &mut Report) {
    for body in placed(ir, positions) {
        if !body.placement.is_proper_rigid() {
            refuse(ir, &body.steps, &body.steps, body.placement);
            report.push(
                Severity::Degraded,
                body.name,
                "this Body's Placement is not a plain rotation and move, so its steps are not \
                 supported yet; its shape is kept as it is. To keep the steps, set the Body's \
                 Placement again in FreeCAD, save, and convert again",
            );
            continue;
        }
        let refused = move_steps(ir, &body);
        if !refused.is_empty() {
            refuse(ir, &refused, &BTreeSet::new(), body.placement);
            report.push(
                Severity::Degraded,
                body.name.clone(),
                format!(
                    "steps of this Body that state a position we can't move with the Body's \
                     Placement: {}. This is not supported yet, and the original shape stands in \
                     for them. To keep them, set the Body's Placement to zero in FreeCAD, save, \
                     and convert again",
                    refused.len()
                ),
            );
        }
        let outside = users_elsewhere(ir, &body);
        if !outside.is_empty() {
            refuse(ir, &outside, &BTreeSet::new(), body.placement);
            report.push(
                Severity::Degraded,
                body.name,
                format!(
                    "steps outside this Body that use its sketches: {}. The Body has a Placement, \
                     and this is not supported yet, so the original shape stands in for them. To \
                     keep them, set the Body's Placement to zero in FreeCAD, save, and convert \
                     again",
                    outside.len()
                ),
            );
        }
        for container in &mut ir.design.containers {
            if let Container::Ordered { id, placement, .. } = container {
                if *id == body.container {
                    *placement = None;
                }
            }
        }
    }
}

/// The Bodies of the design that stand somewhere else than where their steps are stated.
fn placed(ir: &CadIr, positions: &BTreeMap<String, Transform>) -> Vec<Placed> {
    let mut found = Vec::new();
    for container in &ir.design.containers {
        let Container::Ordered {
            id,
            name,
            kind: OrderedKind::Body,
            members,
            placement,
            ..
        } = container
        else {
            continue;
        };
        let steps: BTreeSet<FeatureId> = members
            .iter()
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature.clone()),
                Member::Container(_) => None,
            })
            .collect();
        // The finished shape says where the Body stands, and the steps follow it. A Body with
        // no shape has only the Placement its container states.
        let shapes: Vec<_> = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| &scope.current)
            .filter(|state| within(&state.at, id, &steps))
            .flat_map(|state| &state.bodies)
            .collect();
        let shape = shapes.iter().find_map(|body| positions.get(body.as_str()));
        if shape.is_none() && !shapes.is_empty() {
            continue;
        }
        let stated = placement
            .as_deref()
            .filter(|placement| placement.inputs.is_empty())
            .and_then(|placement| match placement.after.as_slice() {
                [PostStep::Fixed(matrix)] => Some(matrix),
                _ => None,
            });
        let Some(placement) = shape.or(stated).copied() else {
            continue;
        };
        if placement == Transform::identity() {
            continue;
        }
        found.push(Placed {
            container: id.clone(),
            name: name.clone().unwrap_or_else(|| id.as_str().to_owned()),
            placement,
            steps,
        });
    }
    found
}

/// Whether a position lies in the history of a Body.
fn within(at: &Position, container: &ContainerId, steps: &BTreeSet<FeatureId>) -> bool {
    match at {
        Position::Start(id) | Position::After(Member::Container(id)) => id == container,
        Position::After(Member::Feature(id)) => steps.contains(id),
    }
}

/// Move everything a Body's steps state, and give the steps that can't be moved.
fn move_steps(ir: &mut CadIr, body: &Placed) -> BTreeSet<FeatureId> {
    let mover = Mover(body.placement);
    let mut refused = BTreeSet::new();
    let mut owners: BTreeMap<SketchId, FeatureId> = BTreeMap::new();
    for sketch in &mut ir.design.sketches {
        if !body.steps.contains(&sketch.owner) {
            continue;
        }
        owners.insert(sketch.id.clone(), sketch.owner.clone());
        match mover.moved(sketch) {
            Ok(moved) => *sketch = moved,
            Err(Unmoved) => {
                refused.insert(sketch.owner.clone());
                unresolve(&mut sketch.plane);
            }
        }
    }
    // A sketch entity or constraint is flat, but one that uses the model states where it does.
    for entity in &mut ir.design.sketch_entities {
        if let Some(owner) = owners.get(&entity.sketch) {
            match mover.moved(entity) {
                Ok(moved) => *entity = moved,
                Err(Unmoved) => {
                    refused.insert(owner.clone());
                }
            }
        }
    }
    for constraint in &mut ir.design.sketch_constraints {
        if let Some(owner) = owners.get(&constraint.sketch) {
            match mover.moved(constraint) {
                Ok(moved) => *constraint = moved,
                Err(Unmoved) => {
                    refused.insert(owner.clone());
                }
            }
        }
    }
    for feature in &mut ir.design.features {
        if !body.steps.contains(&feature.id) {
            continue;
        }
        match mover.step(feature) {
            Ok(moved) => *feature = moved,
            Err(Unmoved) => {
                refused.insert(feature.id.clone());
            }
        }
    }
    for evaluation in &mut ir.design.evaluations {
        move_state(evaluation, body);
    }
    refused
}

/// The steps outside a Body that use one of its sketches. FreeCAD builds them where the sketch
/// stands in the Body's own frame, and the sketch has moved away from there.
fn users_elsewhere(ir: &CadIr, body: &Placed) -> BTreeSet<FeatureId> {
    let sketches: BTreeSet<&str> = ir
        .design
        .sketches
        .iter()
        .filter(|sketch| body.steps.contains(&sketch.owner))
        .map(|sketch| sketch.id.as_str())
        .collect();
    if sketches.is_empty() {
        return BTreeSet::new();
    }
    ir.design
        .features
        .iter()
        .filter(|feature| !body.steps.contains(&feature.id))
        .filter(|feature| {
            // A step that can't be read this way is not known to leave the sketches alone.
            serde_json::to_value(feature).map_or(true, |value| names_one(&value, &sketches, 0))
        })
        .map(|feature| feature.id.clone())
        .collect()
}

/// Whether a record holds one of `ids`. One nested too deep to read counts as if it did.
fn names_one(value: &Value, ids: &BTreeSet<&str>, depth: usize) -> bool {
    if depth > MAX_NESTING {
        return true;
    }
    match value {
        Value::String(text) => ids.contains(text.as_str()),
        Value::Array(rows) => rows.iter().any(|row| names_one(row, ids, depth + 1)),
        Value::Object(fields) => fields.values().any(|part| names_one(part, ids, depth + 1)),
        _ => false,
    }
}

/// Move the shapes stored after a Body's step, or as its tool, which are in the Body's frame.
fn move_state(evaluation: &mut Evaluation, body: &Placed) {
    let ours = match &evaluation.of {
        Evaluated::State(at) => within(at, &body.container, &body.steps),
        Evaluated::Tool(feature) => body.steps.contains(feature),
    };
    let Some(content) = evaluation.content.as_mut().filter(|_| ours) else {
        return;
    };
    for row in &mut content.delta.records.bodies {
        row.transform = match row.transform {
            None => Some(body.placement),
            Some(own) => body.placement.compose(own).ok().or(Some(own)),
        };
    }
}

/// Refuse `steps`, and leave the sketches of `unplaced` without a plane, so none is written
/// where the Body does not stand.
///
/// The steps are marked with the Placement they could not take: a feature with a placement of
/// its result is not rebuilt.
fn refuse(
    ir: &mut CadIr,
    steps: &BTreeSet<FeatureId>,
    unplaced: &BTreeSet<FeatureId>,
    placement: Transform,
) {
    for feature in &mut ir.design.features {
        if steps.contains(&feature.id) {
            feature.placement = Some(Box::new(fixed(placement, None)));
        }
    }
    for sketch in &mut ir.design.sketches {
        if unplaced.contains(&sketch.owner) {
            unresolve(&mut sketch.plane);
        }
    }
}

fn unresolve(plane: &mut SketchPlane) {
    if let SketchPlane::Placed(frame) = plane {
        frame.resolved = None;
        frame.resolved_in.clear();
    }
}

fn fixed(matrix: Transform, resolved: Option<FrameValue>) -> Construction<kinds::Frame> {
    Construction {
        inputs: Vec::new(),
        after: vec![PostStep::Fixed(matrix)],
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// A record states something in space that can't be moved with certainty.
struct Unmoved;

type Moved = Result<(), Unmoved>;

/// Moves what a record states in space by one rigid motion.
struct Mover(Transform);

impl Mover {
    fn moved<T: Serialize + DeserializeOwned>(&self, record: &T) -> Result<T, Unmoved> {
        let mut value = serde_json::to_value(record).map_err(|_| Unmoved)?;
        self.walk(&mut value, "", 0)?;
        serde_json::from_value(value).map_err(|_| Unmoved)
    }

    fn step(&self, feature: &Feature) -> Result<Feature, Unmoved> {
        match &feature.definition.operation {
            FeatureOperation::SpatialSketch(_) => Err(Unmoved),
            FeatureOperation::Primitive(primitive) if primitive.placement.is_none() => {
                // A primitive that states no frame stands at the origin of its Body.
                let mut feature = feature.clone();
                if let FeatureOperation::Primitive(primitive) = &mut feature.definition.operation {
                    let origin = FrameValue {
                        origin: FinitePoint3::ZERO,
                        x_axis: UnitVector3::X_AXIS,
                        y_axis: UnitVector3::Y_AXIS,
                        z_axis: UnitVector3::Z_AXIS,
                    };
                    primitive.placement = Some(fixed(Transform::identity(), Some(origin)));
                }
                self.moved(&feature)
            }
            _ => self.moved(feature),
        }
    }

    /// Move everything below `value`. `name` is the field or tag that holds it, which tells a
    /// constructed point from a constructed direction.
    fn walk(&self, value: &mut Value, name: &str, depth: usize) -> Moved {
        if depth > MAX_NESTING {
            return Err(Unmoved);
        }
        let fields = match value {
            Value::Array(rows) => {
                return rows
                    .iter_mut()
                    .try_for_each(|row| self.walk(row, name, depth + 1));
            }
            Value::Object(fields) => fields,
            _ => return Ok(()),
        };
        let tag = fields
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if ["inputs", "after", "resolved_in"]
            .iter()
            .all(|key| fields.contains_key(*key))
        {
            let name = if matches!(tag.as_str(), "point" | "direction") {
                tag.as_str()
            } else {
                name
            };
            return self.construction(fields, name, depth);
        }
        // Coordinates no rule below reads: a point and a direction look the same here.
        if coordinates(fields).is_some() {
            return Err(Unmoved);
        }
        // Factors along the axes of the model do not turn with the Body.
        if tag == "per_axis" {
            return Err(Unmoved);
        }
        for (key, child) in fields.iter_mut() {
            match key.as_str() {
                // The source's own names and options, which no step is built from.
                "native" | "native_ref" | "native_options" | "source_settings" => {}
                "witness" => self.witness(child)?,
                "transform" | "transformation" | "carrier" => {
                    if !child.is_null() {
                        return Err(Unmoved);
                    }
                }
                "value" if tag == "containing" => self.point(child)?,
                "value" if !tag.is_empty() => self.walk(child, &tag, depth + 1)?,
                key => self.walk(child, key, depth + 1)?,
            }
        }
        Ok(())
    }

    /// Move a construction: the matrix it starts from, the references it is built from, and
    /// what it resolves to. A matrix that follows references is relative to them and stays.
    fn construction(&self, fields: &mut Map<String, Value>, name: &str, depth: usize) -> Moved {
        let mut referenced = false;
        for input in list(fields, "inputs")? {
            referenced = true;
            let free = input.get("reference").is_none_or(Value::is_null);
            let position = input
                .pointer("/value/kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "position" | "components" | "plane_equation"));
            // Coordinates in the frame of nothing are in the Body's, and may be bound.
            if free && position {
                return Err(Unmoved);
            }
            if let Some(reference) = input.get_mut("reference") {
                self.walk(reference, "reference", depth + 1)?;
            }
        }
        if let Some(first) = list(fields, "after")?.first_mut().filter(|_| !referenced) {
            if first.get("kind").and_then(Value::as_str) == Some("fixed") {
                self.matrix(first.get_mut("value").ok_or(Unmoved)?)?;
            }
        }
        if let Some(resolved) = fields.get_mut("resolved") {
            self.element(resolved, name)?;
        }
        if let Some(Value::Object(others)) = fields.get_mut("resolved_in") {
            for other in others.values_mut() {
                self.element(other, name)?;
            }
        }
        Ok(())
    }

    /// Move what a construction resolves to.
    fn element(&self, value: &mut Value, name: &str) -> Moved {
        let fields = match value {
            Value::Null => return Ok(()),
            Value::Object(fields) => fields,
            _ => return Err(Unmoved),
        };
        if coordinates(fields).is_some() {
            return if POINTS.contains(&name) {
                self.point(value)
            } else if DIRECTIONS.contains(&name) {
                self.direction(value)
            } else {
                Err(Unmoved)
            };
        }
        for (key, part) in fields.iter_mut() {
            match key.as_str() {
                "origin" | "start" | "end" | "center" => self.point(part)?,
                "normal" | "x_axis" | "y_axis" | "z_axis" | "direction" => self.direction(part)?,
                "kind" | "radius" => {}
                _ => return Err(Unmoved),
            }
        }
        Ok(())
    }

    /// Move the geometry a pick was made at.
    fn witness(&self, value: &mut Value) -> Moved {
        let fields = match value {
            Value::Null => return Ok(()),
            Value::Object(fields) => fields,
            _ => return Err(Unmoved),
        };
        for (key, part) in fields.iter_mut().filter(|(_, part)| !part.is_null()) {
            match key.as_str() {
                "point" => self.point(part)?,
                "direction" => self.direction(part)?,
                "endpoints" => part
                    .as_array_mut()
                    .ok_or(Unmoved)?
                    .iter_mut()
                    .try_for_each(|end| self.point(end))?,
                "frame" => self.element(part, "frame")?,
                "curves" => part
                    .as_array_mut()
                    .ok_or(Unmoved)?
                    .iter_mut()
                    .try_for_each(|curve| self.carrier(curve, placed_curve))?,
                "surface" => self.carrier(part, placed_surface)?,
                _ => return Err(Unmoved),
            }
        }
        Ok(())
    }

    /// Move a curve or surface. One that is a placed basis keeps its basis.
    fn carrier<T: Serialize + DeserializeOwned>(
        &self,
        value: &mut Value,
        place: impl Fn(Transform, &T) -> Option<T>,
    ) -> Moved {
        if value.get("kind").and_then(Value::as_str) == Some("transformed") {
            return self.matrix(value.get_mut("transform").ok_or(Unmoved)?);
        }
        let basis = serde_json::from_value(value.clone()).map_err(|_| Unmoved)?;
        let moved = place(self.0, &basis).ok_or(Unmoved)?;
        *value = serde_json::to_value(moved).map_err(|_| Unmoved)?;
        Ok(())
    }

    fn matrix(&self, value: &mut Value) -> Moved {
        let own: Transform = serde_json::from_value(value.clone()).map_err(|_| Unmoved)?;
        let moved = self.0.compose(own).map_err(|_| Unmoved)?;
        *value = serde_json::to_value(moved).map_err(|_| Unmoved)?;
        Ok(())
    }

    fn point(&self, value: &mut Value) -> Moved {
        let [x, y, z] = value.as_object().and_then(coordinates).ok_or(Unmoved)?;
        let moved = self.0.apply_point(Point3::new(x, y, z)).ok_or(Unmoved)?;
        *value = serde_json::to_value(moved).map_err(|_| Unmoved)?;
        Ok(())
    }

    fn direction(&self, value: &mut Value) -> Moved {
        let [x, y, z] = value.as_object().and_then(coordinates).ok_or(Unmoved)?;
        let moved = self
            .0
            .apply_vector(Vector3::new(x, y, z))
            .ok_or(Unmoved)?
            .get();
        let moved = UnitVector3::new(moved)
            .or_else(|| UnitVector3::normalized(moved))
            .ok_or(Unmoved)?;
        *value = serde_json::to_value(moved).map_err(|_| Unmoved)?;
        Ok(())
    }
}

/// The numbers of `{x, y, z}`, and of nothing else.
fn coordinates(fields: &Map<String, Value>) -> Option<[f64; 3]> {
    let read = |axis: &str| fields.get(axis).and_then(Value::as_f64);
    (fields.len() == 3).then_some([read("x")?, read("y")?, read("z")?])
}

fn list<'a>(fields: &'a mut Map<String, Value>, key: &str) -> Result<&'a mut Vec<Value>, Unmoved> {
    fields
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .ok_or(Unmoved)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests;
