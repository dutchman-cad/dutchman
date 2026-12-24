//! Round holes, rods, and rounded edges as true cylinders, and what other round surfaces share with
//! them.
//!
//! The reader names the flat strips that stand for one round surface. Here each surface is checked
//! against the faces of its shell, and what takes the place of its strips is worked out before
//! anything is written. One that fails a check stays as flat strips, whole.
//!
//! A surface is a [`Grid`]: corners on rims around an axis, with one strip, or two triangles,
//! between each four of them. A cylinder or a cone has two rims. See [`super::cones`] and
//! [`super::turned`] for the others. Where two round surfaces meet in a rim, both take the same arc,
//! or both stay flat.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use dutchman_skp::{Cylinder, Face, Point};

use super::{minus, normal, point};

/// How far a corner may be from its arc, and an arc from the plane of the face beside it, in
/// millimeters.
pub(super) const OFF: f64 = 1e-3;

/// How much less than a full turn still is one, in radians. The reader takes the same.
const FULL: f64 = 1e-6;

/// A corner by its exact position.
type Corner = [u64; 3];

/// From one corner to another.
type Side = (Corner, Corner);

pub(super) fn corner(at: Point) -> Corner {
    // Adding zero makes the two zeros one.
    at.map(|value| (value + 0.0).to_bits())
}

/// The same for both directions.
fn line((a, b): Side) -> Side {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

pub(super) fn vector(at: Point) -> Vector3 {
    minus(at, [0.0; 3])
}

pub(super) fn is_full(sweep: f64) -> bool {
    sweep >= TAU - FULL
}

/// An arc that takes the place of straight sides, running counterclockwise about its axis.
#[derive(Clone, Copy)]
pub(super) struct Arc {
    pub(super) circle: CircleCurve,
    pub(super) ends: [Point; 2],
    pub(super) range: [f64; 2],
}

/// A face on a round surface.
pub(super) struct RoundFace {
    pub(super) surface: SolvedSurfaceGeometry,
    /// The strip the surface is named after, as the two halves of a full cylinder share it.
    pub(super) named_after: usize,
    pub(super) outward: bool,
    /// Its corners in order. The straight sides along the rims are arcs.
    pub(super) outer: Vec<Point>,
}

/// One edge of a loop: from one corner to another, along an arc, forward or backward, or straight.
#[derive(Clone, Copy)]
pub(super) struct Span {
    pub(super) start: Point,
    pub(super) end: Point,
    pub(super) arc: Option<(usize, bool)>,
}

/// What a round surface is counted as.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Cylinder,
    Cone,
    Turned,
}

/// How many round surfaces of each kind are written.
#[derive(Clone, Copy, Default)]
pub(super) struct Counts {
    pub(super) cylinders: usize,
    pub(super) cones: usize,
    pub(super) turned: usize,
}

impl Counts {
    fn count(&mut self, kind: Kind) {
        match kind {
            Kind::Cylinder => self.cylinders += 1,
            Kind::Cone => self.cones += 1,
            Kind::Turned => self.turned += 1,
        }
    }

    pub(super) fn add(&mut self, other: Counts) {
        self.cylinders += other.cylinders;
        self.cones += other.cones;
        self.turned += other.turned;
    }
}

/// A round surface as the reader states it.
#[derive(Clone)]
pub(super) struct Grid<'a> {
    pub(super) kind: Kind,
    pub(super) surface: SolvedSurfaceGeometry,
    pub(super) outward: bool,
    /// The unit axis, which every rim runs counterclockwise about.
    pub(super) axis: Vector3,
    /// The unit vector from the axis to the first corner of each rim.
    pub(super) start: Vector3,
    /// Whether the rims go all the way around.
    pub(super) full: bool,
    /// From one end of the surface to the other.
    pub(super) rims: Vec<Rim<'a>>,
    /// The arc across the rims, or nothing when the lines across them are straight.
    pub(super) profile: Option<Profile>,
    /// The flat faces it stands for, as numbers in the body: from the first rim to the last, and
    /// along the axis's turn between two rims.
    pub(super) strips: &'a [usize],
    /// Those with the same number are written together or not at all.
    pub(super) set: Option<usize>,
}

