//! The formulas a writer needs: points on curves, boundaries as ordered pieces, sketch
//! coordinates in the model, the places of a pattern's copies, and placements.
//!
//! Most of them are methods on the types they belong to:
//!
//! | You have | Call |
//! |---|---|
//! | A sketch curve | [`SketchShape::point_at`], [`SketchShape::ends`] |
//! | A curve in the model | [`Curve::point_at`] |
//! | An edge | [`Edge::ends`] |
//! | A profile | [`Profile::rings`], and [`walk`] for each |
//! | A point in a sketch | [`Frame::to_model`] |
//! | A pattern | [`LinearRun::offsets`], [`Arm::offsets`], [`Axis::turn`] |
//! | A mirror | [`MirrorPlane::reflect`] |
//! | A coil | [`Coil::helix_point`] |
//! | An assembly | [`Placement::compose`], [`Handover::placed_instances`](crate::Handover::placed_instances) |
//!
//! A function gives `None` when the document doesn't hold what it needs. It never guesses.

use std::f64::consts::TAU;

use crate::assembly::Placement;
use crate::history::{
    Arm, CircularLayout, Coil, Curve, Edge, Hand, LinearRun, MirrorPlane, PathLayout, Piece,
    Profile, Sketch, SketchCurve, SketchShape, Spacing, Spline,
};
use crate::{Axis, Error, Frame, Vec2, Vec3};

/// How far apart, in millimeters, two pieces of a boundary can be and still join.
///
/// ```
/// assert_eq!(dutchman_module::geometry::JOIN, 1e-4);
/// ```
pub const JOIN: f64 = 1e-4;

/// The most copies [`Spacing::offsets`] and [`Arm::offsets`] list.
///
/// ```
/// assert_eq!(dutchman_module::geometry::MAX_COPIES, 1_000_000);
/// ```
pub const MAX_COPIES: u64 = 1_000_000;

/// The highest degree of a spline we evaluate, as in Dutchman.
const MAX_DEGREE: usize = 25;

fn dot([a, b, c]: Vec3, [x, y, z]: Vec3) -> f64 {
    a * x + b * y + c * z
}

