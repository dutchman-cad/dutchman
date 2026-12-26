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
//! that isn't shown here is refused, with the reason.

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

pub(super) const NOT_FLAT: &str = "moving several connected faces is supported only when each is flat and has room for a point inside it; other faces are not supported yet";
const UNREAD: &str = "the shape stored before it does not show every face of its body, so moving its faces one at a time can't be checked; this is not supported yet";
const REACH: &str = "its body has a face or an edge whose extent can't be checked, such as a sphere, a torus, a freeform face, or an elliptical edge, so moving its faces one at a time is not supported yet";
const CORNERS: &str = "moving several flat faces is supported only when flat faces meet them at straight edges, and three faces at each of their corners; other shapes are not supported yet";
const SLIDES: &str = "its faces only slide in their own planes; this is not supported yet";
const SMALL: &str = "it moves the plane of a face by 0.001 mm or less, too little to check the faces around it; this is not supported yet";
const TOO_MANY: &str =
    "it moves more flat faces, or its body has more edges, than can be checked; this is not supported yet";
const ORDER: &str =
    "no order of single face moves could be shown to be safe; this is not supported yet";
const AFTER: &str = "moving its faces one at a time could not be shown to give the shape stored after it; this is not supported yet";
const NEWER: &str = "moving several flat faces needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable";

/// One edge of the body, between the corners it ends at.
#[derive(Clone, Debug)]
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
#[derive(Clone, Debug)]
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
/// one after it is stored too, the last step has to end on it. `why` says what already keeps the
/// faces from moving in any order, which stays the reason for faces that aren't flat.
pub(in super::super) fn steps(
    feature: &Value,
    value: &Value,
    ctx: &Context,
    by: V3,
    why: String,
) -> Result<Vec<V3>, String> {
    let state = input_state(feature, value, ctx)?;
    let picked: Vec<&str> = value
        .get("faces")
        .and_then(Value::as_array)
        .and_then(|faces| faces.iter().map(Value::as_str).collect())
        .ok_or(UNREAD)?;
    let kinds: Vec<Option<&str>> = picked.iter().map(|face| kind(&state, face)).collect();
    if kinds.iter().any(|kind| *kind != Some("plane")) {
        return Err(if why != SHARED {
            why
        } else if kinds.contains(&None) {
            UNREAD.to_owned()
        } else {
            named(NOT_FLAT, ctx)
        });
    }
    let (solid, numbers) = Solid::read(&state, &picked)?;
    let (points, end) = solid.moved(&numbers, by).map_err(|why| named(why, ctx))?;
    // As for every other moved face, a step after which no shape of this body is stored is left
    // to the checks of the replay.
    let owner = picked
        .first()
        .and_then(|face| owners(&state).get(face).copied());
    let after = ctx
        .states()
        .zip(feature.get("id").and_then(Value::as_str))
        .and_then(|(states, id)| states.shape_after(id, owner));
    if after.is_some_and(|after| !end.is_in(&numbers, &after, owner)) {
        return Err(AFTER.to_owned());
    }
    if !crate::VersionGate::FlatFaceMoves.supported(ctx.target_version) {
        return Err(NEWER.to_owned());
    }
    Ok(points)
}

/// The refusal `why`. Where it says that flat faces could move, an older target also hears which
/// release that needs.
pub(super) fn named(why: &str, ctx: &Context) -> String {
    if matches!(why, NOT_FLAT | CORNERS)
        && !crate::VersionGate::FlatFaceMoves.supported(ctx.target_version)
    {
        format!("{why}, and flat faces need SolidCraft 0.69 or newer")
    } else {
        why.to_owned()
    }
}

/// The kind of surface `state` says `face` lies on.
fn kind<'v>(state: &'v Value, face: &str) -> Option<&'v str> {
    state
        .get("face_geometry")?
        .as_array()?
        .iter()
        .find(|row| row.get("face").and_then(Value::as_str) == Some(face))?
        .pointer("/surface/kind")?
        .as_str()
}

/// The body each face of `state` is on, as far as it says.
fn owners(state: &Value) -> BTreeMap<&str, &str> {
    state
        .get("face_owners")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row.get("face")?.as_str()?, row.get("body")?.as_str()?)))
        .collect()
}