/// The corners on one circle about the axis, or the one point where a surface meets its axis.
#[derive(Clone, Copy)]
pub(super) struct Rim<'a> {
    pub(super) corners: &'a [Point],
    pub(super) center: Point,
    pub(super) radius: f64,
}

/// The arc that makes a sphere or a torus when it turns about the axis.
#[derive(Clone, Copy)]
pub(super) struct Profile {
    /// The center of the sphere or the torus.
    pub(super) center: Point,
    /// How far the center of the arc is from the axis.
    pub(super) ring: f64,
    pub(super) radius: f64,
    /// Where the first rim is, as an angle from the way out toward the axis.
    pub(super) start: f64,
    /// Whether the last rim joins the first.
    pub(super) whole: bool,
}

/// A cylinder as a grid of two rims, or nothing when it states no surface.
pub(super) fn cylinder(cylinder: &Cylinder, set: Option<usize>) -> Option<Grid<'_>> {
    let (axis, start) = frame(cylinder.axis, cylinder.start)?;
    let [base, _] = cylinder.centers;
    let surface = CylinderSurface::try_new(point(base), axis, start, cylinder.radius).ok()?;
    let ends = cylinder.rims.iter().zip(cylinder.centers);
    Some(Grid {
        kind: Kind::Cylinder,
        surface: SolvedSurfaceGeometry::Cylinder(surface),
        outward: cylinder.outward,
        axis,
        start,
        full: is_full(cylinder.sweep),
        rims: ends
            .map(|(corners, center)| Rim {
                corners,
                center,
                radius: cylinder.radius,
            })
            .collect(),
        profile: None,
        strips: &cylinder.faces,
        set,
    })
}

/// The unit axis, and the unit vector to the start at a right angle to it.
pub(super) fn frame(axis: Point, start: Point) -> Option<(Vector3, Vector3)> {
    let axis = vector(axis).unit()?;
    let start = vector(start);
    let start = (start - axis.scale(start.dot(axis))).unit()?;
    Some((axis, start))
}

impl Grid<'_> {
    fn whole(&self) -> bool {
        self.profile.is_some_and(|profile| profile.whole)
    }

    /// How many strips there are along a rim, and from the first rim to the last. Nothing when the
    /// rims don't fit together.
    fn steps(&self) -> Option<(usize, usize)> {
        let corners = self.rims.iter().map(|rim| rim.corners.len()).max()?;
        let last = self.rims.len().checked_sub(1)?;
        let (columns, least) = if self.full {
            (corners, 3)
        } else {
            (corners.checked_sub(1)?, 1)
        };
        let (rows, fewest) = if self.whole() {
            (self.rims.len(), 3)
        } else {
            (last, 1)
        };
        let sound = self.rims.iter().enumerate().all(|(at, rim)| {
            let pole = rim.corners.len() == 1 && !self.whole() && (at == 0 || at == last);
            pole || rim.corners.len() == corners
        });
        (sound && corners > 1 && columns >= least && rows >= fewest).then_some((columns, rows))
    }

    /// The corner in this row and column. The one past the last is the first again.
    fn at(&self, row: usize, column: usize) -> Option<Point> {
        let rim = self.rims.get(row).or_else(|| self.rims.first())?;
        let first = rim.corners.first();
        let here = if rim.corners.len() == 1 {
            first
        } else {
            rim.corners.get(column).or(first)
        };
        here.copied()
    }

    /// The circle of a rim.
    fn round(&self, rim: &Rim) -> Round {
        Round {
            center: rim.center,
            axis: self.axis,
            start: self.start,
            radius: rim.radius,
        }
    }
}