fn cross([a, b, c]: Vec3, [x, y, z]: Vec3) -> Vec3 {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn minus([a, b, c]: Vec3, [x, y, z]: Vec3) -> Vec3 {
    [a - x, b - y, c - z]
}

/// `from` + `by` × `along`.
fn moved([a, b, c]: Vec3, by: f64, [x, y, z]: Vec3) -> Vec3 {
    [a + by * x, b + by * y, c + by * z]
}

fn finite<const N: usize>(point: [f64; N]) -> Option<[f64; N]> {
    point.iter().all(|x| x.is_finite()).then_some(point)
}

/// `start` + t × (`end` - `start`), and exactly `end` at 1.
fn between<const N: usize>(start: [f64; N], end: [f64; N], t: f64) -> [f64; N] {
    let mut point = start;
    for (x, y) in point.iter_mut().zip(end) {
        *x = *x * (1.0 - t) + y * t;
    }
    point
}

/// A point given along an axis and across it, with the axis `angle` from the sketch's x axis.
fn turned([x, y]: Vec2, angle: f64, along: f64, across: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    [
        x + along * cos - across * sin,
        y + along * sin + across * cos,
    ]
}

/// `center` + u × `x_axis` + v × (`axis` × `x_axis`).
fn round(center: Vec3, axis: Vec3, x_axis: Vec3, u: f64, v: f64) -> Vec3 {
    moved(moved(center, u, x_axis), v, cross(axis, x_axis))
}

impl<P> Spline<P> {
    /// The values of `knots` where it begins and ends: `knots[degree]` and `knots[poles.len()]`.
    /// `None`: its numbers don't fit together.
    ///
    /// ```
    /// use dutchman_module::{history::Spline, Vec2};
    /// let spline = Spline::<Vec2> {
    ///     degree: 2,
    ///     knots: vec![0.0, 0.0, 0.0, 5.0, 5.0, 5.0],
    ///     poles: vec![[0.0, 0.0], [1.0, 2.0], [2.0, 0.0]],
    ///     weights: None,
    ///     periodic: false,
    /// };
    /// assert_eq!(spline.range(), Some((0.0, 5.0)));
    /// ```
    pub fn range(&self) -> Option<(f64, f64)> {
        let degree = usize::try_from(self.degree).ok()?;
        let count = self.poles.len();
        if degree == 0 || degree > MAX_DEGREE || count <= degree {
            return None;
        }
        if self.knots.len() < count.checked_add(degree)?.checked_add(1)? {
            return None;
        }
        let (low, high) = (*self.knots.get(degree)?, *self.knots.get(count)?);
        (low.is_finite() && high.is_finite() && low < high).then_some((low, high))
    }
}

impl<const N: usize> Spline<[f64; N]> {
    /// The point at `t`, a value of `knots`, by de Boor's algorithm.
    ///
    /// With weights, the poles are multiplied by their weight, the weight is carried along as one
    /// more coordinate, and the result is divided by it. A `t` outside the [`range`](Self::range)
    /// by no more than a millionth of it counts as the end. `None`: `t` is outside, or the numbers
    /// don't fit together.
    ///
    /// ```
    /// use dutchman_module::history::Spline;
    /// let spline = Spline {
    ///     degree: 2,
    ///     knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    ///     poles: vec![[0.0, 0.0], [1.0, 2.0], [2.0, 0.0]],
    ///     weights: None,
    ///     periodic: false,
    /// };
    /// assert_eq!(spline.point_at(0.5), Some([1.0, 1.0]));
    /// assert_eq!(spline.point_at(2.0), None);
    /// ```
    pub fn point_at(&self, t: f64) -> Option<[f64; N]> {
        let (low, high) = self.range()?;
        let slack = (high - low) * 1e-6;
        if !(low - slack..=high + slack).contains(&t) {
            return None;
        }
        let t = t.max(low).min(high);
        let degree = usize::try_from(self.degree).ok()?;
        // The last span that isn't empty and begins at or before `t`.
        let span = (degree..self.poles.len()).rev().find(|at| {
            let ends = self.knots.get(*at).zip(self.knots.get(at + 1));
            ends.is_some_and(|(a, b)| *a <= t && a < b)
        })?;
        let first = span.checked_sub(degree)?;
        let mut work: Vec<([f64; N], f64)> = Vec::with_capacity(degree + 1);
        for at in first..=span {
            let weight = match &self.weights {
                Some(weights) => *weights.get(at)?,
                None => 1.0,
            };
            work.push((self.poles.get(at)?.map(|x| x * weight), weight));
        }
        for level in 1..=degree {
            for at in (level..=degree).rev() {
                let knot = first + at;
                let a = *self.knots.get(knot)?;
                let b = *self.knots.get(knot + degree + 1 - level)?;
                let mix = if b > a { (t - a) / (b - a) } else { 0.0 };
                let before = *work.get(at - 1)?;
                let here = work.get_mut(at)?;
                here.0 = between(before.0, here.0, mix);
                here.1 = before.1 * (1.0 - mix) + here.1 * mix;
            }
        }
        let (point, weight) = *work.last()?;
        finite(point.map(|x| x / weight))
    }
}

impl SketchShape {
    /// Where the curve begins and ends, as its own parameter. See [`point_at`](Self::point_at) for
    /// what the parameter is on each kind.
    ///
    /// A whole circle or ellipse is 0 to 2π. `None`: it is a point, a line without ends, or a
    /// curve we can't describe.
    ///
    /// ```
    /// use dutchman_module::history::SketchShape;
    /// let line: SketchShape =
    ///     serde_json::from_str(r#"{"kind": "line", "start": [0, 0], "end": [4, 0]}"#)?;
    /// assert_eq!(line.range(), Some((0.0, 1.0)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn range(&self) -> Option<(f64, f64)> {
        match self {
            Self::Line(_) => Some((0.0, 1.0)),
            Self::Circle(_) => Some((0.0, TAU)),
            Self::Arc(arc) => Some((arc.from, arc.to)),
            Self::Ellipse(ellipse) => match (ellipse.from, ellipse.to) {
                (Some(from), Some(to)) => Some((from, to)),
                (None, None) => Some((0.0, TAU)),
                _ => None,
            },
            Self::Parabola(parabola) => Some((parabola.from, parabola.to)),
            Self::Hyperbola(hyperbola) => Some((hyperbola.from, hyperbola.to)),
            Self::Spline(spline) => spline.range(),
            Self::Point(_) | Self::InfiniteLine(_) | Self::Text(_) | Self::Unread(_) | Self::Unknown(_) => None,
        }
    }

    /// The point at `t`, in sketch coordinates.
    ///
    /// Here x' is the direction at the curve's angle from the sketch's x axis, and y' is a quarter
    /// turn counterclockwise from x':
    ///
    /// | Curve | Point at `t` |
    /// |---|---|
    /// | Point | `at`, for every `t` |
    /// | Line | `start` + t (`end` - `start`) |
    /// | Line without ends | `through` + t `direction` |
    /// | Circle, arc | `center` + `radius` (cos t, sin t) |
    /// | Ellipse | `center` + `major_radius` cos t x' + `minor_radius` sin t y' |
    /// | Parabola | `vertex` + t² / (4 `focal_length`) x' + t y' |
    /// | Hyperbola | `center` + `major_radius` cosh t x' + `minor_radius` sinh t y' |
    /// | Spline | de Boor's algorithm, with t a value of `knots` |
    ///
    /// `None`: we can't describe the curve, or `t` is outside a spline.
    ///
    /// ```
    /// use dutchman_module::history::SketchShape;
    /// let text = r#"{"kind": "parabola", "vertex": [0, 0], "axis_angle": 0, "focal_length": 1,
    ///     "from": -2, "to": 2}"#;
    /// let parabola: SketchShape = serde_json::from_str(text)?;
    /// assert_eq!(parabola.point_at(2.0), Some([1.0, 2.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn point_at(&self, t: f64) -> Option<Vec2> {
        let point = match self {
            Self::Point(point) => point.at,
            Self::Line(line) => between(line.start, line.end, t),
            Self::InfiniteLine(line) => {
                let ([x, y], [u, v]) = (line.through, line.direction);
                [x + t * u, y + t * v]
            }
            Self::Circle(circle) => turned(circle.center, t, circle.radius, 0.0),
            Self::Arc(arc) => turned(arc.center, t, arc.radius, 0.0),
            Self::Ellipse(ellipse) => turned(
                ellipse.center,
                ellipse.major_angle,
                ellipse.major_radius * t.cos(),
                ellipse.minor_radius * t.sin(),
            ),
            Self::Parabola(parabola) => turned(
                parabola.vertex,
                parabola.axis_angle,
                t * t / (4.0 * parabola.focal_length),
                t,
            ),
            Self::Hyperbola(hyperbola) => turned(
                hyperbola.center,
                hyperbola.major_angle,
                hyperbola.major_radius * t.cosh(),
                hyperbola.minor_radius * t.sinh(),
            ),
            Self::Spline(spline) => return spline.point_at(t),
            Self::Text(_) | Self::Unread(_) | Self::Unknown(_) => return None,
        };
        finite(point)
    }

    /// The points at the two ends of the [`range`](Self::range). They are the same point on a
    /// closed curve.
    ///
    /// ```
    /// use dutchman_module::history::SketchShape;
    /// let circle: SketchShape =
    ///     serde_json::from_str(r#"{"kind": "circle", "center": [1, 0], "radius": 2}"#)?;
    /// assert_eq!(circle.ends(), Some(([3.0, 0.0], [3.0, 0.0])));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn ends(&self) -> Option<(Vec2, Vec2)> {
        if let Self::Circle(_) = self {
            // Both at 0, because sin 2π isn't exactly 0 in floating point.
            let start = self.point_at(0.0)?;
            return Some((start, start));
        }
        let (from, to) = self.range()?;
        self.point_at(from).zip(self.point_at(to))
    }
}