/// The tip of the cone that a face with these edges lies on, when the face can reach it and no
/// edge ends there. A face that all of two whole rims bound stops short of the tip.
fn hidden_tip(edges: &[Edge]) -> Result<Option<V3>, &'static str> {
    let rims: Vec<(V3, f64, V3, f64)> = edges
        .iter()
        .filter_map(|edge| match edge {
            Edge::Line { .. } => None,
            Edge::Arc {
                center,
                radius,
                axis,
                ..
            } => Some((*center, *radius, *axis, edge_sweep(edge).abs())),
            Edge::Circle {
                center,
                radius,
                axis,
                ..
            } => Some((*center, *radius, *axis, TAU)),
        })
        .collect();
    let &(center, radius, axis, _) = rims.first().ok_or(REACH)?;
    let height = |p: V3| dot(sub(p, center), axis);
    let on_axis = |p: V3| norm(sub(sub(p, center), scale(axis, height(p)))) <= NEAR;
    if edges.iter().any(|edge| {
        let (start, end) = edge.ends();
        on_axis(start) || on_axis(end)
    }) {
        return Ok(None);
    }
    if !rims
        .iter()
        .all(|(other, _, turned, _)| on_axis(*other) && norm(cross(axis, *turned)) <= ANGLE)
    {
        return Err(REACH);
    }
    let &(far, size, _, _) = rims
        .iter()
        .find(|(other, ..)| height(*other).abs() > NEAR)
        .ok_or(REACH)?;
    let whole = |at: f64| {
        let turn: f64 = rims
            .iter()
            .filter(|(other, ..)| (height(*other) - at).abs() <= NEAR)
            .map(|(_, _, _, turn)| turn)
            .sum();
        turn >= TAU - ANGLE
    };
    let up = height(far);
    let between = rims
        .iter()
        .all(|(other, ..)| height(*other).abs() <= NEAR || (height(*other) - up).abs() <= NEAR);
    if between && whole(0.0) && whole(up) {
        return Ok(None);
    }
    if (radius - size).abs() <= NEAR {
        return Err(REACH);
    }
    Ok(Some(add(
        center,
        scale(axis, up * radius / (radius - size)),
    )))
}