/// What takes the place of flat strips in one shell.
#[derive(Default)]
pub(super) struct Rounds {
    /// How many surfaces there are.
    pub(super) counts: Counts,
    /// The first strip of each cylinder, as a number in the body.
    pub(super) cylinders: Vec<usize>,
    pub(super) arcs: Vec<Arc>,
    /// The strips that are gone.
    strips: HashSet<usize>,
    /// Each round face, by the first of its strips.
    faces: HashMap<usize, RoundFace>,
    /// The arc along each straight side, by its two corners, and whether it runs that way.
    sides: HashMap<Side, (usize, bool)>,
}

impl Rounds {
    /// The surfaces of one shell that pass every check. `faces` are those of the shell, and the
    /// first is number `start` of its body.
    pub(super) fn of(faces: &[Face], start: usize, closed: bool, grids: &[Grid]) -> Rounds {
        let mut rounds = Rounds::default();
        if grids.is_empty() {
            return rounds;
        }
        let around = Around::new(faces, start, closed, grids);
        let plans: Vec<Option<Plan>> = grids
            .iter()
            .enumerate()
            .map(|(number, grid)| plan(number, grid, faces, &around))
            .collect();
        let plans = together(plans, grids, &around);
        let gone: HashSet<Side> = plans
            .iter()
            .flat_map(|(plan, _)| plan.gone.iter().copied())
            .collect();
        for (plan, beside) in &plans {
            for (run, beside) in plan.runs.iter().zip(beside) {
                rounds.take_run(run, beside, &around, &gone);
            }
        }
        for (plan, _) in plans {
            rounds.counts.count(plan.kind);
            if matches!(plan.kind, Kind::Cylinder) {
                let first = plan.strips.first();
                rounds.cylinders.extend(first.map(|first| start + first));
            }
            rounds.strips.extend(plan.strips);
            rounds.faces.extend(plan.faces);
        }
        rounds
    }

    /// Adds the arcs along a run, but for the sides that already have one from the surface on their
    /// other side.
    fn take_run(&mut self, run: &Run, beside: &[Beside], around: &Around, gone: &HashSet<Side>) {
        let corners: Vec<Corner> = run.corners.iter().map(|&at| corner(at)).collect();
        let mut from = None;
        for (i, pair) in corners.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            if self.sides.contains_key(&(a, b)) {
                self.take_arc(run, &corners, from.take(), i);
                continue;
            }
            // An arc goes on past a corner that has no other edge, with the same face beside it.
            let before = i.checked_sub(1);
            let goes_on = before.is_some_and(|before| {
                beside.get(before) == beside.get(i)
                    && corners
                        .get(before)
                        .is_some_and(|&before| around.ends_in(a, [before, b], gone))
            });
            if !goes_on {
                self.take_arc(run, &corners, from.take(), i);
            }
            from.get_or_insert(i);
        }
        let end = corners.len().saturating_sub(1);
        self.take_arc(run, &corners, from, end);
    }

    /// Adds the arc from one corner of a run to another.
    fn take_arc(&mut self, run: &Run, corners: &[Corner], from: Option<usize>, to: usize) {
        let arc = from.and_then(|from| {
            let arc = Arc {
                circle: run.circle,
                ends: [*run.corners.get(from)?, *run.corners.get(to)?],
                range: [*run.angles.get(from)?, *run.angles.get(to)?],
            };
            Some((arc, corners.get(from..=to)?))
        });
        let Some((arc, sides)) = arc else { return };
        let number = self.arcs.len();
        self.arcs.push(arc);
        for pair in sides.windows(2) {
            let &[a, b] = pair else { continue };
            self.sides.insert((a, b), (number, true));
            self.sides.insert((b, a), (number, false));
        }
    }

    pub(super) fn is_strip(&self, face: usize) -> bool {
        self.strips.contains(&face)
    }

    /// The round face that stands where this strip was, if it is the first one of a face.
    pub(super) fn take_face(&mut self, strip: usize) -> Option<RoundFace> {
        self.faces.remove(&strip)
    }

    /// The edges of a loop through `corners`, with the sides along one arc as one edge.
    pub(super) fn spans(&self, corners: &[Point]) -> Vec<Span> {
        let next = corners.iter().cycle().skip(1);
        let mut sides: Vec<Span> = corners
            .iter()
            .zip(next)
            .map(|(&start, &end)| Span {
                start,
                end,
                arc: self.side(start, end),
            })
            .collect();
        // The loop may start in the middle of an arc.
        let mut before = sides.last().and_then(|side| side.arc);
        let first = sides.iter().position(|side| {
            let starts = side.arc.is_none() || side.arc != before;
            before = side.arc;
            starts
        });
        sides.rotate_left(first.unwrap_or(0));
        let mut spans: Vec<Span> = Vec::with_capacity(sides.len());
        for side in sides {
            match spans.last_mut() {
                Some(last) if side.arc.is_some() && last.arc == side.arc => last.end = side.end,
                _ => spans.push(side),
            }
        }
        spans
    }

    fn side(&self, start: Point, end: Point) -> Option<(usize, bool)> {
        if self.sides.is_empty() {
            return None;
        }
        self.sides.get(&(corner(start), corner(end))).copied()
    }
}

