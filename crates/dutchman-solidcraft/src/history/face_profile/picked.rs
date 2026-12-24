//! Faces of the input state, found again on the body SolidCraft rebuilds before the step.
//!
//! A delete-face step is written as a point on each face it deletes, and SolidCraft takes the
//! face it finds there. That is another face than the source's where an earlier step left the
//! rebuilt body split or merged in another way. So each face is looked for on the rebuilt bodies
//! by its surface and its whole boundary ([`settle`]):
//!
//! - One rebuilt face that is the stored one: the point stands.
//! - Two such faces, on two bodies that touch, or a face rebuilt in several pieces: refused, and
//!   the reason names two of them.
//! - A larger flat face around it: one point is written for all the deleted faces that make it
//!   up. When they don't make up all of it, the step would delete more than the source did, and
//!   is refused.
//!
//! A face that is not found in any of these ways keeps its point, as does every face when there
//! is no replay: SolidCraft and the comparison with the source's shapes judge those, as before.

use std::collections::BTreeMap;

use super::carried::{frame, queue_picked, whole_boundary};
use super::*;

/// The first SolidCraft release the faces are looked for on. An older target keeps the points it
/// has always been given.
pub(in super::super) const SINCE: crate::SolidCraftVersion = crate::SolidCraftVersion::V0_69_0;

/// How far, in millimeters, a point of one outline may lie outside another and still be on it.
const ON: f64 = 1e-3;

/// A face of the input state.
#[derive(Clone, Debug)]
pub(crate) struct Picked {
    /// The point written for it.
    point: V3,
    /// What finds it again. `None` when it is neither flat nor a whole cylinder.
    proof: Option<Proof>,
}

/// A rebuilt face, by the place of its body and its own place on that body.
type Rebuilt = (usize, usize);

/// Queues the faces `value` selects, each written as the one of `points` in its place, to be
/// looked for on the rebuilt body. `extra` is as in [`queue_picked`].
pub(in super::super) fn queue(
    feature: &Value,
    value: &Value,
    points: &[V3],
    extra: Option<usize>,
    ctx: &mut Context,
) -> Result<(), String> {
    if ctx.target_version < SINCE {
        return Ok(());
    }
    let ids = value.get("faces").and_then(Value::as_array);
    let mut picked = Vec::new();
    for (id, point) in ids.into_iter().flatten().zip(points) {
        // The picked faces may meet at an edge, so each boundary is read on its own.
        let one = json!({"state": value.get("state"), "faces": [id]});
        let mut faces = boundaries(feature, &one, ctx)?;
        picked.push(Picked {
            point: *point,
            proof: faces.pop().and_then(proof),
        });
    }
    let Some(at) = picked
        .iter()
        .find_map(|face| face.proof.as_ref())
        .and_then(|proof| Some((proof.origin, unit(cross(proof.x, proof.y))?)))
    else {
        return Ok(());
    };
    queue_picked(picked, at, extra, ctx)
}

/// The proof that finds a flat face or a whole cylinder by its complete boundary.
fn proof(mut face: Boundary) -> Option<Proof> {
    let flat = plane(std::slice::from_ref(&face), &samples(&face)).ok();
    let (origin, normal) = match flat {
        Some(at) => at,
        None => {
            let cylinder = cylinder_carrier(&face, false).ok()?;
            if !cylinder.curved.iter().all(|curve| curve.3) {
                return None;
            }
            let (center, axis) = (cylinder.origin, cylinder.axis);
            face.area = TAU * cylinder.radius * (cylinder.high - cylinder.low);
            let origin = cylinder_pick(cylinder).ok()?;
            let from = sub(origin, center);
            (origin, unit(sub(from, scale(axis, dot(from, axis))))?)
        }
    };
    let (x, y) = frame(normal).ok()?;
    if flat.is_some() {
        face.area = area(&face, origin, x, y).ok()?;
    }
    Some(Proof {
        sketch: 0,
        name: String::new(),
        origin,
        x,
        y,
        faces: vec![face],
        entry: None,
        placements: Vec::new(),
        cylindrical_terminal: flat.is_none(),
        transform_refusal: None,
        mirrored_start: None,
        world_side: false,
        input_faces: Vec::new(),
        inferred_target: false,
        inferred_body: false,
        inferred_point_side: false,
        datum_entry: false,
        carried: None,
    })
}

