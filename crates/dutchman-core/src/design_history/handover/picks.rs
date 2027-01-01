//! Picked edges and faces, each with how it is known.

use std::f64::consts::{FRAC_PI_4, TAU};

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, rows, text};
use super::super::ops;
use super::geometry::{self, cross, dot, field3, P3};
use super::Source;
use crate::input_edges::off_segment;

/// The most straight steps a curved edge is cut into to find a point inside a flat face.
const STEPS: u32 = 32;
/// The steps a curved edge is cut into on a cylinder or a cone.
const ROUND_STEPS: u32 = 128;
/// The most edges of a round face followed to find a point inside it.
const ROUND_EDGES: usize = 256;
/// How far (mm) an edge may lie from the surface of its face, and its ends from each other.
const ON_FACE: f64 = 1e-3;
/// How far (rad) an edge along the axis may turn around it by rounding.
const UPRIGHT: f64 = 1e-7;

/// The stored shape just before `step`, as the projection sampled it.
pub(super) fn state_before<'a>(source: &Source<'a>, step: &str) -> Option<&'a Value> {
    let plan = source.plan;
    plan.input_topologies
        .iter()
        .find(|state| text(state, "input_of") == Some(step) && state.get("selection_at").is_none())
}

fn unknown(of: &str, reason: &str) -> Value {
    json!({"of": of, "known": "no", "reason": reason})
}

/// The edges a fillet or chamfer set picks, and whether the source runs the blend on along
/// tangent edges. A pick that finds no edge of the stored shape keeps what it says itself.
pub(super) fn blend_edges(
    source: &Source<'_>,
    step: &str,
    selection: &Value,
) -> (Vec<Value>, bool) {
    let spreads = selection.pointer("/picks/kind").and_then(Value::as_str) == Some("rule")
        && selection
            .pointer("/picks/value/resolved")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
        && rows(
            selection.pointer("/picks/value").unwrap_or(&Value::Null),
            "terms",
        )
        .any(|term| term.pointer("/propagation/kind").and_then(Value::as_str) == Some("connected"));
    if super::super::face_edges::face_rule(selection).is_some() {
        return (face_rule_edges(source, step, selection), spreads);
    }
    let picks = match ops::blend_picks(selection) {
        Ok(picks) => picks,
        Err(reason) => return (vec![unknown("edge", &reason)], spreads),
    };
    let pinned = selection.pointer("/at/kind").and_then(Value::as_str) == Some("pinned");
    let mut states = source.plan.input_topologies.iter().filter(|state| {
        text(state, "input_of") == Some(step)
            && if pinned {
                state.get("selection_at") == selection.get("at")
            } else {
                state.get("selection_at").is_none()
            }
    });
    // Two states for one selection prove nothing about which the source meant.
    let state = states
        .next()
        .filter(|_| states.next().is_none())
        .map(|state| source.plan.whole(state));
    let state = state.as_deref();
    let mut edges: Vec<Value> = Vec::new();
    for pick in picks {
        let edge = {
            let found = state
                .ok_or_else(|| "the file stores no shape from before this step".to_owned())
                .and_then(|state| {
                    let members = state
                        .get("edges")
                        .and_then(Value::as_array)
                        .ok_or("the stored shape lists no edges")?;
                    let id = ops::resolve_blend_edge(pick, state, members)?;
                    stored_edge(source, step, state, id, pinned)
                        .ok_or_else(|| "the stored edge has no readable curve".to_owned())
                });
            match found {
                Ok(edge) => edge,
                Err(reason) => described(pick, &reason),
            }
        };
        // Two picks can name one edge. Edges that aren't known stay apart: they may differ.
        let again = text(&edge, "known") == Some("stored") && edges.contains(&edge);
        if !again {
            edges.push(edge);
        }
    }
    (edges, spreads)
}

fn straight(edge: &Value, of: &str) -> Value {
    let end = |key: &str| edge.get(key).and_then(super::super::json::vector);
    let Some((start, end)) = end("start").zip(end("end")) else {
        return unknown(of, "an end of the edge it names is not stated");
    };
    let middle = geometry::along(start, geometry::along(end, start, -1.0), 0.5);
    json!({"of": of, "known": "described",
        "reason": "the file gives its two ends and no stored shape to find it on",
        "edge": {"curve": {"kind": "line", "start": start, "end": end},
            "start": start, "end": end, "middle": middle}})
}

/// The edges of a selection that takes the edges of faces, as the projection finds them.
fn face_rule_edges(source: &Source<'_>, step: &str, selection: &Value) -> Vec<Value> {
    let found = ops::blend_edges(selection, step, &source.plan.whole_inputs(step));
    let found = match found {
        Ok(found) => found,
        Err(reason) => return vec![unknown("edge", &reason)],
    };
    of_row(source, step, &found, "edge")
}