/// The faces of a shell, and what is around the corners of its round surfaces.
struct Around {
    closed: bool,
    /// The plane of each face: its normal and a point on it. None for a face that is left out, or
    /// that has two corners in one place, one after the other.
    planes: Vec<Option<(Vector3, Point)>>,
    /// The faces that use each side between two corners of round surfaces, in that direction.
    sides: HashMap<Side, Vec<usize>>,
    /// The corners that each corner of a round surface has an edge to.
    joined: HashMap<Corner, BTreeSet<Corner>>,
    /// The strips of each grid, as numbers in the shell. None when one is not there.
    strips: Vec<Option<Vec<usize>>>,
    /// The grid that each strip belongs to, or none when two claim it.
    owners: HashMap<usize, Option<usize>>,
}

impl Around {
    fn new(faces: &[Face], start: usize, closed: bool, grids: &[Grid]) -> Around {
        let mut around = Around {
            closed,
            planes: Vec::with_capacity(faces.len()),
            sides: HashMap::new(),
            joined: HashMap::new(),
            strips: Vec::with_capacity(grids.len()),
            owners: HashMap::new(),
        };
        for (number, grid) in grids.iter().enumerate() {
            for &at in grid.rims.iter().flat_map(|rim| rim.corners) {
                around.joined.entry(corner(at)).or_default();
            }
            let strips = grid.strips.iter().map(|&face| {
                let at = face.checked_sub(start)?;
                (at < faces.len()).then_some(at)
            });
            let strips: Option<Vec<usize>> = strips.collect();
            for &strip in strips.iter().flatten() {
                let owner = around.owners.entry(strip);
                owner
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(number));
            }
            around.strips.push(strips);
        }
        for (index, face) in faces.iter().enumerate() {
            let mut sound = true;
            for points in std::iter::once(&face.outer).chain(&face.holes) {
                sound &= points.len() >= 3;
                let next = points.iter().cycle().skip(1);
                for (&a, &b) in points.iter().zip(next) {
                    let (a, b) = (corner(a), corner(b));
                    sound &= a != b;
                    let from = around.joined.get_mut(&a).map(|ends| ends.insert(b));
                    let to = around.joined.get_mut(&b).map(|ends| ends.insert(a));
                    if from.is_some() && to.is_some() {
                        around.sides.entry((a, b)).or_default().push(index);
                    }
                }
            }
            let plane = normal(&face.outer).zip(face.outer.first().copied());
            around.planes.push(plane.filter(|_| sound));
        }
        around
    }

    fn plane(&self, face: usize) -> Option<(Vector3, Point)> {
        self.planes.get(face).copied().flatten()
    }

    /// The faces that run from the first corner to the second.
    fn users(&self, side: Side) -> &[usize] {
        self.sides.get(&side).map_or(&[], Vec::as_slice)
    }

    /// Whether one face only runs this way, and it is a strip of grid `number`.
    fn is_own(&self, number: usize, side: Side) -> bool {
        match self.users(side) {
            [face] => self.owners.get(face) == Some(&Some(number)),
            _ => false,
        }
    }

    /// Whether two strips of a grid share this line, and nothing else uses it.
    fn is_within(&self, number: usize, (a, b): Side) -> bool {
        self.is_own(number, (a, b)) && self.is_own(number, (b, a))
    }

    /// The face on the other side of a strip of grid `number`, if there is one. Nothing when the
    /// side is not at the end of that grid, more faces share it, or a closed body has a gap there.
    fn across(&self, number: usize, (a, b): Side) -> Option<Option<usize>> {
        let other = match (self.is_own(number, (a, b)), self.is_own(number, (b, a))) {
            (true, false) => (b, a),
            (false, true) => (a, b),
            _ => return None,
        };
        match self.users(other) {
            [] if !self.closed => Some(None),
            &[face] => Some(Some(face)),
            _ => None,
        }
    }

    /// Whether all edges at a corner that stay go to one of these two.
    fn ends_in(&self, at: Corner, ends: [Corner; 2], gone: &HashSet<Side>) -> bool {
        self.joined.get(&at).is_some_and(|joined| {
            joined
                .iter()
                .all(|&to| ends.contains(&to) || gone.contains(&line((at, to))))
        })
    }
}

