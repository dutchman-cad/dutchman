//! What a pattern of faces changed in the stored shape, face by face.
//!
//! A pattern whose copies meet other faces does more than add one face for each it copies: it
//! trims and splits the faces the copies cross, and takes away those inside a copy. The stored
//! shape still shows that whole cuts and joins were copied when every new face is accounted for:
//!
//! - each face those steps made has a new face at each copy's place, on the same surface, with the
//!   material on the same side, that reaches every corner of the copied face;
//! - every other new face lies on a surface of the same body from before, so it is an old face
//!   with a new outline;
//! - every face that is gone, and has no such new outline, lies inside the space of one copy.
//!
//! What a copy of the steps would do beyond these faces does not show here. The writer therefore
//! keeps such a pattern only when a replay up to it makes the bodies stored right after it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Sense};
use serde_json::Value;

use super::measures::{Carrier, Motion};
use super::StateIndex;
use crate::design_history::json::vector;

/// Most faces of a stored shape that are compared.
const FACES: usize = 20_000;
/// Most faces one step may add or take away.
const CHANGED: usize = 4096;
/// Most copies of faces that are looked for.
const COPIES: usize = 4096;
/// Most corners the faces that changed, or the copies looked for, may have together.
const CORNERS: usize = 10_000;
/// How many points of a round edge stand for it in the space of a copy. They lie on the edge, so
/// that space is never larger than what the copy reaches.
const ROUND: u32 = 32;
/// Most points of round edges one face may have.
const RIM: usize = 330_000;
/// How far apart, in millimeters, two corners may be stored and still be one. The points where
/// curved faces meet are only as good as the curves the source keeps for them.
const CORNER: f64 = 1e-4;
/// How far, in each component, two outward directions may differ.
const DIRECTION: f64 = 1e-6;

pub(in crate::design_history) const NO_SHAPES: &str =
    "the stored shapes around it, or around the steps that made its picked faces, are missing or have faces that can't be compared";
pub(in crate::design_history) const TOO_MANY: &str =
    "it copies more faces, or faces with more corners, than are compared with the stored shape";
pub(in crate::design_history) const NO_COPIES: &str = "it makes no copies";
pub(in crate::design_history) const MISSING: &str =
    "the stored shape lacks a whole copy of some face that the repeated steps made";
pub(in crate::design_history) const EXTRA: &str =
    "the stored shape has a new face that is no copy of a face the repeated steps made";
pub(in crate::design_history) const GONE: &str =
    "the stored shape has lost a face that is not inside a copy of the repeated steps";

/// On which side of its surface a face has its material.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    /// The outward direction of a plane.
    Out([f64; 3]),
    /// Whether a round face runs against its surface.
    Against(bool),
}

/// A face of a stored shape as far as copies are compared.
#[derive(Clone, Debug)]
pub(in crate::design_history) struct Patch {
    surface: Carrier,
    side: Side,
    body: String,
    /// Where its edges meet, each point once.
    corners: Vec<[f64; 3]>,
    /// Points along its round edges, which reach past the corners.
    rim: Vec<[f64; 3]>,
}

fn near(a: [f64; 3], b: [f64; 3], by: f64) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

impl Patch {
    fn moved(&self, motion: &Motion) -> Self {
        Self {
            surface: self.surface.moved(motion),
            side: match self.side {
                Side::Out(out) => Side::Out(motion.turn(out)),
                against @ Side::Against(_) => against,
            },
            body: self.body.clone(),
            corners: self.corners.iter().map(|at| motion.point(*at)).collect(),
            rim: self.rim.iter().map(|at| motion.point(*at)).collect(),
        }
    }

    /// Whether both lie on one surface with the material on one side.
    fn alike(&self, other: &Self) -> bool {
        self.surface.same(&other.surface)
            && match (self.side, other.side) {
                (Side::Out(a), Side::Out(b)) => near(a, b, DIRECTION),
                (Side::Against(a), Side::Against(b)) => a == b,
                _ => false,
            }
    }

    /// Whether every corner of `other` is a corner of this face.
    fn reaches(&self, other: &Self) -> bool {
        other
            .corners
            .iter()
            .all(|at| self.corners.iter().any(|own| near(*own, *at, CORNER)))
    }

    /// Whether this is `old` with another outline.
    fn recuts(&self, old: &Self) -> bool {
        self.body == old.body && self.alike(old)
    }

    /// The points its outline is known to reach.
    fn reach(&self) -> impl Iterator<Item = &[f64; 3]> {
        self.corners.iter().chain(&self.rim)
    }
}