/// What a pick says about itself: the line or circle the edge lies on, its ends, and a point.
fn described(pick: &Value, reason: &str) -> Value {
    let mut out = unknown("edge", reason);
    let Some(fields) = out.as_object_mut() else {
        return out;
    };
    let Some(witness) = pick.get("witness").filter(|w| w.is_object()) else {
        return out;
    };
    let mut edge = Map::new();
    if let Some([curve]) = witness
        .get("curves")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        edge.insert("curve".into(), geometry::curve(curve));
    }
    if let Some([start, end]) = witness
        .get("endpoints")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        if let (Some(start), Some(end)) = (
            super::super::json::vector(start),
            super::super::json::vector(end),
        ) {
            edge.insert("start".into(), json!(start));
            edge.insert("end".into(), json!(end));
        }
    }
    if let Some(point) = field3(witness, "point") {
        edge.insert("middle".into(), json!(point));
    }
    if !edge.is_empty() {
        fields.insert("known".into(), json!("described"));
        fields.insert("edge".into(), Value::Object(edge));
    }
    out
}

/// An edge of a stored shape.
fn stored_edge(
    source: &Source<'_>,
    step: &str,
    state: &Value,
    id: &str,
    pinned: bool,
) -> Option<Value> {
    let sample = rows(state, "edge_geometry").find(|row| text(row, "edge") == Some(id))?;
    let mut start = field3(sample, "start")?;
    let mut end = field3(sample, "end")?;
    let mut direction = field3(sample, "tangent")?;
    let carrier = sample
        .get("carrier")
        .filter(|_| text(sample, "curve_kind") != Some("line"));
    let (curve, from, to) = match carrier {
        Some(carrier) => {
            let curve = geometry::curve(carrier.get("curve")?);
            let [from, to] = carrier.get("range")?.as_array()?.as_slice() else {
                return None;
            };
            let (from, to) = (from.as_f64()?, to.as_f64()?);
            // The stored edge may run against its curve. Here an edge always starts at `from`.
            if let (Some(first), Some(last)) = (
                geometry::curve_point(&curve, from),
                geometry::curve_point(&curve, to),
            ) {
                let apart = |a: P3, b: P3| {
                    let between = geometry::along(a, b, -1.0);
                    dot(between, between)
                };
                if apart(first, end) + apart(last, start) < apart(first, start) + apart(last, end) {
                    std::mem::swap(&mut start, &mut end);
                }
            }
            let middle = (from + to) / 2.0;
            let step = (to - from) * 1e-3;
            if let (Some(before), Some(after)) = (
                geometry::curve_point(&curve, middle - step),
                geometry::curve_point(&curve, middle + step),
            ) {
                if dot(geometry::along(after, before, -1.0), direction) < 0.0 {
                    direction = geometry::along([0.0; 3], direction, -1.0);
                }
            }
            (curve, from, to)
        }
        // Its two ends don't say how a curve runs between them.
        None if !straight_sample(sample) => return None,
        // A straight edge is its two ends, as a line in a sketch is.
        None => {
            if dot(geometry::along(end, start, -1.0), direction) < 0.0 {
                direction = geometry::along([0.0; 3], direction, -1.0);
            }
            (
                json!({"kind": "line", "start": start, "end": end}),
                0.0,
                1.0,
            )
        }
    };
    let mut edge = json!({"start": start, "end": end, "middle": field3(sample, "interior")?,
        "direction": direction, "curve": curve, "from": from, "to": to});
    let fields = edge.as_object_mut()?;
    let beside: Vec<Value> = rows(sample, "faces")
        .filter_map(Value::as_str)
        .filter_map(|face| face_row(source, step, state, face, pinned))
        .collect();
    fields.insert("faces".into(), json!(beside));
    Some(json!({"of": "edge", "known": "stored", "id": id, "edge": edge}))
}