/// All that one round surface changes.
struct Plan {
    kind: Kind,
    strips: Vec<usize>,
    faces: Vec<(usize, RoundFace)>,
    /// The lines between its strips that go away.
    gone: Vec<Side>,
    runs: Vec<Run>,
}

/// Straight sides in a row that become one or more arcs of a circle.
struct Run {
    round: Round,
    circle: CircleCurve,
    /// One more than there are sides. A full circle has the first one again at the end.
    corners: Vec<Point>,
    angles: Vec<f64>,
    /// It parts two faces of the same surface.
    seam: bool,
}

impl Run {
    fn new(round: Round, mut corners: Vec<Point>, full: bool, seam: bool) -> Option<Run> {
        let angles = round.angles(&corners, full)?;
        if full {
            corners.push(*corners.first()?);
        }
        let center = point(round.center);
        Some(Run {
            circle: CircleCurve::try_new(center, round.axis, round.start, round.radius).ok()?,
            round,
            corners,
            angles,
            seam,
        })
    }

    fn sides(&self) -> impl Iterator<Item = Side> + '_ {
        let next = self.corners.iter().skip(1);
        let sides = self.corners.iter().zip(next);
        sides.map(|(&a, &b)| (corner(a), corner(b)))
    }
}

/// What is on the other side of a run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// The same surface.
    Itself,
    /// The end of an open body.
    Nothing,
    Flat(usize),
    /// Another grid, by its number.
    Round(usize),
}

