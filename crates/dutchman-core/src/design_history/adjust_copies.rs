//! An adjusting pattern whose copies can differ from its seed, projected one copy at a time:
//! each copy is the seed's sketch moved to where the copy lands and an extrusion of it, whose
//! ends are found there.
//!
//! A cut through everything stays one. An end at a plane, at a flat face, or at the next face
//! becomes the distance to it from the copy's own sketch. A pattern that leaves out positions,
//! which no SolidCraft pattern can, is written this way too when its seeds allow it.
//!
//! What a source means by building the copies one after another or all at once never matters
//! for the copies written here: a tool that would see another copy's result is refused.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use serde_json::{json, Value};

use super::adjust::{cuts_outside, differs, label, refusal};
use super::json::{kind, payload, text, vector, xyz};
use super::landing::{self, add, cross, dot, parallel, scale, unit, Sweep, V3};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::Plan;

/// The most extrusions one pattern becomes. A history of more steps than this is no longer one
/// a person edits.
const MAX_COPIES: usize = 200;
/// How far (radians) an angle may be from a full turn and still be one.
const FULL_TURN: f64 = 1e-9;

/// One extrusion of one copy, with the sketch it sweeps, whose id is the copy's own followed by
/// `/profile`.
pub(super) struct Copy {
    /// The copy and the seed it repeats, as the end of the ids of its rows.
    pub(super) key: String,
    pub(super) name: String,
    pub(super) sketch: Value,
    pub(super) entities: Vec<Value>,
    pub(super) extrude: Value,
    /// The parameters that set the copy's dimensions, as they set the seed's.
    pub(super) bound: Vec<String>,
}

/// Whether `operation` is a pattern of features that adjusts its copies.
fn adjusting(operation: &Value) -> bool {
    kind(operation) == Some("pattern")
        && operation
            .pointer("/value/seeds/method/kind")
            .and_then(Value::as_str)
            == Some("adjust")
}

/// The features a pattern names as its seeds, without checking that it can use them.
fn named_seeds(operation: &Value) -> impl Iterator<Item = &str> {
    operation
        .pointer("/value/seeds/features/picks/value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pick| pick.pointer("/target/value").and_then(Value::as_str))
}

fn operation_of<'p>(id: &str, plan: &'p Plan) -> Option<&'p Value> {
    plan.features.get(id)?.pointer("/definition/operation")
}

/// Whether a pattern leaves out some of its positions.
fn skips(operation: &Value) -> bool {
    operation
        .pointer("/value/instances/value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|instance| instance.get("change").and_then(kind) == Some("skipped"))
}

/// Whether feature `id` is a pattern that is projected one copy at a time, so no single row
/// stands for all of its copies.
pub(super) fn one_by_one(id: &str, plan: &Plan) -> bool {
    operation_of(id, plan).is_some_and(|operation| {
        adjusting(operation)
            && (skips(operation)
                || named_seeds(operation).any(|seed| differs(seed, plan).is_some()))
    })
}

/// The features whose input models the copies are measured in: an adjusting pattern of a seed
/// that ends at the next face, and a seed of one that ends at a face or plane.
pub(super) fn measured_inputs(plan: &Plan) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in &plan.order.members {
        let Some(operation) = operation_of(id, plan).filter(|operation| adjusting(operation)) else {
            continue;
        };
        for seed in named_seeds(operation) {
            let Some(extrude) =
                operation_of(seed, plan).filter(|seed| kind(seed) == Some("extrude"))
            else {
                continue;
            };
            for end in ["/value/span/start/kind", "/value/span/end/kind"] {
                match extrude.pointer(end).and_then(Value::as_str) {
                    Some("next") => out.insert(id.clone()),
                    Some("to_geometry" | "to_plane") => out.insert(seed.to_owned()),
                    _ => false,
                };
            }
        }
    }
    out
}

/// How a copy is placed: every point of the seed moved the same way.
#[derive(Debug, Clone, Copy)]
enum Move {
    Along(V3),
    About { origin: V3, axis: V3, angle: f64 },
}

impl Move {
    fn direction(self, v: V3) -> V3 {
        match self {
            Self::Along(_) => v,
            Self::About { axis, angle, .. } => {
                let (sine, cosine) = angle.sin_cos();
                add(
                    add(scale(v, cosine), scale(cross(axis, v), sine)),
                    scale(axis, dot(axis, v) * (1.0 - cosine)),
                )
            }
        }
    }

    fn point(self, p: V3) -> V3 {
        match self {
            Self::Along(by) => add(p, by),
            Self::About { origin, .. } => {
                add(origin, self.direction(add(p, scale(origin, -1.0))))
            }
        }
    }
}

/// The positions of one direction's instances: the index the source gives each, and how far
/// along the direction it lies. A symmetric direction alternates its sides, along it first.
fn run(value: &Value) -> Result<Vec<(i64, V3)>, String> {
    let direction = value
        .get("direction")
        .and_then(vector)
        .and_then(unit)
        .ok_or("its direction is malformed")?;
    if let Some(offsets) = value.get("offsets").and_then(Value::as_array) {
        return offsets
            .iter()
            .zip(0..)
            .map(|(offset, index)| {
                offset
                    .as_f64()
                    .filter(|offset| offset.is_finite())
                    .map(|offset| (index, scale(direction, offset)))
                    .ok_or_else(|| "its spacing is malformed".to_owned())
            })
            .collect();
    }
    let count = value
        .get("count")
        .and_then(Value::as_i64)
        .filter(|count| *count >= 1)
        .ok_or("its count is malformed")?;
    if count > MAX_COPIES as i64 {
        return Err(too_many());
    }
    let spacing = value.get("spacing").and_then(Value::as_f64).unwrap_or(0.0);
    if count > 1 && !(spacing.is_finite() && spacing != 0.0) {
        return Err("its spacing is zero or isn't known".to_owned());
    }
    let symmetric = value.get("symmetric").and_then(Value::as_bool) == Some(true);
    Ok((0..count)
        .map(|position| {
            let index = match (symmetric, position % 2) {
                (false, _) => position,
                (true, 0) => -(position / 2),
                (true, _) => position / 2 + 1,
            };
            (index, scale(direction, spacing * index as f64))
        })
        .collect())
}

fn too_many() -> String {
    format!("it would become more than {MAX_COPIES} separate steps")
}

