//! How a step moved or copied whole bodies, as the states stored around it show.
//!
//! A body keeps the identities of its vertices and faces when it moves, so its vertices before
//! and after the step pair up and state the motion. A copy gets identities of its own: it is
//! paired with its source by the stated motion, which has to take every vertex and surface of
//! exactly one source to those of the copy.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::math::{Point3, Vector3};
use serde_json::Value;

use super::StateIndex;
use crate::design_history::motion::Motion;

/// How far (mm) a moved vertex or surface may be from where the motion takes it.
const NEAR: f64 = 1e-6;
/// How far from parallel two unit directions may be.
const ALIGNED: f64 = 1e-6;
/// The most copies one step is read for.
const MOST_COPIES: usize = 256;
/// The most faces of one body whose surfaces are compared without identities.
const MOST_FACES: usize = 5_000;

const NO_SHAPE: &str = "a stored state does not state the whole shape of its body";

/// A body a step added as a moved copy of another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyCopy {
    /// Which of the asked sources it is a copy of.
    pub source: usize,
    /// How often the motion was applied to it, from 1.
    pub times: u32,
    /// The copy's id in the state after the step.
    pub body: String,
    /// The copy's name, when the state gives it one.
    pub name: Option<String>,
}

/// What places a surface, with the sizes that stay as they are when it moves.
#[derive(Clone, Debug, PartialEq)]
struct Carrier {
    /// The kind of surface, or an empty text when it is not stated.
    kind: String,
    at: Option<[f64; 3]>,
    along: Option<[f64; 3]>,
    sizes: Vec<f64>,
}

impl Carrier {
    fn moved(&self, motion: &Motion) -> Self {
        Self {
            kind: self.kind.clone(),
            at: self.at.map(|at| motion.point(at)),
            along: self.along.map(|along| motion.direction(along)),
            sizes: self.sizes.clone(),
        }
    }

    /// Whether both are the same surface. A plane may be stated from any point on it and a
    /// cylinder from any point on its axis. Of a free-form surface only the kind is compared:
    /// the vertices place it.
    fn same(&self, other: &Self) -> bool {
        if self.kind != other.kind
            || self.sizes.len() != other.sizes.len()
            || self
                .sizes
                .iter()
                .zip(&other.sizes)
                .any(|(a, b)| (a - b).abs() > NEAR)
        {
            return false;
        }
        let parallel = match (self.along, other.along) {
            (Some(a), Some(b)) => {
                let along = dot(a, b);
                // The two ends of a cone's axis are not alike.
                (along > 0.0 || self.kind != "cone") && 1.0 - along.abs() <= ALIGNED * ALIGNED
            }
            (None, None) => true,
            _ => false,
        };
        if !parallel {
            return false;
        }
        let (Some(a), Some(b)) = (self.at, other.at) else {
            return self.at.is_none() && other.at.is_none();
        };
        let ([ax, ay, az], [bx, by, bz]) = (a, b);
        let off = [bx - ax, by - ay, bz - az];
        let along = self.along.map_or(0.0, |along| dot(off, along));
        match self.kind.as_str() {
            "plane" => along.abs() <= NEAR,
            "cylinder" => (dot(off, off) - along * along).max(0.0).sqrt() <= NEAR,
            _ => dot(off, off).sqrt() <= NEAR,
        }
    }
}

/// The vertices and the surfaces of one body, in the place its state gives it.
#[derive(Clone)]
struct Shape {
    vertices: BTreeMap<String, [f64; 3]>,
    /// By face id.
    surfaces: BTreeMap<String, Carrier>,
}

