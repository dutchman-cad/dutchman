//! Where a profile swept from a new place ends: how far a face of a stored model state lies
//! from it, proved from the state's own sampled edges.
//!
//! Only flat faces square to the sweep can be the end, with convex outlines of straight edges
//! and of arcs that round their corners. They must cover the whole box around the profile, and
//! nothing else may be in the way. Whatever is not proved is refused.

use std::collections::BTreeMap;

use serde_json::Value;

use super::json::{kind, text, vector};

pub(super) type V3 = [f64; 3];

/// Points closer than this (mm) are the same point, and planes one plane.
const NEAR: f64 = 1e-6;
/// How far (as a cosine) two directions may be from parallel.
const PARALLEL: f64 = 1e-9;
/// The most faces and edges of a state that are compared.
const MAX_RECORDS: usize = 10_000;
/// The most edges of one face that are compared with each other.
const MAX_FACE_EDGES: usize = 512;

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn scale(a: V3, by: f64) -> V3 {
    a.map(|v| v * by)
}

pub(super) fn unit(a: V3) -> Option<V3> {
    let length = dot(a, a).sqrt();
    (length.is_finite() && length > 1e-12).then(|| scale(a, 1.0 / length))
}

pub(super) fn parallel(a: V3, b: V3) -> bool {
    dot(a, b).abs() >= 1.0 - PARALLEL
}

/// The box around a swept profile: the corners of its cross-section where the sweep starts,
/// and the unit direction of travel.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sweep {
    pub(super) corners: [V3; 4],
    pub(super) travel: V3,
}

/// A box in the sweep's own axes, the third of which is the travel.
#[derive(Debug, Clone, Copy)]
struct Span {
    low: V3,
    high: V3,
}

impl Span {
    const EMPTY: Self = Self {
        low: [f64::INFINITY; 3],
        high: [f64::NEG_INFINITY; 3],
    };

    fn include(&mut self, point: V3) {
        for (low, value) in self.low.iter_mut().zip(point) {
            *low = low.min(value);
        }
        for (high, value) in self.high.iter_mut().zip(point) {
            *high = high.max(value);
        }
    }

    fn join(&mut self, other: &Self) {
        self.include(other.low);
        self.include(other.high);
    }

    /// The box with `by` more on every side.
    fn grown(mut self, by: f64) -> Self {
        for low in &mut self.low {
            *low -= by;
        }
        for high in &mut self.high {
            *high += by;
        }
        self
    }

    fn finite(&self) -> bool {
        self.low.iter().chain(&self.high).all(|v| v.is_finite())
    }

    /// Whether the two boxes stay apart as seen along the travel.
    fn beside(&self, other: &Self) -> bool {
        self.low[0] > other.high[0] + NEAR
            || other.low[0] > self.high[0] + NEAR
            || self.low[1] > other.high[1] + NEAR
            || other.low[1] > self.high[1] + NEAR
    }
}

/// The axes a sweep is measured in.
struct Axes {
    origin: V3,
    x: V3,
    y: V3,
    travel: V3,
}

impl Axes {
    fn new(sweep: &Sweep) -> Option<Self> {
        let travel = unit(sweep.travel)?;
        // The axis the travel is least along gives a cross product far from zero.
        let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .min_by(|a, b| dot(*a, travel).abs().total_cmp(&dot(*b, travel).abs()))?;
        let x = unit(cross(helper, travel))?;
        Some(Self {
            origin: sweep.corners[0],
            x,
            y: cross(travel, x),
            travel,
        })
    }

    fn local(&self, point: V3) -> V3 {
        let away = add(point, scale(self.origin, -1.0));
        [
            dot(away, self.x),
            dot(away, self.y),
            dot(away, self.travel),
        ]
    }

    fn span(&self, sweep: &Sweep) -> Span {
        let mut span = Span::EMPTY;
        for corner in sweep.corners {
            span.include(self.local(corner));
        }
        span
    }
}

/// Whether two sweeps along one line can never touch, so neither changes what the other meets.
pub(super) fn apart(a: &Sweep, b: &Sweep) -> bool {
    parallel(a.travel, b.travel)
        && Axes::new(a).is_some_and(|axes| axes.span(a).beside(&axes.span(b)))
}

/// One edge of a face, in the sweep's axes.
struct Edge {
    ends: [V3; 2],
    straight: bool,
    /// A point between the ends, when the sample states one.
    middle: Option<V3>,
    span: Span,
}