/// What `grid` changes, or nothing when it has to stay flat. What is beside it is not yet looked
/// at.
fn plan(number: usize, grid: &Grid, faces: &[Face], around: &Around) -> Option<Plan> {
    let strips = around.strips.get(number)?.as_ref()?;
    let (columns, rows) = grid.steps()?;
    let color = faces.get(*strips.first()?)?.color;
    for strip in strips {
        let face = faces.get(*strip)?;
        let sound = around.owners.get(strip) == Some(&Some(number))
            && around.plane(*strip).is_some()
            && face.holes.is_empty()
            && face.color == color;
        if !sound {
            return None;
        }
    }

    // The first strip of each cell, and the diagonals of those that are two triangles.
    let mut firsts = Vec::with_capacity(strips.len());
    let mut within = Vec::new();
    let mut rest = strips.iter().copied();
    let outline = |strip: usize| {
        let outer = faces.get(strip)?.outer.iter();
        Some(outer.map(|&at| corner(at)).collect::<Vec<Corner>>())
    };
    for row in 0..rows {
        for column in 0..columns {
            let cell = [
                grid.at(row, column)?,
                grid.at(row, column + 1)?,
                grid.at(row + 1, column + 1)?,
                grid.at(row + 1, column)?,
            ];
            let mut wanted: Vec<Corner> = cell.map(corner).to_vec();
            // At a pole two of them are the same.
            wanted.dedup();
            if !grid.outward {
                wanted.reverse();
            }
            let first = rest.next()?;
            firsts.push(first);
            let one = outline(first)?;
            if !same_loop(&one, &wanted) {
                let two = outline(rest.next()?)?;
                within.push((halves(&one, &two, &wanted)?, true));
            }
        }
    }
    if rest.next().is_some() {
        return None;
    }

    // Where one face ends and the next starts. What goes all the way around is cut in two, so that
    // no face closes on itself.
    let rim = grid.rims.iter().find(|rim| rim.corners.len() > 1)?;
    let turns = grid.round(rim).angles(rim.corners, grid.full)?;
    let column_cuts = cuts(columns, grid.full.then_some(turns.as_slice()))?;
    let along = |column: usize| -> Option<(Round, Vec<Point>)> {
        let round = grid.profile.as_ref()?.at(grid, *turns.get(column)?)?;
        let corners = (0..grid.rims.len()).map(|row| grid.at(row, column));
        Some((round, corners.collect::<Option<_>>()?))
    };
    let row_cuts = if grid.whole() {
        let (round, corners) = along(0)?;
        cuts(rows, Some(&round.angles(&corners, true)?))?
    } else {
        cuts(rows, None)?
    };

    // The lines between the strips. All but those at the cuts go away.
    for column in usize::from(!grid.full)..columns {
        let goes = !column_cuts.contains(&column);
        for row in 0..rows {
            let ends = (grid.at(row, column)?, grid.at(row + 1, column)?);
            within.push(((corner(ends.0), corner(ends.1)), goes));
        }
    }
    for row in usize::from(!grid.whole())..rows {
        let goes = !row_cuts.contains(&row);
        for column in 0..columns {
            let ends = (grid.at(row, column)?, grid.at(row, column + 1)?);
            within.push(((corner(ends.0), corner(ends.1)), goes));
        }
    }
    if !within
        .iter()
        .all(|&(side, _)| around.is_within(number, side))
    {
        return None;
    }
    let gone = within.into_iter().filter(|(_, goes)| *goes);
    let gone = gone.map(|(side, _)| line(side)).collect();

    let mut runs = Vec::new();
    for &row in &row_cuts {
        // The last cut of a whole profile is the first one again.
        let Some(rim) = grid.rims.get(row).filter(|rim| rim.corners.len() > 1) else {
            continue;
        };
        let corners = rim.corners.to_vec();
        runs.push(Run::new(grid.round(rim), corners, grid.full, grid.whole())?);
    }
    if grid.profile.is_some() {
        for &column in &column_cuts {
            if grid.full && column == columns {
                continue;
            }
            let (round, corners) = along(column)?;
            runs.push(Run::new(round, corners, grid.whole(), grid.full)?);
        }
    }

    let mut round_faces = Vec::new();
    for pair in row_cuts.windows(2) {
        let &[low, high] = pair else { continue };
        for pair in column_cuts.windows(2) {
            let &[from, to] = pair else { continue };
            // Around the face: out along the first rim, across, back along the other, and across.
            let places = (from..to)
                .map(|column| (low, column))
                .chain((low..high).map(|row| (row, to)))
                .chain((from + 1..=to).rev().map(|column| (high, column)))
                .chain((low + 1..=high).rev().map(|row| (row, from)));
            let outer = places.map(|(row, column)| grid.at(row, column));
            let mut outer = outer.collect::<Option<Vec<Point>>>()?;
            // A pole is one corner.
            outer.dedup_by_key(|at| corner(*at));
            if !grid.outward {
                outer.reverse();
            }
            let cell = low.checked_mul(columns)?.checked_add(from)?;
            let face = RoundFace {
                surface: grid.surface.clone(),
                named_after: *strips.first()?,
                outward: grid.outward,
                outer,
            };
            round_faces.push((*firsts.get(cell)?, face));
        }
    }
    Some(Plan {
        kind: grid.kind,
        strips: strips.clone(),
        faces: round_faces,
        gone,
        runs,
    })
}

