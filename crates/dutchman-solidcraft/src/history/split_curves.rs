//! Splits of one body by curves of one sketch that join end to end, swept along the sketch's
//! normal, as Fusion's Split Body with sketch curves as its tool states them.
//!
//! SolidCraft cuts with the same swept curves in one Split. Two things need proof before one is
//! written: which stored piece is which, and what happens past the ends of an open chain.
//!
//! The chain, continued straight past its open ends, parts the sketch plane in two. Each stored
//! piece has to lie on its own side of it, so the stored result shows the cut and the piece that
//! keeps the body's name.
//!
//! SolidCraft continues an open end along its tangent, and Fusion extends an arc or a spline in
//! its own way. So one of these has to hold for each open end:
//!
//! - The drawn curves already reach out of the body, and the straight line on from there never
//!   comes back to it. Then neither program's extension cuts anything: a second cut would show
//!   as another piece or as a corner on the wrong side.
//! - The end is a line's, and the pieces share a corner on its straight continuation. A line goes
//!   on as itself in both programs, and the corner shows that the cut did.
//! - The end is an arc's or a spline's, the pieces share a corner on its tangent, and both have a
//!   flat face there. Then Fusion went straight on as well, and a replay confirms the shapes.
//! - The pieces share no corner past the drawn end. Then a replay has to confirm the shapes.
//!
//! With "Extend Splitting Tool" off nothing is continued, in either program. A cut that runs past
//! a drawn end is then refused, and SolidCraft itself refuses curves that do not cut through. Where
//! the straight line from one end to the other passes the body by, it closes the chain in place of
//! the continuations, so an arc that turns back on itself has two sides as well.

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_4, TAU};

use dutchman_core::design_history::states::StoredPiece;
use serde_json::{json, Value};

use super::modify::faces_on;
use super::sketch::{
    cross, distance, dot, number, p2, spline_boundary, spline_parts, unit, Curve, Mapped,
    COINCIDENT, GAP, P2, PARALLEL, V3,
};
use super::Context;

/// The lowest and the highest corner of a box that holds the body.
type Room = (V3, V3);

/// How far (mm) the chords drawn for an arc may lie from it, unless that takes too many.
const CHORD: f64 = 1e-4;

/// The most chords one arc or circle is drawn with, and the most a whole chain may have.
const MAX_ARC_CHORDS: usize = 1024;
const MAX_CHORDS: usize = 8192;

/// About how many points of a closed chain are paired to find one well inside it.
const MIDDLE_POINTS: usize = 24;

const SEPARATE: &str = "splitting a body by sketch curves that do not join end to end into one chain is not supported yet; the final shape is kept";
const BRANCH: &str = "splitting a body by sketch curves where three or more meet at one point is not supported yet; the final shape is kept";
const CROSSES: &str = "splitting a body by sketch curves that cross or touch each other is not supported yet; the final shape is kept";
const SHORT: &str = "its splitting sketch curves do not run through the whole body as they are drawn, and \"Extend Splitting Tool\" is off, which is not supported yet; draw them past the body in Fusion and convert again";
const OWN_WAY: &str = "Fusion extends the open end of its splitting arc or spline, and the stored pieces do not show that it goes straight on from there, as SolidCraft does; this is not supported yet, draw the curve past the body in Fusion and convert again";
const UNPLACED: &str = "its splitting sketch curves are not placed where the sketch draws them, which is not supported yet; the final shape is kept";

/// A sketch curve of the tool, from its start to its end.
#[derive(Debug)]
struct Segment {
    /// The SolidCraft curves it became, in order.
    ids: Vec<String>,
    /// Points along it. The chords between them lie within `slack` of it.
    path: Vec<P2>,
    slack: f64,
    kind: &'static str,
    /// The unit directions that leave it at its start and at its end; `None` when it closes.
    out: Option<[P2; 2]>,
}

impl Segment {
    fn ends(&self) -> impl Iterator<Item = P2> + '_ {
        self.path
            .first()
            .into_iter()
            .chain(self.path.last())
            .copied()
    }

    fn turn_round(&mut self) {
        self.ids.reverse();
        self.path.reverse();
        if let Some(out) = &mut self.out {
            out.reverse();
        }
    }
}

/// A chord of the chain.
#[derive(Clone, Copy, Debug)]
struct Chord {
    from: P2,
    to: P2,
    slack: f64,
    /// The curve it belongs to, by its place in the chain.
    curve: usize,
    /// Whether that curve can cross itself.
    spline: bool,
}

/// An open end of the chain.
#[derive(Clone, Copy, Debug)]
struct End {
    at: P2,
    /// The unit direction that leaves the chain here.
    out: P2,
    straight: bool,
}