struct Face {
    edges: Vec<Edge>,
    span: Span,
}

const UNMEASURED: &str = "the model there has a face whose extent can't be measured yet";

fn edge(row: &Value, axes: &Axes) -> Result<Edge, String> {
    let point = |key: &str| row.get(key).and_then(vector).map(|p| axes.local(p));
    let (Some(start), Some(end)) = (point("start"), point("end")) else {
        return Err(UNMEASURED.to_owned());
    };
    let mut span = Span::EMPTY;
    span.include(start);
    span.include(end);
    let straight = match text(row, "curve_kind") {
        Some("line") => true,
        Some("circle" | "ellipse") => {
            // The whole carrier holds the edge, however it is trimmed.
            let carrier = row.pointer("/carrier/curve").ok_or(UNMEASURED)?;
            let vector_of = |key: &str| carrier.get(key).and_then(vector);
            let center = vector_of("center").ok_or(UNMEASURED)?;
            let normal = vector_of("axis").and_then(unit).ok_or(UNMEASURED)?;
            let radius = ["radius", "major_radius", "minor_radius"]
                .iter()
                .filter_map(|key| carrier.get(*key).and_then(Value::as_f64))
                .fold(0.0, f64::max);
            if radius <= 0.0 {
                return Err(UNMEASURED.to_owned());
            }
            // A circle reaches its radius times the sine of the angle its axis makes with a
            // direction, so one that lies in a plane adds nothing across it.
            let reach = [axes.x, axes.y, axes.travel].map(|axis| {
                let sine = cross(normal, axis);
                radius * dot(sine, sine).sqrt()
            });
            let center = axes.local(center);
            span.include(add(center, reach));
            span.include(add(center, scale(reach, -1.0)));
            false
        }
        _ => return Err(UNMEASURED.to_owned()),
    };
    if !span.finite() {
        return Err(UNMEASURED.to_owned());
    }
    Ok(Edge {
        ends: [start, end],
        straight,
        middle: point("interior"),
        span,
    })
}

/// How far a face on this surface can reach past the box around its edges, `None` when that
/// isn't known. Stored surfaces are not placed with their body, so only their sizes count.
fn overhang(surface: &Value, edges: &[Edge]) -> Option<f64> {
    let size = |key: &str| {
        surface
            .get(key)
            .and_then(Value::as_f64)
            .map(f64::abs)
            .filter(|size| size.is_finite())
    };
    match kind(surface)? {
        "plane" | "cylinder" => Some(0.0),
        // No two points of a sphere or a torus are farther apart than across all of it.
        "sphere" => Some(2.0 * size("radius")?),
        "torus" => Some(2.0 * (size("major_radius")? + size("minor_radius")?)),
        // A cone that comes to its point reaches past its one circle.
        "cone" => {
            let mut round = edges.iter().filter(|edge| !edge.straight);
            let first = round.next()?.span;
            round
                .any(|edge| {
                    first
                        .low
                        .iter()
                        .zip(edge.span.low)
                        .any(|(a, b)| (a - b).abs() > NEAR)
                })
                .then_some(0.0)
        }
        _ => None,
    }
}

/// The faces of `state` with the boxes that hold them, `None` for one that isn't measured.
fn faces(state: &Value, axes: &Axes) -> Result<Vec<Option<Face>>, String> {
    let list = |key: &str| records(state, key);
    let mut bounds: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for sample in list("edge_geometry")? {
        for face in sample
            .get("faces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            bounds.entry(face).or_default().push(sample);
        }
    }
    let surfaces: BTreeMap<&str, &Value> = list("face_geometry")?
        .iter()
        .filter_map(|row| Some((text(row, "face")?, row.get("surface")?)))
        .collect();
    let measured = |id: &Value| -> Option<Face> {
        let id = id.as_str()?;
        let edges = bounds
            .get(id)
            .filter(|rows| rows.len() <= MAX_FACE_EDGES)?
            .iter()
            .map(|row| edge(row, axes).ok())
            .collect::<Option<Vec<_>>>()?;
        let overhang = overhang(surfaces.get(id)?, &edges)?;
        let mut span = Span::EMPTY;
        for edge in &edges {
            span.join(&edge.span);
        }
        Some(Face {
            edges,
            span: span.grown(overhang),
        })
    };
    Ok(list("faces")?.iter().map(measured).collect())
}

