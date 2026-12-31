//! The proof a twisted sweep needs before its area may be compared as that of a fitted surface.
//!
//! The volume, the center of mass, and the box of such a sweep say little about its angle, and the
//! wider area allowance alone would hide a small error in it. So the angle is settled first: the
//! end faces of the sweep must lie where the original has them, which rules out any other angle
//! but whole turns, and a turn more or less must change the area by far more than is allowed.
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// How many times the allowance another turn has to change the area by.
const CLEAR: f64 = 10.0;
/// The pieces each section curve is measured in.
const PIECES: u32 = 256;
/// How far, in millimeters, the end of a path may be from the plane of the section it starts at.
const ON_PLANE: f64 = 1e-6;
/// The most corners of an end face to look at.
const MAX_CORNERS: usize = 64;
/// The keys of a written sweep that turns its section and does nothing else to it.
const PLAIN: [&str; 12] = [
    "id",
    "name",
    "type",
    "suppressed",
    "sketch",
    "profiles",
    "operation",
    "path_sketch",
    "path",
    "twist",
    "targets",
    "body_names",
];

type P2 = [f64; 2];
type P3 = [f64; 3];

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn minus(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn apart(a: P3, b: P3) -> f64 {
    dot(minus(a, b), minus(a, b)).sqrt()
}

fn triple(row: &Value, key: &str) -> Option<P3> {
    let values = row.get(key)?.as_array()?;
    let [x, y, z] = values.as_slice() else {
        return None;
    };
    let finite = |value: &Value| value.as_f64().filter(|value| value.is_finite());
    Some([finite(x)?, finite(y)?, finite(z)?])
}

/// One curve of a section, about the path.
#[derive(Clone, Copy, Debug)]
enum Curve {
    Line(P2, P2),
    /// About a center, with a radius, from an angle on, counterclockwise.
    Arc(P2, f64, f64, f64),
}

/// A section that turns along a straight path at right angles to it, from `origin`, where the
/// section is drawn, to the far end, where it has turned by the whole angle.
#[derive(Clone, Debug)]
struct Straight {
    origin: P3,
    axis: P3,
    length: f64,
    /// The section's curves, by their names in its sketch.
    section: Vec<(String, Curve)>,
}

impl Straight {
    /// The areas that the pieces of a section curve sweep while they turn by `angle` radians.
    fn pieces(&self, curve: &Curve, angle: f64) -> Vec<f64> {
        let pace = angle / self.length;
        let piece = 1.0 / f64::from(PIECES);
        (0..PIECES)
            .map(|at| {
                let t = (f64::from(at) + 0.5) * piece;
                let (point, along) = match *curve {
                    Curve::Line(a, b) => {
                        let along = [b[0] - a[0], b[1] - a[1]];
                        ([a[0] + t * along[0], a[1] + t * along[1]], along)
                    }
                    Curve::Arc(center, radius, from, sweep) => {
                        let (sin, cos) = (from + t * sweep).sin_cos();
                        (
                            [center[0] + radius * cos, center[1] + radius * sin],
                            [-radius * sweep * sin, radius * sweep * cos],
                        )
                    }
                };
                // A point at `q` moves by the path's unit length and `pace` times `q` turned
                // by a right angle. What it sweeps with the curve's step `d` is their cross
                // product, whose length is the root of |d|² + (pace q·d)².
                let turned = pace * (point[0] * along[0] + point[1] * along[1]);
                (along[0].powi(2) + along[1].powi(2) + turned.powi(2)).sqrt() * piece * self.length
            })
            .collect()
    }

    /// The least that turning by `other` instead of `angle` changes the area of the faces that
    /// are left of a sweep, which `left` gives by section curve. Later steps may have cut away or
    /// covered any part of a curve's face. What is left may then be the part that changes least,
    /// such as the one nearest to the path, so that part is taken. `None` when a face is not that
    /// of a section curve.
    fn change(&self, left: &BTreeMap<String, f64>, angle: f64, other: f64) -> Option<f64> {
        let mut sum = 0.0;
        for (name, left) in left {
            let (_, curve) = self.section.iter().find(|(id, _)| id == name)?;
            let mut pieces: Vec<(f64, f64)> = self
                .pieces(curve, angle)
                .into_iter()
                .zip(self.pieces(curve, other))
                .map(|(area, other)| ((other / area - 1.0).abs(), area))
                .collect();
            pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut left = *left;
            for (share, area) in pieces {
                let taken = area.min(left);
                sum += share * taken;
                left -= taken;
            }
        }
        Some(sum)
    }

    /// Whether an end face lies at the far end of the path, or at the start of it.
    fn holds(&self, face: &Side, far: bool, allowed: f64) -> bool {
        let at = if far { self.length } else { 0.0 };
        face.centroid.is_some_and(|center| {
            (dot(minus(center, self.origin), self.axis) - at).abs() <= allowed
        })
    }

    fn off_axis(&self, point: P3) -> f64 {
        let from = minus(point, self.origin);
        let along = dot(from, self.axis);
        (dot(from, from) - along * along).max(0.0).sqrt()
    }
}

/// A twisted sweep of the written design.
#[derive(Clone, Debug)]
struct Sweep {
    id: u64,
    /// In radians.
    angle: f64,
    /// `None` where the area it sweeps can't be calculated from its section and path.
    straight: Option<Straight>,
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn degrees(twist: &str) -> Option<f64> {
    twist
        .strip_suffix(" deg")?
        .parse::<f64>()
        .ok()
        .filter(|twist| twist.is_finite())
}

/// The twisted sweeps of a written design, or `None` when the angle of one can't be read.
fn sweeps(document: &Value) -> Option<Vec<Sweep>> {
    list(document, "features")
        .iter()
        .filter(|row| {
            text(row, "type") == Some("sweep")
                && row.get("suppressed").and_then(Value::as_bool) != Some(true)
        })
        .filter_map(|row| Some((row, row.get("twist")?)))
        .map(|(row, twist)| {
            Some(Sweep {
                id: row.get("id")?.as_u64()?,
                angle: degrees(twist.as_str()?)?.to_radians(),
                straight: straight(document, row),
            })
        })
        .collect()
}

fn straight(document: &Value, sweep: &Value) -> Option<Straight> {
    if sweep
        .as_object()?
        .keys()
        .any(|key| !PLAIN.contains(&key.as_str()))
    {
        return None;
    }
    let sketch = |key: &str| {
        let id = sweep.get(key)?.as_u64()?;
        let row = list(document, "features")
            .iter()
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(id))?;
        let frame = crate::history::written_frame(row.get("plane")?)?;
        Some((row.get("sketch")?, frame))
    };
    let (path, [origin, u, v]) = sketch("path_sketch")?;
    let [Value::String(line)] = list(sweep, "path") else {
        return None;
    };
    let line = curve(path, line)?;
    if text(line, "type") != Some("line") {
        return None;
    }
    let world = |[a, b]: P2| {
        [
            origin[0] + a * u[0] + b * v[0],
            origin[1] + a * u[1] + b * v[1],
            origin[2] + a * u[2] + b * v[2],
        ]
    };
    let (from, to) = (
        world(place(path, line, "a")?),
        world(place(path, line, "b")?),
    );
    let length = apart(from, to);
    let axis = minus(to, from).map(|value| value / length);
    let (drawn, [center, x, y]) = sketch("sketch")?;
    let normal = cross(x, y);
    let square = dot(cross(normal, axis), cross(normal, axis)).sqrt() <= 1e-9;
    if !(length > 0.0 && length.is_finite() && square) {
        return None;
    }
    // The section turns from its own plane on, so the path starts there, at whichever of its ends
    // that is, and the twist is complete at the other one.
    let off = |end: P3| dot(minus(end, center), normal).abs();
    let (start, axis) = if off(from) <= ON_PLANE {
        (from, axis)
    } else if off(to) <= ON_PLANE {
        (to, axis.map(|value| -value))
    } else {
        return None;
    };
    let foot = [dot(minus(start, center), x), dot(minus(start, center), y)];
    let about = |[a, b]: P2| [a - foot[0], b - foot[1]];
    let profiles = sweep.get("profiles")?;
    if text(profiles, "type") != Some("curves") {
        return None;
    }
    let section = list(profiles, "loops")
        .iter()
        .flat_map(|ring| ring.as_array().into_iter().flatten())
        .map(|name| {
            let name = name.as_str()?;
            let row = curve(drawn, name)?;
            let at = |key: &str| place(drawn, row, key).map(about);
            let curve = match text(row, "type")? {
                "line" => Curve::Line(at("a")?, at("b")?),
                "circle" => {
                    let radius = row.get("r")?.as_f64()?;
                    Curve::Arc(at("c")?, radius, 0.0, TAU)
                }
                "arc" => {
                    let (center, a, b) = (at("c")?, at("a")?, at("b")?);
                    let out = |to: P2| [to[0] - center[0], to[1] - center[1]];
                    let angle = |to: P2| out(to)[1].atan2(out(to)[0]);
                    let sweep = (angle(b) - angle(a)).rem_euclid(TAU);
                    Curve::Arc(center, out(a)[0].hypot(out(a)[1]), angle(a), sweep)
                }
                _ => return None,
            };
            Some((name.to_owned(), curve))
        })
        .collect::<Option<Vec<(String, Curve)>>>()
        .filter(|section| !section.is_empty())?;
    Some(Straight {
        origin: start,
        axis,
        length,
        section,
    })
}

fn curve<'a>(sketch: &'a Value, id: &str) -> Option<&'a Value> {
    list(sketch, "curves")
        .iter()
        .find(|curve| text(curve, "id") == Some(id))
}