/// The steps where a face starts or ends. With `angles`, which then go all the way around, there is
/// one more, nearest to the middle.
fn cuts(count: usize, angles: Option<&[f64]>) -> Option<Vec<usize>> {
    let mut cuts = vec![0];
    if let Some(angles) = angles {
        let half = angles.iter().enumerate().take(count).skip(1);
        let half = half.min_by(|a, b| (a.1 - PI).abs().total_cmp(&(b.1 - PI).abs()));
        cuts.push(half?.0);
    }
    cuts.push(count);
    Some(cuts)
}

/// Whether a face has these corners in this order, wherever it starts.
fn same_loop(outer: &[Corner], wanted: &[Corner]) -> bool {
    let first = outer.iter().position(|at| Some(at) == wanted.first());
    outer.len() == wanted.len()
        && first.is_some_and(|first| {
            let around = outer.iter().cycle().skip(first).take(wanted.len());
            around.eq(wanted)
        })
}

/// The diagonal that two triangles share, when they make up these four corners together.
fn halves(one: &[Corner], two: &[Corner], wanted: &[Corner]) -> Option<Side> {
    let &[a, b, c, d] = wanted else { return None };
    [[a, b, c, d], [b, c, d, a]]
        .into_iter()
        .find_map(|[a, b, c, d]| {
            let (first, second) = ([a, b, c], [a, c, d]);
            let fits = |x: &[Corner], y: &[Corner]| same_loop(x, &first) && same_loop(y, &second);
            (fits(one, two) || fits(two, one)).then_some((a, c))
        })
}

/// The plans that can be carried out together, each with what is beside its runs.
fn together(
    plans: Vec<Option<Plan>>,
    grids: &[Grid],
    around: &Around,
) -> Vec<(Plan, Vec<Vec<Beside>>)> {
    // The circle along each side that a plan gives an arc.
    let mut rounds: HashMap<(usize, Side), Round> = HashMap::new();
    for (number, plan) in plans.iter().enumerate() {
        for run in plan.iter().flat_map(|plan| &plan.runs) {
            for side in run.sides() {
                rounds.insert((number, line(side)), run.round);
            }
        }
    }
    let beside: Vec<Option<Vec<Vec<Beside>>>> = plans
        .iter()
        .enumerate()
        .map(|(number, plan)| {
            let runs = plan.as_ref()?.runs.iter();
            runs.map(|run| besides(number, run, around, &rounds))
                .collect()
        })
        .collect();

    // Which ones need each other.
    let mut linked = vec![BTreeSet::new(); grids.len()];
    let mut link = |a: usize, b: usize| {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(linked) = linked.get_mut(from) {
                linked.insert(to);
            }
        }
    };
    let mut sets = HashMap::new();
    for (number, grid) in grids.iter().enumerate() {
        if let Some(set) = grid.set {
            link(number, *sets.entry(set).or_insert(number));
        }
    }
    for (number, beside) in beside.iter().enumerate() {
        for beside in beside.iter().flatten().flatten() {
            if let &Beside::Round(other) = beside {
                link(number, other);
            }
        }
    }
    let lost = beside.iter().enumerate();
    let lost = lost.filter(|(_, beside)| beside.is_none());
    let mut next: Vec<usize> = lost.map(|(number, _)| number).collect();
    let mut lost: HashSet<usize> = next.iter().copied().collect();
    while let Some(number) = next.pop() {
        for &other in linked.get(number).into_iter().flatten() {
            if lost.insert(other) {
                next.push(other);
            }
        }
    }
    let both = plans.into_iter().zip(beside).enumerate();
    both.filter(|(number, _)| !lost.contains(number))
        .filter_map(|(_, (plan, beside))| plan.zip(beside))
        .collect()
}