fn records<'s>(state: &'s Value, key: &str) -> Result<&'s [Value], String> {
    state
        .get(key)
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= MAX_RECORDS)
        .map(Vec::as_slice)
        .ok_or_else(|| "the model there isn't stored completely".to_owned())
}

fn meet(a: V3, b: V3) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= NEAR)
}

/// The edges of a face as the rings they form.
fn rings(edges: &[Edge]) -> Vec<Vec<&Edge>> {
    let mut rings: Vec<Vec<&Edge>> = Vec::new();
    for edge in edges {
        let mut joined = vec![edge];
        let mut others = Vec::new();
        for ring in rings {
            let touches = ring.iter().any(|other| {
                other
                    .ends
                    .iter()
                    .any(|a| edge.ends.iter().any(|b| meet(*a, *b)))
            });
            if touches {
                joined.extend(ring);
            } else {
                others.push(ring);
            }
        }
        others.push(joined);
        rings = others;
    }
    rings
}

impl Face {
    /// How far along the travel the face lies, when it is flat and square to the travel.
    fn square(&self) -> Option<f64> {
        let (low, high) = (self.span.low[2], self.span.high[2]);
        (high - low <= NEAR).then_some(low * 0.5 + high * 0.5)
    }

    /// Whether the face covers all of `profile`: the profile lies inside the convex polygon
    /// through the corners of one outline, and clear of every other ring. An arc of the
    /// outline must bulge out of that polygon, as a rounded corner does.
    fn covers(&self, profile: &Span) -> bool {
        let near: Vec<Vec<&Edge>> = rings(&self.edges)
            .into_iter()
            .filter(|ring| {
                let mut span = Span::EMPTY;
                for edge in ring {
                    span.join(&edge.span);
                }
                !span.beside(profile)
            })
            .collect();
        let [ring] = near.as_slice() else {
            return false;
        };
        if ring.len() < 3 {
            return false;
        }
        let corners = [
            [profile.low[0], profile.low[1]],
            [profile.high[0], profile.low[1]],
            [profile.high[0], profile.high[1]],
            [profile.low[0], profile.high[1]],
        ];
        // Inside a convex outline, everything lies on one side of every edge.
        ring.iter().all(|edge| {
            let [a, b] = edge.ends;
            let along = [b[0] - a[0], b[1] - a[1]];
            let slack = NEAR * along[0].hypot(along[1]);
            let across = |[u, v]: [f64; 2]| along[0] * (v - a[1]) - along[1] * (u - a[0]);
            let (mut low, mut high) = (0.0_f64, 0.0_f64);
            for point in ring
                .iter()
                .flat_map(|edge| edge.ends)
                .map(|end| [end[0], end[1]])
                .chain(corners)
            {
                let side = across(point);
                low = low.min(side);
                high = high.max(side);
            }
            let bulge = match edge.middle.map(|middle| across([middle[0], middle[1]])) {
                _ if edge.straight => 0.0,
                Some(bulge) => bulge,
                None => return false,
            };
            high - low > slack
                && ((low >= -slack && bulge <= slack) || (high <= slack && bulge >= -slack))
        })
    }
}

fn axes(sweep: &Sweep) -> Result<(Axes, Span), String> {
    let axes = Axes::new(sweep).ok_or("its direction is malformed")?;
    let profile = axes.span(sweep);
    if !profile.finite() || profile.high[2] - profile.low[2] > NEAR {
        return Err("its profile isn't square to its direction".to_owned());
    }
    Ok((axes, profile))
}

/// The distance along the travel to the first face the sweep meets in `state`.
pub(super) fn first_face(state: &Value, sweep: &Sweep) -> Result<f64, String> {
    if state
        .get("bodies")
        .and_then(Value::as_array)
        .is_none_or(|bodies| bodies.len() != 1)
    {
        return Err(
            "the model there holds several bodies, so the first face it meets isn't known"
                .to_owned(),
        );
    }
    let (axes, profile) = axes(sweep)?;
    // A face the state owns and doesn't describe could be the first one.
    if records(state, "faces")?.len() != records(state, "face_owners")?.len() {
        return Err(UNMEASURED.to_owned());
    }
    let faces = faces(state, &axes)?
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(UNMEASURED)?;
    let ahead: Vec<&Face> = faces
        .iter()
        .filter(|face| !face.span.beside(&profile) && face.span.high[2] > NEAR)
        .collect();
    if ahead.is_empty() {
        return Err("it meets no face there".to_owned());
    }
    let distance = ahead
        .iter()
        .filter_map(|face| face.square().filter(|height| *height > NEAR && face.covers(&profile)))
        .min_by(f64::total_cmp)
        .ok_or("no single flat face covers its whole profile there")?;
    // A wall that starts at the end face, or a face farther on, changes nothing.
    if ahead
        .iter()
        .any(|face| face.span.low[2] < distance - NEAR)
    {
        return Err("another face is in the way of part of its profile there".to_owned());
    }
    Ok(distance)
}