/// Where the point is that `curve` names under `key`: `7` is the point `p7`, `0` the origin.
fn place(sketch: &Value, curve: &Value, key: &str) -> Option<P2> {
    let name = match curve.get(key)?.as_u64()? {
        0 => "origin".to_owned(),
        number => format!("p{number}"),
    };
    let point = list(sketch, "points")
        .iter()
        .find(|point| text(point, "id") == Some(name.as_str()))?;
    let [u, v] = list(point, "pos") else {
        return None;
    };
    Some([u.as_f64()?, v.as_f64()?])
}

/// A face of a body, as far as an end face is compared.
#[derive(Clone, Debug)]
struct Side {
    name: String,
    area: f64,
    centroid: Option<P3>,
    normal: Option<P3>,
}

/// The faces of one body, and where its edges start and end, by the names of their faces.
#[derive(Clone, Debug, Default)]
struct Shown {
    faces: Vec<Side>,
    edges: Vec<ReplayedEdge>,
}

impl Shown {
    /// The corners of the face `name`. A round edge has none.
    fn corners(&self, name: &str, allowed: f64) -> Vec<P3> {
        let mut corners: Vec<P3> = Vec::new();
        for edge in &self.edges {
            if !edge.name.split('|').any(|face| face == name)
                || apart(edge.start, edge.end) <= allowed
            {
                continue;
            }
            for end in [edge.start, edge.end] {
                if !corners.iter().any(|known| apart(*known, end) <= allowed) {
                    corners.push(end);
                }
            }
        }
        corners
    }
}

