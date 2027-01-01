//! What to draw and how far to push it, and in which order.
//!
//! The levels, their outlines, and the arcs along them are the reader's. Here they are placed in the
//! plane of a sketch, held against the stored body, and put in an order in which each step adds to
//! what is there.

use std::collections::BTreeSet;
use std::f64::consts::TAU;

use cadmpeg_ir::math::Vector3;
use dutchman_skp::{Body, Cylinder, OutlineArc, Point, Slabs};

use crate::sketchup::minus;

/// How far apart two places may be that are one, in millimeters. SolidCraft takes the ends of two
/// curves for one point up to twice this.
const SAME: f64 = 5e-7;
/// How far the end of an arc may be from the corner it meets. The writers take two ends for one up
/// to 1e-7, and a ring with a wider gap for one that is open.
const MEETS: f64 = 9e-8;
/// How far the ends of a cylinder may be from those of a level, and the least depth and radius.
const OFF: f64 = 1e-3;
/// How far a corner may be from the height of its outline. The reader leaves one that is off by up
/// to half of this where the file has it. In a sketch, it lies in the plane all the same.
const ACROSS: f64 = 2e-6;
/// How far the ends of a side may be from those of the strip it is, and an arc from its cylinder, as
/// the direction can be off a little from the axis of the cylinder.
const NEAR: f64 = 1e-5;
/// How far the volume may be off, as a part of the whole.
const VOLUME_OFF: f64 = 1e-6;
/// The most sides the outlines of one body may have. The work for a body grows with their square.
const MOST_SIDES: usize = 500;

/// A place in a sketch.
pub(super) type Flat = [f64; 2];

/// The directions every sketch of a body has.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub(super) x: Vector3,
    pub(super) y: Vector3,
    pub(super) normal: Vector3,
}

impl Frame {
    fn new([x, y, z]: Point) -> Option<Frame> {
        let normal = Vector3::new(x, y, z).unit()?;
        // The axis of the part that is most across the normal, so that a sketch lies straight.
        let [a, b, c] = [normal.x.abs(), normal.y.abs(), normal.z.abs()];
        let near = if a <= b && a <= c {
            Vector3::new(1.0, 0.0, 0.0)
        } else if b <= c {
            Vector3::new(0.0, 1.0, 0.0)
        } else {
            Vector3::new(0.0, 0.0, 1.0)
        };
        let x = (near - normal.scale(near.dot(normal))).unit()?;
        Some(Frame {
            x,
            y: normal.cross(x),
            normal,
        })
    }

    /// Where a point is in a sketch, and how far along the normal.
    fn place(&self, at: Point) -> (Flat, f64) {
        let from = minus(at, [0.0; 3]);
        // Adding zero drops the sign of a negative zero.
        let flat = [from.dot(self.x) + 0.0, from.dot(self.y) + 0.0];
        (flat, from.dot(self.normal))
    }
}

/// One curve of a ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Curve {
    Line {
        start: Flat,
        end: Flat,
    },
    /// Counterclockwise from one angle to a larger one, in radians.
    Arc {
        center: Flat,
        radius: f64,
        from: f64,
        to: f64,
        /// The ring runs along it the other way.
        reversed: bool,
    },
    Circle {
        center: Flat,
        radius: f64,
    },
}

/// One outline of a step: its outer ring first, and then its holes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Region {
    pub(super) rings: Vec<Vec<Curve>>,
}

/// A sketch and its extrusion.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Step {
    /// Where the sketch is along the normal, and how deep the extrusion.
    pub(super) from: f64,
    pub(super) depth: f64,
    pub(super) regions: Vec<Region>,
}

/// The steps of one body, in order. The first makes it, and the others are joined to it.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pub(super) frame: Frame,
    pub(super) steps: Vec<Step>,
}

/// How many sides all outlines have, or nothing when these are too many.
pub(super) fn sides(slabs: &Slabs) -> Option<usize> {
    let outlines = slabs.levels.iter().flat_map(|level| &level.outlines);
    let sides = outlines
        .flat_map(|outline| std::iter::once(&outline.outer).chain(&outline.holes))
        .fold(0_usize, |sum, ring| sum.saturating_add(ring.len()));
    (sides <= MOST_SIDES).then_some(sides)
}