/// How the faces of the stored shape changed at one step.
pub(in crate::design_history) struct Changed {
    /// The new faces, by id, and whether each is an old face with a new outline.
    pub(in crate::design_history) added: BTreeMap<String, (Patch, bool)>,
    /// The faces that are gone and that no new face is on the surface of.
    gone: Vec<Patch>,
}

/// The steps whose faces a pattern picked, and what the pattern did to the stored shape.
pub(in crate::design_history) struct Copied {
    /// The cuts, holes and joins, in timeline order.
    pub(in crate::design_history) makers: Vec<String>,
    /// The faces each of them made, picked or not.
    pub(in crate::design_history) made: Vec<Vec<Patch>>,
    pub(in crate::design_history) changed: Changed,
}

impl Copied {
    /// Whether the stored shape shows a whole copy of these steps at each place `motions` gives,
    /// and nothing that is not due to one. The error says what is missing.
    pub(in crate::design_history) fn shown(&self, motions: &[Motion]) -> Result<(), &'static str> {
        let made = self.made.iter().map(Vec::len).sum::<usize>();
        let copies = made.saturating_mul(motions.len());
        let corners = self.made.iter().flatten().map(|face| face.corners.len());
        let corners = corners.sum::<usize>().checked_mul(motions.len());
        if copies == 0 {
            return Err(NO_COPIES);
        }
        if copies > COPIES || corners.is_none_or(|corners| corners > CORNERS) {
            return Err(TOO_MANY);
        }
        if copies > self.changed.added.len() {
            return Err(MISSING);
        }
        let mut free: Vec<&(Patch, bool)> = self.changed.added.values().collect();
        let mut spaces = Vec::new();
        for motion in motions {
            for faces in &self.made {
                let faces: Vec<Patch> = faces.iter().map(|face| face.moved(motion)).collect();
                for face in &faces {
                    // On the body of the face it copies: another one it runs into is not the
                    // body these steps changed.
                    let whole = |(new, _): &&(Patch, bool)| new.recuts(face) && new.reaches(face);
                    // One with the same corners first: a larger one can be the copy of another.
                    let at = free
                        .iter()
                        .position(|new| whole(new) && face.reaches(&new.0))
                        .or_else(|| free.iter().position(whole))
                        .ok_or(MISSING)?;
                    free.swap_remove(at);
                }
                spaces.push(space(&faces));
            }
        }
        if free.iter().any(|(_, recut)| !recut) {
            return Err(EXTRA);
        }
        let inside = |face: &Patch| {
            spaces.iter().any(|(low, high)| {
                face.reach().all(|at| {
                    at.iter()
                        .zip(low.iter().zip(high))
                        .all(|(at, (low, high))| *at >= low - CORNER && *at <= high + CORNER)
                })
            })
        };
        if !self.changed.gone.iter().all(inside) {
            return Err(GONE);
        }
        Ok(())
    }
}

/// The lowest and the highest corner of the box around the outlines of `faces`.
fn space(faces: &[Patch]) -> ([f64; 3], [f64; 3]) {
    faces.iter().flat_map(Patch::reach).fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |([a, b, c], [d, e, f]), [x, y, z]| {
            (
                [a.min(*x), b.min(*y), c.min(*z)],
                [d.max(*x), e.max(*y), f.max(*z)],
            )
        },
    )
}

