//! The outline of an extrude whose sketch the design no longer holds, or whose sketch text
//! states no letters, read from the bodies stored right before and right after the step.
//!
//! A straight extrude over a stated distance leaves a flat face at its end, and every edge of
//! that face is an edge of the outline moved along the travel. The outline is taken only when
//! the stored bodies leave exactly one choice:
//!
//! - every edge of the end face meets a wall that stands straight on it and does not pass it;
//! - every other face the step made or changed is such a wall, or lies where the step starts;
//! - the start lies at the stated distance: a second end face of the same outline, a face the
//!   body before the step has there, or the plane of the text's sketch.
//!
//! Anything else keeps the step refused. The curves are the stored edges themselves; no
//! dimension of the lost sketch is made up. The writer still has to confirm the step's body.
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::topology::{Coedge, Edge, Face, FaceBoundary, Loop, Sense};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, literal, native_pick_text, payload, rows, text, vector, xyz};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::states::StateIndex;
use super::stored_solid::{along, cross, dot, norm, sub, unit, V};

/// Points and planes this close, in millimeters, are the same.
const NEAR: f64 = 1e-5;
/// Unit vectors that differ by less than this have one direction.
const TURNED: f64 = 1e-6;
/// How far a stored curve may end from its stored vertex. The profile reader joins two curves
/// within twice this.
const JOINED: f64 = 5e-8;
const MAX_FACES: usize = 20_000;
/// The curves of one outline.
const MAX_CURVES: usize = 4_096;
/// The steps read in one design.
const MAX_STEPS: usize = 2_000;
/// The points a circle is followed by to compare boxes and directions.
const CIRCLE_POINTS: u32 = 64;
const TURN: f64 = std::f64::consts::TAU;

const NO_STATE: &str =
    "the file stores no usable shape right before or right after it, so there is nothing to read the outline from";
const NO_DISTANCE: &str =
    "it states no plain distance, so the finished shape doesn't say where it starts and ends";
const NO_END: &str =
    "the finished shape has no flat end face at the stated distance with straight walls all around it";
const SEVERAL: &str = "more than one outline fits the finished shape";
const OTHER_BODY: &str = "the step changed another body too";
const NO_CURVES: &str = "the outline in the finished shape has a curve that can't be used exactly";

/// Why the design itself does not give the outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lost {
    /// No sketch of the design is the one the step names.
    Sketch,
    /// The sketch is there, but the source states no curves for its text.
    Text,
}

impl Lost {
    /// The value of the feature row's `outline_from_shape` property.
    pub(super) fn property(self) -> &'static str {
        match self {
            Self::Sketch => "sketch",
            Self::Text => "text",
        }
    }

    pub(super) fn note(self) -> &'static str {
        match self {
            Self::Sketch => "the sketch its profile names couldn't be found in the design: it was deleted, or belongs to another design. Dutchman takes the outline from the finished shape, as the file stores it right after this step, and keeps the step only if the rebuilt body matches. The new sketch holds the outline as fixed curves without dimensions; the file doesn't say at which end of the step the sketch was",
            Self::Text => "the file doesn't state the letters of its sketch text as curves. Dutchman takes their outline from the finished shape, as the file stores it right after this step, and keeps the step only if the rebuilt body matches. The new sketch holds the outline as fixed curves; it can't be edited as text",
        }
    }
}

/// What the stored bodies gave for the steps without a usable outline.
#[derive(Default)]
pub(super) struct Restored {
    /// The design with a sketch for every proven outline. `None` when there is none.
    pub(super) design: Option<Value>,
    pub(super) steps: BTreeMap<String, Lost>,
    /// Why a step whose sketch is not in the design stays refused.
    pub(super) refused: BTreeMap<String, String>,
}

/// What an extrude states that this proof reads.
struct Step<'a> {
    id: &'a str,
    name: &'a str,
    lost: Lost,
    adds: bool,
    new_body: bool,
    /// The two ends, measured from the profile plane along the stated direction.
    low: f64,
    high: f64,
    /// The stated direction runs against the profile normal.
    reversed: bool,
    /// The sketch of a text: its origin, first axis and normal.
    frame: Option<[V; 3]>,
}

/// The end faces of a step in the stored state after it.
struct Ends<'a> {
    /// Out of the material a step added, or into the material it removed.
    way: V,
    /// How far along `way` the end faces lie.
    at: f64,
    faces: Vec<&'a str>,
}

/// Restates every step whose outline the stored bodies prove.
pub(super) fn restore(ir: &CadIr, design: &Value) -> Restored {
    let mut out = Restored::default();
    let candidates: Vec<(&Value, Lost)> = rows(design, "features")
        .filter_map(|feature| Some((feature, lost(feature, design)?)))
        .take(MAX_STEPS)
        .collect();
    if candidates.is_empty() {
        return out;
    }
    let binder = Binder::new(design);
    let sketches = Sketches::new(design);
    let states = StateIndex::new(ir);
    let mut steps = Vec::new();
    for (feature, lost) in candidates {
        let Some(id) = text(feature, "id") else {
            continue;
        };
        match read(id, feature, lost, &sketches, &binder) {
            Ok(step) => steps.push(step),
            Err(why) => refuse(&mut out, id, lost, why),
        }
    }
    // In the order the states build on each other, so that each is composed once.
    steps.sort_by_cached_key(|step| states.step_visit(step.id));
    let mut found = Vec::new();
    for step in &steps {
        match prove(step, &states) {
            Ok(outline) => found.push((step, outline)),
            Err(why) => refuse(&mut out, step.id, step.lost, why),
        }
    }
    states.release_states();
    if found.is_empty() {
        return out;
    }
    let mut design = design.clone();
    for (index, (step, outline)) in found.iter().enumerate() {
        if outline.write(index, step, &mut design).is_some() {
            out.steps.insert(step.id.to_owned(), step.lost);
        }
    }
    out.design = Some(design);
    out
}