const NOT_LISTED: &str = "SolidCraft did not list the faces of its ends";

/// The faces and edges of each of `names` in `design`.
fn shown(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
    names: &[String],
) -> Result<Vec<Shown>, &'static str> {
    let script: Vec<Value> = names
        .iter()
        .flat_map(|name| {
            ["model.faces", "model.edges"]
                .map(|command| json!({"command": command, "params": {"body": name}}))
        })
        .collect();
    let results = cli
        .run(design, &script, timeout, "twisted-ends")
        .map_err(|_| NOT_LISTED)?;
    if results.len() != script.len() {
        return Err(NOT_LISTED);
    }
    results
        .chunks(2)
        .map(|both| {
            let [faces, edges] = both else { return None };
            let faces = faces.get("faces")?.as_array()?.iter().map(|row| {
                Some(Side {
                    name: text(row, "name")?.to_owned(),
                    area: row.get("area")?.as_f64()?,
                    centroid: triple(row, "centroid"),
                    normal: triple(row, "plane_normal"),
                })
            });
            let edges = edges.get("edges")?.as_array()?.iter().map(edge_fields);
            Some(Shown {
                faces: faces.collect::<Option<_>>()?,
                edges: edges.collect::<Option<_>>()?,
            })
        })
        .collect::<Option<_>>()
        .ok_or(NOT_LISTED)
}