/// A face of a stored shape: its surface, its body, and a point on it.
fn face_row(
    source: &Source<'_>,
    step: &str,
    state: &Value,
    id: &str,
    pinned: bool,
) -> Option<Value> {
    let row = rows(state, "face_geometry").find(|row| text(row, "face") == Some(id))?;
    let body = rows(state, "face_owners")
        .find(|row| text(row, "face") == Some(id))
        .and_then(|row| text(row, "body"));
    // The projection states surfaces in their body's own frame but edges in the model's. The two
    // are one frame only when the body is not moved.
    let apart = if pinned {
        Some("a body of an earlier shape")
    } else {
        (!(source.unmoved)(step, body?)).then_some("a moved body")
    };
    if let Some(why) = apart {
        return Some(json!({"id": id, "body": body,
        "surface": {"kind": "unread", "source_kind": why, "reason": format!(
            "the file stores its surface apart from the place of {why}, which we don't work out yet"
        )}}));
    }
    let reversed = row.get("reversed").and_then(Value::as_bool)?;
    let surface = geometry::surface(row.get("surface")?, reversed);
    let mut out = json!({"id": id, "body": body, "surface": surface});
    let edges: Vec<&Value> = rows(state, "edge_geometry")
        .filter(|sample| rows(sample, "faces").any(|face| face.as_str() == Some(id)))
        .collect();
    let rims: Vec<&Value> = edges
        .iter()
        .copied()
        .filter(|sample| bounds(sample, id))
        .collect();
    let (point, place) = match inside(&surface, &rims) {
        Some(point) => (Some(point), "inside"),
        None => (
            edges.first().and_then(|sample| field3(sample, "interior")),
            "border",
        ),
    };
    if let (Some(point), Some(fields)) = (point, out.as_object_mut()) {
        fields.insert("point".into(), json!(point));
        fields.insert("point_on".into(), json!(place));
    }
    Some(out)
}

/// Whether an edge is on the border of a face. One the face meets on both sides, such as the seam
/// of a cylinder or a slit, lists the face twice and has the face all around it.
fn bounds(sample: &Value, face: &str) -> bool {
    rows(sample, "faces")
        .filter(|beside| beside.as_str() == Some(face))
        .count()
        == 1
}

/// A point inside a face, from its surface and all the edges of its border. `None` when the edges
/// don't prove one. On a sphere or a torus they never do: a boundary there has the face on one side and the
/// rest of the surface on the other, and the edges alone don't say which is which.
pub(super) fn inside(surface: &Value, edges: &[&Value]) -> Option<P3> {
    match text(surface, "kind")? {
        "plane" => inside_flat(surface, edges),
        "cylinder" | "cone" => inside_round(surface, edges),
        _ => None,
    }
}

