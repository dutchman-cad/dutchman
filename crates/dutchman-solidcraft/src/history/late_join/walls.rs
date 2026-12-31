//! Whether the finished body shows the faces that a join makes.
//!
//! The faces of the replayed bodies before and after the join are compared. Each face that the
//! join makes or changes must be a face of one finished body: on the same surface, with the same
//! area and the same edges. A face that the join removes must not be there. So a closing that
//! differs, or one that fills a hole, is refused, and so is a right join whose faces a later
//! step changed.

use std::collections::BTreeMap;

use crate::verify::{Replay, ReplayedEdge, ReplayedFace};

/// How far two readings of one point or length may be apart, in millimeters.
const NEAR: f64 = 1e-4;
/// The same for the direction of a unit vector.
const TURNED: f64 = 1e-8;
/// The most faces of one replayed state that are compared.
const FACES: usize = 5_000;

/// A face with the edges around it.
struct Bounded<'a> {
    face: &'a ReplayedFace,
    edges: Vec<&'a ReplayedEdge>,
}

/// The faces of each body.
fn bodies(replay: &Replay) -> Result<Vec<Vec<Bounded<'_>>>, String> {
    if replay.faces.len() != replay.bodies.len() {
        return Err("SolidCraft gave no faces for the bodies".to_owned());
    }
    if replay.faces.iter().map(Vec::len).sum::<usize>() > FACES {
        return Err("the bodies have too many faces to compare".to_owned());
    }
    Ok(replay
        .bodies
        .iter()
        .zip(&replay.faces)
        .map(|((_, edges), faces)| {
            let mut around: BTreeMap<&str, Vec<&ReplayedEdge>> = BTreeMap::new();
            for edge in edges {
                for name in edge.name.split('|') {
                    around.entry(name).or_default().push(edge);
                }
            }
            faces
                .iter()
                .map(|face| Bounded {
                    face,
                    edges: around.get(face.name.as_str()).cloned().unwrap_or_default(),
                })
                .collect()
        })
        .collect())
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    let apart = minus(a, b);
    dot(apart, apart).sqrt() <= NEAR
}

/// Whether two faces lie on one surface, and a flat one faces the same way. Of a surface that
/// is neither flat nor cylindrical SolidCraft states nothing, so its edges and area decide.
fn same_surface(a: &ReplayedFace, b: &ReplayedFace) -> bool {
    match ((a.normal, a.cylinder), (b.normal, b.cylinder)) {
        ((Some(m), None), (Some(n), None)) => {
            dot(m, n) >= 1.0 - TURNED && dot(m, minus(a.point, b.point)).abs() <= NEAR
        }
        ((None, Some(c)), (None, Some(d))) => {
            let between = minus(d.origin, c.origin);
            let along = dot(between, c.axis);
            let off = dot(between, between) - along * along;
            dot(c.axis, d.axis).abs() >= 1.0 - TURNED
                && (c.radius - d.radius).abs() <= NEAR
                && off.max(0.0).sqrt() <= NEAR
        }
        ((None, None), (None, None)) => true,
        _ => false,
    }
}

fn same_edge(a: &ReplayedEdge, b: &ReplayedEdge) -> bool {
    if (a.length - b.length).abs() > NEAR {
        return false;
    }
    let closed = near(a.start, a.end);
    if closed != near(b.start, b.end) {
        return false;
    }
    if closed {
        // The seam of a circle can sit anywhere; its center is halfway from seam to midpoint.
        let center = |e: &ReplayedEdge| -> [f64; 3] {
            std::array::from_fn(|i| {
                (e.start.get(i).copied().unwrap_or(0.0) + e.mid.get(i).copied().unwrap_or(0.0))
                    * 0.5
            })
        };
        return near(center(a), center(b));
    }
    near(a.mid, b.mid)
        && ((near(a.start, b.start) && near(a.end, b.end))
            || (near(a.start, b.end) && near(a.end, b.start)))
}

fn same(a: &Bounded<'_>, b: &Bounded<'_>) -> bool {
    let area = a.face.area.max(b.face.area);
    if (a.face.area - b.face.area).abs() > NEAR.max(area * 1e-6)
        || !same_surface(a.face, b.face)
        || a.edges.is_empty()
        || a.edges.len() != b.edges.len()
    {
        return false;
    }
    let mut free = b.edges.clone();
    a.edges.iter().all(|edge| {
        let found = free.iter().position(|other| same_edge(edge, other));
        found.map(|at| free.swap_remove(at)).is_some()
    })
}

/// The faces of `from` that have no face of their own in `to`.
fn without<'a, 'b>(from: &[&'b Bounded<'a>], to: &[&'b Bounded<'a>]) -> Vec<&'b Bounded<'a>> {
    let mut free = to.to_vec();
    from.iter()
        .copied()
        .filter(|face| {
            let found = free.iter().position(|other| same(face, other));
            found.map(|at| free.swap_remove(at)).is_none()
        })
        .collect()
}

/// Proves the join between `before` and `after` on the `finished` bodies, or says what the
/// finished body does not show.
pub(crate) fn check(before: &Replay, after: &Replay, finished: &Replay) -> Result<(), String> {
    if before.bodies.len() != after.bodies.len() {
        return Err("the join changes the number of bodies".to_owned());
    }
    let (before, after, finished) = (bodies(before)?, bodies(after)?, bodies(finished)?);
    let before: Vec<&Bounded<'_>> = before.iter().flatten().collect();
    let after: Vec<&Bounded<'_>> = after.iter().flatten().collect();
    let made = without(&after, &before);
    let removed = without(&before, &after);
    // A flat face states its outward side, and its neighbors share its edges.
    if !made.iter().any(|face| face.face.normal.is_some()) {
        return Err("the join makes no flat face that shows its side".to_owned());
    }
    if made
        .iter()
        .any(|face| face.face.normal.is_none() && face.face.cylinder.is_none())
    {
        return Err("the join makes a face that is neither flat nor cylindrical".to_owned());
    }
    // Without edges it cannot be recognized on the finished body.
    if removed.iter().any(|face| face.edges.is_empty()) {
        return Err("the join removes a face without edges".to_owned());
    }
    let lacking = finished
        .iter()
        .map(|body| without(&made, &body.iter().collect::<Vec<_>>()).len())
        .min()
        .unwrap_or(made.len());
    if lacking > 0 {
        return Err(format!(
            "the finished body does not have {lacking} of the {} faces the join makes",
            made.len()
        ));
    }
    let kept = finished
        .iter()
        .flatten()
        .any(|face| removed.iter().any(|gone| same(gone, face)));
    if kept {
        return Err("the finished body still has a face that the join removes".to_owned());
    }
    Ok(())
}

#[cfg(test)]
#[path = "walls/tests.rs"]
mod tests;