/// A text without curves keeps the refusal it has.
fn refuse(out: &mut Restored, id: &str, lost: Lost, why: &str) {
    if lost == Lost::Sketch {
        out.refused.insert(
            id.to_owned(),
            format!("the sketch or face its profile names couldn't be found in the file, and its outline can't be taken from the finished shape: {why}; this is not supported yet"),
        );
    }
}

/// Whether the profile of `feature` is an extrude's and names nothing the design states curves
/// for.
fn lost(feature: &Value, design: &Value) -> Option<Lost> {
    let operation = feature.pointer("/definition/operation")?;
    if kind(operation) != Some("extrude")
        || !matches!(super::suppressed(feature), Ok(None | Some(false)))
    {
        return None;
    }
    let profile = payload(operation).get("profile")?;
    if profile.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || profile.get("native").is_some()
        || profile.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return None;
    }
    let picks = profile.pointer("/picks/value")?.as_array()?;
    if picks.is_empty() {
        return None;
    }
    // Only the source's own record number is left of the profile.
    let unnamed = |pick: &Value| {
        pick.get("target") == Some(&json!({"kind": "native", "value": {}}))
            && pick.pointer("/native/codec").and_then(Value::as_str) == Some("f3d")
            && native_pick_text(pick).is_none()
            && pick.as_object().is_some_and(|fields| {
                fields
                    .keys()
                    .all(|key| matches!(key.as_str(), "target" | "native"))
            })
    };
    if picks.iter().all(unnamed) {
        return Some(Lost::Sketch);
    }
    if picks
        .iter()
        .all(|pick| kind(pick.get("target").unwrap_or(&Value::Null)) == Some("sketch_entity"))
    {
        return text_sketch(picks, design).map(|_| Lost::Text);
    }
    None
}

/// The one sketch whose texts, all without curves, `picks` name.
fn text_sketch<'a>(picks: &[Value], design: &'a Value) -> Option<&'a str> {
    let named: BTreeSet<&str> = picks
        .iter()
        .map(|pick| pick.pointer("/target/value").and_then(Value::as_str))
        .collect::<Option<_>>()?;
    let mut sketch = None;
    let mut found = 0_usize;
    for entity in rows(design, "sketch_entities") {
        if !text(entity, "id").is_some_and(|id| named.contains(id)) {
            continue;
        }
        let body = payload(entity.get("definition")?);
        if body.get("form") != Some(&json!({"kind": "native", "value": "f3d:text"}))
            || body.get("solved").is_some_and(|solved| !solved.is_null())
        {
            return None;
        }
        let owner = text(entity, "sketch")?;
        if sketch.is_some_and(|known| known != owner) {
            return None;
        }
        sketch = Some(owner);
        found = found.saturating_add(1);
    }
    sketch.filter(|_| found == named.len())
}

fn read<'a>(
    id: &'a str,
    feature: &'a Value,
    lost: Lost,
    sketches: &Sketches<'a>,
    binder: &Binder<'_>,
) -> Result<Step<'a>, &'static str> {
    const OPTIONS: &str = "it uses an option that this check doesn't cover";
    let operation = payload(feature.pointer("/definition/operation").ok_or(OPTIONS)?);
    let known = |value: &Value, keys: &[&str]| {
        value
            .as_object()
            .is_some_and(|fields| fields.keys().all(|key| keys.contains(&key.as_str())))
    };
    let output = operation.get("output").ok_or(OPTIONS)?;
    let boolean = output.get("boolean").ok_or(OPTIONS)?;
    // A draft of any size, a start away from the profile, or an option not listed here changes
    // the shape between the two ends.
    if !known(
        operation,
        &[
            "profile",
            "direction",
            "origin",
            "span",
            "output",
            "native_options",
            "source_settings",
        ],
    ) || !known(output, &["body", "boolean"])
        || !known(boolean, &["kind", "op", "targets"])
        || output.pointer("/body/kind").and_then(Value::as_str) != Some("solid")
        || operation.pointer("/origin/kind").and_then(Value::as_str) != Some("profile_plane")
    {
        return Err(OPTIONS);
    }
    let (adds, new_body) = match (
        kind(boolean),
        boolean.pointer("/op/kind").and_then(Value::as_str),
    ) {
        (Some("new_body"), None) => (true, true),
        (Some("apply"), Some("join")) => (true, false),
        (Some("apply"), Some("cut")) => (false, false),
        _ => return Err("it neither adds nor cuts material"),
    };
    let direction = operation
        .get("direction")
        .filter(|direction| {
            kind(direction) == Some("profile_normal") && known(direction, &["kind", "reversed"])
        })
        .ok_or("it doesn't run straight out of its sketch")?;
    let reversed = match direction.get("reversed") {
        None => false,
        Some(stated) => literal(stated).and_then(Value::as_bool).ok_or(OPTIONS)?,
    };
    let marks = binder.marks();
    let span = operation
        .get("span")
        .and_then(|span| super::extent::extrude(span, binder).ok());
    binder.reset_marks(marks);
    let (low, high) = span
        .and_then(|(extent, against)| ends(&extent, against))
        .ok_or(NO_DISTANCE)?;
    let frame = match lost {
        Lost::Sketch => None,
        Lost::Text => {
            let pick = operation
                .pointer("/profile/picks/value/0/target/value")
                .and_then(Value::as_str)
                .ok_or(OPTIONS)?;
            let [origin, u, normal] = sketches
                .sketch_of(pick)
                .and_then(|sketch| sketches.frame(sketch))
                .ok_or("its sketch has no plane")?;
            let straight = |a: V| (dot(a, a) - 1.).abs() <= 1e-7;
            if !straight(u) || !straight(normal) || dot(u, normal).abs() > 1e-7 {
                return Err("its sketch has no plane");
            }
            Some([origin, u, normal])
        }
    };
    Ok(Step {
        id,
        name: text(feature, "name").unwrap_or("Extrude"),
        lost,
        adds,
        new_body,
        low,
        high,
        reversed,
        frame,
    })
}