/// The steps that make `body`, or nothing when that is not certain. `written` are the true
/// cylinders it was written with, each by the first of its faces.
pub(super) fn plan(body: &Body, slabs: &Slabs, written: &BTreeSet<usize>) -> Option<Plan> {
    let sides = sides(slabs)?;
    let frame = Frame::new(slabs.axis)?;
    // The drawing has to be as round as the stored shape, so an arc is drawn where that has a true
    // cylinder, and straight sides where it has flat strips.
    let round: Vec<&Cylinder> = body
        .cylinders
        .iter()
        .filter(|cylinder| {
            let first = cylinder.faces.first();
            first.is_some_and(|first| written.contains(first))
        })
        .collect();
    let strips = round.iter().map(|cylinder| cylinder.faces.len());
    // Each strip is a side of some level.
    if round.len() != written.len() || strips.sum::<usize>() > sides {
        return None;
    }
    let rounds = round
        .iter()
        .map(|cylinder| Round::of(cylinder, &frame))
        .collect::<Option<Vec<Round>>>()?;

    let mut levels = Vec::with_capacity(slabs.levels.len());
    let mut steps = Vec::with_capacity(slabs.levels.len());
    let mut volume = 0.0;
    let mut end: Option<f64> = None;
    for level in &slabs.levels {
        let depth = level.to - level.from;
        // Written so that a value that is no number fails.
        let sound = depth > OFF && depth.is_finite() && level.from.is_finite();
        let meets = end.is_none_or(|end| (level.from - end).abs() <= SAME);
        if !sound || !meets || level.outlines.is_empty() {
            return None;
        }
        end = Some(level.to);
        let mut regions = Vec::with_capacity(level.outlines.len());
        let mut shapes = Vec::with_capacity(level.outlines.len());
        for outline in &level.outlines {
            let rings_count = outline.holes.len() + 1;
            if outline.arcs.iter().any(|arc| arc.ring >= rings_count) {
                return None;
            }
            let mut curves = Vec::with_capacity(rings_count);
            let mut rings = Vec::with_capacity(rings_count);
            for (number, ring) in std::iter::once(&outline.outer)
                .chain(&outline.holes)
                .enumerate()
            {
                let corners = ring.iter().map(|&at| {
                    let (flat, along) = frame.place(at);
                    ((along - level.from).abs() <= ACROSS).then_some(flat)
                });
                let corners = corners.collect::<Option<Vec<Flat>>>()?;
                let arcs = outline.arcs.iter().filter(|arc| arc.ring == number);
                let arcs: Vec<Bend> = arcs.map(|arc| Bend::of(arc, &frame)).collect();
                let drawn = draw(&corners, &arcs, &rounds, [level.from, level.to])?;
                // A hole takes away what it encloses, and its arcs what they add to it.
                volume += depth * if number == 0 { drawn.area } else { -drawn.area };
                curves.push(drawn.curves);
                rings.push(corners);
            }
            regions.push(Region { rings: curves });
            shapes.push(rings);
        }
        levels.push(shapes);
        steps.push(Step {
            from: level.from,
            depth: tidy(depth),
            regions,
        });
    }

    let changes = round.iter().map(|cylinder| cylinder.volume_change());
    let stored = faceted(body)? + changes.sum::<f64>();
    let off = (volume - stored).abs();
    if !(stored > 0.0 && off <= VOLUME_OFF * stored) {
        return None;
    }
    let mut in_place: Vec<Option<Step>> = steps.into_iter().map(Some).collect();
    let steps = order(&levels)?
        .into_iter()
        .map(|at| in_place.get_mut(at)?.take())
        .collect::<Option<Vec<Step>>>()?;
    Some(Plan { frame, steps })
}

/// A length without the last digits that a turned plane or a changed unit leaves behind. What it
/// takes away is far less than two places that are one may be apart.
fn tidy(length: f64) -> f64 {
    (length * 1e9).round() / 1e9
}

/// The volume between the flat faces of a body.
fn faceted(body: &Body) -> Option<f64> {
    // From a corner of the body, as one far from the origin would lose digits.
    let base = *body.faces.first()?.outer.first()?;
    let mut sum = 0.0;
    for face in body.all_faces() {
        for points in std::iter::once(&face.outer).chain(&face.holes) {
            let Some(&first) = points.first() else {
                continue;
            };
            let first = minus(first, base);
            for pair in points.windows(2) {
                let &[a, b] = pair else { continue };
                sum += first.dot(minus(a, base).cross(minus(b, base))) / 6.0;
            }
        }
    }
    Some(sum)
}