/// A point inside a flat face: the middle of the widest stretch of the face on one of a few
/// straight cuts across it. `None` when an edge cannot be followed.
fn inside_flat(surface: &Value, edges: &[&Value]) -> Option<P3> {
    let origin = field3(surface, "origin")?;
    let normal = field3(surface, "normal")?;
    let [nx, ny, nz] = normal.map(f64::abs);
    let helper = if nx <= ny && nx <= nz {
        [1.0, 0.0, 0.0]
    } else if ny <= nz {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let x = cross(helper, normal);
    let length = dot(x, x).sqrt();
    if !length.is_finite() || length <= 1e-9 {
        return None;
    }
    let x = x.map(|n| n / length);
    let y = cross(normal, x);
    let flat = |p: P3| {
        let from = geometry::along(p, origin, -1.0);
        [dot(from, x), dot(from, y)]
    };
    let mut segments = Vec::new();
    for sample in edges {
        let mut points = Vec::new();
        match sample.get("carrier") {
            Some(carrier) if text(sample, "curve_kind").is_some_and(|shape| shape != "line") => {
                let curve = geometry::curve(carrier.get("curve")?);
                let [from, to] = carrier.get("range")?.as_array()?.as_slice() else {
                    return None;
                };
                let (from, to) = (from.as_f64()?, to.as_f64()?);
                for step in 0..=STEPS {
                    let part = f64::from(step) / f64::from(STEPS);
                    points.push(flat(geometry::curve_point(
                        &curve,
                        from + (to - from) * part,
                    )?));
                }
            }
            _ if !straight_sample(sample) => return None,
            _ => points.extend([flat(field3(sample, "start")?), flat(field3(sample, "end")?)]),
        }
        segments.extend(
            points
                .iter()
                .copied()
                .zip(points.iter().copied().skip(1))
                .collect::<Vec<_>>(),
        );
    }
    let heights = || segments.iter().flat_map(|([_, a], [_, b])| [*a, *b]);
    let low = heights().fold(f64::INFINITY, f64::min);
    let high = heights().fold(f64::NEG_INFINITY, f64::max);
    if !(high - low).is_finite() || high - low <= 1e-9 {
        return None;
    }
    let mut best: Option<(f64, [f64; 2])> = None;
    // Uneven parts, so a cut rarely runs through a corner.
    for part in [0.4871, 0.2713, 0.7319, 0.1137, 0.8923] {
        let cut = low + (high - low) * part;
        let mut hits: Vec<f64> = segments
            .iter()
            .filter(|([_, a], [_, b])| (*a <= cut) != (*b <= cut))
            .map(|([ax, ay], [bx, by])| ax + (bx - ax) * (cut - ay) / (by - ay))
            .collect();
        hits.sort_by(f64::total_cmp);
        if !hits.len().is_multiple_of(2) {
            continue;
        }
        for [a, b] in hits.as_chunks::<2>().0 {
            if best.is_none_or(|(width, _)| b - a > width) {
                best = Some((b - a, [(a + b) / 2.0, cut]));
            }
        }
    }
    let (width, [u, v]) = best?;
    (width > 1e-6).then(|| geometry::along(geometry::along(origin, x, u), y, v))
}

/// Whether the stored edge is a straight one. One without a kind of its own counts as straight.
fn straight_sample(sample: &Value) -> bool {
    text(sample, "curve_kind").is_none_or(|shape| shape == "line")
}

/// The angle between two directions, brought to within half a turn either way.
fn half_turn(angle: f64) -> f64 {
    angle - (angle / TAU).round() * TAU
}

/// A cylinder or a cone unrolled into the angle around its axis and the height along it.
struct Round {
    origin: P3,
    axis: P3,
    x: P3,
    y: P3,
    radius: f64,
    /// How much the radius grows with each millimeter of height.
    slope: f64,
}

impl Round {
    fn new(surface: &Value) -> Option<Self> {
        let axis = field3(surface, "axis")?;
        let [nx, ny, nz] = axis.map(f64::abs);
        if (dot(axis, axis) - 1.0).abs() > 1e-9 {
            return None;
        }
        let helper = if nx <= ny && nx <= nz {
            [1.0, 0.0, 0.0]
        } else if ny <= nz {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let x = cross(helper, axis);
        let length = dot(x, x).sqrt();
        let x = x.map(|n| n / length);
        let slope = match geometry::number(surface, "half_angle") {
            Some(angle) => angle.tan(),
            None => 0.0,
        };
        let radius = geometry::number(surface, "radius")?.abs();
        (slope.is_finite() && x.iter().all(|n| n.is_finite())).then_some(Self {
            origin: field3(surface, "origin")?,
            axis,
            x,
            y: cross(axis, x),
            radius,
            slope,
        })
    }

    /// The radius at a height. Below zero it is the other half of a double cone.
    fn at(&self, height: f64) -> f64 {
        self.radius + self.slope * height
    }

    /// The height of a cone's tip.
    fn tip(&self) -> Option<f64> {
        (self.slope.abs() > 1e-9).then(|| -self.radius / self.slope)
    }

    fn point(&self, angle: f64, height: f64) -> P3 {
        let radius = self.at(height);
        let foot = geometry::along(self.origin, self.axis, height);
        let out = geometry::along(foot, self.x, radius * angle.cos());
        geometry::along(out, self.y, radius * angle.sin())
    }

    /// Where a point of the surface is when it's unrolled. The tip has no angle. `None` when the
    /// point is off the surface or on the other half of a double cone.
    fn unrolled(&self, point: P3) -> Option<(Option<f64>, f64)> {
        let from = geometry::along(point, self.origin, -1.0);
        let height = dot(from, self.axis);
        let (across, up) = (dot(from, self.x), dot(from, self.y));
        let radius = self.at(height);
        if radius < -ON_FACE || (across.hypot(up) - radius).abs() > ON_FACE {
            return None;
        }
        let angle = (radius > 2.0 * ON_FACE).then(|| up.atan2(across));
        Some((angle, height))
    }
}

/// An edge of a round face, unrolled.
struct Unrolled {
    points: Vec<P3>,
    /// The angle, without jumps from one point to the next, and the height.
    flat: Vec<(f64, f64)>,
    /// How far the curve may leave the straight lines between `points`.
    bulge: f64,
}

impl Unrolled {
    fn new(round: &Round, sample: &Value) -> Option<Self> {
        let carrier = sample
            .get("carrier")
            .filter(|_| text(sample, "curve_kind") != Some("line"));
        let mut points = Vec::new();
        if let Some(carrier) = carrier {
            let curve = geometry::curve(carrier.get("curve")?);
            let [from, to] = carrier.get("range")?.as_array()?.as_slice() else {
                return None;
            };
            let (from, to) = (from.as_f64()?, to.as_f64()?);
            for step in 0..=ROUND_STEPS {
                let part = f64::from(step) / f64::from(ROUND_STEPS);
                points.push(geometry::curve_point(&curve, from + (to - from) * part)?);
            }
        } else if straight_sample(sample) {
            let (start, end) = (field3(sample, "start")?, field3(sample, "end")?);
            // The middle shows whether a straight edge runs along the surface or cuts through.
            let middle = geometry::along(start, geometry::along(end, start, -1.0), 0.5);
            points.extend([start, middle, end]);
        } else {
            return None;
        }
        let mut places = points
            .iter()
            .map(|point| round.unrolled(*point))
            .collect::<Option<Vec<_>>>()?;
        // An edge may end at the tip of a cone, where its angle is the one it arrives at.
        let second = places.get(1)?.0;
        let second_last = places.get(places.len().checked_sub(2)?)?.0;
        if let Some((first, _)) = places.first_mut() {
            *first = first.or(second);
        }
        if let Some((last, _)) = places.last_mut() {
            *last = last.or(second_last);
        }
        let mut flat: Vec<(f64, f64)> = Vec::with_capacity(places.len());
        for (angle, height) in places {
            let mut angle = angle?;
            if let Some((before, _)) = flat.last() {
                let step = half_turn(angle - before);
                // A larger step could have gone around the other way.
                if step.abs() > FRAC_PI_4 {
                    return None;
                }
                angle = before + step;
            }
            flat.push((angle, height));
        }
        // How far a point is from the line between the two beside it bounds how far the curve
        // is from the shorter lines through it.
        let bulge = points
            .iter()
            .zip(points.iter().skip(1))
            .zip(points.iter().skip(2))
            .map(|((a, p), b)| off_segment(*p, *a, *b))
            .fold(0.0, f64::max);
        Some(Self {
            points,
            flat,
            bulge,
        })
    }

    /// Whether the edge runs straight along the axis, at one angle.
    fn upright(&self) -> bool {
        self.flat.first().is_some_and(|(first, _)| {
            self.flat
                .iter()
                .all(|(angle, _)| (angle - first).abs() <= UPRIGHT)
        })
    }
}

/// Whether the edges of a round face close around it, so that every line along the axis crosses
/// its border and nothing else. An edge the face meets on both sides, where the surface was cut
/// open, isn't a border. It does no harm when it runs along the axis, and any other one leaves an
/// odd number of ends here.
fn closed(edges: &[Unrolled]) -> bool {
    let mut corners: Vec<P3> = Vec::new();
    // For each corner, how many ends of slanted edges meet there, and the group of corners that
    // upright edges join it to.
    let mut ends: Vec<usize> = Vec::new();
    let mut groups: Vec<usize> = Vec::new();
    for edge in edges {
        let (Some(first), Some(last)) = (edge.points.first(), edge.points.last()) else {
            return false;
        };
        let mut corner = |point: P3| {
            let known = corners.iter().position(|corner| {
                let between = geometry::along(*corner, point, -1.0);
                dot(between, between).sqrt() <= 2.0 * ON_FACE
            });
            known.unwrap_or_else(|| {
                corners.push(point);
                ends.push(0);
                groups.push(groups.len());
                corners.len() - 1
            })
        };
        let (first, last) = (corner(*first), corner(*last));
        if edge.upright() {
            let joined = groups.get(first).copied().zip(groups.get(last).copied());
            if let Some((kept, gone)) = joined {
                for group in &mut groups {
                    if *group == gone {
                        *group = kept;
                    }
                }
            }
        } else {
            for at in [first, last] {
                if let Some(count) = ends.get_mut(at) {
                    *count += 1;
                }
            }
        }
    }
    (0..groups.len()).all(|wanted| {
        groups
            .iter()
            .zip(&ends)
            .filter(|(group, _)| **group == wanted)
            .map(|(_, count)| count)
            .sum::<usize>()
            .is_multiple_of(2)
    })
}

/// A point inside a face of a cylinder or a cone: of the middles of the stretches that a few
/// lines along the axis have inside the face, the one farthest from every edge.
fn inside_round(surface: &Value, edges: &[&Value]) -> Option<P3> {
    if edges.is_empty() || edges.len() > ROUND_EDGES {
        return None;
    }
    let round = Round::new(surface)?;
    let edges = edges
        .iter()
        .map(|sample| Unrolled::new(&round, sample))
        .collect::<Option<Vec<_>>>()?;
    if !closed(&edges) {
        return None;
    }
    let mut angles: Vec<f64> = edges
        .iter()
        .flat_map(|edge| edge.flat.iter().map(|(angle, _)| angle.rem_euclid(TAU)))
        .collect();
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() <= 10.0 * UPRIGHT);
    let gaps = angles.len().checked_sub(1).filter(|gaps| *gaps > 0)?;
    let mut best: Option<(f64, P3)> = None;
    // Lines between the angles of the edges, so a line rarely runs along one.
    for part in [48_usize, 27, 73, 11, 89] {
        let at = gaps * part / 100;
        let (Some(before), Some(after)) = (angles.get(at), angles.get(at + 1)) else {
            continue;
        };
        // A line this close to an upright edge could cross it by rounding.
        if after - before <= 100.0 * UPRIGHT {
            continue;
        }
        let cut = before + (after - before) * 0.4871;
        let mut hits: Vec<f64> = Vec::new();
        for edge in edges.iter().filter(|edge| !edge.upright()) {
            for ((a, low), (b, high)) in edge.flat.iter().zip(edge.flat.iter().skip(1)) {
                // The same line, on the turn this step is on.
                let cut = cut + ((a - cut) / TAU).round() * TAU;
                if (*a <= cut) != (*b <= cut) {
                    hits.push(low + (high - low) * (cut - a) / (b - a));
                }
            }
        }
        hits.sort_by(f64::total_cmp);
        if !hits.len().is_multiple_of(2) {
            // Beyond the last edge there is only the tip of a cone.
            let Some(tip) = round.tip() else {
                continue;
            };
            hits.push(tip);
            hits.sort_by(f64::total_cmp);
        }
        for [low, high] in hits.as_chunks::<2>().0 {
            let point = round.point(cut, (low + high) / 2.0);
            let clear = edges
                .iter()
                .flat_map(|edge| {
                    let bulge = edge.bulge;
                    edge.points
                        .iter()
                        .zip(edge.points.iter().skip(1))
                        .map(move |(a, b)| off_segment(point, *a, *b) - bulge)
                })
                .fold(f64::INFINITY, f64::min);
            if best.is_none_or(|(most, _)| clear > most) {
                best = Some((clear, point));
            }
        }
    }
    best.filter(|(clear, _)| *clear > 2.0 * ON_FACE)
        .map(|(_, point)| point)
}

/// The faces or edges a projected row picks.
pub(super) fn of_row(source: &Source<'_>, step: &str, selection: &Value, of: &str) -> Vec<Value> {
    let value = payload(selection);
    match kind(selection) {
        // Straight edges the file gives by their two ends, with no stored shape to find them on.
        Some("stored_edges") => value
            .as_array()
            .into_iter()
            .flatten()
            .map(|edge| straight(edge, of))
            .collect(),
        Some("historical") => {
            let state = text(value, "state");
            let Some(state) = source
                .plan
                .input_topologies
                .iter()
                .find(|row| text(row, "id") == state && state.is_some())
            else {
                return vec![unknown(of, "the shape it was picked on is not stored")];
            };
            let state = source.plan.whole(state);
            let state: &Value = &state;
            let pinned = state.get("selection_at").is_some();
            let key = if of == "edge" { "edges" } else { "faces" };
            rows(value, key)
                .filter_map(Value::as_str)
                .map(|id| {
                    let found = if of == "edge" {
                        stored_edge(source, step, state, id, pinned)
                    } else {
                        face_row(source, step, state, id, pinned).map(
                            |face| json!({"of": "face", "known": "stored", "id": id, "face": face}),
                        )
                    };
                    found.unwrap_or_else(|| {
                        let mut out =
                            unknown(of, "the stored shape holds no readable geometry for it");
                        if let Some(fields) = out.as_object_mut() {
                            fields.insert("id".into(), json!(id));
                        }
                        out
                    })
                })
                .collect()
        }
        // Faces named by id alone: known when the shape before this step holds that very face, and
        // otherwise only a face of the final shape.
        Some("faces") => {
            let before = state_before(source, step)
                .filter(|_| of == "face")
                .map(|state| source.plan.whole(state));
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|id| {
                    let stored = before
                        .as_deref()
                        .and_then(|state| face_row(source, step, state, id, false));
                    if let Some(face) = stored {
                        return json!({"of": "face", "known": "stored", "id": id, "face": face});
                    }
                    json!({"of": of, "known": "no", "id": id,
                        "reason": "the file names it on the final shape, not on the shape before this step"})
                })
                .collect()
        }
        _ => vec![unknown(of, "the file's pick is not readable yet")],
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::*;

    fn at(p: P3) -> Value {
        let [x, y, z] = p;
        json!({"x": x, "y": y, "z": z})
    }

    /// A shaft of radius 5 along z.
    fn shaft() -> Value {
        json!({"kind": "cylinder", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
            "radius": 5.0, "material": "inside"})
    }

    /// A cone of radius 5 at height 0 that ends in a tip at height 5.
    fn cone() -> Value {
        json!({"kind": "cone", "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
            "radius": 5.0, "half_angle": -PI / 4.0, "material": "inside"})
    }

    /// An arc around z at a height.
    fn arc(radius: f64, height: f64, from: f64, to: f64) -> Value {
        json!({"curve_kind": "circle", "carrier": {"range": [from, to], "curve": {
            "kind": "circle", "center": at([0.0, 0.0, height]), "axis": at([0.0, 0.0, 1.0]),
            "ref_direction": at([1.0, 0.0, 0.0]), "radius": radius}}})
    }

    fn line(start: P3, end: P3) -> Value {
        json!({"curve_kind": "line", "start": at(start), "end": at(end)})
    }

    /// A point of the shaft at an angle and a height.
    fn on(angle: f64, height: f64) -> P3 {
        [5.0 * angle.cos(), 5.0 * angle.sin(), height]
    }

    fn found(surface: &Value, edges: &[Value]) -> Option<P3> {
        inside(surface, &edges.iter().collect::<Vec<_>>())
    }

    fn turn(point: P3) -> f64 {
        point[1].atan2(point[0])
    }

    #[test]
    fn a_band_around_a_shaft_has_a_point_at_half_its_height() {
        let rings = [arc(5.0, 0.0, 0.0, TAU), arc(5.0, 8.0, 0.0, TAU)];
        let bare = found(&shaft(), &rings).unwrap();
        assert!((bare[2] - 4.0).abs() < 1e-9, "{bare:?}");
        assert!((bare[0].hypot(bare[1]) - 5.0).abs() < 1e-9, "{bare:?}");
        // The seam, where the surface was cut open, changes nothing.
        let [low, high] = rings;
        let seam = line(on(0.0, 0.0), on(0.0, 8.0));
        let cut = found(&shaft(), &[low, seam, high]).unwrap();
        assert!((cut[2] - 4.0).abs() < 1e-9, "{cut:?}");
    }

    #[test]
    fn a_strip_of_a_shaft_has_its_point_between_its_sides() {
        // From three quarters of a right angle to one and a quarter, 0 to 2 high.
        let (from, to) = (0.75 * FRAC_PI_2, 1.25 * FRAC_PI_2);
        let point = found(
            &shaft(),
            &[
                arc(5.0, 0.0, from, to),
                line(on(to, 0.0), on(to, 2.0)),
                arc(5.0, 2.0, from, to),
                line(on(from, 0.0), on(from, 2.0)),
            ],
        )
        .unwrap();
        assert!((point[2] - 1.0).abs() < 1e-9, "{point:?}");
        assert!(turn(point) > from && turn(point) < to, "{point:?}");
    }

    #[test]
    fn a_strip_across_the_start_of_the_angle_is_found_too() {
        let edges = [
            arc(5.0, 0.0, -0.5, 0.5),
            line(on(0.5, 0.0), on(0.5, 2.0)),
            arc(5.0, 2.0, -0.5, 0.5),
            line(on(-0.5, 0.0), on(-0.5, 2.0)),
        ];
        let point = found(&shaft(), &edges).unwrap();
        assert!((point[2] - 1.0).abs() < 1e-9, "{point:?}");
        assert!(turn(point).abs() < 0.5, "{point:?}");
    }

    #[test]
    fn a_cone_with_its_tip_has_a_point_between_the_ring_and_the_tip() {
        let ring = arc(5.0, 0.0, 0.0, TAU);
        let seam = line([5.0, 0.0, 0.0], [0.0, 0.0, 5.0]);
        for edges in [vec![ring.clone()], vec![ring, seam]] {
            let point = found(&cone(), &edges).unwrap();
            assert!((point[2] - 2.5).abs() < 1e-9, "{point:?}");
            assert!((point[0].hypot(point[1]) - 2.5).abs() < 1e-9, "{point:?}");
        }
    }

    #[test]
    fn a_blunt_cone_has_a_point_between_its_rings() {
        let rings = [arc(5.0, 0.0, 0.0, TAU), arc(3.0, 2.0, 0.0, TAU)];
        let point = found(&cone(), &rings).unwrap();
        assert!((point[2] - 1.0).abs() < 1e-9, "{point:?}");
    }

    #[test]
    fn a_round_face_whose_edges_prove_nothing_has_no_inside_point() {
        let ring = arc(5.0, 0.0, 0.0, TAU);
        let half = arc(5.0, 8.0, 0.0, PI);
        // One ring of a shaft: the face could go up or down.
        assert_eq!(found(&shaft(), std::slice::from_ref(&ring)), None);
        // A border that isn't closed.
        assert_eq!(found(&shaft(), &[ring.clone(), half]), None);
        // An edge off the surface, and a straight one that cuts through it.
        let off = arc(5.5, 8.0, 0.0, TAU);
        assert_eq!(found(&shaft(), &[ring.clone(), off]), None);
        let through = line(on(0.0, 0.0), on(PI, 0.0));
        assert_eq!(found(&shaft(), &[ring.clone(), through]), None);
        // An edge whose curve isn't stored.
        let bare = json!({"curve_kind": "circle", "start": at(on(0.0, 8.0)),
            "end": at(on(0.0, 8.0))});
        assert_eq!(found(&shaft(), &[ring, bare]), None);
        assert_eq!(found(&shaft(), &[]), None);
    }

    #[test]
    fn a_band_too_thin_for_a_sure_point_has_none() {
        let rings = [arc(5.0, 0.0, 0.0, TAU), arc(5.0, 0.003, 0.0, TAU)];
        assert_eq!(found(&shaft(), &rings), None);
    }

    #[test]
    fn a_sphere_and_a_torus_have_no_inside_point() {
        let ring = arc(5.0, 0.0, 0.0, TAU);
        let sphere = json!({"kind": "sphere", "center": [0.0, 0.0, 0.0], "radius": 5.0,
            "material": "inside"});
        let torus = json!({"kind": "torus", "center": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
            "major_radius": 4.0, "minor_radius": 1.0, "material": "inside"});
        for surface in [sphere, torus] {
            assert_eq!(found(&surface, std::slice::from_ref(&ring)), None);
        }
    }

    #[test]
    fn a_flat_face_with_a_curved_edge_that_is_not_stored_has_no_inside_point() {
        let plane = json!({"kind": "plane", "origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]});
        let corners = [
            [0.0, 0.0, 0.0],
            [9.0, 0.0, 0.0],
            [9.0, 9.0, 0.0],
            [0.0, 9.0, 0.0],
        ];
        let mut edges: Vec<Value> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| line(*a, *b))
            .collect();
        assert!(found(&plane, &edges).is_some());
        // A round hole whose curve is gone could be anywhere around its one corner.
        edges.push(json!({"curve_kind": "circle", "start": at([4.0, 4.0, 0.0]),
            "end": at([4.0, 4.0, 0.0])}));
        assert_eq!(found(&plane, &edges), None);
    }

    #[test]
    fn an_edge_with_the_face_on_both_sides_is_no_border() {
        assert!(bounds(&json!({"faces": ["a", "b"]}), "a"));
        assert!(!bounds(&json!({"faces": ["a", "a"]}), "a"));
        assert!(!bounds(&json!({"faces": ["b"]}), "a"));
        // A square with a square hole from 4 to 5, and a slit on each side of the hole.
        let square = |low: f64, high: f64| {
            let corners = [[low, low], [high, low], [high, high], [low, high]];
            let sides: Vec<Value> = corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|([ax, ay], [bx, by])| {
                    let mut side = line([*ax, *ay, 0.0], [*bx, *by, 0.0]);
                    side["faces"] = json!(["f", "other"]);
                    side
                })
                .collect();
            sides
        };
        let mut edges = square(0.0, 9.0);
        edges.extend(square(4.0, 5.0));
        for x in [2.0, 7.0] {
            let mut slit = line([x, 1.0, 0.0], [x, 8.0, 0.0]);
            slit["faces"] = json!(["f", "f"]);
            edges.push(slit);
        }
        let plane = json!({"kind": "plane", "origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]});
        let rims: Vec<&Value> = edges.iter().filter(|edge| bounds(edge, "f")).collect();
        assert_eq!(rims.len(), 8);
        let [x, y, _] = inside(&plane, &rims).unwrap();
        let hole = |n: f64| (4.0..=5.0).contains(&n);
        assert!(!(hole(x) && hole(y)), "{x} {y}");
        assert!(x > 0.0 && x < 9.0 && y > 0.0 && y < 9.0, "{x} {y}");
    }

    #[test]
    fn a_described_edge_on_a_parabola_keeps_its_curve() {
        let pick = json!({"witness": {"curves": [{"kind": "parabola",
            "vertex": at([0.0, 0.0, 0.0]), "axis": at([0.0, 0.0, 1.0]),
            "major_direction": at([1.0, 0.0, 0.0]), "focal_distance": 2.0}]}});
        let out = described(&pick, "why");
        assert_eq!(out["known"], "described");
        assert_eq!(out["edge"]["curve"]["kind"], "parabola");
        assert_eq!(out["edge"]["curve"]["focal_length"], 2.0);
    }
}