/// What is beside each side of a run, or nothing when it can't have an arc there.
fn besides(
    number: usize,
    run: &Run,
    around: &Around,
    rounds: &HashMap<(usize, Side), Round>,
) -> Option<Vec<Beside>> {
    if run.seam {
        return Some(vec![Beside::Itself; run.sides().count()]);
    }
    let mut found: Vec<Beside> = Vec::with_capacity(run.corners.len());
    for side in run.sides() {
        let beside = match around.across(number, side)? {
            None => Beside::Nothing,
            Some(face) => match around.owners.get(&face) {
                None => Beside::Flat(face),
                // The other surface has to end in the same arc.
                Some(&Some(other)) => {
                    let round = rounds.get(&(other, line(side)))?;
                    if !round.agrees(&run.round) {
                        return None;
                    }
                    Beside::Round(other)
                }
                Some(None) => return None,
            },
        };
        if found.last() != Some(&beside) {
            if let Beside::Flat(face) = beside {
                if !run.round.lies_in(around.plane(face)?) {
                    return None;
                }
            }
        }
        found.push(beside);
    }
    Some(found)
}

impl Profile {
    /// The arc after this turn about the axis.
    fn at(&self, grid: &Grid, turn: f64) -> Option<Round> {
        let (sin, cos) = turn.sin_cos();
        let out = grid.start.scale(cos) + grid.axis.cross(grid.start).scale(sin);
        let center = vector(self.center) + out.scale(self.ring);
        let (sin, cos) = self.start.sin_cos();
        Some(Round {
            center: [center.x, center.y, center.z],
            axis: out.cross(grid.axis).unit()?,
            start: (out.scale(cos) + grid.axis.scale(sin)).unit()?,
            radius: self.radius,
        })
    }
}

/// The circle at one end of a round surface, or across it.
#[derive(Clone, Copy)]
struct Round {
    center: Point,
    axis: Vector3,
    start: Vector3,
    radius: f64,
}

impl Round {
    /// The angle of each corner, growing along the rim, with a whole turn at the end of a full
    /// one. Nothing when a corner is off the circle or out of order.
    fn angles(&self, rim: &[Point], full: bool) -> Option<Vec<f64>> {
        let side = self.axis.cross(self.start);
        let mut angles: Vec<f64> = Vec::with_capacity(rim.len() + 1);
        for &at in rim {
            let from = minus(at, self.center);
            let angle = match angles.last() {
                None => 0.0,
                Some(&before) => {
                    let angle = from.dot(side).atan2(from.dot(self.start)).rem_euclid(TAU);
                    if angle.is_nan() || angle <= before || angle >= TAU {
                        return None;
                    }
                    angle
                }
            };
            let (sin, cos) = angle.sin_cos();
            let on = self.start.scale(self.radius * cos) + side.scale(self.radius * sin);
            let off = (from - on).norm();
            if off.is_nan() || off > OFF {
                return None;
            }
            angles.push(angle);
        }
        if full {
            angles.push(TAU);
        }
        Some(angles)
    }

    /// Whether the whole circle is in a plane.
    fn lies_in(&self, (normal, origin): (Vector3, Point)) -> bool {
        let away = minus(self.center, origin).dot(normal).abs();
        away + self.radius * normal.cross(self.axis).norm() <= OFF
    }

    /// Whether the two are one circle, whichever way they run.
    fn agrees(&self, other: &Round) -> bool {
        let away = minus(self.center, other.center).norm() + (self.radius - other.radius).abs();
        away + self.radius * self.axis.cross(other.axis).norm() <= OFF
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub(super) mod tests;