/// A true cylinder of the stored body, as seen along the direction.
struct Round {
    center: Flat,
    radius: f64,
    /// Where it starts and ends along the direction.
    low: f64,
    high: f64,
    /// The corners along each end, and how many sides these have.
    rims: [Vec<Flat>; 2],
    sides: usize,
}

impl Round {
    /// Nothing when the cylinder does not run along the direction.
    fn of(cylinder: &Cylinder, frame: &Frame) -> Option<Round> {
        let [(center, a), (other, b)] = cylinder.centers.map(|at| frame.place(at));
        let flat = |rim: &Vec<Point>| rim.iter().map(|&at| frame.place(at).0).collect();
        let [first, last] = &cylinder.rims;
        (apart(center, other) <= NEAR).then(|| Round {
            center,
            radius: cylinder.radius,
            low: a.min(b),
            high: a.max(b),
            rims: [flat(first), flat(last)],
            sides: cylinder.faces.len(),
        })
    }

    /// Whether this side of an outline, all the way from one height to the other, is one of its
    /// strips.
    fn holds(&self, (a, b): (Flat, Flat), [from, to]: [f64; 2]) -> bool {
        let same = |one: Flat, two: Flat| apart(one, two) <= NEAR;
        self.low <= from + OFF
            && to <= self.high + OFF
            && self.rims.iter().any(|rim| {
                let next = rim.iter().cycle().skip(1);
                let mut strips = rim.iter().zip(next).take(self.sides);
                strips.any(|(&c, &d)| (same(a, c) && same(b, d)) || (same(a, d) && same(b, c)))
            })
    }
}

/// An arc of an outline, as the reader states it, in the plane of the sketch.
struct Bend {
    first: usize,
    /// How many sides it stands for.
    sides: usize,
    center: Flat,
    radius: f64,
    /// Above zero when it is counterclockwise.
    sweep: f64,
    full: bool,
}

impl Bend {
    fn of(arc: &OutlineArc, frame: &Frame) -> Bend {
        // A full circle has as many sides as corners, and any other arc one less.
        let full = arc.sweep.abs() >= TAU;
        Bend {
            first: arc.first,
            sides: arc.count.saturating_sub(usize::from(!full)),
            center: frame.place(arc.center).0,
            radius: arc.radius,
            sweep: arc.sweep,
            full,
        }
    }

    /// Whether it runs along this cylinder.
    fn is_on(&self, round: &Round) -> bool {
        apart(self.center, round.center) <= NEAR && (self.radius - round.radius).abs() <= NEAR
    }

    /// The arc or the circle, and the area between it and its sides, which is positive when it is
    /// counterclockwise. `corners` are those along it, the last one included. Nothing when it does
    /// not end where the sides do.
    fn curve(&self, corners: &[Flat]) -> Option<(Curve, f64)> {
        let sound = self.radius > OFF && self.radius.is_finite() && self.sweep.is_finite();
        let (&first, &last) = corners.first().zip(corners.last())?;
        let off = |at: Flat| (apart(at, self.center) - self.radius).abs();
        if !sound || self.sweep == 0.0 {
            return None;
        }
        // Worked out side by side, as the reader does it for a cylinder.
        let slivers = corners.windows(2).map(|pair| {
            let &[a, b] = pair else { return 0.0 };
            let ([ax, ay], [bx, by]) = (from(self.center, a), from(self.center, b));
            let turn = (ax * by - ay * bx).atan2(ax * bx + ay * by);
            turn - turn.sin()
        });
        let change = self.radius * self.radius / 2.0 * slivers.sum::<f64>();
        let center = self.center.map(|value| value + 0.0);
        let radius = tidy(self.radius);
        if self.full {
            // Lines meet no circle, so its corners only have to be near it.
            let near = corners.iter().all(|&at| off(at) <= OFF);
            return near.then_some((Curve::Circle { center, radius }, change));
        }
        let [x, y] = from(self.center, first);
        let start = y.atan2(x);
        let (sin, cos) = (start + self.sweep).sin_cos();
        let [u, v] = self.center;
        // With the radius that is written, as the writers find the ends from that one.
        let end = [u + radius * cos, v + radius * sin];
        // Written so that a value that is no number fails.
        let begins = (apart(first, self.center) - radius).abs() <= MEETS;
        let meets = begins && apart(end, last) <= MEETS;
        let (low, high) = if self.sweep > 0.0 {
            (start, start + self.sweep)
        } else {
            (start + self.sweep, start)
        };
        let arc = Curve::Arc {
            center,
            radius,
            from: low,
            to: high,
            reversed: self.sweep < 0.0,
        };
        meets.then_some((arc, change))
    }
}