/// The two ends of an extent of stated distances, along the stated direction.
fn ends(extent: &Value, against: bool) -> Option<(f64, f64)> {
    let length = |side: &str| {
        let end = extent.get(side)?.get("termination")?;
        (kind(end) == Some("blind"))
            .then(|| end.get("length")?.as_f64())
            .flatten()
    };
    let (low, high) = match kind(extent)? {
        "one_sided" => (0., length("side")?),
        "symmetric" => {
            let half = length("side")? / 2.;
            (-half, half)
        }
        "two_sided" => (-length("second")?, length("first")?),
        _ => return None,
    };
    let (low, high) = if against { (-high, -low) } else { (low, high) };
    (low.is_finite() && high.is_finite() && high - low > 10. * NEAR).then_some((low, high))
}

/// The records of a stored state by id.
struct Model<'a> {
    faces: BTreeMap<&'a str, &'a Face>,
    surfaces: BTreeMap<&'a str, &'a Surface>,
    loops: BTreeMap<&'a str, &'a Loop>,
    coedges: BTreeMap<&'a str, &'a Coedge>,
    edges: BTreeMap<&'a str, &'a Edge>,
    curves: BTreeMap<&'a str, &'a Curve>,
    vertices: BTreeMap<&'a str, V>,
    /// The body of each shell.
    shells: BTreeMap<&'a str, &'a str>,
    bodies: BTreeSet<&'a str>,
}

/// A flat face: a point on it, and the direction out of the body.
struct Flat {
    point: V,
    out: V,
}

fn json_of<T: serde::Serialize>(value: &T) -> Option<Value> {
    serde_json::to_value(value).ok()
}

impl<'a> Model<'a> {
    /// `None` when a body is placed, not stated in full, or too large.
    fn read(records: &'a Topology) -> Option<Self> {
        let placed = |body: &cadmpeg_ir::topology::Body| {
            body.transform
                .as_ref()
                .is_some_and(|placed| *placed != cadmpeg_ir::transform::Transform::identity())
        };
        if records.faces.len() > MAX_FACES
            || records.edges.len() > 8 * MAX_FACES
            || records
                .bodies
                .iter()
                .any(|body| placed(body) || body.unstated.is_some())
            || records
                .regions
                .iter()
                .any(|region| region.unstated.is_some())
            || records.shells.iter().any(|shell| shell.unstated.is_some())
        {
            return None;
        }
        let points: BTreeMap<&str, V> = records
            .points
            .iter()
            .filter_map(|row| Some((row.id.as_str(), vector(&json_of(&row.position())?)?)))
            .collect();
        let regions: BTreeMap<&str, &str> = records
            .regions
            .iter()
            .map(|region| (region.id.as_str(), region.body.as_str()))
            .collect();
        Some(Self {
            faces: records
                .faces
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            surfaces: records
                .surfaces
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            loops: records
                .loops
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            coedges: records
                .coedges
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            edges: records
                .edges
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            curves: records
                .curves
                .iter()
                .map(|row| (row.id.as_str(), row))
                .collect(),
            vertices: records
                .vertices
                .iter()
                .filter_map(|row| Some((row.id.as_str(), *points.get(row.point.as_str())?)))
                .collect(),
            shells: records
                .shells
                .iter()
                .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
                .collect(),
            bodies: records.bodies.iter().map(|body| body.id.as_str()).collect(),
        })
    }

    fn surface(&self, face: &Face) -> Option<&'a SolvedSurfaceGeometry> {
        self.surfaces.get(face.surface.as_str())?.geometry.solved()
    }

    fn body(&self, face: &Face) -> Option<&'a str> {
        self.shells.get(face.shell.as_str()).copied()
    }

    fn flat(&self, face: &Face) -> Option<Flat> {
        let surface = self.surface(face)?;
        if !matches!(surface, SolvedSurfaceGeometry::Plane(_)) {
            return None;
        }
        let row = json_of(surface)?;
        let normal = unit(vector(row.get("normal")?)?)?;
        Some(Flat {
            point: vector(row.get("origin")?)?,
            out: if face.sense == Sense::Reversed {
                normal.map(|x| -x)
            } else {
                normal
            },
        })
    }

    /// The boundary of a face that states all of it.
    fn rings(&self, face: &Face) -> Option<Vec<Vec<&'a Coedge>>> {
        let mut out = Vec::new();
        for id in face.loops.boundary()?.iter() {
            let ring = self.loops.get(id.as_str())?.coedges();
            if ring.is_empty() {
                return None;
            }
            out.push(
                ring.iter()
                    .map(|id| {
                        self.coedges
                            .get(id.as_str())
                            .copied()
                            .filter(|coedge| coedge.use_curve.is_none())
                    })
                    .collect::<Option<Vec<_>>>()?,
            );
        }
        Some(out)
    }

    /// The ends of an edge; `None` for a closed edge without a vertex.
    fn ends(&self, edge: &Edge) -> Option<(V, V)> {
        let start = self.vertices.get(edge.start()?.as_str())?;
        let end = self.vertices.get(edge.end()?.as_str())?;
        Some((*start, *end))
    }

    /// How far the corners of a face reach along `way`: the least and the greatest.
    fn reach(&self, face: &Face, way: V) -> Option<(f64, f64)> {
        let mut reach: Option<(f64, f64)> = None;
        for coedge in self.rings(face)?.into_iter().flatten() {
            let edge = self.edges.get(coedge.edge.as_str())?;
            // A closed edge without a vertex runs around a wall at one height.
            let points = match self.ends(edge) {
                Some((start, end)) => [start, end],
                None => {
                    let curve = self.curves.get(edge.curve()?.as_str())?.geometry.solved()?;
                    let center = vector(json_of(curve)?.get("center")?)?;
                    [center, center]
                }
            };
            for point in points {
                let at = dot(point, way);
                reach = Some(reach.map_or((at, at), |(low, high)| (low.min(at), high.max(at))));
            }
        }
        reach
    }

    /// Whether the face stands straight along the unit vector `way`.
    fn straight(&self, face: &Face, way: V) -> bool {
        let Some(surface) = self.surface(face) else {
            return false;
        };
        let stated = |row: &Value, key: &str| row.get(key).and_then(vector).and_then(unit);
        match surface {
            SolvedSurfaceGeometry::Plane(_) => json_of(surface)
                .and_then(|row| stated(&row, "normal"))
                .is_some_and(|normal| dot(normal, way).abs() <= TURNED),
            SolvedSurfaceGeometry::Cylinder(_) => json_of(surface)
                .and_then(|row| stated(&row, "axis"))
                .is_some_and(|axis| norm(cross(axis, way)) <= TURNED),
            SolvedSurfaceGeometry::Nurbs(_) => {
                json_of(surface).is_some_and(|row| ruled_along(&row, way) == Some(true))
            }
            _ => false,
        }
    }
}