impl Curve {
    /// Where the curve begins and ends, as its own parameter. An edge has a `from` and a `to` of
    /// its own, which say what piece of the curve it covers.
    ///
    /// ```
    /// use dutchman_module::history::Curve;
    /// let line: Curve =
    ///     serde_json::from_str(r#"{"kind": "line", "start": [0, 0, 0], "end": [0, 0, 8]}"#)?;
    /// assert_eq!(line.range(), Some((0.0, 1.0)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn range(&self) -> Option<(f64, f64)> {
        match self {
            Self::Line(_) => Some((0.0, 1.0)),
            Self::Circle(_) | Self::Ellipse(_) => Some((0.0, TAU)),
            Self::Arc(arc) => Some((arc.from, arc.to)),
            Self::Spline(spline) => spline.range(),
            Self::Point(_) | Self::InfiniteLine(_) | Self::Unread(_) | Self::Unknown(_) => None,
        }
    }

    /// The point at `t`, in the model.
    ///
    /// Here y' is `axis` × `x_axis`:
    ///
    /// | Curve | Point at `t` |
    /// |---|---|
    /// | Point | `at`, for every `t` |
    /// | Line | `start` + t (`end` - `start`) |
    /// | Line without ends | `through` + t `direction` |
    /// | Circle, arc | `center` + `radius` (cos t `x_axis` + sin t y') |
    /// | Ellipse | `center` + `major_radius` cos t `x_axis` + `minor_radius` sin t y' |
    /// | Spline | de Boor's algorithm, with t a value of `knots` |
    ///
    /// `None`: we can't describe the curve, `t` is outside a spline, or a circle doesn't state its
    /// `x_axis`, so there is nothing to measure from.
    ///
    /// ```
    /// use dutchman_module::history::Curve;
    /// let text = r#"{"kind": "circle", "center": [0, 0, 5], "axis": [0, 0, 1], "radius": 2}"#;
    /// let circle: Curve = serde_json::from_str(text)?;
    /// assert_eq!(circle.point_at(0.0), None); // The file doesn't say where it starts.
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn point_at(&self, t: f64) -> Option<Vec3> {
        let (sin, cos) = t.sin_cos();
        let point = match self {
            Self::Point(point) => point.at,
            Self::Line(line) => between(line.start, line.end, t),
            Self::InfiniteLine(line) => moved(line.through, t, line.direction),
            Self::Circle(circle) => {
                let r = circle.radius;
                round(circle.center, circle.axis, circle.x_axis?, r * cos, r * sin)
            }
            Self::Arc(arc) => {
                let r = arc.radius;
                round(arc.center, arc.axis, arc.x_axis, r * cos, r * sin)
            }
            Self::Ellipse(ellipse) => round(
                ellipse.center,
                ellipse.axis,
                ellipse.x_axis,
                ellipse.major_radius * cos,
                ellipse.minor_radius * sin,
            ),
            Self::Spline(spline) => return spline.point_at(t),
            Self::Unread(_) | Self::Unknown(_) => return None,
        };
        finite(point)
    }
}

impl Edge {
    /// The two ends of the edge: `start` and `end` when they are stated, and otherwise the points
    /// of its curve at `from` and `to`. `None`: the pick doesn't say enough.
    ///
    /// On a line without ends, `from` and `to` are not used, because the document doesn't say what
    /// they count there.
    ///
    /// ```
    /// use dutchman_module::history::Edge;
    /// let edge: Edge = serde_json::from_str(r#"{"middle": [1, 0, 0]}"#)?;
    /// assert_eq!(edge.ends(), None);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn ends(&self) -> Option<(Vec3, Vec3)> {
        let at = |t: Option<f64>| match self.curve.as_ref()? {
            Curve::InfiniteLine(_) => None,
            curve => curve.point_at(t?),
        };
        let start = self.start.or_else(|| at(self.from));
        let end = self.end.or_else(|| at(self.to));
        start.zip(end)
    }
}