/// The curves of a ring, and the area inside them.
struct Drawn {
    curves: Vec<Curve>,
    area: f64,
}

/// Draws a ring between two heights, with an arc in place of the sides that are strips of a cylinder
/// of the stored body.
fn draw(corners: &[Flat], arcs: &[Bend], rounds: &[Round], heights: [f64; 2]) -> Option<Drawn> {
    let count = corners.len();
    if count < 3 {
        return None;
    }
    let sides = || {
        let next = corners.iter().copied().cycle().skip(1);
        corners.iter().copied().zip(next)
    };
    if sides().any(|(a, b)| apart(a, b) <= SAME) {
        return None;
    }
    let on: Vec<Option<&Round>> = sides()
        .map(|side| rounds.iter().find(|round| round.holds(side, heights)))
        .collect();
    // The arc that starts at each side, of those that are round in the stored body as well.
    let mut starts: Vec<Option<&Bend>> = vec![None; count];
    let mut bent = 0_usize;
    for arc in arcs {
        let sound = arc.first < count && (1..=count).contains(&arc.sides);
        if !sound || arc.full != (arc.sides == count) {
            return None;
        }
        let strips = || on.iter().cycle().skip(arc.first).take(arc.sides);
        if strips().all(Option::is_none) {
            // The stored body has flat strips there, so the sides stay straight.
            continue;
        }
        if !strips().all(|round| round.is_some_and(|round| arc.is_on(round))) {
            return None;
        }
        let slot = starts.get_mut(arc.first)?;
        if slot.replace(arc).is_some() {
            return None;
        }
        bent += arc.sides;
    }
    // A side that is round in the stored body has to be on an arc of the drawing, too.
    if on.iter().flatten().count() != bent {
        return None;
    }

    let area = twice_area(corners)? / 2.0;
    let counterclockwise = area > 0.0;
    let mut size = area.abs();
    // The ring may start in the middle of an arc.
    let start = starts.iter().position(Option::is_some).unwrap_or(0);
    let mut curves = Vec::with_capacity(count);
    let (mut done, mut drawn) = (0, 0);
    while done < count {
        let at = (start + done) % count;
        let mut ends = corners.iter().copied().cycle().skip(at);
        let Some(arc) = starts.get(at)? else {
            let (start, end) = (ends.next()?, ends.next()?);
            curves.push(Curve::Line { start, end });
            done += 1;
            continue;
        };
        let along: Vec<Flat> = ends.take(arc.sides + 1).collect();
        let (curve, change) = arc.curve(&along)?;
        curves.push(curve);
        // An arc that turns the way the ring does goes out from what the ring encloses.
        size += if counterclockwise { change } else { -change };
        done += arc.sides;
        drawn += arc.sides;
    }
    // Where two arcs share a side, one of them is not drawn, or the last one runs past the start.
    let sound = done == count && drawn == bent && size > 0.0 && size.is_finite();
    sound.then_some(Drawn { curves, area: size })
}

fn from([x, y]: Flat, [a, b]: Flat) -> Flat {
    [a - x, b - y]
}

fn apart(a: Flat, b: Flat) -> f64 {
    let [x, y] = from(a, b);
    x.hypot(y)
}

/// Twice the area of a ring, positive when it runs counterclockwise.
fn twice_area(corners: &[Flat]) -> Option<f64> {
    let base = *corners.first()?;
    let mut sum = 0.0;
    for pair in corners.windows(2) {
        let &[a, b] = pair else { continue };
        let ([ax, ay], [bx, by]) = (from(base, a), from(base, b));
        sum += ax * by - ay * bx;
    }
    Some(sum)
}

/// The rings of one outline.
type Shape = Vec<Vec<Flat>>;