/// Whether a spline surface is one curve moved along `way`: two rows of poles, each pair of
/// them apart along `way` only and with one weight.
fn ruled_along(surface: &Value, way: V) -> Option<bool> {
    let pole = |value: &Value| -> Option<(V, f64)> {
        match value.get("point") {
            Some(point) => Some((vector(point)?, value.get("weight")?.as_f64()?)),
            None => Some((vector(value)?, 1.)),
        }
    };
    let grid = surface
        .pointer("/poles/rows")?
        .as_array()?
        .iter()
        .map(|row| row.as_array()?.iter().map(pole).collect::<Option<Vec<_>>>())
        .collect::<Option<Vec<_>>>()?;
    let moved = |(a, one): (V, f64), (b, other): (V, f64)| {
        norm(cross(sub(b, a), way)) <= NEAR && (one - other).abs() <= 1e-9 * one.abs().max(1.)
    };
    let linear = |key: &str| surface.get(key).and_then(Value::as_u64) == Some(1);
    if let (true, [first, second]) = (linear("u_degree"), grid.as_slice()) {
        if first.len() == second.len() && first.iter().zip(second).all(|(a, b)| moved(*a, *b)) {
            return Some(true);
        }
    }
    Some(
        linear("v_degree")
            && !grid.is_empty()
            && grid
                .iter()
                .all(|row| matches!(row.as_slice(), [a, b] if moved(*a, *b))),
    )
}

fn same_way(a: V, b: V) -> bool {
    norm(sub(a, b)) <= TURNED
}

fn turned(a: V) -> V {
    a.map(|x| -x)
}

/// The proven outline of `step`.
fn prove(step: &Step<'_>, states: &StateIndex<'_>) -> Result<Outline, &'static str> {
    let (before, after) = states.around(step.id).ok_or(NO_STATE)?;
    let none = Topology::default();
    let before =
        Model::read(before.as_ref().map_or(&none, |state| state.records())).ok_or(NO_STATE)?;
    let after = Model::read(after.records()).ok_or(NO_STATE)?;
    let ends = end_faces(step, &before, &after)?;
    Outline::read(step, &after, &ends)
}

/// What the step did to the faces of the stored bodies.
struct Change<'a> {
    made: BTreeSet<&'a str>,
    /// Faces of the state before that are gone, or have another surface after.
    gone: BTreeSet<&'a str>,
    /// Faces with the same surface and another boundary.
    cut: BTreeSet<&'a str>,
}