/// The distance along the travel to the plane of `state`'s face or faces at `height` along it,
/// when one of them covers the whole profile.
pub(super) fn over_face(state: &Value, sweep: &Sweep, height: f64) -> Result<f64, String> {
    let (axes, profile) = axes(sweep)?;
    let covered = faces(state, &axes)?.iter().flatten().any(|face| {
        face.square()
            .is_some_and(|there| (there - height).abs() <= NEAR)
            && face.covers(&profile)
    });
    if covered {
        Ok(height)
    } else {
        Err("the face it ends at doesn't reach under all of its profile there".to_owned())
    }
}

/// The distance along the travel to the plane through `origin` with `normal`.
pub(super) fn plane(sweep: &Sweep, origin: V3, normal: V3) -> Result<f64, String> {
    let travel = unit(sweep.travel).ok_or("its direction is malformed")?;
    if !unit(normal).is_some_and(|normal| parallel(normal, travel)) {
        return Err("the plane it ends at isn't parallel to its sketch there".to_owned());
    }
    let distance = dot(add(origin, scale(sweep.corners[0], -1.0)), travel);
    if distance.is_finite() && distance > NEAR {
        Ok(distance)
    } else {
        Err("the plane it ends at isn't ahead of it there".to_owned())
    }
}

/// The distance along the travel to the plane of face `id` of `state`, when the face covers
/// the whole profile.
pub(super) fn face(state: &Value, id: &str, sweep: &Sweep) -> Result<f64, String> {
    const GONE: &str = "the face it ends at isn't stored";
    let corner = state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|sample| {
            sample
                .get("faces")
                .and_then(Value::as_array)
                .is_some_and(|faces| faces.iter().any(|face| face.as_str() == Some(id)))
        })
        .and_then(|sample| sample.get("start").and_then(vector))
        .ok_or(GONE)?;
    let normal = state
        .get("face_geometry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| text(row, "face") == Some(id))
        .and_then(|row| row.get("surface"))
        .filter(|surface| kind(surface) == Some("plane"))
        .and_then(|surface| surface.get("normal").and_then(vector))
        .ok_or("it ends at a face that isn't flat")?;
    let height = plane(sweep, corner, normal)?;
    over_face(state, sweep, height)
}