/// Curves of one sketch, joined end to end.
#[derive(Debug)]
pub(super) struct Chain {
    /// The SolidCraft sketch that draws them.
    pub(super) sketch: u64,
    /// The SolidCraft curves, from one end of the chain to the other.
    pub(super) ids: Vec<String>,
    origin: V3,
    x_dir: V3,
    y_dir: V3,
    normal: V3,
    chords: Vec<Chord>,
    /// The two open ends; `None` for a closed chain.
    ends: Option<[End; 2]>,
}

/// What the stored pieces show about the cut.
#[derive(Debug, PartialEq)]
pub(super) struct Proof {
    /// A point on the piece that keeps the body's name, away from the cut.
    pub(super) keep_at: V3,
    /// Whether SolidCraft's result still has to be compared with the source's bodies.
    pub(super) compare: bool,
}

/// The chain the sketch curves `tools` join into.
pub(super) fn read(tools: &[Value], ctx: &Context) -> Result<Chain, String> {
    let mut drawn_on = None;
    let mut picked = BTreeSet::new();
    let mut names = Vec::new();
    for tool in tools {
        let stated = |key: &str| tool.get("value")?.get(key)?.as_str();
        let (Some(sketch), Some(curve)) = (stated("sketch"), stated("curve")) else {
            return Err("its splitting sketch curve is not resolved".to_owned());
        };
        if *drawn_on.get_or_insert(sketch) != sketch {
            return Err(
                "splitting a body by curves of several sketches is not supported yet; the final shape is kept"
                    .to_owned(),
            );
        }
        if !picked.insert(curve) {
            return Err(
                "splitting a body by a sketch curve picked twice is not supported yet; the final shape is kept"
                    .to_owned(),
            );
        }
        names.push(curve);
    }
    let mapped = drawn_on
        .and_then(|sketch| ctx.sketches.get(sketch))
        .ok_or("its splitting sketch is not an earlier mapped sketch")?;
    let mut curves = Vec::new();
    for name in names {
        let curve = mapped
            .curve(name)
            .ok_or("its splitting sketch curve is not carried by the sketch")?;
        if !matches!(
            curve.kind,
            "line" | "arc" | "circle" | "ellipse" | "spline" | "compound_spline"
        ) {
            return Err(
                "splitting a body by sketch curves other than lines, arcs, circles, ellipses, and splines is not supported yet; the final shape is kept"
                    .to_owned(),
            );
        }
        let geometry = ctx
            .row("sketch_entities", name)
            .and_then(|row| row.get("geometry"))
            .unwrap_or(&Value::Null);
        curves.push((curve, geometry));
    }
    // A sketch can be written with its axes turned by quarter turns. The turn that puts every
    // curve where the written sketch has its points is the one it was written with.
    let segments = (0..4)
        .find_map(|quarters| {
            curves
                .iter()
                .map(|(curve, geometry)| segment(mapped, curve, geometry, quarters))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or(UNPLACED)?;
    let (segments, closed) = joined(segments)?;
    let mut chords = Vec::new();
    for (curve, segment) in segments.iter().enumerate() {
        for (from, to) in segment.path.iter().zip(segment.path.iter().skip(1)) {
            chords.push(Chord {
                from: *from,
                to: *to,
                slack: segment.slack,
                curve,
                spline: matches!(segment.kind, "spline" | "compound_spline"),
            });
        }
    }
    if chords.len() > MAX_CHORDS {
        return Err(
            "splitting a body by sketch curves with this many bends is not supported yet; the final shape is kept"
                .to_owned(),
        );
    }
    if crosses_itself(&chords, closed) {
        return Err(CROSSES.to_owned());
    }
    let ends = if closed {
        None
    } else {
        let (first, last) = segments.first().zip(segments.last()).ok_or(SEPARATE)?;
        let ([out_first, _], [_, out_last]) = first.out.zip(last.out).ok_or(SEPARATE)?;
        let (from, to) = first.path.first().zip(last.path.last()).ok_or(SEPARATE)?;
        Some([
            End {
                at: *from,
                out: out_first,
                straight: first.kind == "line",
            },
            End {
                at: *to,
                out: out_last,
                straight: last.kind == "line",
            },
        ])
    };
    Ok(Chain {
        sketch: mapped.feature,
        ids: segments
            .into_iter()
            .flat_map(|segment| segment.ids)
            .collect(),
        origin: mapped.origin,
        x_dir: mapped.x_dir,
        y_dir: mapped.y_dir,
        normal: mapped.normal,
        chords,
        ends,
    })
}

/// The curve `curve` of a sketch written with its axes turned by `quarters` quarter turns, from
/// the source's own `geometry`. `None` when that is not where the written sketch has its points.
fn segment(mapped: &Mapped, curve: &Curve, geometry: &Value, quarters: usize) -> Option<Segment> {
    let turned = |at: P2| (0..quarters).fold(at, |[u, v], _| [-v, u]);
    let written = |index: Option<usize>| {
        index
            .and_then(|index| mapped.points.get(index))
            .map(|(_, at)| *at)
    };
    let (mut path, mut slack, out) = match curve.kind {
        "line" => {
            let (start, end) = (written(curve.start)?, written(curve.end)?);
            let along = towards(start, end)?;
            (vec![start, end], 0.0, Some([along.map(|n| -n), along]))
        }
        "arc" | "circle" => {
            let center = p2(geometry.get("center"))?;
            let radius = number(geometry.get("radius")).filter(|radius| *radius > 0.0)?;
            let whole = curve.kind == "circle";
            let (from, to) = if whole {
                (0.0, TAU)
            } else {
                (
                    number(geometry.get("start_angle"))?,
                    number(geometry.get("end_angle"))?,
                )
            };
            if distance(turned(center), written(curve.center)?) > GAP {
                return None;
            }
            let (points, slack) = round(center, radius, from, to);
            // The direction the arc runs in at `angle`.
            let sense = (to - from).signum();
            let along = |angle: f64| [-sense * angle.sin(), sense * angle.cos()];
            let out = (!whole).then(|| [turned(along(from).map(|n| -n)), turned(along(to))]);
            (points.into_iter().map(turned).collect(), slack, out)
        }
        // Only a whole ellipse keeps this kind; a part of one becomes conics.
        "ellipse" => {
            let center = p2(geometry.get("center"))?;
            let size = |key: &str| number(geometry.get(key)).filter(|radius| *radius > 0.0);
            let (major, minor) = (size("major_radius")?, size("minor_radius")?);
            let (sin, cos) = number(geometry.get("major_angle"))?.sin_cos();
            if distance(turned(center), written(curve.center)?) > GAP {
                return None;
            }
            // A circle of the larger radius, flattened, which brings no point farther from its
            // chord.
            let wide = major.max(minor);
            let (points, slack) = round([0.0; 2], wide, 0.0, TAU);
            let path = points
                .into_iter()
                .map(|[u, v]| {
                    let (u, v) = (u * major / wide, v * minor / wide);
                    turned([center[0] + u * cos - v * sin, center[1] + u * sin + v * cos])
                })
                .collect();
            (path, slack, None)
        }
        "spline" | "compound_spline" => {
            let source = geometry.get("curve");
            let (points, slack) = spline_boundary(source)?;
            let parts = spline_parts(source, true).ok()?;
            let closes = distance(*points.first()?, *points.last()?) <= COINCIDENT;
            let out = if closes {
                None
            } else {
                let first = leaving(parts.pieces.first()?.iter().copied())?;
                let last = leaving(parts.pieces.last()?.iter().rev().copied())?;
                Some([turned(first), turned(last)])
            };
            (points.into_iter().map(turned).collect(), slack, out)
        }
        _ => return None,
    };
    // The written sketch can join two ends that the source leaves a hair apart.
    if !matches!(curve.kind, "circle" | "ellipse") {
        slack += settled(path.first_mut()?, written(curve.start)?)?;
        slack += settled(path.last_mut()?, written(curve.end)?)?;
    }
    Some(Segment {
        ids: curve.ids(),
        path,
        slack,
        kind: curve.kind,
        out,
    })
}

/// Moves `own` to `written` and says how far that was; `None` when they are not one point.
fn settled(own: &mut P2, written: P2) -> Option<f64> {
    let moved = distance(*own, written);
    *own = written;
    (moved <= GAP).then_some(moved)
}

/// Points along an arc from the angle `from` to `to`, and how far their chords lie from it.
fn round(center: P2, radius: f64, from: f64, to: f64) -> (Vec<P2>, f64) {
    let sweep = to - from;
    // A chord over the angle `step` lies `radius * (1 - cos(step / 2))` from its arc.
    let step = 2.0 * (1.0 - CHORD / radius).clamp(0.0, 1.0).acos();
    let count = [8_u16, 16, 32, 64, 128, 256, 512]
        .into_iter()
        .find(|count| sweep.abs() <= step * f64::from(*count))
        .map_or(MAX_ARC_CHORDS, usize::from);
    let part = sweep / count as f64;
    let points = (0..=count)
        .map(|n| {
            let angle = from + part * n as f64;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect();
    (points, radius * (1.0 - (part / 2.0).cos()))
}

/// The unit direction that leaves a spline at the first of `poles`, away from the others.
fn leaving(mut poles: impl Iterator<Item = P2>) -> Option<P2> {
    let end = poles.next()?;
    let next = poles.find(|pole| distance(*pole, end) > COINCIDENT)?;
    towards(next, end)
}

/// The unit direction from `a` to `b`.
fn towards(a: P2, b: P2) -> Option<P2> {
    let length = distance(a, b);
    (length > COINCIDENT && length.is_finite())
        .then(|| [(b[0] - a[0]) / length, (b[1] - a[1]) / length])
}

/// `left` in the order and the sense they run in, and whether they close.
fn joined(mut left: Vec<Segment>) -> Result<(Vec<Segment>, bool), String> {
    if left.iter().any(|segment| segment.out.is_none()) {
        return if left.len() == 1 {
            Ok((left, true))
        } else {
            Err(SEPARATE.to_owned())
        };
    }
    let mut open = Vec::new();
    for end in left.iter().flat_map(Segment::ends) {
        let meeting = left
            .iter()
            .flat_map(Segment::ends)
            .filter(|other| distance(*other, end) <= COINCIDENT)
            .count();
        match meeting {
            1 => open.push(end),
            2 => {}
            _ => return Err(BRANCH.to_owned()),
        }
    }
    let closed = open.is_empty();
    if !closed && open.len() != 2 {
        return Err(SEPARATE.to_owned());
    }
    let mut at = open
        .first()
        .copied()
        .or_else(|| left.first()?.path.first().copied())
        .ok_or(SEPARATE)?;
    let mut chain = Vec::new();
    while !left.is_empty() {
        // A closed loop beside the chain is never reached.
        let next = left
            .iter()
            .position(|segment| segment.ends().any(|end| distance(end, at) <= COINCIDENT))
            .ok_or(SEPARATE)?;
        let mut segment = left.remove(next);
        if segment
            .path
            .first()
            .is_none_or(|first| distance(*first, at) > COINCIDENT)
        {
            segment.turn_round();
        }
        at = segment.path.last().copied().ok_or(SEPARATE)?;
        chain.push(segment);
    }
    Ok((chain, closed))
}

/// Whether the chain meets itself anywhere but where one chord goes on into the next.
fn crosses_itself(chords: &[Chord], closed: bool) -> bool {
    let last = chords.len().saturating_sub(1);
    chords.iter().enumerate().any(|(n, a)| {
        chords.iter().enumerate().skip(n + 1).any(|(m, b)| {
            // The next chord, and the one that closes the chain.
            if m == n + 1 {
                return runs_back(a, b);
            }
            if closed && n == 0 && m == last {
                return runs_back(b, a);
            }
            if a.curve == b.curve {
                // An arc never meets itself.
                return a.spline && cross_over([a.from, a.to], [b.from, b.to]);
            }
            apart([a.from, a.to], [b.from, b.to]) <= a.slack + b.slack + COINCIDENT
        })
    })
}

/// Whether the chord `b`, which starts where `a` ends, runs back along it.
fn runs_back(a: &Chord, b: &Chord) -> bool {
    towards(a.from, a.to)
        .zip(towards(b.from, b.to))
        .is_some_and(|([ax, ay], [bx, by])| ax * bx + ay * by <= -1.0 + 1e-9)
}

/// Whether two line segments cross.
fn cross_over(a: [P2; 2], b: [P2; 2]) -> bool {
    let turn =
        |[p, q]: [P2; 2], r: P2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let parts = |line: [P2; 2], [p, q]: [P2; 2]| (turn(line, p) > 0.0) != (turn(line, q) > 0.0);
    parts(a, b) && parts(b, a)
}

/// How far `at` is from the line segment `line`.
fn off([p, q]: [P2; 2], at: P2) -> f64 {
    let along = [q[0] - p[0], q[1] - p[1]];
    let length = along[0] * along[0] + along[1] * along[1];
    if length <= 0.0 {
        return distance(p, at);
    }
    let t = ((at[0] - p[0]) * along[0] + (at[1] - p[1]) * along[1]) / length;
    let t = t.clamp(0.0, 1.0);
    distance([p[0] + t * along[0], p[1] + t * along[1]], at)
}

/// How far two line segments are apart.
fn apart(a: [P2; 2], b: [P2; 2]) -> f64 {
    if cross_over(a, b) {
        return 0.0;
    }
    let ends = b.map(|end| off(a, end));
    a.iter()
        .map(|end| off(b, *end))
        .chain(ends)
        .fold(f64::INFINITY, f64::min)
}

/// Whether `at` is inside the closed line through `ring`.
fn inside(ring: &[P2], at: P2) -> bool {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|(a, b)| {
            (a[1] > at[1]) != (b[1] > at[1])
                && at[0] < a[0] + (at[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
        })
        .count()
        % 2
        == 1
}

/// The eight corners of a box.
fn corners((low, high): Room) -> Vec<V3> {
    let mut corners = Vec::new();
    for x in [low[0], high[0]] {
        for y in [low[1], high[1]] {
            for z in [low[2], high[2]] {
                corners.push([x, y, z]);
            }
        }
    }
    corners
}

/// Whether a straight continuation misses every segment between the projected box corners.
fn misses(at: P2, out: P2, outline: &[P2], far: f64) -> bool {
    // An end drawn exactly to the edge of the body starts there.
    let from = |by: f64| [at[0] + by * out[0], at[1] + by * out[1]];
    let ray = [from(2.0 * COINCIDENT), from(far)];
    outline.iter().enumerate().all(|(n, a)| {
        outline
            .iter()
            .skip(n + 1)
            .all(|b| apart(ray, [*a, *b]) > COINCIDENT)
    })
}

/// Whether the straight line between `ends` of the sketch `mapped` reaches past the body in
/// `room` at both ends, so that it cuts the body as its whole plane does.
pub(super) fn cuts_as_plane(mapped: &Mapped, [start, end]: [P2; 2], room: Room) -> bool {
    let outline: Vec<P2> = corners(room)
        .into_iter()
        .map(|at| flat(mapped.origin, mapped.x_dir, mapped.y_dir, at))
        .collect();
    let reach = outline
        .iter()
        .flat_map(|at| [distance(start, *at), distance(end, *at)])
        .fold(0.0, f64::max);
    let far = 2.0 * reach + 1.0;
    far.is_finite()
        && towards(start, end).is_some_and(|along| {
            misses(start, along.map(|n| -n), &outline, far) && misses(end, along, &outline, far)
        })
}

/// `at` in the axes `x_dir` and `y_dir` of a sketch plane through `origin`, as the plane's
/// normal projects it.
fn flat(origin: V3, x_dir: V3, y_dir: V3, at: V3) -> P2 {
    let from = [at[0] - origin[0], at[1] - origin[1], at[2] - origin[2]];
    [dot(from, x_dir), dot(from, y_dir)]
}

/// Where a corner of a stored piece lies.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lies {
    /// On the drawn curves.
    Drawn,
    /// On the straight continuation of an open end, by its place among the ends.
    Past(usize),
    /// On one side of both.
    Beside(bool),
}

impl Chain {
    /// The plane of the sketch, as SolidCraft writes it.
    pub(super) fn plane(&self) -> Value {
        json!({"type": "custom", "plane": {
            "origin": self.origin, "x_dir": self.x_dir, "y_dir": self.y_dir}})
    }

    /// Whether the chain closes on itself.
    pub(super) fn closed(&self) -> bool {
        self.ends.is_none()
    }

    /// `at` as the sketch's normal projects it onto the sketch plane.
    fn flat(&self, at: V3) -> P2 {
        flat(self.origin, self.x_dir, self.y_dir, at)
    }

    /// The direction `along` of the sketch plane, in space.
    fn space(&self, [u, v]: P2) -> V3 {
        let ([ux, uy, uz], [vx, vy, vz]) = (self.x_dir, self.y_dir);
        [u * ux + v * vx, u * uy + v * vy, u * uz + v * vz]
    }

    /// The straight continuations of the open ends, each `far` long.
    fn rays(&self, far: f64) -> Vec<[P2; 2]> {
        self.ends
            .iter()
            .flatten()
            .map(|End { at, out, .. }| [*at, [at[0] + far * out[0], at[1] + far * out[1]]])
            .collect()
    }

    /// A closed line that has one side of the chain inside: the chain itself, or an open chain
    /// with its two continuations, closed by a wide bow far outside of everything.
    fn ring(&self, rays: &[[P2; 2]], far: f64) -> Vec<P2> {
        let mut ring: Vec<P2> = self.chords.iter().map(|chord| chord.from).collect();
        let [[center, first], [end, last]] = rays else {
            return ring;
        };
        ring.push(*end);
        ring.push(*last);
        let angle = |at: &P2| (at[1] - center[1]).atan2(at[0] - center[0]);
        let from = angle(last);
        let sweep = (angle(first) - from).rem_euclid(TAU);
        let bow = (1..8)
            .map(|n| f64::from(n) * FRAC_PI_4)
            .take_while(|turn| *turn < sweep)
            .map(|turn| {
                let angle = from + turn;
                [center[0] + far * angle.cos(), center[1] + far * angle.sin()]
            });
        ring.extend(bow);
        ring.push(*first);
        ring
    }

    /// Whether the straight line between two points of the sketch stays outside of the body, which
    /// lies in `room`: some line parts the two from every corner of the box, as the sketch's
    /// normal projects them.
    fn passes_by(&self, line: [P2; 2], room: Option<Room>) -> bool {
        let Some(room) = room else {
            return false;
        };
        let corners: Vec<P2> = corners(room).into_iter().map(|at| self.flat(at)).collect();
        // Two shapes without a dent are apart when a side of one of them parts them.
        let parted_along = |from: P2, to: P2| {
            let Some([x, y]) = towards(from, to) else {
                return false;
            };
            let span = |points: &[P2]| {
                points
                    .iter()
                    .map(|at| at[1] * x - at[0] * y)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), n| {
                        (low.min(n), high.max(n))
                    })
            };
            let ((low, high), (from, to)) = (span(&corners), span(&line));
            from > high + COINCIDENT || to < low - COINCIDENT
        };
        let [from, to] = line;
        parted_along(from, to)
            || corners
                .iter()
                .enumerate()
                .any(|(n, a)| corners.iter().skip(n + 1).any(|b| parted_along(*a, *b)))
    }

    /// The drawn curves of an open chain, closed by the straight line between its ends. `None`
    /// when that line could meet the body, which lies in `room`, or meets the curves.
    fn closed_outside(&self, room: Option<Room>) -> Option<Vec<P2>> {
        let [from, to] = self.ends?.map(|end| end.at);
        let line = [from, to];
        let last = self.chords.len().checked_sub(1)?;
        let clear = self.passes_by(line, room)
            && self.chords.iter().enumerate().all(|(n, chord)| {
                // The first and the last chord start at an end of the line, so only their other
                // end can be on it.
                match (n == 0, n == last) {
                    (true, true) => false,
                    (true, false) => off(line, chord.to) > chord.slack + COINCIDENT,
                    (false, true) => off(line, chord.from) > chord.slack + COINCIDENT,
                    (false, false) => {
                        apart(line, [chord.from, chord.to]) > chord.slack + COINCIDENT
                    }
                }
            });
        clear.then(|| {
            let mut ring: Vec<P2> = self.chords.iter().map(|chord| chord.from).collect();
            ring.push(to);
            ring
        })
    }

    /// Whether the straight continuation of `end` never meets the body, which lies in `room`:
    /// it misses every line between two corners of the box as the sketch's normal projects them,
    /// and so the outline they span. From a point inside the outline it would have to cross one.
    fn clears(&self, end: End, room: Option<Room>, far: f64) -> bool {
        let Some(room) = room else {
            return false;
        };
        let corners: Vec<P2> = corners(room).into_iter().map(|at| self.flat(at)).collect();
        // An end drawn exactly to the edge of the body starts there.
        let from = |by: f64| [end.at[0] + by * end.out[0], end.at[1] + by * end.out[1]];
        let ray = [from(2.0 * COINCIDENT), from(far)];
        corners.iter().enumerate().all(|(n, a)| {
            corners
                .iter()
                .skip(n + 1)
                .all(|b| apart(ray, [*a, *b]) > COINCIDENT)
        })
    }

    /// Checks that `pieces`, the bodies the source stores after the split, are the two sides of
    /// the chain, and finds what SolidCraft needs to keep the name on the piece `original`.
    /// `extend` is what the source says of the open ends, and `room` holds the body before the
    /// split.
    pub(super) fn prove(
        &self,
        extend: bool,
        pieces: &[StoredPiece],
        original: usize,
        room: Option<Room>,
    ) -> Result<Proof, String> {
        let unproven = super::split_several::unproven;
        if pieces.len() > 2 {
            return Err(
                "a split by joined sketch curves that leaves more than two pieces is not supported yet; the final shape is kept"
                    .to_owned(),
            );
        }
        let beside = pieces.iter().enumerate().find(|(at, _)| *at != original);
        let (Some(kept), Some((_, other))) = (pieces.get(original), beside) else {
            return Err(if extend {
                unproven("there are not two pieces")
            } else {
                SHORT.to_owned()
            });
        };
        // The pieces fill the body, so a box that does not hold them all is not the body's.
        let room = room.filter(|(low, high)| {
            pieces.iter().flat_map(|piece| &piece.vertices).all(|at| {
                at.iter()
                    .zip(low.iter().zip(high))
                    .all(|(at, (low, high))| (*low - GAP..=*high + GAP).contains(at))
            })
        });
        let start = self.chords.first().ok_or(SEPARATE)?.from;
        let reach = pieces
            .iter()
            .flat_map(|piece| piece.vertices.iter().copied())
            .chain(room.map(corners).into_iter().flatten())
            .map(|at| self.flat(at))
            .chain(self.chords.iter().map(|chord| chord.to))
            .map(|at| distance(start, at))
            .fold(0.0, f64::max);
        if !reach.is_finite() {
            return Err(unproven("a piece is not placed"));
        }
        let far = 4.0 * reach + 1.0;
        let (rays, ring) = match self.closed_outside(room).filter(|_| !extend) {
            Some(ring) => (Vec::new(), ring),
            None => {
                let rays = self.rays(far);
                if self.runs_into_itself(&rays) {
                    return Err(
                        "splitting a body by sketch curves that turn back so far that their ends would meet if they went straight on is not supported yet; the final shape is kept"
                            .to_owned(),
                    );
                }
                let ring = self.ring(&rays, far);
                (rays, ring)
            }
        };
        let lies = |at: V3| {
            let at = self.flat(at);
            if self
                .chords
                .iter()
                .any(|chord| off([chord.from, chord.to], at) <= chord.slack + GAP)
            {
                return Lies::Drawn;
            }
            rays.iter()
                .position(|ray| off(*ray, at) <= GAP)
                .map_or_else(|| Lies::Beside(inside(&ring, at)), Lies::Past)
        };
        // Corners on the wrong side come from Fusion's own way on where the curve leaves its end
        // inside the body.
        let own_way = extend
            && self
                .ends
                .iter()
                .flatten()
                .any(|end| !end.straight && !self.clears(*end, room, far));
        let astray = |why: &str| {
            if own_way {
                OWN_WAY.to_owned()
            } else {
                unproven(why)
            }
        };
        let mut sides = Vec::new();
        for piece in [kept, other] {
            let mut own = None;
            let mut cut = false;
            for at in &piece.vertices {
                let Lies::Beside(side) = lies(*at) else {
                    cut = true;
                    continue;
                };
                if *own.get_or_insert(side) != side {
                    return Err(astray(
                        "a piece does not lie on one side of its splitting curves",
                    ));
                }
            }
            if !cut {
                return Err(astray("a piece does not reach its splitting curves"));
            }
            sides.push(own);
        }
        // SolidCraft's contract speaks of joined curves without saying that they may close, so
        // the shapes of a closed chain are compared.
        let mut compare = self.closed();
        let core = match (
            sides.first().copied().flatten(),
            sides.last().copied().flatten(),
        ) {
            (Some(ours), Some(theirs)) if ours != theirs => None,
            (Some(_), Some(_)) => {
                return Err(astray(
                    "both pieces lie on the same side of its splitting curves",
                ))
            }
            // A piece can have all of its corners on the cut. The name stays with the other one,
            // whose side is known, and the comparison shows whether this one is what is left.
            (Some(_), None) => {
                compare = true;
                None
            }
            // What a closed chain cuts out keeps the name only at a point that is surely in it.
            (None, Some(false)) if self.closed() => Some(
                self.core(kept)
                    .ok_or_else(|| unproven("a piece has no corner beside the cut"))?,
            ),
            _ => return Err(unproven("a piece has no corner beside the cut")),
        };
        // Where both pieces have a corner past a drawn end, the cut went on past it.
        let past = |end: usize| {
            kept.vertices
                .iter()
                .filter(|at| lies(**at) == Lies::Past(end))
                .any(|at| {
                    other.vertices.iter().any(|theirs| {
                        let between = [at[0] - theirs[0], at[1] - theirs[1], at[2] - theirs[2]];
                        dot(between, between).sqrt() <= 2.0 * GAP
                    })
                })
        };
        for (n, end) in self.ends.iter().flatten().enumerate() {
            let on = past(n);
            if !extend && on {
                return Err(SHORT.to_owned());
            }
            if (end.straight && on) || self.clears(*end, room, far) {
                continue;
            }
            // Curves that are not extended stop outside of the body, wherever they point.
            if !extend && self.passes_by([end.at; 2], room) {
                continue;
            }
            if on {
                let facing = unit(cross(self.space(end.out), self.normal));
                let at = self.world(end.at);
                if !facing.is_some_and(|facing| {
                    [kept, other]
                        .iter()
                        .all(|piece| faces_on(piece, at, facing))
                }) {
                    return Err(OWN_WAY.to_owned());
                }
            }
            compare = true;
        }
        let clear = |at: &V3| {
            let at = self.flat(*at);
            self.chords
                .iter()
                .map(|chord| [chord.from, chord.to])
                .chain(rays.iter().copied())
                .map(|line| off(line, at))
                .fold(f64::INFINITY, f64::min)
        };
        // Off the cut, a point of one piece is no point of the other. The one farthest off is
        // the surest.
        let keep_at = core
            .or_else(|| {
                kept.vertices
                    .iter()
                    .filter(|at| matches!(lies(**at), Lies::Beside(_)))
                    .max_by(|a, b| clear(a).total_cmp(&clear(b)))
                    .copied()
            })
            .ok_or_else(|| unproven("a piece has no corner beside the cut"))?;
        Ok(Proof { keep_at, compare })
    }

    /// The points where one curve of a closed chain goes on into the next; none for one curve.
    fn joints(&self) -> Vec<P2> {
        self.chords
            .iter()
            .zip(self.chords.iter().cycle().skip(1))
            .filter(|(chord, next)| chord.curve != next.curve)
            .map(|(chord, _)| chord.to)
            .collect()
    }

    /// Whether `piece`, which has every corner on this closed chain, has walls along the whole of
    /// it. Where the chain leaves the body, the piece has corners at the points where it does,
    /// and the body's own walls between them.
    fn whole_loop(&self, piece: &StoredPiece) -> bool {
        let near = |a: P2, b: P2| distance(a, b) <= 2.0 * GAP;
        let corners: Vec<P2> = piece.vertices.iter().map(|at| self.flat(*at)).collect();
        let joints = self.joints();
        let at_joints = if joints.is_empty() {
            // One closed curve has one corner, where the source starts it.
            corners
                .first()
                .is_some_and(|first| corners.iter().all(|at| near(*first, *at)))
        } else {
            corners
                .iter()
                .all(|at| joints.iter().any(|joint| near(*joint, *at)))
                && joints
                    .iter()
                    .all(|joint| corners.iter().any(|at| near(*joint, *at)))
        };
        at_joints
            && piece.flat_faces.iter().all(|(at, facing)| {
                let Some(facing) = unit(*facing) else {
                    return false;
                };
                let level = dot(facing, self.normal).abs();
                if level >= 1.0 - PARALLEL {
                    // An end of the core.
                    return true;
                }
                if level > COINCIDENT {
                    // A slanted face is no wall the chain sweeps.
                    return false;
                }
                let ([x, y], from) = (
                    [dot(facing, self.x_dir), dot(facing, self.y_dir)],
                    self.flat(*at),
                );
                let on = |at: P2| ((at[0] - from[0]) * x + (at[1] - from[1]) * y).abs() <= GAP;
                self.chords
                    .iter()
                    .any(|chord| on(chord.from) && on(chord.to))
            })
    }

    /// A point inside `piece`, which has every corner on this closed chain, when it is the plain
    /// core the chain cuts out: walls along the whole chain, a flat face at each end, square to
    /// the sketch's normal, and corners at those two heights only. Nothing else has an edge in
    /// it, so it fills the loop from one face to the other.
    fn core(&self, piece: &StoredPiece) -> Option<V3> {
        let height = |at: &V3| {
            dot(
                [
                    at[0] - self.origin[0],
                    at[1] - self.origin[1],
                    at[2] - self.origin[2],
                ],
                self.normal,
            )
        };
        let heights: Vec<f64> = piece.vertices.iter().map(height).collect();
        let low = heights.iter().copied().fold(f64::INFINITY, f64::min);
        let high = heights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let raised = |by: f64, at: V3| {
            let ([x, y, z], [nx, ny, nz]) = (at, self.normal);
            [x + by * nx, y + by * ny, z + by * nz]
        };
        let plain = self.whole_loop(piece)
            && high - low > GAP
            && heights
                .iter()
                .all(|at| (at - low).abs() <= COINCIDENT || (at - high).abs() <= COINCIDENT)
            && [low, high]
                .into_iter()
                .all(|by| faces_on(piece, raised(by, self.origin), self.normal));
        if !plain {
            return None;
        }
        Some(raised((low + high) / 2.0, self.world(self.middle()?)))
    }

    /// A point well inside a closed chain: of the points halfway between two of its own, the one
    /// farthest from it.
    fn middle(&self) -> Option<P2> {
        let ring: Vec<P2> = self.chords.iter().map(|chord| chord.from).collect();
        // The middles of the chords too: halfway between two corners of a triangle is its side.
        let few: Vec<P2> = self
            .chords
            .iter()
            .step_by(ring.len().div_ceil(MIDDLE_POINTS).max(1))
            .flat_map(|Chord { from, to, .. }| {
                [*from, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]]
            })
            .collect();
        let clear = |at: P2| {
            self.chords
                .iter()
                .map(|chord| off([chord.from, chord.to], at) - chord.slack)
                .fold(f64::INFINITY, f64::min)
        };
        few.iter()
            .enumerate()
            .flat_map(|(n, a)| {
                few.iter()
                    .skip(n + 1)
                    .map(move |b| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])
            })
            .filter(|at| inside(&ring, *at))
            .map(|at| (clear(at), at))
            .filter(|(clear, _)| *clear > GAP)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, at)| at)
    }

    /// Where the sketch point `at` is in space.
    fn world(&self, at: P2) -> V3 {
        let ([x, y, z], [dx, dy, dz]) = (self.origin, self.space(at));
        [x + dx, y + dy, z + dz]
    }

    /// Whether the straight continuations of the open ends meet the chain or each other.
    fn runs_into_itself(&self, rays: &[[P2; 2]]) -> bool {
        let last = self.chords.len().saturating_sub(1);
        let [first_ray, last_ray] = rays else {
            return false;
        };
        apart(*first_ray, *last_ray) <= COINCIDENT
            || self.chords.iter().enumerate().any(|(n, chord)| {
                // Each continuation starts at the end of the chord it continues.
                [(first_ray, 0), (last_ray, last)]
                    .into_iter()
                    .filter(|(_, own)| *own != n)
                    .any(|(ray, _)| apart(*ray, [chord.from, chord.to]) <= chord.slack + COINCIDENT)
            })
    }
}

/// Refuses a chain with a curve that its written sketch, one of `preceding`, has as
/// construction: SolidCraft does not say that such a curve splits a body.
pub(super) fn drawn_solid(chain: &Chain, preceding: &[Value]) -> Result<(), String> {
    let curves = preceding
        .iter()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(chain.sketch))
        .and_then(|row| row.pointer("/sketch/curves"))
        .and_then(Value::as_array)
        .ok_or("its splitting sketch is not an earlier mapped sketch")?;
    let solid: BTreeSet<&str> = curves
        .iter()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
        .filter_map(|curve| curve.get("id").and_then(Value::as_str))
        .collect();
    if chain.ids.iter().all(|id| solid.contains(id.as_str())) {
        return Ok(());
    }
    Err(
        "splitting a body by construction curves of a sketch is not supported yet; the final shape is kept"
            .to_owned(),
    )
}

#[cfg(test)]
mod tests;