/// The order in which to make the levels, so that each touches what is there before it with all
/// its outlines, and the first is one piece. Nothing when there is none.
fn order(levels: &[Vec<Shape>]) -> Option<Vec<usize>> {
    let count = levels.len();
    // Whether all outlines of a level touch the level below it, and the one above it.
    let mut on_lower = vec![false; count];
    let mut on_upper = vec![false; count];
    for (at, pair) in levels.windows(2).enumerate() {
        let [lower, upper] = pair else { continue };
        let [below, above] = touching(lower, upper);
        if let Some(flag) = on_upper.get_mut(at) {
            *flag = below;
        }
        if let Some(flag) = on_lower.get_mut(at + 1) {
            *flag = above;
        }
    }
    // All levels from here up touch the one below them, and all from the bottom up to here the
    // one above.
    let up_from = on_lower.iter().rposition(|&on| !on).unwrap_or(0);
    let down_to = on_upper.iter().position(|&on| !on).unwrap_or(count);
    // The first level has none below it and the last none above, so both are always found.
    let first = (up_from..=down_to)
        .find(|&at| levels.get(at).is_some_and(|outlines| outlines.len() == 1))?;
    Some((first..count).chain((0..first).rev()).collect())
}

/// One side of an outline that is not level, from its lower end to its upper one.
struct Side {
    low: Flat,
    high: Flat,
    /// The outlines of the lower level first, and then those of the upper one.
    owner: usize,
}

/// Whether every outline of the lower level shares some area with the upper level, and whether
/// every one of the upper level does with the lower.
///
/// Both are cut at a few heights between every two corners. Two outlines that only cross between
/// those heights are not found, which costs the history and nothing else.
fn touching(lower: &[Shape], upper: &[Shape]) -> [bool; 2] {
    let mut sides = Vec::new();
    let mut heights = Vec::new();
    for (owner, shape) in lower.iter().chain(upper).enumerate() {
        for ring in shape {
            let next = ring.iter().cycle().skip(1);
            for (&a, &b) in ring.iter().zip(next) {
                let ([_, ay], [_, by]) = (a, b);
                heights.push(ay);
                if ay < by {
                    sides.push(Side {
                        low: a,
                        high: b,
                        owner,
                    });
                } else if by < ay {
                    sides.push(Side {
                        low: b,
                        high: a,
                        owner,
                    });
                }
            }
        }
    }
    heights.sort_by(f64::total_cmp);
    let mut touched = vec![false; lower.len() + upper.len()];
    for pair in heights.windows(2) {
        let &[bottom, top] = pair else { continue };
        if top - bottom <= SAME {
            continue;
        }
        for part in [0.5, 0.05, 0.95] {
            let height = bottom + (top - bottom) * part;
            mark(&sides, height, lower.len(), &mut touched);
        }
    }
    let (below, above) = touched.split_at(lower.len().min(touched.len()));
    [below, above].map(|flags| flags.iter().all(|&flag| flag))
}

/// Marks the outlines that share some width with one of the other level at this height. The first
/// `lower` outlines are those of the lower level.
fn mark(sides: &[Side], height: f64, lower: usize, touched: &mut [bool]) {
    let mut crossed: Vec<(usize, f64)> = Vec::new();
    for side in sides {
        let ([x, y], [to_x, to_y]) = (side.low, side.high);
        if y < height && height < to_y {
            crossed.push((side.owner, x + (to_x - x) * (height - y) / (to_y - y)));
        }
    }
    crossed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    // An outline is entered and left in turns.
    let mut spans = [Vec::new(), Vec::new()];
    let [below, above] = &mut spans;
    let mut rest = crossed.as_slice();
    while let [(owner, start), (other, end), after @ ..] = rest {
        if owner != other {
            // An odd number of crossings: this outline is not one that can be told.
            rest = rest.get(1..).unwrap_or_default();
            continue;
        }
        let span = (*start, *end, *owner);
        if *owner < lower {
            below.push(span);
        } else {
            above.push(span);
        }
        rest = after;
    }
    for list in &mut spans {
        list.sort_by(|a: &(f64, f64, usize), b| a.0.total_cmp(&b.0));
    }
    let [below, above] = &spans;
    let (mut one, mut two) = (below.iter().peekable(), above.iter().peekable());
    while let (Some(&&(a, a_end, a_owner)), Some(&&(b, b_end, b_owner))) = (one.peek(), two.peek())
    {
        if a_end.min(b_end) - a.max(b) > SAME {
            for owner in [a_owner, b_owner] {
                if let Some(flag) = touched.get_mut(owner) {
                    *flag = true;
                }
            }
        }
        if a_end < b_end {
            one.next();
        } else {
            two.next();
        }
    }
}