impl Solid {
    /// The body that the `picked` faces are on, and their numbers in it. Every face of it has to
    /// be there with all its edges: one that isn't could be in the way unseen.
    fn read(state: &Value, picked: &[&str]) -> Result<(Self, Vec<usize>), &'static str> {
        let rows = |key: &str| state.get(key).and_then(Value::as_array).ok_or(UNREAD);
        let name = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
        let owners = owners(state);
        let owner = picked.first().and_then(|face| owners.get(face));
        let elsewhere = |face: &str| {
            owner
                .zip(owners.get(face))
                .is_some_and(|(owner, other)| owner != other)
        };
        let mut numbers: BTreeMap<&str, usize> = BTreeMap::new();
        for face in rows("faces")? {
            let face = face.as_str().ok_or(UNREAD)?;
            if !elsewhere(face) && numbers.insert(face, numbers.len()).is_some() {
                return Err(UNREAD);
            }
        }
        let unsampled = state
            .get("unsampled_faces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|row| !name(row, "face").is_some_and(|face| elsewhere(&face)));
        let missing = owners
            .keys()
            .any(|face| !elsewhere(face) && !numbers.contains_key(face));
        if unsampled || missing {
            return Err(UNREAD);
        }
        let mut kinds: BTreeMap<usize, &str> = BTreeMap::new();
        for row in rows("face_geometry")? {
            let face = row.get("face").and_then(Value::as_str).ok_or(UNREAD)?;
            let Some(&face) = numbers.get(face) else {
                continue;
            };
            let kind = row
                .pointer("/surface/kind")
                .and_then(Value::as_str)
                .ok_or(UNREAD)?;
            // The edges of these say how far the face reaches.
            if !matches!(kind, "plane" | "cylinder" | "cone") {
                return Err(REACH);
            }
            if kinds.insert(face, kind).is_some() {
                return Err(UNREAD);
            }
        }
        if kinds.len() != numbers.len() {
            return Err(UNREAD);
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
                .get("faces")
                .and_then(Value::as_array)
                .and_then(|faces| faces.iter().map(Value::as_str).collect())
                .ok_or(UNREAD)?;
            if beside.iter().all(|face| elsewhere(face)) {
                continue;
            }
            let faces: BTreeSet<usize> = beside
                .iter()
                .map(|face| numbers.get(face).copied())
                .collect::<Option<_>>()
                .ok_or(UNREAD)?;
            if !names.insert(name(row, "edge").ok_or(UNREAD)?) {
                return Err(UNREAD);
            }
            if sides.len() >= SIDES {
                return Err(TOO_MANY);
            }
            let edge = edge(row).map_err(|_| REACH)?;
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
            let edges = around.remove(&face).ok_or(REACH)?;
            faces.push(match kinds.get(&face).copied() {
                Some("plane") => {
                    let boundary = outline(&edges);
                    let points = samples(&boundary);
                    Some(plane(std::slice::from_ref(&boundary), &points).map_err(|_| UNREAD)?)
                }
                Some("cone") => {
                    if let Some(tip) = hidden_tip(&edges)? {
                        // No edge ends there, so a side without a length stands for it.
                        let tip = corner(tip);
                        sides.push(Side {
                            ends: [tip, tip],
                            round: None,
                            faces: BTreeSet::from([face]),
                        });
                    }
                    None
                }
                _ => None,
            });
        }
        let found: Vec<usize> = picked
            .iter()
            .map(|face| numbers.get(face).copied())
            .collect::<Option<_>>()
            .ok_or(UNREAD)?;
        if found.iter().collect::<BTreeSet<_>>().len() != found.len() {
            return Err(UNREAD);
        }
        let solid = Self {
            corners,
            sides,
            faces,
        };
        Ok((solid, found))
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
    fn moved(&self, picked: &[usize], by: V3) -> Result<(Vec<V3>, Self), &'static str> {
        let mut left = Vec::new();
        for &face in picked {
            self.neighbors(face).ok_or(CORNERS)?;
            let (_, normal) = self.flat(face).ok_or(CORNERS)?;
            let shift = dot(normal, by).abs();
            if shift <= KEPT {
                continue;
            }
            if shift <= ROOM {
                return Err(SMALL);
            }
            // The planes have to state every corner where the body has it.
            let stated = self.corners_of(face).into_iter().all(|corner| {
                self.around(corner)
                    .and_then(|faces| self.meeting(faces))
                    .zip(self.at(corner))
                    .is_some_and(|(meeting, at)| close(meeting, at))
            });
            if !stated {
                return Err(CORNERS);
            }
            left.push(face);
        }
        if left.is_empty() {
            return Err(SLIDES);
        }
        if left.len() > MOVES {
            return Err(TOO_MANY);
        }
        let mut points = Vec::with_capacity(left.len());
        let mut now = self.clone();
        while !left.is_empty() {
            // Steps that work keep every corner, so taking one never leads elsewhere.
            let (index, point, next) = left
                .iter()
                .enumerate()
                .find_map(|(index, &face)| {
                    let next = now.step(face, by)?;
                    Some((index, now.pick(face)?, next))
                })
                .ok_or(ORDER)?;
            left.remove(index);
            points.push(point);
            now = next;
        }
        Ok((points, now))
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

    /// Whether the stored shape `after` has each of the `picked` faces as it is here: a face with
    /// exactly these edges. Only faces of the body `owner` count, when that shape has it.
    fn is_in(&self, picked: &[usize], after: &Value, owner: Option<&str>) -> bool {
        let owners = owners(after);
        let owner = owner.filter(|owner| owners.values().any(|held| held == owner));
        let list = |key: &str| {
            after
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        // A face that could not be sampled is not among these. It may have edges nobody states.
        let mut stored: BTreeMap<&str, Vec<Option<(V3, V3)>>> = list("faces")
            .filter_map(Value::as_str)
            .filter(|face| owner.is_none_or(|owner| owners.get(face) == Some(&owner)))
            .map(|face| (face, Vec::new()))
            .collect();
        for row in list("edge_geometry") {
            let straight = match edge(row) {
                Ok(Edge::Line { start, end }) => Some((start, end)),
                _ => None,
            };
            let beside = row.get("faces").and_then(Value::as_array);
            for face in beside.into_iter().flatten().filter_map(Value::as_str) {
                if let Some(edges) = stored.get_mut(face) {
                    edges.push(straight);
                }
            }
        }
        picked.iter().all(|face| {
            let ours: Option<Vec<(V3, V3)>> = self
                .sides_of(*face)
                .map(|side| {
                    let [start, end] = side.ends;
                    self.at(start).zip(self.at(end))
                })
                .collect();
            ours.is_some_and(|ours| {
                stored.values().any(|theirs| {
                    theirs.len() == ours.len()
                        && ours.iter().all(|(a, b)| {
                            theirs.iter().flatten().any(|(c, d)| {
                                (close(*a, *c) && close(*b, *d)) || (close(*a, *d) && close(*b, *c))
                            })
                        })
                })
            })
        })
    }
}

#[cfg(test)]
mod tests;
