//! Several flat faces moved together by one translation, as one face move after another.
//!
//! SolidCraft's Transform Face moves the surface of one face and trims or extends the faces
//! around it, which stay on their own surfaces. A translation of several faces gives the same
//! solid when every step leaves the same faces around every corner: the planes are the same in
//! the end, and the corners are where they meet. A face whose plane the translation keeps needs
//! no step, since its neighbors alone decide its new outline.
//!
//! So the corners are followed from step to step. A step is taken only when no edge shrinks away
//! or turns around, and when nothing that the moved face doesn't touch is on its way. Anything
//! that isn't shown here is `None`, and the caller keeps its refusal.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// The most faces that are put in an order.
const MOVES: usize = 16;
/// The most edges a body may have here.
const SIDES: usize = 4096;
/// The room (mm) a step has to leave: to anything on its way, and along each edge.
const ROOM: f64 = 1e-3;
/// A plane that shifts by less than this (mm) is the same plane.
const KEPT: f64 = 1e-7;
/// How far from parallel (as a sine or a triple product) planes have to be to state a corner.
const ACROSS: f64 = 1e-2;

/// One edge of the body, between the corners it ends at.
#[derive(Clone)]
struct Side {
    ends: [usize; 2],
    /// The center and radius of an arc or a circle.
    round: Option<(V3, f64)>,
    faces: BTreeSet<usize>,
}

impl Side {
    fn touches(&self, corners: &BTreeSet<usize>) -> bool {
        self.ends.iter().any(|end| corners.contains(end))
    }
}

/// The edges of one body and the planes of its flat faces.
#[derive(Clone)]
struct Solid {
    corners: Vec<V3>,
    sides: Vec<Side>,
    /// A point and the unit normal of each flat face; `None` for a cylinder or a cone.
    faces: Vec<Option<(V3, V3)>>,
}

/// The least and the greatest coordinate along each of three directions.
type Span = [(f64, f64); 3];

const NOTHING: Span = [(f64::INFINITY, f64::NEG_INFINITY); 3];

fn widen(span: Span, frame: &[V3; 3], at: V3, by: f64) -> Span {
    let mut out = span;
    for ((low, high), axis) in out.iter_mut().zip(frame) {
        let along = dot(at, *axis);
        *low = low.min(along - by);
        *high = high.max(along + by);
    }
    out
}

fn apart(a: &Span, b: &Span) -> bool {
    a.iter()
        .zip(b)
        .any(|((low, high), (from, to))| high + ROOM < *from || to + ROOM < *low)
}

/// The points that a translation of `value`'s faces by `by` moves faces at, one step for each,
/// in an order in which every step works. The body is the stored one before `feature`; where the
/// one after it is stored too, the last step has to end on it.
pub(in super::super) fn steps(
    feature: &Value,
    value: &Value,
    ctx: &Context,
    by: V3,
) -> Option<Vec<V3>> {
    let state = input_state(feature, value, ctx).ok()?;
    let picked = value.get("faces")?.as_array()?;
    let picked: Vec<&str> = picked.iter().map(Value::as_str).collect::<Option<_>>()?;
    let (solid, picked) = Solid::read(&state, &picked)?;
    let (points, end) = solid.moved(&picked, by)?;
    // As for every other moved face, a step whose stored shapes are missing is left to the
    // checks of the replay.
    let id = feature.get("id").and_then(Value::as_str);
    if let Some(Ok((_, after))) = ctx
        .states()
        .zip(id)
        .map(|(states, id)| states.shapes_around(id))
    {
        if !end.is_in(&picked, &after) {
            return None;
        }
    }
    Some(points)
}