/// The faces of `records` that can be read, by id, with their corners where `corners` wants
/// them. `None` when a body with faces is placed by a transform of its own, or when there are
/// more of these corners than are compared.
fn patches(
    records: &Topology,
    corners: impl Fn(&str) -> bool,
) -> Option<BTreeMap<String, Option<Patch>>> {
    if records.faces.len() > FACES
        || records.bodies.iter().any(|body| {
            body.transform
                .is_some_and(|placed| placed != cadmpeg_ir::transform::Transform::identity())
        })
    {
        return None;
    }
    let regions: BTreeMap<&str, &str> = records
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.body.as_str()))
        .collect();
    let bodies: BTreeMap<&str, &str> = records
        .shells
        .iter()
        .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
        .collect();
    let surfaces: BTreeMap<&str, _> = records
        .surfaces
        .iter()
        .filter_map(|surface| Some((surface.id.as_str(), surface.geometry.solved()?)))
        .collect();
    let loops: BTreeMap<&str, _> = records
        .loops
        .iter()
        .map(|ring| (ring.id.as_str(), ring))
        .collect();
    let edges: BTreeMap<&str, _> = records
        .edges
        .iter()
        .map(|edge| (edge.id.as_str(), edge))
        .collect();
    let coedges: BTreeMap<&str, &str> = records
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge.edge.as_str()))
        .collect();
    let points: BTreeMap<&str, [f64; 3]> = records
        .points
        .iter()
        .map(|point| {
            let at = point.position().get();
            (point.id.as_str(), [at.x, at.y, at.z])
        })
        .collect();
    let vertices: BTreeMap<&str, [f64; 3]> = records
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.as_str(), *points.get(vertex.point.as_str())?)))
        .collect();
    // Only circles: another curve can hold any number of points, and none of them is used.
    let circles: BTreeMap<&str, _> = records
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Circle(_))
            )
        })
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect();
    type Points = Vec<[f64; 3]>;
    let outline = |loops_of: &FaceLoops| -> Option<(Points, Points)> {
        if !matches!(
            loops_of,
            FaceLoops::Unspecified { .. } | FaceLoops::Classified { .. }
        ) {
            return None;
        }
        let mut met = BTreeSet::new();
        let (mut found, mut rim) = (Vec::new(), Vec::new());
        for id in loops_of.stated() {
            for id in loops.get(id.as_str())?.coedges() {
                let edge = edges.get(coedges.get(id.as_str())?)?;
                for vertex in edge.vertices() {
                    if met.insert(vertex.as_str()) {
                        found.push(*vertices.get(vertex.as_str())?);
                    }
                }
                let edge = serde_json::to_value(edge).ok()?;
                let curve = edge.pointer("/carrier/curve").and_then(Value::as_str);
                if let Some(curve) = curve.and_then(|id| circles.get(id)) {
                    rim.extend(round(&serde_json::to_value(curve).ok()?, &edge));
                }
                if found.len() > CORNERS || rim.len() > RIM {
                    return None;
                }
            }
        }
        // Without a corner nothing says how far the face reaches.
        (!found.is_empty()).then_some((found, rim))
    };
    let read = |face: &cadmpeg_ir::topology::Face| -> Option<Patch> {
        let surface = Carrier::of(surfaces.get(face.surface.as_str())?)?;
        let reversed = face.sense == Sense::Reversed;
        let side = match &surface {
            Carrier::Plane(normal, _) if reversed => Side::Out(normal.map(|v| -v)),
            Carrier::Plane(normal, _) => Side::Out(*normal),
            _ => Side::Against(reversed),
        };
        let (corners, rim) = if corners(face.id.as_str()) {
            outline(&face.loops)?
        } else {
            (Vec::new(), Vec::new())
        };
        Some(Patch {
            surface,
            side,
            body: (*bodies.get(face.shell.as_str())?).to_owned(),
            corners,
            rim,
        })
    };
    let mut found = BTreeMap::new();
    let mut left = CORNERS;
    for face in &records.faces {
        let patch = read(face);
        left = left.checked_sub(patch.as_ref().map_or(0, |patch| patch.corners.len()))?;
        found.insert(face.id.as_str().to_owned(), patch);
    }
    Some(found)
}

/// Points along `edge` where its `curve` is a circle, evenly from its start to its end.
fn round(curve: &Value, edge: &Value) -> Vec<[f64; 3]> {
    let read = || {
        let circle = curve.get("value")?;
        if circle.get("kind")?.as_str()? != "circle" {
            return None;
        }
        let center = vector(circle.get("center")?)?;
        let [x, y, z] = vector(circle.get("ref_direction")?)?;
        let [a, b, c] = vector(circle.get("axis")?)?;
        // The way from the reference direction, a quarter turn on.
        let side = [b * z - c * y, c * x - a * z, a * y - b * x];
        let radius = circle.get("radius")?.as_f64()?;
        let range = edge.pointer("/carrier/param_range")?.as_array()?;
        let [from, to] = range.as_slice() else {
            return None;
        };
        let (from, to) = (from.as_f64()?, to.as_f64()?);
        let at = |step: u32| {
            let turn = from + (to - from) * f64::from(step) / f64::from(ROUND);
            let (sin, cos) = turn.sin_cos();
            let out = |along: f64, side: f64| radius * (along * cos + side * sin);
            let ([p, q, r], [d, e, f]) = (center, side);
            [p + out(x, d), q + out(y, e), r + out(z, f)]
        };
        Some((0..=ROUND).map(at).collect())
    };
    read().unwrap_or_default()
}

/// The ids of the bodies of `records`, without the edges the source saves on their own.
fn solids(records: &Topology) -> BTreeSet<&str> {
    records
        .bodies
        .iter()
        .filter(|body| body.kind != BodyKind::Wire)
        .map(|body| body.id.as_str())
        .collect()
}

fn ids(records: &Topology) -> BTreeSet<&str> {
    records.faces.iter().map(|face| face.id.as_str()).collect()
}