/// The points to write instead of those `picked` has, or `None` when they stand. Refused where
/// they would delete another face than the source did.
pub(super) fn settle(picked: &[Picked], replay: &Replay) -> Result<Option<Vec<V3>>, String> {
    // A face two bodies both have is found on each, so the bodies are searched one by one.
    let bodies: Vec<Replay> = replay
        .bodies
        .iter()
        .zip(&replay.faces)
        .map(|(body, faces)| Replay {
            bodies: vec![body.clone()],
            faces: vec![faces.clone()],
        })
        .collect();
    let mut merged: BTreeMap<Rebuilt, Vec<usize>> = BTreeMap::new();
    for (at, face) in picked.iter().enumerate() {
        let Some(proof) = &face.proof else {
            continue;
        };
        let same: Vec<Rebuilt> = bodies
            .iter()
            .enumerate()
            .filter_map(|(body, alone)| {
                let (_, found) = prove_selected(proof, alone, &mut Vec::new()).ok()?;
                Some((body, found.first()?.1))
            })
            .collect();
        match same.as_slice() {
            [] => {}
            [_] => continue,
            [first, second, ..] => {
                return Err(format!(
                    "a face it deletes fits two rebuilt faces, {} and {}; which one it deletes is \
                     not known",
                    named(*first, replay),
                    named(*second, replay)
                ))
            }
        }
        let (around, pieces) = overlapping(face.point, proof, replay);
        match (around.as_slice(), pieces.as_slice()) {
            ([first, second, ..], _) => {
                return Err(format!(
                    "a face it deletes lies within two rebuilt faces, {} and {}; which one it \
                     deletes is not known",
                    named(*first, replay),
                    named(*second, replay)
                ))
            }
            ([one], _) => merged.entry(*one).or_default().push(at),
            ([], [first, second, ..]) => {
                return Err(format!(
                    "a face it deletes is rebuilt in several pieces, such as {} and {}; deleting \
                     them together is not supported yet",
                    named(*first, replay),
                    named(*second, replay)
                ))
            }
            ([], _) => {}
        }
    }
    let mut dropped = Vec::new();
    for (rebuilt, parts) in &merged {
        let whole = replay
            .faces
            .get(rebuilt.0)
            .and_then(|faces| faces.get(rebuilt.1))
            .map_or(0.0, |face| face.area);
        let boundaries: Vec<&Boundary> = parts
            .iter()
            .filter_map(|at| picked.get(*at)?.proof.as_ref()?.faces.first())
            .collect();
        let together: f64 = boundaries.iter().map(|face| face.area).sum();
        let slack = boundaries
            .iter()
            .map(|face| area_share(face))
            .fold(0.0, f64::max);
        if (whole - together).abs() > slack * together.max(1.0) {
            return Err(format!(
                "a face it deletes is rebuilt as part of a larger one, {}, and the step does not \
                 delete all of that; this is not supported yet",
                named(*rebuilt, replay)
            ));
        }
        // One point deletes the whole of it.
        dropped.extend(parts.iter().skip(1).copied());
    }
    if dropped.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        picked
            .iter()
            .enumerate()
            .filter(|(at, _)| !dropped.contains(at))
            .map(|(_, face)| face.point)
            .collect(),
    ))
}