impl Piece {
    /// The curve's parameters where you begin and stop walking the piece: `from` and `to`, or `to`
    /// and `from` when it is `reversed`.
    ///
    /// ```
    /// use dutchman_module::history::Piece;
    /// let piece = Piece {
    ///     curve: "c1".to_owned(),
    ///     from: 0.0,
    ///     to: 1.0,
    ///     reversed: false,
    ///     start: [0.0, 0.0],
    ///     end: [4.0, 0.0],
    /// };
    /// assert_eq!(piece.parameters(), (0.0, 1.0));
    /// ```
    pub fn parameters(&self) -> (f64, f64) {
        if self.reversed {
            (self.to, self.from)
        } else {
            (self.from, self.to)
        }
    }
}

/// What a boundary of a profile does.
///
/// ```
/// use dutchman_module::geometry::Role;
/// assert_ne!(Role::Hole, Role::EvenOdd);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It is filled inside. It runs counterclockwise.
    Outer,
    /// It cuts a hole into the outer boundary before it. It runs clockwise.
    Hole,
    /// The space inside an odd number of these is filled. All of them run counterclockwise, and
    /// the document doesn't say which ones are holes.
    EvenOdd,
}

/// One closed boundary of a profile.
///
/// [`Profile::rings`] lists them.
///
/// ```
/// use dutchman_module::geometry::{Ring, Role};
/// let ring = Ring { area: 0, role: Role::Outer, pieces: &[] };
/// assert!(ring.pieces.is_empty());
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring<'a> {
    /// The number of the area it belongs to, from 0. It is always 0 with [`Role::EvenOdd`].
    pub area: usize,
    /// What it does.
    pub role: Role,
    /// Its pieces, in walking order. [`walk`] resolves them.
    pub pieces: &'a [Piece],
}

impl Profile {
    /// The sketch it is in. `None`: it is faces of a body, or a kind this crate doesn't know.
    ///
    /// ```
    /// use dutchman_module::history::Profile;
    /// let text = r#"{"kind": "curves", "sketch": "k1", "curves": ["c1"]}"#;
    /// assert_eq!(serde_json::from_str::<Profile>(text)?.sketch(), Some("k1"));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn sketch(&self) -> Option<&str> {
        match self {
            Self::Areas(profile) => Some(&profile.sketch),
            Self::Boundaries(profile) => Some(&profile.sketch),
            Self::Curves(profile) => Some(&profile.sketch),
            Self::Curves3d(profile) => Some(&profile.sketch),
            Self::Faces(_) | Self::Unknown(_) => None,
        }
    }

    /// Its closed boundaries. In [`Profile::Areas`], the holes of an area come right after its
    /// outer boundary.
    ///
    /// `None`: it has none, because it is single curves, faces, or a kind this crate doesn't know.
    ///
    /// ```
    /// use dutchman_module::{geometry::Role, history::Profile};
    /// let text = r#"{"kind": "areas", "sketch": "k1", "areas": [{"outer": [], "holes": [[]]}]}"#;
    /// let profile: Profile = serde_json::from_str(text)?;
    /// let roles: Vec<Role> = profile.rings().unwrap().iter().map(|ring| ring.role).collect();
    /// assert_eq!(roles, [Role::Outer, Role::Hole]);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn rings(&self) -> Option<Vec<Ring<'_>>> {
        match self {
            Self::Areas(profile) => {
                let mut rings = Vec::new();
                for (area, filled) in profile.areas.iter().enumerate() {
                    rings.push(Ring {
                        area,
                        role: Role::Outer,
                        pieces: &filled.outer,
                    });
                    rings.extend(filled.holes.iter().map(|pieces| Ring {
                        area,
                        role: Role::Hole,
                        pieces,
                    }));
                }
                Some(rings)
            }
            Self::Boundaries(profile) => {
                let rings = profile.boundaries.iter().map(|pieces| Ring {
                    area: 0,
                    role: Role::EvenOdd,
                    pieces,
                });
                Some(rings.collect())
            }
            Self::Curves(_) | Self::Faces(_) | Self::Curves3d(_) | Self::Unknown(_) => None,
        }
    }
}

/// One piece of a boundary, with its curve and its points.
///
/// [`walk`] makes them.
///
/// ```
/// use dutchman_module::geometry::Walked;
/// /// A boundary as straight lines, for a file that has nothing else.
/// fn corners(pieces: &[Walked<'_>]) -> Vec<[f64; 2]> {
///     pieces.iter().flat_map(|piece| [piece.start, piece.middle]).collect()
/// }
/// assert!(corners(&[]).is_empty());
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walked<'a> {
    /// The piece as the document has it.
    pub piece: &'a Piece,
    /// The sketch curve it is a stretch of.
    pub curve: &'a SketchCurve,
    /// Where you begin to walk it, in sketch coordinates.
    pub start: Vec2,
    /// The point halfway between its parameters. An arc is known by its two ends and this one.
    pub middle: Vec2,
    /// Where you leave it.
    pub end: Vec2,
}