impl Shape {
    /// The shape of `body`; `None` when `topology` does not hold it whole.
    fn of(topology: &Topology, body: &str) -> Option<Self> {
        let row = topology.bodies.iter().find(|row| row.id.as_str() == body)?;
        let placed = row
            .transform
            .unwrap_or_else(cadmpeg_ir::transform::Transform::identity);
        let held = super::faces(topology, body);
        if held.is_empty() {
            return None;
        }
        let mut loops = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for ring in &topology.loops {
            if held.contains(ring.face.as_str()) {
                loops.insert(ring.id.as_str());
                ids.extend(ring.vertices().map(|vertex| vertex.as_str()));
            }
        }
        let edges: BTreeSet<&str> = topology
            .coedges
            .iter()
            .filter(|coedge| loops.contains(coedge.owner_loop.as_str()))
            .map(|coedge| coedge.edge.as_str())
            .collect();
        let mut found = 0_usize;
        for edge in &topology.edges {
            if edges.contains(edge.id.as_str()) {
                found += 1;
                ids.extend(edge.vertices().map(|vertex| vertex.as_str()));
            }
        }
        if found != edges.len() {
            return None;
        }
        let points: BTreeMap<&str, [f64; 3]> = topology
            .points
            .iter()
            .filter_map(|point| {
                let at = placed.apply_point(point.position().get())?.get();
                Some((point.id.as_str(), [at.x, at.y, at.z]))
            })
            .collect();
        let vertices: BTreeMap<String, [f64; 3]> = topology
            .vertices
            .iter()
            .filter(|vertex| ids.contains(vertex.id.as_str()))
            .map(|vertex| {
                let at = points.get(vertex.point.as_str())?;
                Some((vertex.id.as_str().to_owned(), *at))
            })
            .collect::<Option<_>>()?;
        if vertices.is_empty() || vertices.len() != ids.len() {
            return None;
        }
        let stated: BTreeMap<&str, _> = topology
            .surfaces
            .iter()
            .map(|surface| (surface.id.as_str(), surface))
            .collect();
        let surfaces = topology
            .faces
            .iter()
            .filter(|face| held.contains(face.id.as_str()))
            .map(|face| {
                let surface = stated.get(face.surface.as_str())?;
                let row = match surface.geometry.solved() {
                    Some(solved) => serde_json::to_value(solved).ok()?,
                    None => Value::Null,
                };
                Some((face.id.as_str().to_owned(), carrier(&row, &placed)?))
            })
            .collect::<Option<_>>()?;
        Some(Self { vertices, surfaces })
    }

    fn moved(&self, motion: &Motion) -> Self {
        let vertices = self.vertices.iter();
        let surfaces = self.surfaces.iter();
        Self {
            vertices: vertices
                .map(|(id, at)| (id.clone(), motion.point(*at)))
                .collect(),
            surfaces: surfaces
                .map(|(id, surface)| (id.clone(), surface.moved(motion)))
                .collect(),
        }
    }

    /// Whether `other` is this shape in this place, with the identities of its own.
    fn stands_as(&self, other: &Self) -> bool {
        self.vertices.len() == other.vertices.len()
            && self.surfaces.len() == other.surfaces.len()
            && self.vertices.iter().all(|(id, at)| {
                other
                    .vertices
                    .get(id)
                    .is_some_and(|other| near(*at, *other))
            })
            && self.surfaces.iter().all(|(id, surface)| {
                other
                    .surfaces
                    .get(id)
                    .is_some_and(|other| surface.same(other))
            })
    }

    /// Whether `other` is this shape in this place, whatever the identities.
    fn fits(&self, other: &Self) -> bool {
        self.vertices.len() == other.vertices.len()
            && self.surfaces.len() == other.surfaces.len()
            && self.surfaces.len() <= MOST_FACES
            && same_points(&self.vertices, &other.vertices)
            && {
                let mut left: Vec<&Carrier> = other.surfaces.values().collect();
                self.surfaces.values().all(|surface| {
                    let at = left.iter().position(|other| surface.same(other));
                    at.map(|at| left.swap_remove(at)).is_some()
                })
            }
    }
}