/// Whether the points are the same ones, in any order.
fn same_points(a: &[P3], b: &[P3], allowed: f64) -> bool {
    let mut left = b.to_vec();
    a.len() == b.len()
        && a.iter().all(|point| {
            let found = left
                .iter()
                .position(|other| apart(*point, *other) <= allowed);
            found.map(|at| left.swap_remove(at)).is_some()
        })
}

/// Whether the original has the end face `end` of the written body in the same place.
fn in_place(end: &Side, written: &Shown, source: &Shown, allowed: f64) -> bool {
    let (Some(normal), Some(center)) = (end.normal, end.centroid) else {
        return false;
    };
    let corners = written.corners(&end.name, allowed);
    corners.len() <= MAX_CORNERS
        && source.faces.iter().any(|face| {
            let (Some(facing), Some(at)) = (face.normal, face.centroid) else {
                return false;
            };
            let larger = face.area.abs().max(end.area.abs());
            apart(facing, normal) <= crate::tolerances::SURFACE_DIRECTION
                && apart(at, center) <= allowed
                && within(
                    (face.area - end.area).abs(),
                    crate::tolerances::EXACT_MEASURE_RELATIVE * larger,
                )
                && (corners.is_empty()
                    || same_points(&corners, &source.corners(&face.name, allowed), allowed))
        })
}

/// The smallest turn, in radians, that puts the end faces of a sweep, with these corners and
/// centers, back in their places: a quarter turn for a square about the path, half a turn for two
/// wires on opposite sides of it, a full one for most.
fn repeats(points: &[P3], normal: P3, path: Option<&Straight>, allowed: f64) -> f64 {
    let mut count = 0.0;
    let mut middle = [0.0; 3];
    for point in points {
        count += 1.0;
        middle = [
            middle[0] + point[0],
            middle[1] + point[1],
            middle[2] + point[2],
        ];
    }
    let middle = middle.map(|sum| sum / count);
    let Some(first) = points
        .iter()
        .max_by(|a, b| apart(**a, middle).total_cmp(&apart(**b, middle)))
    else {
        return TAU;
    };
    let radius = apart(*first, middle);
    // One point, or points about another axis than the path, only repeat after a full turn.
    if radius <= allowed || path.is_some_and(|path| path.off_axis(middle) > allowed) {
        return TAU;
    }
    let x = minus(*first, middle).map(|value| value / radius);
    let y = cross(normal, x);
    let turned = |point: &P3, by: f64| {
        let (sin, cos) = by.sin_cos();
        let out = minus(*point, middle);
        let (a, b, height) = (dot(out, x), dot(out, y), dot(out, normal));
        let (a, b) = (a * cos - b * sin, a * sin + b * cos);
        [
            middle[0] + a * x[0] + b * y[0] + height * normal[0],
            middle[1] + a * x[1] + b * y[1] + height * normal[1],
            middle[2] + a * x[2] + b * y[2] + height * normal[2],
        ]
    };
    points
        .iter()
        .filter(|point| apart(**point, *first) > allowed)
        .map(|point| {
            let out = minus(*point, middle);
            dot(out, y).atan2(dot(out, x)).rem_euclid(TAU)
        })
        .filter(|by| {
            let all: Vec<P3> = points.iter().map(|point| turned(point, *by)).collect();
            // Twice the limit, so that points a little off still count as a repeat.
            same_points(&all, points, 2.0 * allowed)
        })
        .fold(TAU, f64::min)
}