/// The grid positions a linear layout leaves out.
fn omitted(layout: &Value) -> Result<BTreeSet<(i64, i64)>, String> {
    layout
        .get("omitted_instances")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|index| {
            let index = index
                .as_array()
                .map(|index| index.iter().map(Value::as_i64).collect::<Vec<_>>());
            match index.as_deref() {
                Some([Some(first)]) => Ok((*first, 0)),
                Some([Some(first), Some(second)]) => Ok((*first, *second)),
                _ => Err("a position it leaves out is malformed".to_owned()),
            }
        })
        .collect()
}

/// How each copy a projected layout adds to the seed is placed.
fn moves(layout: &Value) -> Result<Vec<Move>, String> {
    match kind(layout) {
        Some("linear" | "linear_offsets") => {
            let first = run(layout)?;
            let second = match layout.get("second").filter(|second| !second.is_null()) {
                Some(second) => run(second)?,
                None => vec![(0, [0.0; 3])],
            };
            if first.len().saturating_mul(second.len()) > MAX_COPIES {
                return Err(too_many());
            }
            let mut left_out = omitted(layout)?;
            if left_out.contains(&(0, 0)) {
                return Err("it leaves out the seed's own position".to_owned());
            }
            let mut out = Vec::new();
            for (i, along) in &first {
                for (j, across) in &second {
                    if (*i, *j) != (0, 0) && !left_out.remove(&(*i, *j)) {
                        out.push(Move::Along(add(*along, *across)));
                    }
                }
            }
            if left_out.is_empty() {
                Ok(out)
            } else {
                Err("it leaves out a position that it doesn't have".to_owned())
            }
        }
        Some("circular" | "circular_angles") => {
            let point = |key: &str| layout.get(key).and_then(vector);
            let origin = point("axis_origin").ok_or("its axis is malformed")?;
            let axis = point("axis_dir")
                .and_then(unit)
                .ok_or("its axis is malformed")?;
            let angles = if kind(layout) == Some("circular") {
                let count = layout
                    .get("count")
                    .and_then(Value::as_u64)
                    .filter(|count| *count >= 1)
                    .ok_or("its count is malformed")?;
                if count > MAX_COPIES as u64 {
                    return Err(too_many());
                }
                let turn = layout
                    .get("angle")
                    .and_then(Value::as_f64)
                    .filter(|angle| (angle - TAU).abs() <= FULL_TURN)
                    .ok_or("its angle is malformed")?;
                (0..count)
                    .map(|index| turn * index as f64 / count as f64)
                    .collect::<Vec<_>>()
            } else {
                layout
                    .get("angles")
                    .and_then(Value::as_array)
                    .ok_or("its angles are malformed")?
                    .iter()
                    .map(|angle| angle.as_f64().filter(|angle| angle.is_finite()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("its angles are malformed")?
            };
            if angles.len() > MAX_COPIES {
                return Err(too_many());
            }
            if angles.iter().any(|angle| angle.abs() >= TAU - FULL_TURN) {
                return Err(
                    "its last copy comes back to the seed, so how the copies share the turn isn't certain"
                        .to_owned(),
                );
            }
            Ok(angles
                .into_iter()
                .skip(1)
                .map(|angle| Move::About {
                    origin,
                    axis,
                    angle,
                })
                .collect())
        }
        _ => Err("it is neither rectangular nor circular".to_owned()),
    }
}

/// Where a sketch lies: its origin, normal, and first axis.
#[derive(Debug, Clone, Copy)]
struct Frame {
    origin: V3,
    normal: V3,
    u: V3,
}

impl Frame {
    fn read(sketch: &Value) -> Option<Self> {
        let frame = sketch.pointer("/placement/frame")?;
        let axis = |key: &str| frame.get(key).and_then(vector);
        Some(Self {
            origin: axis("origin")?,
            normal: axis("normal").and_then(unit)?,
            u: axis("u_axis").and_then(unit)?,
        })
    }

    fn moved(self, by: Move) -> Self {
        Self {
            origin: by.point(self.origin),
            normal: by.direction(self.normal),
            u: by.direction(self.u),
        }
    }

    fn row(self) -> Value {
        json!({"kind": "resolved", "frame": {"origin": xyz(self.origin),
            "normal": xyz(self.normal), "u_axis": xyz(self.u)}})
    }
}

/// A box in a sketch's coordinates.
type Outline = ([f64; 2], [f64; 2]);

/// A seed ready to be repeated.
struct Seed<'p> {
    id: &'p str,
    name: &'p str,
    sketch_id: String,
    sketch: Value,
    entities: Vec<Value>,
    /// The operands of its projected extrude row.
    extrude: Value,
    bound: Vec<String>,
    frame: Frame,
    /// Which way it travels along its sketch's normal.
    sense: f64,
    /// How far along the normal it starts.
    start: f64,
}

/// The sides of an extrusion's extent, and whether each runs along its travel or against it.
const SIDES: [(&str, f64); 3] = [
    ("/extent/side/termination", 1.0),
    ("/extent/first/termination", 1.0),
    ("/extent/second/termination", -1.0),
];

impl<'p> Seed<'p> {
    fn read(
        id: &'p str,
        pattern: &str,
        seeds: &[String],
        plan: &'p Plan,
        sketches: &Sketches<'_>,
        binder: &Binder<'_>,
    ) -> Result<Self, String> {
        let name = label(id, plan);
        let feature = plan
            .features
            .get(id)
            .ok_or_else(|| format!("its seed {name} is not stated"))?;
        if !matches!(super::suppressed(feature), Ok(None | Some(false))) {
            return Err(format!("its seed {name} may be suppressed"));
        }
        let operation = feature
            .pointer("/definition/operation")
            .unwrap_or(&Value::Null);
        if kind(operation) != Some("extrude") {
            return Err(differs(id, plan).unwrap_or_else(|| {
                format!(
                    "its seed {name} is not an extrusion, the only kind of step whose copies can be built one by one"
                )
            }));
        }
        let (operation, _) = super::ops::without_no_effect_options(operation);
        let output = operation.pointer("/value/output").unwrap_or(&Value::Null);
        if output.get("body").and_then(kind) != Some("solid") {
            return Err(format!("its seed {name} is not a solid extrusion"));
        }
        if cuts_outside(payload(&operation)) {
            return Err(format!("its seed {name} cuts what lies outside its profile"));
        }
        let boolean = output.get("boolean").unwrap_or(&Value::Null);
        let op = match (kind(boolean), boolean.get("op").and_then(kind)) {
            (Some("apply"), Some(op @ ("join" | "cut"))) => op.to_owned(),
            (Some("apply"), Some("intersect")) => {
                return Err(format!(
                    "its seed {name} keeps only what it shares with the model"
                ))
            }
            _ => return Err(format!("its seed {name} neither joins nor cuts")),
        };
        if boolean.get("targets").and_then(kind) == Some("selected")
            && !undisturbed(id, pattern, seeds, plan)
        {
            return Err(format!(
                "its seed {name} changes chosen bodies, and a step between it and the pattern may add another"
            ));
        }
        binder.take();
        let (row, _) = super::ops::project(&operation, id, plan, sketches, binder)
            .map_err(|reason| format!("its seed {name} isn't supported: {reason}"))?;
        let bound = binder.take();
        let mut extrude = payload(&row).clone();
        // A seed that starts the part is written as a new body. Its copies join that body.
        if let Some(fields) = extrude.as_object_mut() {
            fields.insert("op".to_owned(), json!(op));
        }
        let start = extrude.get("start").unwrap_or(&Value::Null);
        let start = match kind(start) {
            Some("profile_plane") => 0.0,
            Some("offset_profile_plane") => start
                .get("offset")
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("the start of its seed {name} is malformed"))?,
            _ => {
                return Err(format!(
                    "its seed {name} does not start at its sketch plane or at a distance from it"
                ))
            }
        };
        let sense = match extrude.get("direction").and_then(kind) {
            Some("profile_normal") => 1.0,
            Some("reversed_profile_normal") => -1.0,
            _ => return Err(format!("the direction of its seed {name} isn't known")),
        };
        for (path, _) in SIDES {
            if extrude
                .pointer(path)
                .is_some_and(|end| kind(end) == Some("through_all"))
                && op != "cut"
            {
                return Err(format!(
                    "its seed {name} runs through everything and is not a cut"
                ));
            }
        }
        let sketch_id = profile_sketch(&extrude)
            .ok_or_else(|| format!("the profile of its seed {name} is not a sketch"))?
            .to_owned();
        let (sketch, entities, _) = sketches
            .build(&sketch_id)
            .map_err(|reason| format!("the sketch of its seed {name} isn't supported: {reason}"))?;
        let frame = Frame::read(&sketch)
            .ok_or_else(|| format!("where the sketch of its seed {name} lies isn't known"))?;
        Ok(Self {
            id,
            name,
            sketch_id,
            sketch,
            entities,
            extrude,
            bound,
            frame,
            sense,
            start,
        })
    }

    fn ends_at(&self, limit: &str) -> bool {
        SIDES.iter().any(|(path, _)| {
            self.extrude
                .pointer(path)
                .is_some_and(|end| kind(end) == Some(limit))
        })
    }

    /// The box around the profile as `frame` places it, traveling along `side` of the seed's
    /// own direction.
    fn sweep(&self, frame: Frame, side: f64) -> Result<Sweep, String> {
        let ([u0, v0], [u1, v1]) = self.outline()?;
        let v_axis = cross(frame.normal, frame.u);
        let origin = add(frame.origin, scale(frame.normal, self.start));
        let at = |u: f64, v: f64| add(add(origin, scale(frame.u, u)), scale(v_axis, v));
        Ok(Sweep {
            corners: [at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)],
            travel: scale(frame.normal, self.sense * side),
        })
    }

    /// The box around the curves the profile uses, or around the whole sketch when the
    /// profile doesn't name them.
    fn outline(&self) -> Result<Outline, String> {
        let used = self.used_curves();
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for entity in &self.entities {
            let named = text(entity, "id");
            if entity.get("construction").and_then(Value::as_bool) == Some(true)
                || used
                    .as_ref()
                    .is_some_and(|used| !named.is_some_and(|id| used.contains(id)))
            {
                continue;
            }
            let geometry = entity.get("geometry").unwrap_or(&Value::Null);
            let number = |key: &str| geometry.get(key).and_then(Value::as_f64);
            let point = |key: &str| {
                let point = geometry.get(key)?;
                Some([point.get("u")?.as_f64()?, point.get("v")?.as_f64()?])
            };
            let (points, radius) = match kind(geometry) {
                Some("point") => continue,
                Some("line") => ([point("start"), point("end")], Some(0.0)),
                // The whole carrier holds an arc, however it is trimmed.
                Some("circle" | "arc") => ([point("center"); 2], number("radius")),
                Some("ellipse") => ([point("center"); 2], number("major_radius")),
                _ => ([None; 2], None),
            };
            for point in points {
                let (Some(point), Some(radius)) = (point, radius) else {
                    return Err(format!(
                        "the profile of its seed {} has a curve whose size can't be measured yet",
                        self.name
                    ));
                };
                for ((low, high), value) in low.iter_mut().zip(&mut high).zip(point) {
                    *low = low.min(value - radius);
                    *high = high.max(value + radius);
                }
            }
        }
        if low.iter().chain(&high).all(|value| value.is_finite()) {
            Ok((low, high))
        } else {
            Err(format!("the profile of its seed {} has no curves", self.name))
        }
    }

    /// The curves of the profile's outer loops, `None` when they aren't named.
    fn used_curves(&self) -> Option<BTreeSet<&str>> {
        let profile = self.extrude.pointer("/profile/value")?;
        let value = payload(profile);
        let loops = self.sketch.get("profiles")?.as_array()?;
        let ring = |ring: &'_ Value| -> Option<Vec<String>> {
            // A loop the source left unread is stored empty, and says nothing of its size.
            ring.as_array()
                .filter(|edges| !edges.is_empty())?
                .iter()
                .map(|edge| text(edge, "entity").map(str::to_owned))
                .collect()
        };
        let numbered = |index: &Value| ring(loops.get(usize::try_from(index.as_u64()?).ok()?)?);
        let names: Vec<Vec<String>> = match kind(profile)? {
            "sketch_profiles" => value
                .get("profiles")?
                .as_array()?
                .iter()
                .map(numbered)
                .collect::<Option<_>>()?,
            "sketch_regions" => value
                .get("regions")?
                .as_array()?
                .iter()
                .map(|region| match kind(region)? {
                    "loops" => numbered(region.get("outer")?),
                    "trimmed" => ring(region.get("outer_boundary")?),
                    _ => None,
                })
                .collect::<Option<_>>()?,
            _ => return None,
        };
        let names: BTreeSet<String> = names.into_iter().flatten().collect();
        // Name the sketch's own rows, so a curve that has no row leaves the whole sketch.
        let found: BTreeSet<&str> = self
            .entities
            .iter()
            .filter_map(|entity| text(entity, "id"))
            .filter(|id| names.contains(*id))
            .collect();
        (!found.is_empty() && found.len() == names.len()).then_some(found)
    }

    /// The seed's extrude row as copy `key` builds it in `frame`: its ends found from there.
    fn landed(
        &self,
        frame: Frame,
        before: Option<&Value>,
        plan: &Plan,
        steady: bool,
    ) -> Result<Value, String> {
        let mut extrude = self.extrude.clone();
        for (path, side) in SIDES {
            let Some(end) = self.extrude.pointer(path) else {
                continue;
            };
            if matches!(kind(end), Some("blind" | "through_all")) {
                continue;
            }
            // A taper widens or narrows the profile on its way, so the box around the sketch
            // is not what reaches the end.
            if self
                .extrude
                .pointer(&path.replace("/termination", "/draft"))
                .is_some_and(|draft| draft.as_f64() != Some(0.0))
            {
                return Err("it is tapered and ends where the model says".to_owned());
            }
            let distance = match kind(end) {
                Some("through_next") => {
                    let state = before
                        .ok_or("the model just before the pattern isn't stored in the file")?;
                    landing::first_face(state, &self.sweep(frame, side)?)?
                }
                Some("to_plane") => {
                    let plane = |key: &str| end.pointer(&format!("/plane/{key}")).and_then(vector);
                    let (Some(origin), Some(normal)) = (plane("origin"), plane("normal")) else {
                        return Err("the plane it ends at is malformed".to_owned());
                    };
                    let sweep = self.sweep(frame, side)?;
                    let distance = landing::plane(&sweep, origin, normal)?;
                    if text(end, "source") == Some("face_surface") {
                        landing::over_face(self.input(plan, steady)?, &sweep, distance)?;
                    }
                    distance
                }
                Some("to_shape" | "to_face") => {
                    if end
                        .get("offset")
                        .is_some_and(|offset| offset.as_f64() != Some(0.0))
                    {
                        return Err("it ends at a distance from a face".to_owned());
                    }
                    let target = end.get("target").or_else(|| end.get("face"));
                    let faces = target
                        .filter(|target| kind(target) == Some("historical"))
                        .and_then(|target| target.pointer("/value/faces"))
                        .and_then(Value::as_array)
                        .map(Vec::as_slice);
                    let Some([id]) = faces else {
                        return Err("it doesn't end at one face of the model before it".to_owned());
                    };
                    let id = id.as_str().ok_or("the face it ends at is malformed")?;
                    landing::face(self.input(plan, steady)?, id, &self.sweep(frame, side)?)?
                }
                _ => return Err("it has an end that can't be found again there".to_owned()),
            };
            if let Some(end) = extrude.pointer_mut(path) {
                *end = json!({"kind": "blind", "length": distance});
            }
        }
        Ok(extrude)
    }

    /// The model stored just before the seed, where nothing after it moved its faces.
    fn input<'a>(&self, plan: &'a Plan, steady: bool) -> Result<&'a Value, String> {
        if !steady {
            return Err(
                "a step between the seed and the pattern may have moved the face it ends at"
                    .to_owned(),
            );
        }
        plan.adjust_inputs
            .get(self.id)
            .ok_or_else(|| "the model just before the seed isn't stored in the file".to_owned())
    }
}