/// A boundary as ordered pieces, each with its curve and its points.
///
/// Each point is [`SketchShape::point_at`] at the piece's `from` or `to`. The pieces are checked
/// before you get them: every curve is there and described, `from` is below `to`, the computed
/// points are the stated ones, and each piece begins where the one before it ends, also the first
/// one. Points within [`JOIN`] count as the same.
///
/// ```
/// use dutchman_module::{geometry::walk, history::{Boundary, Sketch}};
/// let sketch: Sketch = serde_json::from_str(r#"{"id": "k1", "plane": null, "constraints": [],
///     "curves": [{"id": "c1", "construction": false, "kind": "circle", "center": [0, 0],
///                 "radius": 3}]}"#)?;
/// let boundary: Boundary = serde_json::from_str(r#"[{"curve": "c1", "from": 0,
///     "to": 6.283185307179586, "reversed": false, "start": [3, 0], "end": [3, 0]}]"#)?;
/// let pieces = walk(&sketch, &boundary)?;
/// assert!((pieces[0].middle[0] + 3.0).abs() < 1e-9); // The other side of the circle.
/// # Ok::<(), dutchman_module::Error>(())
/// ```
pub fn walk<'a>(sketch: &'a Sketch, boundary: &'a [Piece]) -> Result<Vec<Walked<'a>>, Error> {
    let mut walked: Vec<Walked<'a>> = Vec::with_capacity(boundary.len());
    for piece in boundary {
        let id = &piece.curve;
        let curve = sketch.curve(id).ok_or_else(|| {
            format!("the profile names the curve {id:?}, which is not in its sketch")
        })?;
        let in_order = piece.from.is_finite() && piece.to.is_finite() && piece.from < piece.to;
        if !in_order {
            return Err(format!(
                "the profile uses the curve {id:?} from {} to {}, and we need the first to be lower",
                piece.from, piece.to
            )
            .into());
        }
        let point = |t: f64| {
            curve
                .shape
                .point_at(t)
                .ok_or_else(|| format!("we have no point on the curve {id:?} at {t}"))
        };
        let (first, last) = piece.parameters();
        let found = Walked {
            piece,
            curve,
            start: point(first)?,
            middle: point(piece.from + (piece.to - piece.from) / 2.0)?,
            end: point(last)?,
        };
        if !joins(found.start, piece.start) || !joins(found.end, piece.end) {
            return Err(format!(
                "the ends stated for the curve {id:?} are not where the curve has them"
            )
            .into());
        }
        if walked
            .last()
            .is_some_and(|before| !joins(before.end, found.start))
        {
            return Err(
                format!("the curve {id:?} doesn't begin where the one before it ends").into(),
            );
        }
        walked.push(found);
    }
    match (walked.first(), walked.last()) {
        (Some(first), Some(last)) if joins(last.end, first.start) => Ok(walked),
        (Some(_), Some(_)) => Err("the boundary doesn't end where it begins".into()),
        _ => Err("the boundary has no pieces".into()),
    }
}

fn joins([a, b]: Vec2, [x, y]: Vec2) -> bool {
    (a - x).hypot(b - y) <= JOIN
}

impl Frame {
    /// A point of the sketch, in the model: `origin` + x × `x_axis` + y × `y_axis`.
    ///
    /// ```
    /// use dutchman_module::Frame;
    /// let front = Frame {
    ///     origin: [0.0, 5.0, 0.0],
    ///     x_axis: [1.0, 0.0, 0.0],
    ///     y_axis: [0.0, 0.0, 1.0],
    ///     normal: [0.0, -1.0, 0.0],
    /// };
    /// assert_eq!(front.to_model([2.0, 3.0]), [2.0, 5.0, 3.0]);
    /// ```
    pub fn to_model(&self, [x, y]: Vec2) -> Vec3 {
        moved(moved(self.origin, x, self.x_axis), y, self.y_axis)
    }

    /// A direction of the sketch, in the model: x × `x_axis` + y × `y_axis`, without the origin.
    ///
    /// ```
    /// # use dutchman_module::Frame;
    /// # let front = Frame { origin: [0.0, 5.0, 0.0], x_axis: [1.0, 0.0, 0.0],
    /// #     y_axis: [0.0, 0.0, 1.0], normal: [0.0, -1.0, 0.0] };
    /// assert_eq!(front.direction_to_model([0.0, 1.0]), [0.0, 0.0, 1.0]);
    /// ```
    pub fn direction_to_model(&self, [x, y]: Vec2) -> Vec3 {
        moved(moved([0.0; 3], x, self.x_axis), y, self.y_axis)
    }

    /// A point of the model in this frame: its x and y in the sketch, and its height above the
    /// plane along `normal`. With d = point - `origin`, they are d · `x_axis`, d · `y_axis`, and
    /// d · `normal`.
    ///
    /// ```
    /// # use dutchman_module::Frame;
    /// # let front = Frame { origin: [0.0, 5.0, 0.0], x_axis: [1.0, 0.0, 0.0],
    /// #     y_axis: [0.0, 0.0, 1.0], normal: [0.0, -1.0, 0.0] };
    /// assert_eq!(front.to_sketch([2.0, 1.0, 3.0]), ([2.0, 3.0], 4.0));
    /// ```
    pub fn to_sketch(&self, point: Vec3) -> (Vec2, f64) {
        let from = minus(point, self.origin);
        (
            [dot(from, self.x_axis), dot(from, self.y_axis)],
            dot(from, self.normal),
        )
    }
}