impl<'a> Change<'a> {
    fn read(before: &Model<'a>, after: &Model<'a>) -> Self {
        let same = |a: &Face, b: &Face| {
            a.sense == b.sense
                && a.surface == b.surface
                && before
                    .surfaces
                    .get(a.surface.as_str())
                    .zip(after.surfaces.get(b.surface.as_str()))
                    .is_some_and(|(a, b)| a.geometry == b.geometry)
        };
        let boundary = |model: &Model<'a>, face: &Face| {
            model.rings(face).map(|rings| {
                rings
                    .into_iter()
                    .map(|ring| {
                        ring.into_iter()
                            .map(|coedge| (coedge.edge.as_str(), coedge.sense == Sense::Reversed))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
        };
        let mut out = Self {
            made: BTreeSet::new(),
            gone: BTreeSet::new(),
            cut: BTreeSet::new(),
        };
        for (id, face) in &after.faces {
            match before.faces.get(id) {
                Some(old) if same(old, face) => {
                    if boundary(before, old) != boundary(after, face) {
                        out.cut.insert(*id);
                    }
                }
                _ => {
                    out.made.insert(*id);
                }
            }
        }
        for (id, old) in &before.faces {
            if !after.faces.get(id).is_some_and(|face| same(old, face)) {
                out.gone.insert(*id);
            }
        }
        out
    }
}

/// New flat faces of one plane, and the walls on their edges.
struct End<'a> {
    way: V,
    at: f64,
    faces: BTreeSet<&'a str>,
    walls: BTreeSet<&'a str>,
}

fn end_faces<'a>(
    step: &Step<'_>,
    before: &Model<'a>,
    after: &Model<'a>,
) -> Result<Ends<'a>, &'static str> {
    let length = step.high - step.low;
    let change = Change::read(before, after);
    let old: Vec<Flat> = before
        .faces
        .values()
        .filter_map(|face| before.flat(face))
        .collect();
    if step.new_body {
        // Only the new body says something about the step, and no other one may differ.
        let fresh = |id: &str| {
            after
                .faces
                .get(id)
                .and_then(|face| after.body(face))
                .is_some_and(|body| !before.bodies.contains(body))
        };
        if !change.gone.is_empty()
            || !change.cut.is_empty()
            || !change.made.iter().all(|id| fresh(id))
        {
            return Err(OTHER_BODY);
        }
    }
    let known = step.frame.map(|[_, _, normal]| normal);
    let mut sides: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, face) in &after.faces {
        for coedge in after.rings(face).into_iter().flatten().flatten() {
            sides.entry(coedge.edge.as_str()).or_default().push(*id);
        }
    }
    let mut groups: Vec<End<'a>> = Vec::new();
    for id in &change.made {
        let Some(flat) = after.faces.get(id).and_then(|face| after.flat(face)) else {
            continue;
        };
        let way = if step.adds {
            flat.out
        } else {
            turned(flat.out)
        };
        if known.is_some_and(|normal| norm(cross(way, normal)) > TURNED) {
            continue;
        }
        let of_group = |group: &&mut End<'a>| {
            same_way(group.way, way) && (dot(flat.point, group.way) - group.at).abs() <= NEAR
        };
        match groups.iter_mut().find(of_group) {
            Some(group) => {
                group.faces.insert(*id);
            }
            None => groups.push(End {
                way,
                at: dot(flat.point, way),
                faces: BTreeSet::from([*id]),
                walls: BTreeSet::new(),
            }),
        }
        // Each plane is compared with every other one below.
        if groups.len() > 2_000 {
            return Err(SEVERAL);
        }
    }
    groups.retain_mut(|group| stands_free(group, step, &old, after, &sides));

    // The start plane lies behind the end, and holds everything else the step touched.
    let start = |flat: &Flat, end: &End<'a>| {
        norm(cross(flat.out, end.way)) <= TURNED
            && (dot(flat.point, end.way) - (end.at - length)).abs() <= NEAR
    };
    let all_told = |end: &End<'a>, opposite: Option<&End<'a>>| {
        let mine = |id: &str| {
            [Some(end), opposite]
                .into_iter()
                .flatten()
                .any(|end| end.faces.contains(id) || end.walls.contains(id))
        };
        change.made.iter().all(|id| {
            let Some(face) = after.faces.get(id) else {
                return false;
            };
            if !mine(id) {
                return after.flat(face).is_some_and(|flat| start(&flat, end));
            }
            // A new wall reaches from one end to the other and no farther.
            after
                .reach(face, end.way)
                .is_some_and(|(low, _)| low >= end.at - length - NEAR)
        }) && change.gone.iter().chain(&change.cut).all(|id| {
            before.faces.get(id).is_some_and(|face| {
                before.straight(face, end.way)
                    || before.flat(face).is_some_and(|flat| start(&flat, end))
            })
        })
    };
    let mut found = Vec::new();
    if step.adds {
        for (index, end) in groups.iter().enumerate() {
            for other in groups.iter().skip(index.saturating_add(1)) {
                if same_way(end.way, turned(other.way))
                    && (end.at + other.at - length).abs() <= NEAR
                    && all_told(end, Some(other))
                    && same_outline(after, end, other)
                {
                    found.push(end);
                }
            }
        }
    }
    // One end is enough where the step starts at its sketch and joins or cuts another body.
    if found.is_empty() && !step.new_body && (step.low == 0. || step.high == 0.) {
        for end in &groups {
            // The body before has the face the step starts from: a boss stands on it, and a
            // pocket opens in it.
            let out = if step.adds { end.way } else { turned(end.way) };
            let begins = known.is_some()
                || old
                    .iter()
                    .any(|flat| start(flat, end) && same_way(flat.out, out));
            if begins && all_told(end, None) {
                found.push(end);
            }
        }
    }
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(end), None) => Ok(Ends {
            way: end.way,
            at: end.at,
            faces: end.faces.iter().copied().collect(),
        }),
        (Some(_), Some(_)) => Err(SEVERAL),
        (None, _) => Err(NO_END),
    }
}

/// Whether every edge of the group's faces meets a wall that stands straight on it and ends
/// there, and the body before had no face in the same plane that could hide a part of the
/// outline. Fills in the walls.
fn stands_free<'a>(
    group: &mut End<'a>,
    step: &Step<'_>,
    old: &[Flat],
    after: &Model<'a>,
    sides: &BTreeMap<&'a str, Vec<&'a str>>,
) -> bool {
    let out = if step.adds {
        group.way
    } else {
        turned(group.way)
    };
    let hidden = |flat: &Flat| {
        same_way(flat.out, out) && (dot(flat.point, group.way) - group.at).abs() <= NEAR
    };
    if !step.new_body && old.iter().any(hidden) {
        return false;
    }
    for id in &group.faces {
        let Some(rings) = after.faces.get(id).and_then(|face| after.rings(face)) else {
            return false;
        };
        for coedge in rings.into_iter().flatten() {
            let wall = match sides.get(coedge.edge.as_str()).map(Vec::as_slice) {
                Some([a, b]) if a == id => *b,
                Some([a, b]) if b == id => *a,
                _ => return false,
            };
            if group.faces.contains(wall) {
                return false;
            }
            if group.walls.insert(wall)
                && !after.faces.get(wall).is_some_and(|face| {
                    after.straight(face, group.way)
                        && after
                            .reach(face, group.way)
                            .is_some_and(|(_, high)| high <= group.at + NEAR)
                })
            {
                return false;
            }
        }
    }
    !group.walls.is_empty()
}