impl Solid {
    /// The body that the `picked` faces are on, and their numbers in it.
    fn read(state: &Value, picked: &[&str]) -> Option<(Self, Vec<usize>)> {
        let rows = |key: &str| state.get(key).and_then(Value::as_array);
        let owners: BTreeMap<&str, &str> = rows("face_owners")
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row.get("face")?.as_str()?, row.get("body")?.as_str()?)))
            .collect();
        let owner = owners.get(picked.first()?);
        let elsewhere = |face: &str| {
            owner
                .zip(owners.get(face))
                .is_some_and(|(owner, other)| owner != other)
        };
        let mut numbers: BTreeMap<&str, usize> = BTreeMap::new();
        for face in rows("faces")? {
            let face = face.as_str()?;
            if !elsewhere(face) && numbers.insert(face, numbers.len()).is_some() {
                return None;
            }
        }
        let mut kinds: BTreeMap<usize, &str> = BTreeMap::new();
        for row in rows("face_geometry")? {
            let Some(&face) = numbers.get(row.get("face")?.as_str()?) else {
                continue;
            };
            // The edges of these say how far the face reaches.
            let kind = row
                .pointer("/surface/kind")?
                .as_str()
                .filter(|kind| matches!(*kind, "plane" | "cylinder" | "cone"))?;
            if kinds.insert(face, kind).is_some() {
                return None;
            }
        }
        if kinds.len() != numbers.len() {
            return None;
        }

        let mut corners: Vec<V3> = Vec::new();
        let mut corner = |at: V3| {
            corners
                .iter()
                .position(|known| close(*known, at))
                .unwrap_or_else(|| {
                    corners.push(at);
                    corners.len() - 1
                })
        };
        let mut sides = Vec::new();
        let mut around: BTreeMap<usize, Vec<Edge>> = BTreeMap::new();
        let mut names = BTreeSet::new();
        for row in rows("edge_geometry")? {
            let beside: Vec<&str> = row
                .get("faces")?
                .as_array()?
                .iter()
                .map(Value::as_str)
                .collect::<Option<_>>()?;
            if beside.iter().all(|face| elsewhere(face)) {
                continue;
            }
            let faces: BTreeSet<usize> = beside
                .iter()
                .map(|face| numbers.get(face).copied())
                .collect::<Option<_>>()?;
            if sides.len() >= SIDES || !names.insert(row.get("edge")?.as_str()?) {
                return None;
            }
            let edge = edge(row).ok()?;
            let (start, end) = edge.ends();
            let round = match &edge {
                Edge::Line { .. } => None,
                Edge::Arc { center, radius, .. } | Edge::Circle { center, radius, .. } => {
                    Some((*center, *radius))
                }
            };
            sides.push(Side {
                ends: [corner(start), corner(end)],
                round,
                faces: faces.clone(),
            });
            for face in faces {
                around.entry(face).or_default().push(edge.clone());
            }
        }
        let mut faces = Vec::with_capacity(numbers.len());
        for face in 0..numbers.len() {
            let edges = around.remove(&face)?;
            faces.push(match kinds.get(&face).copied()? {
                "plane" => {
                    let boundary = outline(&edges);
                    let points = samples(&boundary);
                    Some(plane(std::slice::from_ref(&boundary), &points).ok()?)
                }
                // The one rim of a whole cone doesn't say where its tip is.
                "cone" if edges.len() < 2 => return None,
                _ => None,
            });
        }
        let found: Vec<usize> = picked
            .iter()
            .map(|face| numbers.get(face).copied())
            .collect::<Option<_>>()?;
        (found.iter().collect::<BTreeSet<_>>().len() == found.len()).then_some((
            Self {
                corners,
                sides,
                faces,
            },
            found,
        ))
    }

    fn flat(&self, face: usize) -> Option<(V3, V3)> {
        self.faces.get(face).copied().flatten()
    }

    fn at(&self, corner: usize) -> Option<V3> {
        self.corners.get(corner).copied()
    }

    fn sides_of(&self, face: usize) -> impl Iterator<Item = &Side> {
        self.sides
            .iter()
            .filter(move |side| side.faces.contains(&face))
    }

    fn corners_of(&self, face: usize) -> BTreeSet<usize> {
        self.sides_of(face).flat_map(|side| side.ends).collect()
    }

    /// The faces across the edges of `face`. `None` unless every edge is straight and lies where
    /// two planes cross, so that the planes alone say where it is.
    fn neighbors(&self, face: usize) -> Option<BTreeSet<usize>> {
        let (_, normal) = self.flat(face)?;
        let mut found = BTreeSet::new();
        for side in self.sides_of(face) {
            let mut others = side.faces.iter().filter(|other| **other != face);
            let (Some(&other), None, None) = (others.next(), others.next(), side.round) else {
                return None;
            };
            let (_, across) = self.flat(other)?;
            if norm(cross(normal, across)) < ACROSS {
                return None;
            }
            found.insert(other);
        }
        Some(found)
    }

    /// The three flat faces around `corner`, whose planes meet in it alone. `None` when other or
    /// more faces do.
    fn around(&self, corner: usize) -> Option<[usize; 3]> {
        let sides: Vec<&Side> = self
            .sides
            .iter()
            .filter(|side| side.ends.contains(&corner))
            .collect();
        let faces: BTreeSet<usize> = sides
            .iter()
            .flat_map(|side| side.faces.iter().copied())
            .collect();
        let faces: Vec<usize> = faces.into_iter().collect();
        let [a, b, c] = *faces.as_slice() else {
            return None;
        };
        (sides.len() == 3 && sides.iter().all(|side| side.round.is_none())).then_some([a, b, c])
    }

    /// Where the planes of three faces meet.
    fn meeting(&self, faces: [usize; 3]) -> Option<V3> {
        let [a, b, c] = faces;
        let ((p, l), (q, m), (r, n)) = (self.flat(a)?, self.flat(b)?, self.flat(c)?);
        let volume = dot(l, cross(m, n));
        if volume.abs() < ACROSS {
            return None;
        }
        let sum = add(
            add(scale(cross(m, n), dot(p, l)), scale(cross(n, l), dot(q, m))),
            scale(cross(l, m), dot(r, n)),
        );
        Some(scale(sum, 1.0 / volume))
    }

    /// The point each step picks, in order, and the body after the last one.
    fn moved(&self, picked: &[usize], by: V3) -> Option<(Vec<V3>, Self)> {
        let mut left = Vec::new();
        for &face in picked {
            self.neighbors(face)?;
            let (_, normal) = self.flat(face)?;
            let shift = dot(normal, by).abs();
            if shift <= KEPT {
                continue;
            }
            if shift <= ROOM {
                return None;
            }
            left.push(face);
        }
        if left.is_empty() || left.len() > MOVES {
            return None;
        }
        let mut points = Vec::with_capacity(left.len());
        let mut now = self.clone();
        while !left.is_empty() {
            // Steps that work keep every corner, so taking one never leads elsewhere.
            let (index, point, next) = left.iter().enumerate().find_map(|(index, &face)| {
                let next = now.step(face, by)?;
                Some((index, now.pick(face)?, next))
            })?;
            left.remove(index);
            points.push(point);
            now = next;
        }
        Some((points, now))
    }

    /// A point inside `face` as it is now, found as for any other flat face that moves.
    fn pick(&self, face: usize) -> Option<V3> {
        let edges = self
            .sides_of(face)
            .map(|side| {
                let [start, end] = side.ends;
                Some(Edge::Line {
                    start: self.at(start)?,
                    end: self.at(end)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        point_in(&outline(&edges), true, true).ok()
    }

    /// How far `sides` reach, whole circles included.
    fn reach<'s>(&self, sides: impl Iterator<Item = &'s Side>, frame: &[V3; 3]) -> Option<Span> {
        let mut span = NOTHING;
        for side in sides {
            for end in side.ends {
                span = widen(span, frame, self.at(end)?, 0.0);
            }
            if let Some((center, radius)) = side.round {
                span = widen(span, frame, center, radius);
            }
        }
        Some(span)
    }

    /// The body with `face` moved by `by`, when that keeps every edge and the way is free.
    fn step(&self, face: usize, by: V3) -> Option<Self> {
        let (point, normal) = self.flat(face)?;
        let beside = self.neighbors(face)?;
        let corners = self.corners_of(face);
        let mut next = self.clone();
        *next.faces.get_mut(face)? = Some((add(point, by), normal));
        for &corner in &corners {
            let faces = self.around(corner)?;
            let to = next.meeting(faces)?;
            // The planes have to state the corner where the body has it.
            if !close(self.meeting(faces)?, self.at(corner)?) {
                return None;
            }
            *next.corners.get_mut(corner)? = to;
        }

        // Every corner runs along a line at a steady pace, and no edge changes its direction. So
        // an edge that has room at both ends of the step has it all the way.
        let along = |solid: &Self, side: &Side| {
            let [start, end] = side.ends;
            Some(sub(solid.at(end)?, solid.at(start)?))
        };
        for side in self.sides.iter().filter(|side| side.touches(&corners)) {
            let (old, new) = (along(self, side)?, along(&next, side)?);
            if norm(old) <= ROOM || norm(new) <= ROOM || dot(old, new) <= 0.0 {
                return None;
            }
        }

        let first = along(self, self.sides_of(face).next()?)?;
        let x = unit(sub(first, scale(normal, dot(first, normal))))?;
        let frame = [normal, x, cross(normal, x)];
        let both = |span: Span, more: Span| -> Span {
            let mut out = span;
            for ((low, high), (from, to)) in out.iter_mut().zip(more) {
                *low = low.min(from);
                *high = high.max(to);
            }
            out
        };
        let way = |sides: &[&Side]| {
            Some(both(
                self.reach(sides.iter().copied(), &frame)?,
                next.reach(sides.iter().copied(), &frame)?,
            ))
        };
        let own: Vec<&Side> = self.sides_of(face).collect();
        let swept = way(&own)?;
        for side in self.sides.iter().filter(|side| !side.touches(&corners)) {
            if !apart(&swept, &self.reach(std::iter::once(side), &frame)?) {
                return None;
            }
        }
        let path: Vec<V3> = [self, &next]
            .into_iter()
            .flat_map(|solid| corners.iter().map(move |corner| solid.at(*corner)))
            .collect::<Option<_>>()?;
        for other in (0..self.faces.len()).filter(|other| *other != face) {
            let sides: Vec<&Side> = self.sides_of(other).collect();
            if beside.contains(&other) {
                // The moved face may run into a face it touches only away from their edge.
                let shared: BTreeSet<usize> = own
                    .iter()
                    .filter(|side| side.faces.contains(&other))
                    .flat_map(|side| side.ends)
                    .collect();
                let there = way(&sides)?;
                for side in own.iter().filter(|side| !side.touches(&shared)) {
                    if !apart(&way(&[*side])?, &there) {
                        return None;
                    }
                }
            } else if apart(&swept, &self.reach(sides.iter().copied(), &frame)?) {
                continue;
            } else if self.crosses(&path, other, &sides)? {
                return None;
            }
        }
        Some(next)
    }

    /// Whether the space between the points of `path` reaches the face `other`, all of whose
    /// edges are known to stay out of the box around it. That space meets the plane of `other` in
    /// one piece that crosses none of its edges, so any point of the piece decides. An arc and
    /// its chord both lie in the box kept clear, and so does a whole circle, so chords do.
    fn crosses(&self, path: &[V3], other: usize, sides: &[&Side]) -> Option<bool> {
        let Some((origin, normal)) = self.flat(other) else {
            // Only its box is known.
            return Some(true);
        };
        let height = |p: V3| dot(sub(p, origin), normal);
        let low = path
            .iter()
            .copied()
            .min_by(|a, b| height(*a).total_cmp(&height(*b)))?;
        let high = path
            .iter()
            .copied()
            .max_by(|a, b| height(*a).total_cmp(&height(*b)))?;
        let (under, over) = (height(low), height(high));
        if under > ROOM || over < -ROOM {
            return Some(false);
        }
        let at = if under >= 0.0 {
            low
        } else if over <= 0.0 {
            high
        } else {
            add(low, scale(sub(high, low), under / (under - over)))
        };
        let helper = if normal.first().is_some_and(|x| x.abs() < 0.9) {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let x = unit(cross(helper, normal))?;
        let y = cross(normal, x);
        let mut within = false;
        for side in sides {
            let [start, end] = side.ends;
            let [(a, b), (c, d)] = [self.at(start)?, self.at(end)?]
                .map(|p| sub(p, at))
                .map(|p| (dot(p, x), dot(p, y)));
            if (b > 0.0) != (d > 0.0) && a - b * (c - a) / (d - b) > 0.0 {
                within = !within;
            }
        }
        Some(within)
    }

    /// Whether the stored shape `after` has every edge of the `picked` faces where it is here.
    fn is_in(&self, picked: &[usize], after: &Value) -> bool {
        let stored: Vec<(V3, V3)> = after
            .get("edge_geometry")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| match edge(row) {
                Ok(Edge::Line { start, end }) => Some((start, end)),
                _ => None,
            })
            .collect();
        picked
            .iter()
            .flat_map(|face| self.sides_of(*face))
            .all(|side| {
                let [start, end] = side.ends;
                self.at(start).zip(self.at(end)).is_some_and(|(a, b)| {
                    stored.iter().any(|(c, d)| {
                        (close(a, *c) && close(b, *d)) || (close(a, *d) && close(b, *c))
                    })
                })
            })
    }
}

#[cfg(test)]
mod tests;