#[cfg(test)]
pub(super) mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::json;

    use super::super::json::xyz;
    use super::*;

    /// A straight-edged face through `corners`, in order around it, with its edge samples.
    pub(crate) fn face_of(name: &str, corners: &[V3], normal: V3) -> (Value, Vec<Value>) {
        let next = corners.iter().cycle().skip(1);
        let edges = corners
            .iter()
            .zip(next)
            .map(|(a, b)| {
                json!({"curve_kind": "line", "start": xyz(*a), "end": xyz(*b), "faces": [name]})
            })
            .collect();
        let surface = json!({"kind": "plane", "origin": corners.first().copied().map(xyz),
            "normal": xyz(normal)});
        (json!({"face": name, "surface": surface}), edges)
    }

    /// A level rectangular face at height `z`.
    pub(crate) fn level(name: &str, z: f64, x: [f64; 2], y: [f64; 2]) -> (Value, Vec<Value>) {
        let [x0, x1] = x;
        let [y0, y1] = y;
        face_of(
            name,
            &[[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]],
            [0.0, 0.0, 1.0],
        )
    }

    /// A circular edge of face `name`, about a line along z.
    fn round(name: &str, center: V3, radius: f64) -> Value {
        let at = add(center, [radius, 0.0, 0.0]);
        json!({"curve_kind": "circle", "start": xyz(at), "end": xyz(at), "faces": [name],
            "carrier": {"curve": {"kind": "circle", "center": xyz(center),
                "axis": xyz([0.0, 0.0, 1.0]), "radius": radius}}})
    }

    /// A stored state of one body with these faces.
    pub(crate) fn state(faces: Vec<(Value, Vec<Value>)>) -> Value {
        let (rows, edges): (Vec<Value>, Vec<Vec<Value>>) = faces.into_iter().unzip();
        let names: Vec<&Value> = rows.iter().filter_map(|row| row.get("face")).collect();
        let owners: Vec<Value> = names
            .iter()
            .map(|name| json!({"face": name, "body": "body"}))
            .collect();
        json!({"bodies": ["body"], "faces": names, "face_owners": owners,
            "face_geometry": rows, "edge_geometry": edges.concat()})
    }

    /// A 10 mm square at `x`, traveling up from z = 0.
    fn sweep(x: f64) -> Sweep {
        Sweep {
            corners: [
                [x, 0.0, 0.0],
                [x + 10.0, 0.0, 0.0],
                [x + 10.0, 10.0, 0.0],
                [x, 10.0, 0.0],
            ],
            travel: [0.0, 0.0, 1.0],
        }
    }

    /// Two steps: 5 mm high up to x = 15, and 8 mm high from there.
    fn steps() -> Value {
        state(vec![
            level("low", 5.0, [-5.0, 15.0], [-5.0, 15.0]),
            level("high", 8.0, [15.0, 60.0], [-5.0, 15.0]),
            face_of(
                "riser",
                &[
                    [15.0, -5.0, 5.0],
                    [15.0, 15.0, 5.0],
                    [15.0, 15.0, 8.0],
                    [15.0, -5.0, 8.0],
                ],
                [1.0, 0.0, 0.0],
            ),
            level("bottom", 0.0, [-5.0, 60.0], [-5.0, 15.0]),
        ])
    }

    fn near(found: Result<f64, String>, wanted: f64) {
        let found = found.unwrap();
        assert!((found - wanted).abs() < 1e-9, "{found} is not {wanted}");
    }

    #[test]
    fn each_place_meets_its_own_face() {
        near(first_face(&steps(), &sweep(0.0)), 5.0);
        near(first_face(&steps(), &sweep(20.0)), 8.0);
        let down = Sweep {
            travel: [0.0, 0.0, -1.0],
            ..sweep(20.0)
        };
        assert!(first_face(&steps(), &down).unwrap_err().contains("no face"));
    }

    #[test]
    fn a_profile_that_no_single_face_stops_is_refused() {
        // Half over each step.
        let across = first_face(&steps(), &sweep(10.0)).unwrap_err();
        assert!(across.contains("no single flat face"), "{across}");
        // A ledge under part of the profile.
        let ledge = state(vec![
            level("ledge", 2.0, [0.0, 4.0], [0.0, 10.0]),
            level("top", 5.0, [-5.0, 15.0], [-5.0, 15.0]),
        ]);
        let ledge = first_face(&ledge, &sweep(0.0)).unwrap_err();
        assert!(ledge.contains("in the way"), "{ledge}");
    }

    #[test]
    fn a_round_hole_matters_only_under_the_profile() {
        let drilled = |x: f64| {
            let (row, mut edges) = level("top", 5.0, [-5.0, 60.0], [-5.0, 15.0]);
            edges.push(round("top", [x, 5.0, 5.0], 3.0));
            state(vec![(row, edges)])
        };
        near(first_face(&drilled(30.0), &sweep(0.0)), 5.0);
        assert!(first_face(&drilled(30.0), &sweep(25.0)).is_err());
    }

    /// The top of a 40 mm square block whose corner at (20, 20) has a 5 mm arc, rounding it
    /// (`outward`) or cut into it.
    fn cornered(outward: bool) -> Value {
        let (z, tangent, tip) = (5.0, 15.0, 20.0);
        let (row, mut edges) = face_of(
            "top",
            &[
                [-20.0, -20.0, z],
                [tip, -20.0, z],
                [tip, tangent, z],
                [tangent, tip, z],
                [-20.0, tip, z],
            ],
            [0.0, 0.0, 1.0],
        );
        let half = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        let (center, middle) = if outward {
            (tangent, tangent + half)
        } else {
            (tip, tip - half)
        };
        edges[2]["curve_kind"] = json!("circle");
        edges[2]["interior"] = xyz([middle, middle, z]);
        edges[2]["carrier"] = json!({"curve": {"kind": "circle", "radius": 5.0,
            "center": xyz([center, center, z]), "axis": xyz([0.0, 0.0, 1.0])}});
        state(vec![(row, edges)])
    }

    #[test]
    fn a_rounded_corner_leaves_the_rest_of_the_face_an_end() {
        near(first_face(&cornered(true), &sweep(0.0)), 5.0);
        // The same corners with the arc cut into the face are not a convex outline.
        assert!(first_face(&cornered(false), &sweep(0.0)).is_err());
        // An arc whose middle isn't stated could go either way.
        let mut unknown = cornered(true);
        unknown["edge_geometry"][2]
            .as_object_mut()
            .unwrap()
            .remove("interior");
        assert!(first_face(&unknown, &sweep(0.0)).is_err());
    }

    #[test]
    fn a_ball_or_ring_matters_only_near_the_profile() {
        for (surface, reach) in [
            (json!({"kind": "sphere", "radius": -2.0}), 4.0),
            (
                json!({"kind": "torus", "major_radius": 3.0, "minor_radius": 1.0}),
                8.0,
            ),
        ] {
            let rounded = |x: f64| {
                let mut model = steps();
                model["faces"].as_array_mut().unwrap().push(json!("blend"));
                let rows = model["face_owners"].as_array_mut().unwrap();
                rows.push(json!({"face": "blend", "body": "body"}));
                let rows = model["face_geometry"].as_array_mut().unwrap();
                rows.push(json!({"face": "blend", "surface": surface}));
                let edge = round("blend", [x, 5.0, 3.0], 1.0);
                model["edge_geometry"].as_array_mut().unwrap().push(edge);
                model
            };
            // The profile ends at x = 10, and the edge reaches 1 mm from its center.
            near(first_face(&rounded(11.5 + reach), &sweep(0.0)), 5.0);
            assert!(first_face(&rounded(10.5 + reach), &sweep(0.0))
                .unwrap_err()
                .contains("in the way"));
        }
    }

    #[test]
    fn a_face_that_cannot_be_measured_stops_the_search_for_the_first_one() {
        let mut unknown = steps();
        unknown["face_geometry"][3]["surface"] = json!({"kind": "sphere"});
        assert_eq!(
            first_face(&unknown, &sweep(0.0)).unwrap_err(),
            UNMEASURED.to_owned()
        );
        let mut hidden = steps();
        hidden["face_owners"]
            .as_array_mut()
            .unwrap()
            .push(json!({"face": "other", "body": "body"}));
        assert!(first_face(&hidden, &sweep(0.0)).is_err());
        let mut two = steps();
        two["bodies"] = json!(["body", "other"]);
        assert!(first_face(&two, &sweep(0.0))
            .unwrap_err()
            .contains("several bodies"));
    }

    #[test]
    fn a_chosen_face_is_the_end_only_where_it_covers_the_profile() {
        near(face(&steps(), "low", &sweep(0.0)), 5.0);
        assert!(face(&steps(), "low", &sweep(20.0))
            .unwrap_err()
            .contains("doesn't reach"));
        assert!(face(&steps(), "riser", &sweep(0.0))
            .unwrap_err()
            .contains("isn't parallel"));
        assert!(face(&steps(), "missing", &sweep(0.0)).is_err());
    }

    #[test]
    fn a_plane_ends_a_sweep_only_square_to_it_and_ahead() {
        let up = [0.0, 0.0, 1.0];
        near(plane(&sweep(0.0), [90.0, 90.0, 4.0], up), 4.0);
        near(plane(&sweep(0.0), [0.0, 0.0, 4.0], [0.0, 0.0, -1.0]), 4.0);
        assert!(plane(&sweep(0.0), [0.0, 0.0, -4.0], up).is_err());
        assert!(plane(&sweep(0.0), [0.0, 0.0, 4.0], [0.0, 1.0, 1.0]).is_err());
    }

    #[test]
    fn sweeps_side_by_side_are_apart() {
        assert!(apart(&sweep(0.0), &sweep(20.0)));
        assert!(!apart(&sweep(0.0), &sweep(5.0)));
        let sideways = Sweep {
            travel: [1.0, 0.0, 0.0],
            ..sweep(20.0)
        };
        assert!(!apart(&sweep(0.0), &sideways));
    }
}