/// Whether two opposite ends have the same corners, seen along the travel. Straight walls
/// between them already say so; this catches a wall that was split on one side only.
fn same_outline(model: &Model<'_>, a: &End<'_>, b: &End<'_>) -> bool {
    let corners = |end: &End<'_>| -> Option<Vec<V>> {
        let mut out = Vec::new();
        for id in &end.faces {
            for coedge in model.rings(model.faces.get(id)?)?.into_iter().flatten() {
                let edge = model.edges.get(coedge.edge.as_str())?;
                let point = match model.ends(edge) {
                    Some((start, _)) if coedge.sense == Sense::Forward => start,
                    Some((_, end)) => end,
                    None => {
                        let curve = model.curves.get(edge.curve()?.as_str())?;
                        vector(json_of(curve.geometry.solved()?)?.get("center")?)?
                    }
                };
                out.push(along(point, a.way, -dot(point, a.way)));
                if out.len() > MAX_CURVES {
                    return None;
                }
            }
        }
        Some(out)
    };
    let (Some(one), Some(mut other)) = (corners(a), corners(b)) else {
        return false;
    };
    one.len() == other.len()
        && one.iter().all(|point| {
            other
                .iter()
                .position(|candidate| norm(sub(*candidate, *point)) <= NEAR)
                .map(|at| other.swap_remove(at))
                .is_some()
        })
}

/// A curve of the outline in the sketch's coordinates.
struct Drawn {
    geometry: Value,
    /// The sketch curve runs against the stored edge.
    flipped: bool,
    /// Points along the sketch curve. A spline's are its poles, which hold it.
    points: Vec<[f64; 2]>,
}

/// One closed loop: the index of each curve and whether the loop runs against it.
type Ring = Vec<(usize, bool)>;

struct Outline {
    origin: V,
    u: V,
    normal: V,
    curves: Vec<Value>,
    /// The outer loop and the holes of each end face.
    regions: Vec<(Ring, Vec<Ring>)>,
}

/// The plane the new sketch lies in.
struct Sheet {
    origin: V,
    u: V,
    v: V,
    normal: V,
    way: V,
    at: f64,
}

impl Sheet {
    fn of(step: &Step<'_>, ends: &Ends<'_>) -> Result<Self, &'static str> {
        let length = step.high - step.low;
        // A lost sketch leaves open which way its normal ran, and with that at which end it
        // lay. The shape is the same; the normal along the positive axis is taken.
        let normal = step
            .frame
            .map_or_else(|| positive(ends.way), |[_, _, normal]| normal);
        let travel = if step.reversed {
            turned(normal)
        } else {
            normal
        };
        let first = if dot(ends.way, travel) > 0. {
            ends.at - length
        } else {
            -ends.at
        };
        // Along the travel, the material begins `step.low` past the sketch.
        let height = first - step.low;
        let (origin, u) = match step.frame {
            Some([origin, u, _]) => {
                if (dot(origin, travel) - height).abs() > NEAR {
                    return Err(NO_END);
                }
                (origin, u)
            }
            None => (
                along([0.; 3], travel, height),
                across(normal).ok_or(NO_END)?,
            ),
        };
        Ok(Self {
            origin,
            u,
            v: cross(normal, u),
            normal,
            way: ends.way,
            at: ends.at,
        })
    }

    /// A model point of the end plane in the sketch's coordinates.
    fn flat(&self, p: V) -> Option<[f64; 2]> {
        let d = sub(p, self.origin);
        ((dot(p, self.way) - self.at).abs() <= NEAR).then(|| [dot(d, self.u), dot(d, self.v)])
    }

    /// The angle of a direction of the plane.
    fn angle(&self, way: V) -> f64 {
        dot(way, self.v).atan2(dot(way, self.u))
    }
}

/// `way` or its opposite, whichever has its largest part positive. An axis is exact.
fn positive(way: V) -> V {
    let largest =
        way.iter().copied().fold(
            0_f64,
            |best, x| if x.abs() > best.abs() + 1e-9 { x } else { best },
        );
    let way = if largest < 0. { turned(way) } else { way };
    if largest.abs() > 1. - 1e-12 {
        way.map(|x| if x > 0.5 { 1. } else { 0. })
    } else {
        way
    }
}

/// A direction across `normal`: the axis farthest from it, laid into the plane.
fn across(normal: V) -> Option<V> {
    let mut best = ([1., 0., 0.], f64::INFINITY);
    for axis in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] {
        let part = dot(axis, normal).abs();
        if part < best.1 - 1e-9 {
            best = (axis, part);
        }
    }
    unit(along(best.0, normal, -dot(best.0, normal)))
}

fn uv([u, v]: [f64; 2]) -> Value {
    json!({"u": u, "v": v})
}

fn apart([a, b]: [f64; 2], [x, y]: [f64; 2]) -> f64 {
    (a - x).hypot(b - y)
}