/// The rebuilt flat faces that hold all of the flat face `proof` finds and more, and those that
/// are only part of it. A rebuilt face whose boundary can't be read is in neither.
fn overlapping(point: V3, proof: &Proof, replay: &Replay) -> (Vec<Rebuilt>, Vec<Rebuilt>) {
    let (mut around, mut pieces) = (Vec::new(), Vec::new());
    let (Some(face), false) = (proof.faces.first(), proof.cylindrical_terminal) else {
        return (around, pieces);
    };
    let Some(normal) = unit(cross(proof.x, proof.y)) else {
        return (around, pieces);
    };
    let Some(stored) = Outline::of(face, proof, normal) else {
        return (around, pieces);
    };
    for (body, ((_, edges), faces)) in replay.bodies.iter().zip(&replay.faces).enumerate() {
        for (index, candidate) in faces.iter().enumerate() {
            let on_plane = candidate.normal.and_then(unit).is_some_and(|outward| {
                (dot(outward, normal).abs() - 1.0).abs() <= ANGLE
                    && dot(sub(candidate.point, proof.origin), normal).abs()
                        <= crate::tolerances::FACE_PLANE_MM
            });
            if !on_plane {
                continue;
            }
            let Ok((boundary, _)) = whole_boundary(candidate, edges) else {
                continue;
            };
            let Some(rebuilt) = Outline::of(&boundary, proof, normal) else {
                continue;
            };
            let more = boundary.area - face.area;
            let slack = area_share(face).max(area_share(&boundary)) * face.area.max(1.0);
            if more > slack {
                if rebuilt.holds(point) && samples(face).into_iter().all(|p| rebuilt.holds(p)) {
                    around.push((body, index));
                }
            } else if more < -slack
                && point_in(&boundary, true, true).is_ok_and(|inner| stored.holds(inner))
                && samples(&boundary).into_iter().all(|p| stored.holds(p))
            {
                pieces.push((body, index));
            }
        }
    }
    (around, pieces)
}

/// The share of its area a face may differ by, as SolidCraft measures a curved outline from its
/// mesh.
fn area_share(face: &Boundary) -> f64 {
    if is_curved(&face.edges) {
        crate::tolerances::FACE_AREA_CURVED
    } else {
        crate::tolerances::FACE_AREA_STRAIGHT
    }
}

/// How a reason names a rebuilt face.
fn named((body, index): Rebuilt, replay: &Replay) -> String {
    let face = replay
        .faces
        .get(body)
        .and_then(|faces| faces.get(index))
        .map_or("?", |face| face.name.as_str());
    let owner = replay
        .bodies
        .get(body)
        .map_or("?", |(name, _)| name.as_str());
    format!("\"{face}\" of body \"{owner}\"")
}

/// The loops of a flat face, in the plane of the face it is compared with.
struct Outline {
    origin: V3,
    x: V3,
    y: V3,
    rings: Vec<Vec<[f64; 2]>>,
    /// How far a point on the outline may lie from the polygons that stand for it.
    reach: f64,
}

impl Outline {
    fn of(face: &Boundary, base: &Proof, normal: V3) -> Option<Self> {
        let rings = planar_rings(face, base.origin, normal, base.x, base.y).ok()?;
        // A chord lies inside its arc by the most in its middle.
        let sagitta = face
            .edges
            .iter()
            .map(|edge| match edge {
                Edge::Line { .. } => 0.0,
                Edge::Arc { radius, .. } => {
                    radius * (1.0 - (edge_sweep(edge).abs() / f64::from(ARC_STEPS) / 2.0).cos())
                }
                Edge::Circle { radius, .. } => {
                    radius * (1.0 - (TAU / f64::from(CIRCLE_STEPS) / 2.0).cos())
                }
            })
            .fold(0.0, f64::max);
        Some(Self {
            origin: base.origin,
            x: base.x,
            y: base.y,
            rings,
            reach: sagitta + ON,
        })
    }

    /// Whether `point`, a point of the plane, is inside the outline or on it.
    fn holds(&self, point: V3) -> bool {
        let from = sub(point, self.origin);
        let p = [dot(from, self.x), dot(from, self.y)];
        let within = self.rings.iter().filter(|ring| inside(ring, p)).count() % 2 == 1;
        within
            || self.rings.iter().any(|ring| {
                ring.iter()
                    .zip(ring.iter().cycle().skip(1))
                    .any(|(a, b)| segment_distance(p, *a, *b) <= self.reach)
            })
    }
}

#[cfg(test)]
mod tests;