impl Axis {
    /// A point turned by `angle` radians, right-handed about the axis.
    ///
    /// With d = point - `through` and u = `direction`, it is
    /// `through` + cos a d + sin a (u × d) + (1 - cos a) (u · d) u.
    ///
    /// ```
    /// use dutchman_module::Axis;
    /// let up = Axis { through: [1.0, 0.0, 0.0], direction: [0.0, 0.0, 1.0] };
    /// let [x, y, z] = up.turn([2.0, 0.0, 7.0], std::f64::consts::FRAC_PI_2);
    /// assert!((x - 1.0).abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
    /// assert!((z - 7.0).abs() < 1e-12); // Along the axis, nothing changes.
    /// ```
    pub fn turn(&self, point: Vec3, angle: f64) -> Vec3 {
        let turned = self.turn_direction(minus(point, self.through), angle);
        moved(self.through, 1.0, turned)
    }

    /// A direction turned by `angle` radians, right-handed about the axis. It is the formula of
    /// [`turn`](Self::turn) without `through`.
    ///
    /// ```
    /// use dutchman_module::Axis;
    /// let up = Axis { through: [1.0, 0.0, 0.0], direction: [0.0, 0.0, 1.0] };
    /// let [x, y, _] = up.turn_direction([1.0, 0.0, 0.0], std::f64::consts::PI);
    /// assert!((x + 1.0).abs() < 1e-12 && y.abs() < 1e-12);
    /// ```
    pub fn turn_direction(&self, direction: Vec3, angle: f64) -> Vec3 {
        let (sin, cos) = angle.sin_cos();
        let axis = self.direction;
        let mut turned = moved([0.0; 3], cos, direction);
        turned = moved(turned, sin, cross(axis, direction));
        moved(turned, (1.0 - cos) * dot(axis, direction), axis)
    }
}

impl MirrorPlane {
    /// The reflection of a point: point - 2 ((point - `through`) · `normal`) `normal`.
    ///
    /// ```
    /// use dutchman_module::history::MirrorPlane;
    /// let plane = MirrorPlane { through: [0.0, 0.0, 5.0], normal: [0.0, 0.0, 1.0] };
    /// assert_eq!(plane.reflect([1.0, 2.0, 0.0]), [1.0, 2.0, 10.0]);
    /// ```
    pub fn reflect(&self, point: Vec3) -> Vec3 {
        let height = dot(minus(point, self.through), self.normal);
        moved(point, -2.0 * height, self.normal)
    }

    /// The reflection of a direction: direction - 2 (direction · `normal`) `normal`.
    ///
    /// ```
    /// use dutchman_module::history::MirrorPlane;
    /// let plane = MirrorPlane { through: [0.0, 0.0, 5.0], normal: [0.0, 0.0, 1.0] };
    /// assert_eq!(plane.reflect_direction([0.0, 0.0, 1.0]), [0.0, 0.0, -1.0]);
    /// ```
    pub fn reflect_direction(&self, direction: Vec3) -> Vec3 {
        moved(direction, -2.0 * dot(direction, self.normal), self.normal)
    }
}

/// 0, `pitch`, 2 × `pitch`, and so on.
fn evenly(pitch: f64, count: u64) -> Vec<f64> {
    // A count up to `MAX_COPIES` is exact as an `f64`.
    (0..count).map(|k| k as f64 * pitch).collect()
}

/// The running total of the gaps, from 0. There is one more place than there are gaps.
fn after_gaps(gaps: &[crate::Dimension]) -> Vec<f64> {
    let mut at = 0.0;
    let mut places = vec![at];
    for gap in gaps {
        at += gap.value;
        places.push(at);
    }
    places
}

impl Spacing {
    /// How far each of `count` instances is from the original, which is the first. It is in
    /// millimeters along a direction or a path, and in radians around an axis.
    ///
    /// | Spacing | Instance k, from 0 |
    /// |---|---|
    /// | `pitch`, `pitch_and_span` | k × `pitch` |
    /// | `span` | k × `span` / (`count` - 1) |
    /// | `gaps` | the first k gaps together |
    /// | `full_turn` | k × 2π / `count` |
    ///
    /// `None`: the count is 0 or over [`MAX_COPIES`], the number of gaps doesn't fit it, or the
    /// spacing is only for an [`Arm`] or of a kind this crate doesn't know.
    ///
    /// ```
    /// use dutchman_module::history::Spacing;
    /// let quarter = Spacing::FullTurn.offsets(4).unwrap()[1];
    /// assert!((quarter - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    /// ```
    pub fn offsets(&self, count: u64) -> Option<Vec<f64>> {
        if count == 0 || count > MAX_COPIES {
            return None;
        }
        Some(match self {
            Self::Pitch(spacing) => evenly(spacing.pitch.value, count),
            Self::PitchAndSpan(spacing) => evenly(spacing.pitch.value, count),
            Self::Span(_) if count == 1 => vec![0.0],
            Self::Span(spacing) => evenly(spacing.span.value / (count - 1) as f64, count),
            Self::Gaps(spacing) => {
                let places = after_gaps(&spacing.gaps);
                if u64::try_from(places.len()).ok()? != count {
                    return None;
                }
                places
            }
            Self::FullTurn => evenly(TAU / count as f64, count),
            Self::SpanPerSide(_) | Self::Unknown(_) => return None,
        })
    }
}