/// Whether both hold the same points, each one once.
fn same_points(a: &BTreeMap<String, [f64; 3]>, b: &BTreeMap<String, [f64; 3]>) -> bool {
    // Points are looked up by the cube of space they are in, and by the ones beside it that a
    // point this near to its side could be in as well.
    const CELL: f64 = 1e-3;
    let cell = |at: [f64; 3]| at.map(|n| (n / CELL).floor() as i64);
    let mut cells: BTreeMap<[i64; 3], Vec<[f64; 3]>> = BTreeMap::new();
    for at in b.values() {
        cells.entry(cell(*at)).or_default().push(*at);
    }
    a.values().all(|at| {
        let [lx, ly, lz] = cell(at.map(|n| n - NEAR));
        let [hx, hy, hz] = cell(at.map(|n| n + NEAR));
        let beside: BTreeSet<[i64; 3]> = [lx, hx]
            .into_iter()
            .flat_map(|x| [ly, hy].map(|y| (x, y)))
            .flat_map(|(x, y)| [lz, hz].map(|z| [x, y, z]))
            .collect();
        beside.iter().any(|key| {
            let Some(held) = cells.get_mut(key) else {
                return false;
            };
            let found = held.iter().position(|other| near(*at, *other));
            found.map(|found| held.swap_remove(found)).is_some()
        })
    })
}

/// What places the surface `row` states, once its body's own placement is applied.
fn carrier(row: &Value, placed: &cadmpeg_ir::transform::Transform) -> Option<Carrier> {
    let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
    let mut out = Carrier {
        kind: kind.to_owned(),
        at: None,
        along: None,
        sizes: Vec::new(),
    };
    let (at, along, sizes): (_, Option<&str>, &[&str]) = match kind {
        "plane" => ("origin", Some("normal"), &[]),
        "cylinder" => ("origin", Some("axis"), &["radius"]),
        "cone" => ("origin", Some("axis"), &["radius", "ratio", "half_angle"]),
        // A sphere's axis only says how its parameters run.
        "sphere" => ("center", None, &["radius"]),
        "torus" => ("center", Some("axis"), &["major_radius", "minor_radius"]),
        _ => return Some(out),
    };
    let triple = |key: &str| {
        let value = row.get(key)?;
        Some([
            value.get("x")?.as_f64()?,
            value.get("y")?.as_f64()?,
            value.get("z")?.as_f64()?,
        ])
    };
    let [x, y, z] = triple(at)?;
    let at = placed.apply_point(Point3::new(x, y, z))?.get();
    out.at = Some([at.x, at.y, at.z]);
    if let Some(along) = along {
        let [x, y, z] = triple(along)?;
        let along = placed.apply_vector(Vector3::new(x, y, z))?.get();
        let length = along.x.hypot(along.y).hypot(along.z);
        if !length.is_finite() || length == 0.0 {
            return None;
        }
        out.along = Some([along.x, along.y, along.z].map(|n| n / length));
    }
    out.sizes = sizes
        .iter()
        .map(|key| row.get(*key)?.as_f64())
        .collect::<Option<_>>()?;
    Some(out)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    ax * bx + ay * by + az * bz
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    (ax - bx).hypot(ay - by).hypot(az - bz) <= NEAR
}