/// The sketch whose curves an extrude row sweeps, when it names them in a way a copy can.
fn profile_sketch(extrude: &Value) -> Option<&str> {
    let profile = extrude
        .get("profile")
        .filter(|profile| kind(profile) == Some("planar"))
        .map(payload)?;
    match kind(profile)? {
        "sketch" => payload(profile).as_str(),
        "sketch_profiles" | "sketch_entities" => text(payload(profile), "sketch"),
        "sketch_regions" => {
            let regions = payload(profile).get("regions")?.as_array()?;
            regions
                .iter()
                .all(|region| kind(region) != Some("unresolved"))
                .then(|| text(payload(profile), "sketch"))?
        }
        _ => None,
    }
}

/// Whether every step between seed `id` and the pattern leaves the faces the seed read where
/// they were: a sketch, a reference, a suppressed step, or another of the pattern's seeds,
/// which joins or cuts and so can trim a face but not move its plane.
fn undisturbed(id: &str, pattern: &str, seeds: &[String], plan: &Plan) -> bool {
    let (Some(from), Some(to)) = (plan.positions.get(id), plan.positions.get(pattern)) else {
        return false;
    };
    plan.positions
        .iter()
        .filter(|(_, position)| from < *position && *position < to)
        .all(|(other, _)| {
            seeds.contains(other)
                || plan
                    .features
                    .get(other)
                    .is_some_and(|step| matches!(super::suppressed(step), Ok(Some(true))))
                || matches!(
                    operation_of(other, plan).and_then(kind),
                    Some("sketch" | "spatial_sketch" | "datum")
                )
        })
}