impl LinearRun {
    /// How far each instance is from the original along `direction`, in millimeters.
    ///
    /// They are [`Spacing::offsets`]. When the run is `symmetric`, the original is the middle one,
    /// so the place of the middle one is taken from all of them. `None` as there, and also when a
    /// symmetric run has an even count.
    ///
    /// ```
    /// use dutchman_module::history::LinearRun;
    /// let text = r#"{"direction": [1, 0, 0], "count": {"value": 3}, "symmetric": true,
    ///     "spacing": {"kind": "pitch", "pitch": {"value": 10, "unit": "mm"}}}"#;
    /// let run: LinearRun = serde_json::from_str(text)?;
    /// assert_eq!(run.offsets(), Some(vec![-10.0, 0.0, 10.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn offsets(&self) -> Option<Vec<f64>> {
        let mut places = self.spacing.offsets(self.count.value)?;
        if self.symmetric {
            if places.len().is_multiple_of(2) {
                return None;
            }
            let middle = *places.get(places.len() / 2)?;
            for place in &mut places {
                *place -= middle;
            }
        }
        Some(places)
    }
}

impl CircularLayout {
    /// How far each instance is turned from the original about the axis, in radians. They are
    /// [`Spacing::offsets`], and [`Axis::turn`] turns a point by one of them.
    ///
    /// ```
    /// use dutchman_module::history::CircularLayout;
    /// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
    ///     "count": {"value": 6}, "spacing": {"kind": "full_turn"},
    ///     "orientation": "turns_with_axis"}"#;
    /// let layout: CircularLayout = serde_json::from_str(text)?;
    /// assert_eq!(layout.offsets().map(|angles| angles.len()), Some(6));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn offsets(&self) -> Option<Vec<f64>> {
        self.spacing.offsets(self.count.value)
    }
}

impl PathLayout {
    /// How far each instance is from the original along the path, in millimeters of arc length.
    /// They are [`Spacing::offsets`].
    ///
    /// ```
    /// use dutchman_module::history::PathLayout;
    /// let text = r#"{"path": {"kind": "sketch", "sketch": "k1"}, "count": {"value": 2},
    ///     "spacing": {"kind": "pitch", "pitch": {"value": 15, "unit": "mm"}},
    ///     "measured": "arc_length_from_seed", "path_direction": "not_stated",
    ///     "orientation": "fixed"}"#;
    /// let layout: PathLayout = serde_json::from_str(text)?;
    /// assert_eq!(layout.offsets(), Some(vec![0.0, 15.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn offsets(&self) -> Option<Vec<f64>> {
        self.spacing.offsets(self.count.value)
    }
}

impl Arm {
    /// How far each instance is from the original, for the steps `from` to `to` in order. A
    /// negative one is against the direction of the run, or turned left-handed about the axis.
    ///
    /// | Spacing | Step k |
    /// |---|---|
    /// | `pitch`, `pitch_and_span` | k × `pitch` |
    /// | `span` | k × `span` / (`to` - `from`) |
    /// | `span_per_side` | k × `span` / `to` |
    /// | `gaps` | the gaps from the step `from` up to k, less those up to step 0 |
    /// | `full_turn` | k × 2π / `count` |
    ///
    /// `None`: `from` is above 0 or `to` below it, the count or the number of gaps doesn't fit
    /// them, there are over [`MAX_COPIES`], or the spacing is of a kind this crate doesn't know.
    ///
    /// ```
    /// use dutchman_module::history::Arm;
    /// let text = r#"{"from": -1, "to": 1, "count": {"value": 3}, "spacing": {"kind": "gaps",
    ///     "gaps": [{"value": 4, "unit": "mm"}, {"value": 6, "unit": "mm"}]}}"#;
    /// let arm: Arm = serde_json::from_str(text)?;
    /// assert_eq!(arm.offsets(), Some(vec![-4.0, 0.0, 6.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn offsets(&self) -> Option<Vec<f64>> {
        if self.from > 0 || self.to < 0 {
            return None;
        }
        let gaps = self.to.checked_sub(self.from)?;
        let count = u64::try_from(gaps).ok()?.checked_add(1)?;
        if count != self.count.value || count > MAX_COPIES {
            return None;
        }
        let pitch = match &self.spacing {
            Spacing::Pitch(spacing) => spacing.pitch.value,
            Spacing::PitchAndSpan(spacing) => spacing.pitch.value,
            // Only the original.
            Spacing::Span(_) | Spacing::SpanPerSide(_) if gaps == 0 => 0.0,
            Spacing::Span(spacing) => spacing.span.value / gaps as f64,
            Spacing::SpanPerSide(_) if self.to == 0 => return None,
            Spacing::SpanPerSide(spacing) => spacing.span.value / self.to as f64,
            Spacing::FullTurn => TAU / count as f64,
            Spacing::Gaps(spacing) => {
                let mut places = after_gaps(&spacing.gaps);
                if u64::try_from(places.len()).ok()? != count {
                    return None;
                }
                let original = usize::try_from(self.from.unsigned_abs()).ok()?;
                let original = *places.get(original)?;
                for place in &mut places {
                    *place -= original;
                }
                return Some(places);
            }
            Spacing::Unknown(_) => return None,
        };
        Some((self.from..=self.to).map(|k| k as f64 * pitch).collect())
    }
}