impl Outline {
    fn read(step: &Step<'_>, model: &Model<'_>, ends: &Ends<'_>) -> Result<Self, &'static str> {
        let sheet = Sheet::of(step, ends)?;
        let mut curves = Vec::new();
        let mut regions = Vec::new();
        for id in &ends.faces {
            let face = model.faces.get(id).ok_or(NO_CURVES)?;
            let stated = matches!(face.loops.boundary(), Some(FaceBoundary::Classified { .. }));
            let mut rings = Vec::new();
            for ring in model.rings(face).ok_or(NO_CURVES)? {
                if curves.len().saturating_add(ring.len()) > MAX_CURVES {
                    return Err("the outline in the finished shape has too many curves");
                }
                rings.push(follow(&ring, model, &sheet, &mut curves).ok_or(NO_CURVES)?);
            }
            regions.push(nest(rings, stated).ok_or(NO_CURVES)?);
        }
        Ok(Self {
            origin: sheet.origin,
            u: sheet.u,
            normal: sheet.normal,
            curves,
            regions,
        })
    }

    /// Adds the sketch to the design and points the step at it.
    fn write(&self, index: usize, step: &Step<'_>, design: &mut Value) -> Option<()> {
        let sketch = format!("dutchman:outline:sketch#{index}");
        let entity = |curve: usize| format!("dutchman:outline:sketch-entity#{index}-{curve}");
        let edges = |ring: &Ring| {
            json!(ring
                .iter()
                .map(|(curve, reversed)| json!({"entity": entity(*curve), "reversed": reversed}))
                .collect::<Vec<_>>())
        };
        let picks: Vec<Value> = self
            .regions
            .iter()
            .map(|(outer, holes)| {
                json!({"target": {"kind": "sketch_region", "value": {"sketch": sketch,
                    "region": {"outer": edges(outer),
                        "holes": holes.iter().map(edges).collect::<Vec<_>>()}}}})
            })
            .collect();
        let what = match step.lost {
            Lost::Sketch => "outline",
            Lost::Text => "text outline",
        };
        let row = json!({"id": sketch, "name": format!("{} {what} (from the finished shape)", step.name),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz(self.origin), "x_axis": xyz(self.u),
                    "y_axis": xyz(cross(self.normal, self.u)), "z_axis": xyz(self.normal)}},
            "solve": {"status": "current"}, "loops": [], "native_options": {}, "source_settings": {}});
        let profile = design
            .get_mut("features")?
            .as_array_mut()?
            .iter_mut()
            .find(|feature| text(feature, "id") == Some(step.id))?
            .pointer_mut("/definition/operation/value/profile")?;
        *profile = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
        let fields = design.as_object_mut()?;
        fields
            .entry("sketches")
            .or_insert_with(|| json!([]))
            .as_array_mut()?
            .push(row);
        fields
            .entry("sketch_entities")
            .or_insert_with(|| json!([]))
            .as_array_mut()?
            .extend(self.curves.iter().enumerate().map(|(curve, geometry)| {
                json!({"id": entity(curve), "sketch": sketch,
                    "definition": {"kind": "free", "value": geometry}, "roles": [],
                    "construction": false, "native_options": {}, "source_settings": {}})
            }));
        Some(())
    }
}

/// A loop with the points it runs through.
type Followed = (Ring, Vec<[f64; 2]>);

/// The curves of one closed loop, in its order. `None` where a curve is not read or the next one
/// does not start where it ends.
fn follow(
    ring: &[&Coedge],
    model: &Model<'_>,
    sheet: &Sheet,
    curves: &mut Vec<Value>,
) -> Option<Followed> {
    let mut out = Vec::new();
    let mut points: Vec<[f64; 2]> = Vec::new();
    for coedge in ring {
        let drawn = draw(model.edges.get(coedge.edge.as_str())?, model, sheet)?;
        let reversed = (coedge.sense == Sense::Reversed) != drawn.flipped;
        let mut run = drawn.points;
        if reversed {
            run.reverse();
        }
        if let Some(last) = points.last() {
            if apart(*last, *run.first()?) > 2. * JOINED {
                return None;
            }
        }
        points.extend(run);
        out.push((curves.len(), reversed));
        curves.push(drawn.geometry);
    }
    (apart(*points.first()?, *points.last()?) <= 2. * JOINED).then_some((out, points))
}

/// Twice the area a loop encloses, positive when it runs counterclockwise.
fn area(points: &[[f64; 2]]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|([a, b], [x, y])| a * y - x * b)
        .sum()
}

/// The outer loop counterclockwise and the holes clockwise. The outer loop is the one the source
/// names, or the only one whose box holds all others.
fn nest(mut rings: Vec<Followed>, stated: bool) -> Option<(Ring, Vec<Ring>)> {
    let bounds = |points: &[[f64; 2]]| {
        points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[a, b, c, d], [u, v]| [a.min(*u), b.min(*v), c.max(*u), d.max(*v)],
        )
    };
    let boxes: Vec<[f64; 4]> = rings.iter().map(|(_, points)| bounds(points)).collect();
    let holds = |[a, b, c, d]: &[f64; 4], [e, f, g, h]: &[f64; 4]| {
        *a < e - NEAR && *b < f - NEAR && *c > g + NEAR && *d > h + NEAR
    };
    let outer = boxes.iter().enumerate().position(|(index, large)| {
        boxes
            .iter()
            .enumerate()
            .all(|(other, small)| other == index || holds(large, small))
    })?;
    if stated && outer != 0 {
        return None;
    }
    let turn = |(ring, points): Followed, left: bool| {
        let size = area(&points);
        if size.abs() <= 1e-9 || !size.is_finite() {
            return None;
        }
        Some(if (size > 0.) == left {
            ring
        } else {
            ring.into_iter()
                .rev()
                .map(|(curve, reversed)| (curve, !reversed))
                .collect()
        })
    };
    let first = turn(rings.remove(outer), true)?;
    let holes = rings
        .into_iter()
        .map(|ring| turn(ring, false))
        .collect::<Option<Vec<_>>>()?;
    Some((first, holes))
}

/// A stored edge as a sketch curve: a line, a circle, an arc, an ellipse or a whole spline.
fn draw(edge: &Edge, model: &Model<'_>, sheet: &Sheet) -> Option<Drawn> {
    let curve = json_of(
        model
            .curves
            .get(edge.curve()?.as_str())?
            .geometry
            .solved()?,
    )?;
    let ends = match model.ends(edge) {
        Some((start, end)) => Some((sheet.flat(start)?, sheet.flat(end)?)),
        None if edge.ends.is_none() => None,
        None => return None,
    };
    let range = edge.param_range().map(|range| range.get());
    match kind(&curve)? {
        "line" => {
            let (start, end) = ends?;
            (apart(start, end) > NEAR).then(|| Drawn {
                geometry: json!({"kind": "line", "value": {"start": uv(start), "end": uv(end)}}),
                flipped: false,
                points: vec![start, end],
            })
        }
        "circle" => {
            let radius = curve.get("radius")?.as_f64()?;
            round(
                &curve,
                "ref_direction",
                [radius, radius],
                ends,
                range,
                sheet,
            )
        }
        "ellipse" => {
            let radii = [
                curve.get("major_radius")?.as_f64()?,
                curve.get("minor_radius")?.as_f64()?,
            ];
            round(&curve, "major_direction", radii, ends, range, sheet)
        }
        "nurbs" => spline(&curve, ends, range, sheet),
        _ => None,
    }
}