impl StateIndex<'_> {
    /// The ids of the faces that the shape right after `feature` holds and the one right before
    /// it does not. `None` when one of the two is not stored.
    pub(in crate::design_history) fn new_faces(&self, feature: &str) -> Option<BTreeSet<String>> {
        if self.outputs.bodyless.contains(feature) {
            return None;
        }
        let place = self.outputs.places.get(feature)?;
        let before = self.step_state(place, false).ok()?;
        let after = self.step_state(place, true).ok()?;
        let old = ids(before.records());
        let new = ids(after.records()).into_iter();
        Some(
            new.filter(|id| !old.contains(id))
                .map(str::to_owned)
                .collect(),
        )
    }

    /// How the faces changed at `feature`. `None` when a shape on either side of it is not
    /// stored, when it changed which bodies there are, when a face that stays changed its
    /// surface, or when a face that is new or gone can't be read.
    pub(in crate::design_history) fn changed_faces(&self, feature: &str) -> Option<Changed> {
        if self.outputs.bodyless.contains(feature) {
            return None;
        }
        let place = self.outputs.places.get(feature)?;
        let before = self.step_state(place, false).ok()?;
        let after = self.step_state(place, true).ok()?;
        let (before, after) = (before.records(), after.records());
        if solids(before) != solids(after) {
            return None;
        }
        let (was, is) = (ids(before), ids(after));
        if was.difference(&is).count() > CHANGED || is.difference(&was).count() > CHANGED {
            return None;
        }
        let old = patches(before, |id| !is.contains(id))?;
        let new = patches(after, |id| !was.contains(id))?;
        if !stay(before, after, &old, &new) {
            return None;
        }
        let known: Vec<&Patch> = old.values().flatten().collect();
        let mut added = BTreeMap::new();
        for (id, patch) in new.iter().filter(|(id, _)| !was.contains(id.as_str())) {
            let patch = patch.clone()?;
            let recut = known.iter().any(|face| patch.recuts(face));
            added.insert(id.clone(), (patch, recut));
        }
        let mut gone = Vec::new();
        for (_, patch) in old.iter().filter(|(id, _)| !is.contains(id.as_str())) {
            let patch = patch.clone()?;
            if !added.values().any(|(face, _)| face.recuts(&patch)) {
                gone.push(patch);
            }
        }
        Some(Changed { added, gone })
    }

    /// The faces `wanted` as they are right before `user`, when they have had the same surface,
    /// side, body and corners since right after `maker`.
    pub(in crate::design_history) fn untouched(
        &self,
        maker: &str,
        user: &str,
        wanted: &BTreeSet<&str>,
    ) -> Option<BTreeMap<String, Patch>> {
        let read = |feature: &str, after: bool| {
            let place = self.outputs.places.get(feature)?;
            let state = self.step_state(place, after).ok()?;
            patches(state.records(), |id| wanted.contains(id))
        };
        let (made, held) = (read(maker, true)?, read(user, false)?);
        wanted
            .iter()
            .map(|id| {
                let made = made.get(*id)?.as_ref()?;
                let held = held.get(*id)?.as_ref()?;
                (held.recuts(made) && held.reaches(made) && made.reaches(held))
                    .then(|| ((*id).to_owned(), held.clone()))
            })
            .collect()
    }
}

/// Whether every face that both shapes hold is on the same surface, side and body in both.
fn stay(
    before: &Topology,
    after: &Topology,
    old: &BTreeMap<String, Option<Patch>>,
    new: &BTreeMap<String, Option<Patch>>,
) -> bool {
    fn shapes(
        records: &Topology,
    ) -> BTreeMap<&str, (Sense, &cadmpeg_ir::geometry::SurfaceGeometry)> {
        let surfaces: BTreeMap<&str, _> = records
            .surfaces
            .iter()
            .map(|surface| (surface.id.as_str(), &surface.geometry))
            .collect();
        records
            .faces
            .iter()
            .filter_map(|face| {
                let shape = *surfaces.get(face.surface.as_str())?;
                Some((face.id.as_str(), (face.sense, shape)))
            })
            .collect()
    }
    let (was, is) = (shapes(before), shapes(after));
    old.iter()
        .filter_map(|(id, face)| Some((id, face, new.get(id)?)))
        .all(|(id, face, now)| match (face, now) {
            (Some(face), Some(now)) => now.recuts(face),
            // A surface that is not read as numbers has to be stored the same.
            _ => {
                let shape = was.get(id.as_str());
                shape.is_some() && shape == is.get(id.as_str())
            }
        })
}

#[cfg(test)]
mod tests;