impl StateIndex<'_> {
    /// How `feature` moved `body`, by the states stored right before and right after it: the
    /// one motion that takes every vertex and surface of the body to its new place, or `stated`
    /// when the source states the motion's result, which then has to do so. Why there is none,
    /// else.
    pub fn body_motion(
        &self,
        feature: &str,
        body: &str,
        stated: Option<&Motion>,
    ) -> Result<Motion, String> {
        let (before, after) = self.shapes_around(feature, body)?;
        if !before.vertices.keys().eq(after.vertices.keys())
            || !before.surfaces.keys().eq(after.surfaces.keys())
        {
            return Err("its body does not keep its vertices and faces across the step".into());
        }
        let motion = match stated {
            Some(motion) => motion.clone(),
            None => {
                let pairs: Vec<_> = before
                    .vertices
                    .values()
                    .copied()
                    .zip(after.vertices.values().copied())
                    .collect();
                Motion::between(&pairs, NEAR)
                    .ok_or("the vertices of its body do not state one motion")?
            }
        };
        if !before.moved(&motion).stands_as(&after) {
            return Err("the motion does not take its whole body to its stored place".into());
        }
        // A step that is there to move the body and shows no motion proves nothing.
        if motion.same(&Motion::none()) {
            return Err("the stored states show its body in the same place".into());
        }
        Ok(motion)
    }

    /// `body` right before `feature` and right after it.
    fn shapes_around(&self, feature: &str, body: &str) -> Result<(Shape, Shape), String> {
        let (before, after) = self.around_step(feature)?;
        let shape = |topology: &Topology| Shape::of(topology, body).ok_or(NO_SHAPE);
        Ok((shape(before.records())?, shape(after.records())?))
    }

    /// The bodies `feature` added as copies of `sources`, `count` of each: copy `n` of a source
    /// is the source moved `n` times by `motion`. Each new body has to be one of these copies
    /// and each copy one new body, by all of their vertices and surfaces. Two equal copies in
    /// one place can't be told apart, so they are refused. In the order of the sources, and of
    /// the copies of each.
    pub fn body_copies(
        &self,
        feature: &str,
        sources: &[&str],
        motion: &Motion,
        count: u32,
    ) -> Result<Vec<BodyCopy>, String> {
        let expected = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(sources.len()))
            .filter(|expected| (1..=MOST_COPIES).contains(expected))
            .ok_or_else(|| format!("only up to {MOST_COPIES} copies are read"))?;
        let (before, after) = self.around_step(feature)?;
        let (before, after) = (before.records(), after.records());
        let held: BTreeSet<&str> = before.bodies.iter().map(|row| row.id.as_str()).collect();
        let left: BTreeSet<&str> = after.bodies.iter().map(|row| row.id.as_str()).collect();
        if !held.is_subset(&left) {
            return Err("a body vanished across the step".into());
        }
        let made: Vec<_> = after
            .bodies
            .iter()
            .filter(|row| !held.contains(row.id.as_str()))
            .collect();
        if made.len() != expected {
            return Err(format!(
                "the stored states show {} new bodies, and it states {expected} copies",
                made.len()
            ));
        }
        let mut wanted = Vec::new();
        for (source, body) in sources.iter().enumerate() {
            let shape = Shape::of(before, body).ok_or(NO_SHAPE)?;
            if !Shape::of(after, body).is_some_and(|after| shape.stands_as(&after)) {
                return Err("a copied body does not stay where it was".into());
            }
            let mut moved = shape;
            for times in 1..=count {
                moved = moved.moved(motion);
                wanted.push((source, times, moved.clone()));
            }
        }
        let made: Vec<_> = made
            .into_iter()
            .map(|row| Some((row, Shape::of(after, row.id.as_str())?)))
            .collect::<Option<_>>()
            .ok_or(NO_SHAPE)?;
        let mut taken = BTreeSet::new();
        let mut found = Vec::new();
        for (source, times, shape) in &wanted {
            let mut fitting = made
                .iter()
                .enumerate()
                .filter(|(_, (_, other))| shape.fits(other));
            let (at, (row, _)) = fitting
                .next()
                .ok_or("a stored body is not where its motion takes the copy")?;
            // The same new body for two copies means that two copies are in one place.
            if fitting.next().is_some() || !taken.insert(at) {
                return Err(
                    "two equal copies are in the same place, so they can't be told apart".into(),
                );
            }
            found.push(BodyCopy {
                source: *source,
                times: *times,
                body: row.id.as_str().to_owned(),
                name: row.name.clone(),
            });
        }
        Ok(found)
    }
}