impl Coil {
    /// The point of the helix at `t`, from 0 to 2π × `turns`.
    ///
    /// With r = `diameter` / 2, u = the axis direction, and s = `start_direction`, it is
    /// `through` + r (cos t s + sin t (u × s)) + `pitch` t / 2π u. A left-handed coil has the sine
    /// term negated. `None`: the document uses a word for `hand` that this crate doesn't know.
    ///
    /// ```
    /// # use dutchman_module::history::Coil;
    /// # let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
    /// #     "start_direction": [1, 0, 0], "diameter": {"value": 20, "unit": "mm"},
    /// #     "pitch": {"value": 5, "unit": "mm"}, "height": {"value": 10, "unit": "mm"},
    /// #     "turns": {"value": 2}, "stated": ["pitch", "turns"], "hand": "right",
    /// #     "section": {"kind": "circle", "diameter": {"value": 2, "unit": "mm"}},
    /// #     "section_plane": "not_stated", "section_placement": "center",
    /// #     "effect": {"result": "new_body"}}"#;
    /// # let coil: Coil = serde_json::from_str(text)?;
    /// // This coil has a pitch of 5 mm, so it is 5 mm up after one turn.
    /// let up = coil.helix_point(std::f64::consts::TAU).unwrap()[2];
    /// assert!((up - 5.0).abs() < 1e-12);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn helix_point(&self, t: f64) -> Option<Vec3> {
        let hand = match self.hand {
            Hand::Right => 1.0,
            Hand::Left => -1.0,
            Hand::Unknown(_) => return None,
        };
        let r = self.diameter.value / 2.0;
        let (sin, cos) = t.sin_cos();
        let Axis { through, direction } = self.axis;
        let on_circle = round(
            through,
            direction,
            self.start_direction,
            r * cos,
            hand * r * sin,
        );
        finite(moved(on_circle, self.pitch.value * t / TAU, direction))
    }
}

impl Placement {
    /// The place of the assembly itself: nothing is moved or turned.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// assert_eq!(Placement::IDENTITY.to_parent([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    /// ```
    pub const IDENTITY: Self = Self {
        origin: [0.0, 0.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
        z_axis: [0.0, 0.0, 1.0],
    };

    /// A direction of the part, in the assembly: x × `x_axis` + y × `y_axis` + z × `z_axis`.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// let moved = Placement { origin: [5.0, 0.0, 0.0], ..Placement::IDENTITY };
    /// assert_eq!(moved.direction_to_parent([0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);
    /// ```
    pub fn direction_to_parent(&self, [x, y, z]: Vec3) -> Vec3 {
        let flat = moved(moved([0.0; 3], x, self.x_axis), y, self.y_axis);
        moved(flat, z, self.z_axis)
    }

    /// A point of the part, in the assembly:
    /// `origin` + x × `x_axis` + y × `y_axis` + z × `z_axis`.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// let moved = Placement { origin: [5.0, 0.0, 0.0], ..Placement::IDENTITY };
    /// assert_eq!(moved.to_parent([1.0, 0.0, 0.0]), [6.0, 0.0, 0.0]);
    /// ```
    pub fn to_parent(&self, point: Vec3) -> Vec3 {
        moved(self.origin, 1.0, self.direction_to_parent(point))
    }

    /// The place of something inside this one: this × `inner`.
    ///
    /// `self` is where a sub-assembly is, `inner` is where a part is in that sub-assembly, and the
    /// result is where the part is in the assembly that holds the sub-assembly. Its origin is
    /// [`to_parent`](Self::to_parent) of the inner origin, and each axis is
    /// [`direction_to_parent`](Self::direction_to_parent) of the inner axis.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// let outer = Placement { origin: [5.0, 0.0, 0.0], ..Placement::IDENTITY };
    /// let inner = Placement { origin: [0.0, 2.0, 0.0], ..Placement::IDENTITY };
    /// assert_eq!(outer.compose(&inner).origin, [5.0, 2.0, 0.0]);
    /// ```
    #[must_use]
    pub fn compose(&self, inner: &Self) -> Self {
        Self {
            origin: self.to_parent(inner.origin),
            x_axis: self.direction_to_parent(inner.x_axis),
            y_axis: self.direction_to_parent(inner.y_axis),
            z_axis: self.direction_to_parent(inner.z_axis),
        }
    }

    /// Whether the axes are left-handed: `x_axis` · (`y_axis` × `z_axis`) is below 0.
    ///
    /// A mirrored part inside a mirrored sub-assembly isn't mirrored in the top assembly, so ask
    /// this of the total placement.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// let mirrored = Placement { x_axis: [-1.0, 0.0, 0.0], ..Placement::IDENTITY };
    /// assert!(mirrored.is_mirrored());
    /// assert!(!mirrored.compose(&mirrored).is_mirrored());
    /// ```
    pub fn is_mirrored(&self) -> bool {
        dot(self.x_axis, cross(self.y_axis, self.z_axis)) < 0.0
    }
}