/// `value` with every id of `names` replaced by the copy's.
fn renamed(value: &Value, names: &BTreeMap<&str, String>) -> Value {
    match value {
        Value::String(id) => names
            .get(id.as_str())
            .map_or_else(|| value.clone(), |name| json!(name)),
        Value::Array(rows) => rows.iter().map(|row| renamed(row, names)).collect(),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, field)| (key.clone(), renamed(field, names)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// The copies of adjusting pattern `feature`, in the order they are built, or `None` when the
/// pattern doesn't adjust, or when one pattern row says it all: every copy must be its seed
/// moved, and none is left out.
pub(super) fn copies(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<Option<Vec<Copy>>, String> {
    if !adjusting(operation) {
        return Ok(None);
    }
    let body = payload(operation);
    let ids = super::pattern::seed_features(body, feature, plan)?;
    if ids.iter().all(|id| differs(id, plan).is_none()) {
        if !skips(operation) {
            return Ok(None);
        }
        // Seeds that can't be copied one by one keep the pattern row, which lists the positions
        // it leaves out for the mapper to refuse.
        let copies = super::pattern::placed(body, feature, plan, sketches, binder)
            .and_then(|layout| build(&ids, &layout, feature, plan, sketches, binder))
            .ok();
        if copies.is_none() {
            binder.take();
        }
        return Ok(copies);
    }
    let layout = super::pattern::placed(body, feature, plan, sketches, binder)?;
    build(&ids, &layout, feature, plan, sketches, binder)
        .map(Some)
        .map_err(|reason| refusal(&reason))
}

fn build(
    ids: &[String],
    layout: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<Vec<Copy>, String> {
    let seeds = ids
        .iter()
        .map(|id| Seed::read(id, feature, ids, plan, sketches, binder))
        .collect::<Result<Vec<_>, _>>()?;
    let moves = moves(layout)?;
    if moves.is_empty() {
        return Err("it has no copies besides its seed".to_owned());
    }
    if moves.len().saturating_mul(seeds.len()) > MAX_COPIES {
        return Err(too_many());
    }
    // The face a copy meets next is read from the model before the pattern, so no copy may
    // change what another one meets.
    if seeds.iter().any(|seed| seed.ends_at("through_next")) {
        let mut placed: Vec<Sweep> = Vec::new();
        for by in &moves {
            for seed in &seeds {
                let sweep = seed.sweep(seed.frame.moved(*by), 1.0)?;
                if !placed.iter().all(|other| landing::apart(other, &sweep)) {
                    let reason = if placed
                        .iter()
                        .all(|other| parallel(other.travel, sweep.travel))
                    {
                        "its copies overlap, so one can change where another ends"
                    } else {
                        "its copies point different ways, so one can change where another ends"
                    };
                    return Err(reason.to_owned());
                }
                placed.push(sweep);
            }
        }
    }
    let before = plan.adjust_inputs.get(feature);
    let pattern_name = label(feature, plan);
    let mut out = Vec::new();
    for (index, by) in moves.iter().enumerate() {
        // The seed is the first instance, as the source counts them.
        let number = index + 2;
        for (order, seed) in seeds.iter().enumerate() {
            let seed_name = label(seed.id, plan);
            let steady = undisturbed(seed.id, feature, ids, plan);
            let frame = seed.frame.moved(*by);
            let extrude = seed
                .landed(frame, before, plan, steady)
                .map_err(|reason| format!("copy {number} of {seed_name} can't be placed: {reason}"))?;
            let key = format!("copy/{number}/{}", order + 1);
            let sketch_id = format!("{feature}/{key}/profile");
            let mut names: BTreeMap<&str, String> = seed
                .entities
                .iter()
                .filter_map(|entity| text(entity, "id"))
                .enumerate()
                .map(|(index, id)| (id, format!("{sketch_id}/{index}")))
                .collect();
            names.insert(&seed.sketch_id, sketch_id);
            let name = if seeds.len() == 1 {
                format!("{pattern_name} copy {number}")
            } else {
                format!("{pattern_name} copy {number} of {seed_name}")
            };
            let mut sketch = renamed(&seed.sketch, &names);
            if let Some(fields) = sketch.as_object_mut() {
                fields.insert("name".to_owned(), json!(format!("{name} profile")));
                fields.insert("placement".to_owned(), frame.row());
            }
            let mut extrude = extrude;
            if let Some(profile) = extrude.get_mut("profile") {
                *profile = renamed(profile, &names);
            }
            out.push(Copy {
                key,
                name,
                sketch,
                entities: seed
                    .entities
                    .iter()
                    .map(|entity| renamed(entity, &names))
                    .collect(),
                // A length measured here isn't the parameter's, even where they are equal.
                bound: if extrude.get("extent") == seed.extrude.get("extent") {
                    seed.bound.clone()
                } else {
                    Vec::new()
                },
                extrude: json!({"kind": "extrude", "value": extrude}),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::super::adjust::tests::{
        adjust, apply, at_origin, between, circular, lit, pattern, rectangular, resolved, xyz,
    };
    use super::super::landing::tests::{level, state};
    use super::super::tests::{
        blind, blind_to, bound, cut, design_only, design_with_parameters, extrude, feature,
        feature_id, length_parameter, new_body, sketch_id, square_sketch, SCOPE,
    };
    use super::super::{CODE_FEATURE, CODE_PATTERN_COPIES};
    use super::*;
    use crate::Report;
    use cadmpeg_ir::CadIr;

    /// A block, a pocket (feature 2) of its own 10 mm square sketch, and a pattern of it.
    fn design(seed: Value, operation: Value) -> CadIr {
        design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", seed),
                feature(3, "Pattern", operation),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2)],
            None,
        )
    }

    fn to(end: Value) -> Value {
        between(at_origin(), end)
    }

    fn through() -> Value {
        extrude(2, Some(to(json!({"kind": "through_all"}))), cut())
    }

    fn next() -> Value {
        extrude(2, Some(to(json!({"kind": "next"}))), cut())
    }

    fn to_plane(origin: V3, normal: V3) -> Value {
        let x = if normal[0] == 0.0 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let plane = resolved(
            json!({"origin": xyz(origin), "normal": xyz(normal), "x_axis": xyz(x)}),
        );
        extrude(
            2,
            Some(to(json!({"kind": "to_plane", "value": plane}))),
            cut(),
        )
    }

    fn projected(ir: &CadIr) -> (Value, Report) {
        let mut report = Report::default();
        let (model, _) = super::super::project(ir, &mut report).unwrap();
        (model, report)
    }

    fn refusals(report: &Report) -> Vec<String> {
        report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(CODE_FEATURE))
            .map(|loss| loss.detail.clone())
            .collect()
    }

    /// The copies of feature 3, with these models stored just before the features they name.
    fn measured(
        seed: Value,
        operation: Value,
        inputs: Vec<(u32, Value)>,
    ) -> Result<Vec<Copy>, String> {
        let design = serde_json::to_value(&design(seed, operation).design).unwrap();
        let mut plan = Plan::new(&design).unwrap();
        plan.adjust_inputs = inputs
            .into_iter()
            .map(|(id, state)| (feature_id(id), state))
            .collect();
        let operation = operation_of(&feature_id(3), &plan).unwrap();
        copies(
            operation,
            &feature_id(3),
            &plan,
            &Sketches::new(&design),
            &Binder::new(&design),
        )
        .map(Option::unwrap)
    }

    fn lengths(copies: &[Copy]) -> Vec<f64> {
        copies
            .iter()
            .map(|copy| {
                let end = &copy.extrude["value"]["extent"]["side"]["termination"];
                assert_eq!(end["kind"], "blind");
                end["length"].as_f64().unwrap()
            })
            .collect()
    }

    fn close(found: &[f64], wanted: &[f64]) {
        assert_eq!(found.len(), wanted.len(), "{found:?}");
        for (found, wanted) in found.iter().zip(wanted) {
            assert!((found - wanted).abs() < 1e-9, "{found} is not {wanted}");
        }
    }

    fn at(copy: &Copy, key: &str) -> V3 {
        vector(&copy.sketch["placement"]["frame"][key]).unwrap()
    }

    #[test]
    fn a_cut_through_everything_is_written_once_for_each_copy() {
        for layout in [rectangular(3), circular()] {
            let (model, report) = projected(&design(through(), pattern(adjust(), layout)));
            assert!(refusals(&report).is_empty(), "{:?}", refusals(&report));
            let rows = model["features"].as_array().unwrap();
            let kinds: Vec<_> = rows
                .iter()
                .map(|row| row["definition"]["value"]["kind"].as_str().unwrap())
                .collect();
            assert_eq!(
                kinds,
                ["sketch", "extrude", "sketch", "extrude", "sketch", "extrude", "sketch", "extrude"]
            );
            let last = &rows[7];
            assert_eq!(last["id"], json!(feature_id(3)));
            assert_eq!(last["name"], "Pattern");
            for (sketch, extrude) in [(4, 5), (6, 7)] {
                assert_eq!(rows[extrude]["dependencies"], json!([rows[sketch]["id"]]));
                let operands = &rows[extrude]["definition"]["value"]["value"];
                assert_eq!(operands["op"], "cut");
                assert_eq!(operands["extent"]["side"]["termination"]["kind"], "through_all");
                let carried = &rows[sketch]["definition"]["value"]["value"]["sketch"]["sketch"];
                assert_eq!(&operands["profile"]["value"]["value"], carried);
                assert_ne!(carried, &json!(sketch_id(2)));
            }
            let notes = report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some(CODE_PATTERN_COPIES))
                .count();
            assert_eq!(notes, 1);
        }
    }

    #[test]
    fn copies_lie_where_the_layout_puts_them() {
        let row = measured(through(), pattern(adjust(), rectangular(3)), Vec::new()).unwrap();
        let origins: Vec<V3> = row.iter().map(|copy| at(copy, "origin")).collect();
        assert_eq!(origins, [[20.0, 0.0, 0.0], [40.0, 0.0, 0.0]]);
        assert_eq!(at(&row[0], "u_axis"), [1.0, 0.0, 0.0]);

        let ring = measured(through(), pattern(adjust(), circular()), Vec::new()).unwrap();
        close(&at(&ring[0], "u_axis"), &[0.0, 1.0, 0.0]);
        close(&at(&ring[1], "u_axis"), &[-1.0, 0.0, 0.0]);
        close(&at(&ring[1], "normal"), &[0.0, 0.0, 1.0]);

        // Every copy has its own curves.
        let ids: BTreeSet<&str> = ring
            .iter()
            .flat_map(|copy| &copy.entities)
            .map(|entity| entity["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), 8);
        assert_eq!(ring[0].entities[0]["sketch"], ring[0].sketch["id"]);
    }

    #[test]
    fn a_position_the_pattern_leaves_out_has_no_copy() {
        let mut operation = pattern(adjust(), rectangular(3));
        operation["value"]["instances"]["value"] =
            json!([{"index": [1], "change": {"kind": "skipped"}}]);
        let copies = measured(through(), operation.clone(), Vec::new()).unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(at(&copies[0], "origin"), [40.0, 0.0, 0.0]);
        for (index, reason) in [(0, "seed's own position"), (7, "doesn't have")] {
            operation["value"]["instances"]["value"][0]["index"] = json!([index]);
            let refused = measured(through(), operation.clone(), Vec::new())
                .err()
                .unwrap();
            assert!(refused.contains(reason), "{refused}");
        }
    }

    #[test]
    fn two_seeds_are_copied_together_and_keep_their_own_parameters() {
        let mut both = pattern(adjust(), rectangular(3));
        both["value"]["seeds"]["features"]["picks"]["value"] = json!([
            {"target": {"kind": "feature_result", "value": feature_id(2)}},
            {"target": {"kind": "feature_result", "value": feature_id(3)}}]);
        let ir = design_with_parameters(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", through()),
                feature(3, "Boss", extrude(3, Some(blind_to(bound(1))), apply("join"))),
                feature(4, "Pattern", both),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2), square_sketch(3, 3)],
            None,
            vec![length_parameter(1, "Height", Some(3.0))],
        );
        let design = serde_json::to_value(&ir.design).unwrap();
        let plan = Plan::new(&design).unwrap();
        let copies = copies(
            operation_of(&feature_id(4), &plan).unwrap(),
            &feature_id(4),
            &plan,
            &Sketches::new(&design),
            &Binder::new(&design),
        )
        .unwrap()
        .unwrap();
        let names: Vec<&str> = copies.iter().map(|copy| copy.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Pattern copy 2 of Pocket",
                "Pattern copy 2 of Boss",
                "Pattern copy 3 of Pocket",
                "Pattern copy 3 of Boss",
            ]
        );
        for copy in copies.chunks(2) {
            assert!(copy[0].bound.is_empty());
            assert_eq!(copy[0].extrude["value"]["op"], "cut");
            assert_eq!(copy[1].bound, ["Height"]);
            assert_eq!(copy[1].extrude["value"]["op"], "join");
        }
    }

    #[test]
    fn a_seed_of_stated_length_is_copied_one_by_one_only_around_a_gap() {
        let seed = |boolean: Value| extrude(2, Some(blind(2.0)), boolean);
        let mut gap = pattern(adjust(), rectangular(4));
        gap["value"]["instances"]["value"] =
            json!([{"index": [2], "change": {"kind": "skipped"}}]);
        let copies = measured(seed(cut()), gap.clone(), Vec::new()).unwrap();
        close(&lengths(&copies), &[2.0, 2.0]);
        let origins: Vec<V3> = copies.iter().map(|copy| at(copy, "origin")).collect();
        assert_eq!(origins, [[20.0, 0.0, 0.0], [60.0, 0.0, 0.0]]);

        let last = |seed: Value, operation: Value| {
            let (model, _) = projected(&design(seed, operation));
            let rows = model["features"].as_array().unwrap();
            rows.last().unwrap()["definition"]["value"].clone()
        };
        assert_eq!(last(seed(cut()), gap.clone())["kind"], "extrude");
        // Without a gap it is one pattern, and so is a pattern whose copies are identical.
        let whole = pattern(adjust(), rectangular(4));
        assert_eq!(last(seed(cut()), whole)["kind"], "pattern");
        let mut identical = gap.clone();
        identical["value"]["seeds"]["method"] = json!({"kind": "identical"});
        assert_eq!(last(seed(cut()), identical)["kind"], "pattern");
        // A seed that makes its own body can't be copied one by one.
        let bodies = last(seed(new_body()), gap);
        assert_eq!(bodies["kind"], "pattern");
        assert_eq!(bodies["value"]["pattern"]["omitted_instances"], json!([[2]]));
    }

    #[test]
    fn a_copy_that_ends_at_a_plane_takes_its_distance_there() {
        let up = [0.0, 0.0, 1.0];
        for layout in [rectangular(3), circular()] {
            let copies = measured(
                to_plane([0.0, 0.0, 4.0], up),
                pattern(adjust(), layout.clone()),
                Vec::new(),
            )
            .unwrap();
            close(&lengths(&copies), &[4.0, 4.0]);
            let refused = measured(
                to_plane([0.0, 0.0, 4.0], [0.0, 0.6, 0.8]),
                pattern(adjust(), layout),
                Vec::new(),
            )
            .err()
            .unwrap();
            assert!(refused.contains("adjusting pattern"), "{refused}");
            assert!(refused.contains("copy 2 of Pocket"), "{refused}");
            assert!(refused.contains("isn't parallel"), "{refused}");
        }
    }

    #[test]
    fn a_copy_that_ends_at_the_next_face_stops_at_the_one_it_meets() {
        // The rectangular copies lie at x 20 to 30 and 40 to 50; the circular ones left of
        // x = 0, above and below y = 0.
        let steps = state(vec![
            level("near", 5.0, [-5.0, 35.0], [-5.0, 15.0]),
            level("far", 8.0, [35.0, 60.0], [-5.0, 15.0]),
        ]);
        let copies =
            measured(next(), pattern(adjust(), rectangular(3)), vec![(3, steps)]).unwrap();
        close(&lengths(&copies), &[5.0, 8.0]);

        let quarters = state(vec![
            level("above", 6.0, [-15.0, 0.0], [0.0, 15.0]),
            level("below", 9.0, [-15.0, 0.0], [-15.0, 0.0]),
        ]);
        let refused = measured(next(), pattern(adjust(), circular()), vec![(3, quarters)])
            .err()
            .unwrap();
        // The square touches the axis, so its copies share an edge.
        assert!(refused.contains("overlap"), "{refused}");
    }

    #[test]
    fn circular_copies_clear_of_each_other_meet_their_own_faces() {
        let mut layout = circular();
        layout["value"]["axis"]["resolved"]["origin"] = xyz([-10.0, 0.0, 0.0]);
        // A quarter turn about (-10, 0) puts the square at x -20 to -10 and y 10 to 20, and a
        // half turn at x -30 to -20 and y -10 to 0.
        let quarters = state(vec![
            level("above", 6.0, [-35.0, 15.0], [5.0, 35.0]),
            level("below", 9.0, [-35.0, 15.0], [-35.0, 5.0]),
        ]);
        let copies =
            measured(next(), pattern(adjust(), layout), vec![(3, quarters)]).unwrap();
        close(&lengths(&copies), &[6.0, 9.0]);
    }

    #[test]
    fn copies_whose_end_is_not_certain_are_refused_with_the_reason() {
        let layout = || pattern(adjust(), rectangular(3));
        let short = state(vec![level("near", 5.0, [-5.0, 35.0], [-5.0, 15.0])]);
        let mut tapered = next();
        tapered["value"]["draft"] = json!({"neutral": "origin", "end": lit(0.1),
            "holes": {"kind": "with_region"}});
        let joined = extrude(2, Some(to(json!({"kind": "through_all"}))), apply("join"));
        for (seed, inputs, reason) in [
            (next(), Vec::new(), "isn't stored in the file"),
            (next(), vec![(3, short.clone())], "copy 3 of Pocket"),
            (tapered, vec![(3, short)], "tapered"),
            (joined, Vec::new(), "is not a cut"),
        ] {
            let refused = measured(seed, layout(), inputs).err().unwrap();
            assert!(refused.contains("not supported yet"), "{refused}");
            assert!(refused.contains(reason), "{refused}");
        }
    }

    #[test]
    fn the_next_face_is_read_from_the_model_stored_just_before_the_pattern() {
        // A 1 mm square near the corner of the 10 mm example cube, and copies 3 mm apart.
        let (sketch, mut entities) = square_sketch(2, 2);
        for entity in &mut entities {
            let line = &mut entity["definition"]["value"]["value"];
            for end in ["start", "end"] {
                for axis in ["u", "v"] {
                    let value = line[end][axis].as_f64().unwrap();
                    line[end][axis] = json!(1.0 + value * 0.1);
                }
            }
        }
        let mut layout = rectangular(3);
        layout["value"]["first"]["run"]["spacing"]["value"]["pitch"] = lit(3.0);
        let ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(10.0)), new_body())),
                feature(2, "Pocket", next()),
                feature(3, "Pattern", pattern(adjust(), layout)),
            ],
            vec![square_sketch(1, 1), (sketch, entities)],
            None,
        );
        let geometry = serde_json::to_value(&ir.geometry).unwrap();
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["evaluations"] = json!([{
            "id": "test:design:evaluation#1", "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": feature_id(2)}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": geometry,
                "removed": [], "names": [], "owners": {}, "members": {},
                "instance_bodies": [], "poses": []}}
        }]);
        let (model, report) = projected(&crate::ir_wire::from_value(wire).unwrap());
        assert!(refusals(&report).is_empty(), "{:?}", refusals(&report));
        let rows = model["features"].as_array().unwrap();
        for index in [5, 7] {
            let end = &rows[index]["definition"]["value"]["value"]["extent"]["side"]["termination"];
            close(&[end["length"].as_f64().unwrap()], &[10.0]);
        }
    }

    #[test]
    fn a_symmetric_grid_places_its_copies_on_both_sides() {
        let layout = json!({"kind": "linear", "direction": xyz([2.0, 0.0, 0.0]),
            "spacing": 10.0, "count": 4, "symmetric": true,
            "second": {"direction": xyz([0.0, 1.0, 0.0]), "spacing": -3.0, "count": 2},
            "omitted_instances": [[-1, 1], [2, 0]]});
        let places: Vec<V3> = moves(&layout)
            .unwrap()
            .into_iter()
            .map(|by| by.point([0.0; 3]))
            .collect();
        // Along the first direction the copies are 0, 1, -1 and 2 steps from the seed.
        assert_eq!(
            places,
            [
                [0.0, -3.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, -3.0, 0.0],
                [-10.0, 0.0, 0.0],
                [20.0, -3.0, 0.0],
            ]
        );
    }

    #[test]
    fn layouts_that_become_too_many_steps_or_come_back_to_the_seed_are_refused() {
        let row = |count: u32| {
            json!({"kind": "linear", "direction": xyz([1.0, 0.0, 0.0]),
                "spacing": 1.0, "count": count})
        };
        assert_eq!(moves(&row(200)).unwrap().len(), 199);
        let mut grid = row(15);
        grid["second"] = row(15);
        for layout in [row(201), grid] {
            let refused = moves(&layout).err().unwrap();
            assert!(refused.contains("more than 200"), "{refused}");
        }
        let turn = json!({"kind": "circular_angles", "axis_origin": xyz([0.0; 3]),
            "axis_dir": xyz([0.0, 0.0, 1.0]), "angles": [0.0, TAU * 0.5, TAU]});
        let refused = moves(&turn).err().unwrap();
        assert!(refused.contains("comes back to the seed"), "{refused}");
    }

    #[test]
    fn a_seed_that_starts_away_from_its_sketch_measures_from_its_start() {
        let mut seed = to_plane([0.0, 0.0, 9.0], [0.0, 0.0, 1.0]);
        seed["value"]["origin"] = json!({"kind": "offset", "value": lit(2.0)});
        let copies = measured(seed, pattern(adjust(), rectangular(3)), Vec::new()).unwrap();
        close(&lengths(&copies), &[7.0, 7.0]);
        assert_eq!(
            copies[0].extrude["value"]["start"]["kind"],
            "offset_profile_plane"
        );
    }

    #[test]
    fn an_end_at_a_chosen_face_is_read_in_the_model_before_the_seed() {
        let steps = || {
            state(vec![
                level("near", 5.0, [-5.0, 35.0], [-5.0, 15.0]),
                level("far", 8.0, [35.0, 60.0], [-5.0, 15.0]),
            ])
        };
        let design = serde_json::to_value(
            &design(through(), pattern(adjust(), rectangular(3))).design,
        )
        .unwrap();
        let mut plan = Plan::new(&design).unwrap();
        plan.adjust_inputs.insert(feature_id(2), steps());
        let sketches = Sketches::new(&design);
        let binder = Binder::new(&design);
        let (id, consumer) = (feature_id(2), feature_id(3));
        let ids = std::slice::from_ref(&id);
        let mut seed = Seed::read(&id, &consumer, ids, &plan, &sketches, &binder).unwrap();
        seed.extrude["extent"]["side"]["termination"] = json!({"kind": "to_shape",
            "target": {"kind": "historical",
                "value": {"state": "synthetic", "faces": ["near"]}}});
        let there = |x: f64| seed.frame.moved(Move::Along([x, 0.0, 0.0]));
        let row = seed.landed(there(20.0), None, &plan, true).unwrap();
        assert_eq!(row["extent"]["side"]["termination"]["kind"], "blind");
        close(
            &[row["extent"]["side"]["termination"]["length"].as_f64().unwrap()],
            &[5.0],
        );
        // The chosen face ends before the third copy.
        let refused = seed.landed(there(40.0), None, &plan, true).unwrap_err();
        assert!(refused.contains("doesn't reach"), "{refused}");
        let refused = seed.landed(there(20.0), None, &plan, false).unwrap_err();
        assert!(refused.contains("may have moved the face"), "{refused}");
    }

    #[test]
    fn a_two_sided_seed_finds_each_end_on_its_own_side() {
        let plane = |z: f64| {
            to_plane([0.0, 0.0, z], [0.0, 0.0, 1.0])["value"]["span"]["end"].clone()
        };
        let two = |start: f64, end: f64| {
            let seed = extrude(2, Some(between(plane(start), plane(end))), cut());
            measured(seed, pattern(adjust(), rectangular(2)), Vec::new())
        };
        let copies = two(-3.0, 4.0).unwrap();
        assert_eq!(copies.len(), 1);
        let extent = &copies[0].extrude["value"]["extent"];
        for (side, length) in [("first", 4.0), ("second", 3.0)] {
            let end = &extent[side]["termination"];
            assert_eq!(end["kind"], "blind");
            close(&[end["length"].as_f64().unwrap()], &[length]);
        }
        let refused = two(3.0, 4.0).err().unwrap();
        assert!(refused.contains("isn't ahead"), "{refused}");
    }

    #[test]
    fn a_step_that_may_change_the_model_disturbs_the_seed_unless_it_is_suppressed() {
        let steady = |between: Value| {
            let ir = design_only(
                vec![
                    feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                    feature(2, "Pocket", through()),
                    between,
                    feature(4, "Pattern", pattern(adjust(), rectangular(2))),
                ],
                vec![square_sketch(1, 1), square_sketch(2, 2)],
                None,
            );
            let design = serde_json::to_value(&ir.design).unwrap();
            let plan = Plan::new(&design).unwrap();
            undisturbed(&feature_id(2), &feature_id(4), &[feature_id(2)], &plan)
        };
        let step = || feature(3, "Cut", extrude(1, Some(blind(1.0)), cut()));
        assert!(!steady(step()));
        let mut off = step();
        off["suppressed"] = json!({"kind": "literal", "value": true});
        assert!(steady(off));
        assert!(steady(feature(
            3,
            "Section",
            json!({"kind": "sketch", "value": sketch_id(2)})
        )));
    }

    #[test]
    fn a_pattern_of_a_pattern_built_copy_by_copy_is_refused() {
        let mut again = pattern(json!({"kind": "identical"}), rectangular(2));
        again["value"]["seeds"]["features"]["picks"]["value"][0]["target"]["value"] =
            json!(feature_id(3));
        let ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", through()),
                feature(3, "Pattern", pattern(adjust(), rectangular(3))),
                feature(4, "Again", again),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2)],
            None,
        );
        let (_, report) = projected(&ir);
        let refused = refusals(&report);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(
            refused[0].contains("Pattern is an adjusting pattern"),
            "{refused:?}"
        );
    }
}