/// The angles nearest to `angle` in the area they sweep, of those that end like it: one `turn`
/// more, one less, and the two next to its mirror image. The mirror image itself has the same
/// area; building it settles that one.
fn others(angle: f64, turn: f64) -> Vec<f64> {
    let turn = turn.copysign(angle);
    let around = 2.0 * angle / turn;
    let far = [around.floor(), around.ceil()]
        .into_iter()
        .filter(|turns| *turns >= 2.0)
        .map(|turns| angle - turns * turn)
        .filter(|other| (other + angle).abs() > 1e-9);
    [angle + turn, angle - turn]
        .into_iter()
        .chain(far)
        .collect()
}

/// The area of the body `name` with the sweep `id` turned by `angle` instead.
fn rebuilt_area(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    history: &[u8],
    id: u64,
    angle: f64,
    name: &str,
) -> Option<f64> {
    let mut document = crate::saved::document(history).ok()?;
    let row = document
        .get_mut("features")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(id))?;
    *row.get_mut("twist")? = json!(format!("{} deg", angle.to_degrees()));
    let design = crate::saved::with_document(history, &document).ok()?;
    let Ok(Evaluation::Done(eval)) = evaluate(cli, timeout, "other-twist", &design) else {
        return None;
    };
    if !eval.errors.is_empty() {
        return None;
    }
    let at = list(&eval.raw, "bodies")
        .iter()
        .position(|body| text(body, "name") == Some(name))?;
    eval.bodies.get(at)?.area
}

/// What [`proven`] compared: by the place of each written body, whether both ends of its twisted
/// sweeps, or only the far one.
pub(super) type Ends = BTreeMap<usize, bool>;