type Pair = ([f64; 2], [f64; 2]);

/// A circle or an ellipse, whole or in part.
fn round(
    curve: &Value,
    zero: &str,
    [major, minor]: [f64; 2],
    ends: Option<Pair>,
    range: Option<[f64; 2]>,
    sheet: &Sheet,
) -> Option<Drawn> {
    let circle = kind(curve) == Some("circle");
    let axis = unit(vector(curve.get("axis")?)?)?;
    if norm(cross(axis, sheet.normal)) > TURNED || !(minor > NEAR && major.is_finite()) {
        return None;
    }
    let center = sheet.flat(vector(curve.get("center")?)?)?;
    let zero = sheet.angle(vector(curve.get(zero)?)?);
    let same = dot(axis, sheet.normal) > 0.;
    let closed = ends.is_none_or(|(start, end)| apart(start, end) <= NEAR);
    let (from, sweep) = if closed {
        // A closed edge runs around once, or its range would say something else.
        if range.is_some_and(|[from, to]| (to - from - TURN).abs() > 1e-6) {
            return None;
        }
        (0., TURN)
    } else {
        let [from, to] = range?;
        if !(to - from > 1e-9 && to - from < TURN) {
            return None;
        }
        (if same { from } else { -to }, to - from)
    };
    // A circle's angles start at the sketch's first axis, an ellipse's at its long one.
    let (from, lean) = if circle {
        (from + zero, 0.)
    } else {
        (from, zero)
    };
    let from = from.rem_euclid(TURN);
    let at = |t: f64| {
        let (x, y) = (major * t.cos(), minor * t.sin());
        let [u, v] = center;
        [
            u + x * lean.cos() - y * lean.sin(),
            v + x * lean.sin() + y * lean.cos(),
        ]
    };
    let mut points: Vec<[f64; 2]> = (0..=CIRCLE_POINTS)
        .map(|k| at(from + sweep * f64::from(k) / f64::from(CIRCLE_POINTS)))
        .collect();
    if closed {
        *points.last_mut()? = *points.first()?;
    } else {
        let (start, end) = ends?;
        let (start, end) = if same { (start, end) } else { (end, start) };
        if apart(*points.first()?, start) > JOINED || apart(*points.last()?, end) > JOINED {
            return None;
        }
    }
    let geometry = match (circle, closed) {
        (true, true) => json!({"kind": "circle", "value": {"center": uv(center), "radius": major}}),
        (true, false) => json!({"kind": "arc", "value": {"center": uv(center), "radius": major,
            "start": from, "end": from + sweep}}),
        (false, true) => json!({"kind": "ellipse", "value": {"center": uv(center),
            "major": [lean.cos(), lean.sin()], "radii": [major, minor]}}),
        (false, false) => json!({"kind": "ellipse", "value": {"center": uv(center),
            "major": [lean.cos(), lean.sin()], "radii": [major, minor],
            "range": [from, from + sweep]}}),
    };
    Some(Drawn {
        geometry,
        flipped: !same,
        points,
    })
}

/// A spline of the end plane, cut to the edge's own range and with its end poles on the edge's
/// vertices.
fn spline(
    curve: &Value,
    ends: Option<Pair>,
    range: Option<[f64; 2]>,
    sheet: &Sheet,
) -> Option<Drawn> {
    if curve.get("periodic").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    let rational = curve.pointer("/poles/kind").and_then(Value::as_str) == Some("rational");
    let poles = curve
        .pointer("/poles/points")?
        .as_array()
        .filter(|poles| poles.len() <= MAX_CURVES)?
        .iter()
        .map(|pole| {
            if rational {
                let point = sheet.flat(vector(pole.get("point")?)?)?;
                Some(json!({"point": uv(point), "weight": pole.get("weight")?}))
            } else {
                Some(uv(sheet.flat(vector(pole)?)?))
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let knots = curve.get("knots")?.as_array()?;
    let degree = usize::try_from(curve.get("degree")?.as_u64()?).ok()?;
    let domain = [
        knots.get(degree)?.as_f64()?,
        knots.get(poles.len())?.as_f64()?,
    ];
    let mut flat = json!({"degree": degree, "knots": knots, "periodic": false,
        "poles": {"kind": if rational { "rational" } else { "polynomial" }, "points": poles}});
    if let Some([from, to]) = range {
        let [low, high] = domain;
        let slack = 1e-9 * (high - low).abs();
        if (from - low).abs() > slack || (to - high).abs() > slack {
            flat = crate::spline::restricted(&flat, from, to)?;
        }
    }
    // Also refuses what the sketch can't hold.
    if let Some(clamped) = crate::spline::clamped(&flat).ok()? {
        flat = clamped;
    }
    let place = |pole: &Value| {
        let pole = pole.get("point").unwrap_or(pole);
        Some([pole.get("u")?.as_f64()?, pole.get("v")?.as_f64()?])
    };
    let rows = flat.pointer_mut("/poles/points")?.as_array_mut()?;
    let (first, last) = (place(rows.first()?)?, place(rows.last()?)?);
    // A closed edge may have no vertex; then it has to close by itself.
    let (start, end) = ends.unwrap_or((first, first));
    if apart(first, start) > JOINED || apart(last, end) > JOINED {
        return None;
    }
    let set = |pole: &mut Value, point: [f64; 2]| match pole.get_mut("point") {
        Some(held) => *held = uv(point),
        None => *pole = uv(point),
    };
    set(rows.first_mut()?, start);
    set(rows.last_mut()?, end);
    let points = rows.iter().map(place).collect::<Option<Vec<_>>>()?;
    Some(Drawn {
        geometry: json!({"kind": "nurbs", "value": flat}),
        flipped: false,
        points,
    })
}

#[cfg(test)]
#[path = "restored_outline/tests.rs"]
mod tests;