/// Whether the angle of every twisted sweep in the bodies whose areas differ by more than usual
/// is certain, so that their areas may be compared as those of fitted surfaces; or why not.
///
/// Each question to SolidCraft gets the whole `timeout`: every one of them builds the sweep anew,
/// which takes long on a slow computer, and there are few of them.
///
/// `read`: whether the section and the path are sketches as the source has them. Only then may the
/// start of a sweep be merged into its body: the sketch places the start, which has not turned yet.
pub(super) fn proven(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    (history, original): (&[u8], &[u8]),
    read: bool,
    source: &Eval,
    written: &Eval,
) -> Result<Ends, &'static str> {
    const UNNAMED: &str = "its body has no name of its own";
    let sweeps = crate::saved::document(history)
        .ok()
        .and_then(|document| sweeps(&document))
        .ok_or("the angle of its twisted sweep could not be read")?;
    let mut pairs = Vec::new();
    let mut ends = Ends::new();
    let mut places = Vec::new();
    for (got_at, want_at) in pair_bodies(&written.bodies, &source.bodies) {
        let (Some(got), Some(want)) = (written.bodies.get(got_at), source.bodies.get(want_at))
        else {
            continue;
        };
        let (Some(a), Some(b)) = (got.area, want.area) else {
            continue;
        };
        if within((a - b).abs(), area_allowed(got, want)) {
            continue;
        }
        let name = surfaces::own_name(written, &json!(got_at)).ok_or(UNNAMED)?;
        let stored = surfaces::own_name(source, &json!(want_at)).ok_or(UNNAMED)?;
        pairs.push((name, stored, b, centroid_allowed(got, want)));
        ends.insert(got_at, true);
        places.push(got_at);
    }
    let names: Vec<String> = pairs.iter().map(|(name, ..)| name.clone()).collect();
    let stored: Vec<String> = pairs.iter().map(|(_, name, ..)| name.clone()).collect();
    let wanted = shown(cli, timeout, original, &stored)?;
    let built = shown(cli, timeout, history, &names)?;
    let mut held = vec![false; pairs.len()];
    for sweep in &sweeps {
        let face_of = |face: &Side, what: &str| {
            face.name
                .strip_prefix(&format!("F{}:{what}", sweep.id))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        };
        let path = sweep.straight.as_ref();
        let mut points = Vec::new();
        let mut facing = None;
        let mut limit = f64::INFINITY;
        // The bodies the sweep shows in: name, the original's area, and that of the sweep's faces
        // by the section curve they belong to.
        let mut shows = Vec::new();
        for (((((name, _, area, allowed), wanted), built), held), place) in pairs
            .iter()
            .zip(&wanted)
            .zip(&built)
            .zip(&mut held)
            .zip(&places)
        {
            let faces = || built.faces.iter();
            let mut left = BTreeMap::new();
            for face in faces().filter(|face| face_of(face, "side")) {
                let whole = format!("F{}:side", sweep.id);
                let curve = face.name.strip_prefix(&whole).unwrap_or_default();
                *left
                    .entry(curve.trim_start_matches(':').to_owned())
                    .or_insert(0.0) += face.area;
            }
            if left.is_empty() {
                continue;
            }
            *held = true;
            // Every curve that is left has to reach the end, or another step took it away there.
            let free = |what: &str| {
                left.keys().all(|curve| {
                    let side = match curve.as_str() {
                        "" => format!("F{}:side", sweep.id),
                        curve => format!("F{}:side:{curve}", sweep.id),
                    };
                    built.edges.iter().any(|edge| {
                        edge.name.split('|').any(|name| name == side)
                            && edge.name.split('|').any(|name| {
                                faces().any(|face| face.name == name && face_of(face, what))
                            })
                    })
                })
            };
            if !free("end") {
                return Err("the far end of its twisted sweep has no face to compare");
            }
            let both = free("start");
            if !both {
                // Without a path to go by, only SolidCraft's name says which end is the far one.
                if path.is_none() || !read {
                    return Err(
                        "the start of its twisted sweep is merged, and no sketch of the source \
                         says where it is",
                    );
                }
                ends.insert(*place, false);
            }
            for (what, far) in [("start", false), ("end", true)] {
                for face in faces().filter(|face| face_of(face, what)) {
                    if path.is_some_and(|path| !path.holds(face, far, *allowed)) {
                        return Err(
                            "an end face of its twisted sweep is not at that end of its path",
                        );
                    }
                    if !in_place(face, built, wanted, *allowed) {
                        return Err(
                            "an end face of its twisted sweep is not where the original has one",
                        );
                    }
                }
            }
            for face in faces().filter(|face| face_of(face, "end")) {
                facing = face.normal;
                points.extend(face.centroid);
                points.extend(built.corners(&face.name, *allowed));
            }
            limit = limit.min(*allowed);
            shows.push((name, *area, left));
        }
        let Some(facing) = facing else { continue };
        let turn = repeats(&points, facing, path, limit);
        for other in others(sweep.angle, turn) {
            for (name, area, left) in &shows {
                let calculated = path.and_then(|path| path.change(left, sweep.angle, other));
                let change = match calculated {
                    Some(change) => change,
                    None => rebuilt_area(cli, timeout, history, sweep.id, other, name)
                        .map(|other| (other - area).abs())
                        .ok_or("its twisted sweep could not be built with another turn")?,
                };
                let clear = CLEAR * crate::tolerances::FITTED_AREA_RELATIVE * area.abs();
                if change.is_nan() || change < clear {
                    return Err("another turn of its twisted sweep changes the area too little");
                }
            }
        }
    }
    if held.contains(&false) {
        return Err("a body differs in area without a face of a twisted sweep");
    }
    Ok(ends)
}

#[cfg(test)]
#[path = "turned_tests.rs"]
mod tests;
