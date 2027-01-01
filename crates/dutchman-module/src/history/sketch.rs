//! Flat sketches, 3D sketches, their curves, and their constraints.

use serde::de::Deserializer;
use serde::Deserialize;

use crate::value::{both, kinds, nullable, words};
use crate::{Dimension, Frame, Id, Vec2, Vec3};

/// A flat sketch.
///
/// ```
/// use dutchman_module::history::{Sketch, SketchShape};
/// let text = r#"{"id": "k1", "constraints": [],
///     "plane": {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
///               "normal": [0, 0, 1]},
///     "curves": [{"id": "c1", "construction": false, "kind": "circle", "center": [0, 0],
///                 "radius": 3}]}"#;
/// let sketch: Sketch = serde_json::from_str(text)?;
/// let circle = sketch.curve("c1").map(|curve| &curve.shape);
/// assert!(matches!(circle, Some(SketchShape::Circle(circle)) if circle.radius == 3.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sketch {
    /// Its id, which profiles and steps name.
    pub id: Id,
    /// Its name in the source.
    pub name: Option<String>,
    /// The step that carries it.
    pub step: Option<Id>,
    /// Where it lies in the model. `None`: the file doesn't give the sketch a position.
    #[serde(deserialize_with = "nullable")]
    pub plane: Option<Frame>,
    /// Every curve.
    pub curves: Vec<SketchCurve>,
    /// Every constraint and dimension, also the ones we can't describe.
    pub constraints: Vec<Constraint>,
}

impl Sketch {
    /// The curve with this id.
    ///
    /// ```
    /// # use dutchman_module::history::Sketch;
    /// # let sketch: Sketch = serde_json::from_str(
    /// #     r#"{"id": "k", "plane": null, "curves": [], "constraints": []}"#)?;
    /// assert!(sketch.curve("no such curve").is_none());
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn curve(&self, id: &str) -> Option<&SketchCurve> {
        self.curves.iter().find(|curve| curve.id == id)
    }
}

/// A curve of a flat sketch.
///
/// ```
/// use dutchman_module::history::SketchCurve;
/// let text = r#"{"id": "c1", "construction": null, "kind": "point", "at": [1, 2]}"#;
/// let curve: SketchCurve = serde_json::from_str(text)?;
/// assert_eq!(curve.construction, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SketchCurve {
    /// Its id, which boundary pieces and constraints name.
    pub id: Id,
    /// `Some(true)` when it bounds nothing. `None`: the file doesn't say.
    pub construction: Option<bool>,
    /// What it is.
    pub shape: SketchShape,
    /// The source record for `text`. Missing and null stay distinct.
    pub text: crate::Field<serde_json::Value>,
    /// The source record for `derived`. Missing and null stay distinct.
    pub derived: crate::Field<serde_json::Value>,
    /// The source record for `offset`. Missing and null stay distinct.
    pub offset: crate::Field<serde_json::Value>,
    /// The source record for `offset_of`. Missing and null stay distinct.
    pub offset_of: crate::Field<serde_json::Value>,
}

impl<'de> Deserialize<'de> for SketchCurve {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            #[serde(default)]
            text: crate::Field<serde_json::Value>,
            #[serde(default)]
            derived: crate::Field<serde_json::Value>,
            #[serde(default)]
            offset: crate::Field<serde_json::Value>,
            #[serde(default)]
            offset_of: crate::Field<serde_json::Value>,
            id: Id,
            #[serde(deserialize_with = "nullable")]
            construction: Option<bool>,
        }
        let (beside, shape): (Beside, SketchShape) = both(deserializer)?;
        Ok(Self {
            text: beside.text,
            derived: beside.derived,
            offset: beside.offset,
            offset_of: beside.offset_of,
            id: beside.id,
            construction: beside.construction,
            shape,
        })
    }
}

kinds! {
    /// The shape of a curve in a flat sketch.
    ///
    /// [`SketchShape::point_at`] gives a point on any of them, with the formula for each.
    ///
    /// ```
    /// use dutchman_module::history::SketchShape;
    /// let text = r#"{"kind": "line", "start": [0, 0], "end": [4, 0]}"#;
    /// let line: SketchShape = serde_json::from_str(text)?;
    /// assert_eq!(line.ends(), Some(([0.0, 0.0], [4.0, 0.0])));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    SketchShape, "a sketch curve", "kind" {
        /// A point.
        Point(PointAt<Vec2>) = "point",
        /// Text placed in the sketch.
        Text(SketchText) = "text",
        /// A straight line between two points.
        Line(Line<Vec2>) = "line",
        /// A line without ends.
        InfiniteLine(InfiniteLine<Vec2>) = "infinite_line",
        /// A full circle.
        Circle(FlatCircle) = "circle",
        /// A piece of a circle.
        Arc(FlatArc) = "arc",
        /// An ellipse, whole or a piece of one.
        Ellipse(FlatEllipse) = "ellipse",
        /// A piece of a parabola.
        Parabola(FlatParabola) = "parabola",
        /// A piece of a hyperbola.
        Hyperbola(FlatHyperbola) = "hyperbola",
        /// A B-spline.
        Spline(Spline<Vec2>) = "spline",
        /// A curve Dutchman could not describe.
        Unread(UnreadShape) = "unread",
    }
}

/// A point, in a flat sketch (`P` is [`Vec2`]) or in the model (`P` is [`Vec3`]).
///
/// ```
/// use dutchman_module::{history::PointAt, Vec2};
/// let point: PointAt<Vec2> = serde_json::from_str(r#"{"at": [1, 2]}"#)?;
/// assert_eq!(point.at, [1.0, 2.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct PointAt<P> {
    /// Where it is.
    pub at: P,
}

/// A straight line between two points.
///
/// ```
/// use dutchman_module::{history::Line, Vec3};
/// let line: Line<Vec3> = serde_json::from_str(r#"{"start": [0, 0, 0], "end": [0, 0, 5]}"#)?;
/// assert_eq!(line.end, [0.0, 0.0, 5.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Line<P> {
    /// Where `from` = 0 is.
    pub start: P,
    /// Where `to` = 1 is.
    pub end: P,
}

/// A line without ends.
///
/// ```
/// use dutchman_module::{history::InfiniteLine, Vec2};
/// let text = r#"{"through": [0, 0], "direction": [1, 0]}"#;
/// let line: InfiniteLine<Vec2> = serde_json::from_str(text)?;
/// assert_eq!(line.direction, [1.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct InfiniteLine<P> {
    /// A point on it.
    pub through: P,
    /// The way it runs.
    pub direction: P,
}

/// A full circle in a flat sketch.
///
/// ```
/// use dutchman_module::history::FlatCircle;
/// let circle: FlatCircle = serde_json::from_str(r#"{"center": [0, 0], "radius": 3}"#)?;
/// assert_eq!(circle.radius, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct FlatCircle {
    /// Its center.
    pub center: Vec2,
    /// Its radius.
    pub radius: f64,
}

/// A piece of a circle in a flat sketch.
///
/// ```
/// use dutchman_module::history::FlatArc;
/// let text = r#"{"center": [0, 0], "radius": 3, "from": 0, "to": 1.5}"#;
/// let arc: FlatArc = serde_json::from_str(text)?;
/// assert!(arc.from < arc.to);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct FlatArc {
    /// The center of its circle.
    pub center: Vec2,
    /// The radius of its circle.
    pub radius: f64,
    /// Where it begins: an angle from the sketch's x axis, counterclockwise.
    pub from: f64,
    /// Where it ends. It is above `from`, and above 2π when the arc crosses the x axis.
    pub to: f64,
}

/// An ellipse in a flat sketch, whole or a piece of one.
///
/// ```
/// use dutchman_module::history::FlatEllipse;
/// let text = r#"{"center": [0, 0], "major_angle": 0, "major_radius": 4, "minor_radius": 2}"#;
/// let ellipse: FlatEllipse = serde_json::from_str(text)?;
/// assert_eq!(ellipse.from, None); // The whole ellipse.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct FlatEllipse {
    /// Its center.
    pub center: Vec2,
    /// The angle of its longer half axis from the sketch's x axis.
    pub major_angle: f64,
    /// The length of its longer half axis.
    pub major_radius: f64,
    /// The length of its shorter half axis.
    pub minor_radius: f64,
    /// Where a piece begins, as the ellipse's own parameter. `None`: this is the whole ellipse.
    pub from: Option<f64>,
    /// Where a piece ends.
    pub to: Option<f64>,
}

/// A piece of a parabola in a flat sketch.
///
/// ```
/// use dutchman_module::history::FlatParabola;
/// let text = r#"{"vertex": [0, 0], "axis_angle": 0, "focal_length": 1, "from": -2, "to": 2}"#;
/// let parabola: FlatParabola = serde_json::from_str(text)?;
/// assert_eq!(parabola.focal_length, 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct FlatParabola {
    /// Its vertex.
    pub vertex: Vec2,
    /// The angle of its axis, from the vertex toward the focus, from the sketch's x axis.
    pub axis_angle: f64,
    /// The distance from the vertex to the focus.
    pub focal_length: f64,
    /// Where it begins: the signed distance from its axis.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
}

/// A piece of a hyperbola in a flat sketch.
///
/// ```
/// use dutchman_module::history::FlatHyperbola;
/// let text = r#"{"center": [0, 0], "major_angle": 0, "major_radius": 2, "minor_radius": 1,
///     "from": -1, "to": 1}"#;
/// let hyperbola: FlatHyperbola = serde_json::from_str(text)?;
/// assert_eq!(hyperbola.major_radius, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct FlatHyperbola {
    /// Its center.
    pub center: Vec2,
    /// The angle of its major axis, toward the branch, from the sketch's x axis.
    pub major_angle: f64,
    /// The distance from the center to the vertex.
    pub major_radius: f64,
    /// The length of the half axis across it.
    pub minor_radius: f64,
    /// Where it begins, as the hyperbola's own parameter.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
}

/// A B-spline, in a flat sketch (`P` is [`Vec2`]) or in the model (`P` is [`Vec3`]).
///
/// ```
/// use dutchman_module::{history::Spline, Vec2};
/// let text = r#"{"degree": 1, "knots": [0, 0, 1, 1], "poles": [[0, 0], [2, 0]],
///     "periodic": false}"#;
/// let spline: Spline<Vec2> = serde_json::from_str(text)?;
/// assert_eq!(spline.range(), Some((0.0, 1.0)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Spline<P> {
    /// Its degree, 1 or more.
    pub degree: u32,
    /// Every knot, a repeated one as often as it counts.
    pub knots: Vec<f64>,
    /// Its poles.
    pub poles: Vec<P>,
    /// A weight for each pole. `None`: they all count the same.
    pub weights: Option<Vec<f64>>,
    /// Whether the source keeps it as a closed, periodic curve.
    pub periodic: bool,
}

/// A curve or surface Dutchman could not describe.
///
/// ```
/// use dutchman_module::history::UnreadShape;
/// let shape: UnreadShape = serde_json::from_str(r#"{"source_kind": "offset"}"#)?;
/// assert_eq!(shape.source_kind, "offset");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct UnreadShape {
    /// A label for logs. It can change.
    pub source_kind: String,
    /// Why, ready to show to a person. Only a curve of a 3D sketch has it.
    pub reason: Option<String>,
}

/// A 3D sketch. It has no plane.
///
/// ```
/// use dutchman_module::history::Sketch3d;
/// let text = r#"{"id": "k3", "constraints": [], "curves": [{"id": "c1", "construction": false,
///     "kind": "line", "start": [0, 0, 0], "end": [0, 0, 9]}]}"#;
/// let sketch: Sketch3d = serde_json::from_str(text)?;
/// assert_eq!(sketch.curves.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sketch3d {
    /// Its id, which its `sketch_3d` step names.
    pub id: Id,
    /// Its name in the source.
    pub name: Option<String>,
    /// The step that carries it.
    pub step: Option<Id>,
    /// Every curve.
    pub curves: Vec<SketchCurve3d>,
    /// Every constraint and dimension, also the ones we can't describe.
    pub constraints: Vec<Constraint>,
}

/// A curve of a 3D sketch.
///
/// ```
/// use dutchman_module::history::{CurveRole, SketchCurve3d};
/// let text = r#"{"id": "p", "construction": null, "kind": "point", "at": [0, 0, 9],
///     "roles": [{"curve": "c1", "as": "end"}]}"#;
/// let point: SketchCurve3d = serde_json::from_str(text)?;
/// assert_eq!(point.roles[0].role, CurveRole::End);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SketchCurve3d {
    /// Its id.
    pub id: Id,
    /// `Some(true)` when it bounds nothing. `None`: the file doesn't say.
    pub construction: Option<bool>,
    /// The curves this one is the start, end, or center of.
    pub roles: Vec<CurveRoleOf>,
    /// Set when the curve was made from other geometry. Its own shape is what you get, not where
    /// it came from.
    pub derived: Option<Derived>,
    /// What it is.
    pub shape: Curve,
    /// The source record for `derived`. Missing and null stay distinct.
    pub derived: crate::Field<serde_json::Value>,
}

impl<'de> Deserialize<'de> for SketchCurve3d {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            #[serde(default)]
            derived: crate::Field<serde_json::Value>,
            id: Id,
            #[serde(deserialize_with = "nullable")]
            construction: Option<bool>,
            #[serde(default)]
            roles: Vec<CurveRoleOf>,
            derived: Option<Derived>,
        }
        let (beside, shape): (Beside, Curve) = both(deserializer)?;
        Ok(Self {
            derived: beside.derived,
            id: beside.id,
            construction: beside.construction,
            roles: beside.roles,
            derived: beside.derived,
            shape,
        })
    }
}

/// Says that a curve is the start, end, or center of another one.
///
/// ```
/// use dutchman_module::history::{CurveRole, CurveRoleOf};
/// let role: CurveRoleOf = serde_json::from_str(r#"{"curve": "c1", "as": "center"}"#)?;
/// assert_eq!((role.curve.as_str(), role.role), ("c1", CurveRole::Center));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CurveRoleOf {
    /// The other curve.
    pub curve: Id,
    /// What this one is to it (`as` in the document).
    #[serde(rename = "as")]
    pub role: CurveRole,
}

words! {
    /// What a point is to another curve.
    ///
    /// ```
    /// use dutchman_module::history::CurveRole;
    /// assert_eq!(CurveRole::Start.as_str(), "start");
    /// ```
    CurveRole {
        /// Its start.
        Start = "start",
        /// Its end.
        End = "end",
        /// Its center.
        Center = "center",
    }
}

words! {
    /// How a curve of a 3D sketch was made from other geometry.
    ///
    /// ```
    /// use dutchman_module::history::Derived;
    /// assert_eq!(Derived::Include.as_str(), "include");
    /// ```
    Derived {
        /// It was included from other geometry.
        Include = "include",
    }
}

kinds! {
    /// A curve in the model: one of a 3D sketch, or the one an edge runs along.
    ///
    /// [`Curve::point_at`] gives a point on any of them, with the formula for each.
    ///
    /// ```
    /// use dutchman_module::history::Curve;
    /// let text = r#"{"kind": "circle", "center": [0, 0, 5], "axis": [0, 0, 1],
    ///     "x_axis": [1, 0, 0], "radius": 2}"#;
    /// let circle: Curve = serde_json::from_str(text)?;
    /// assert_eq!(circle.point_at(0.0), Some([2.0, 0.0, 5.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Curve, "a curve", "kind" {
        /// A point. Only in a 3D sketch.
        Point(PointAt<Vec3>) = "point",
        /// A straight line between two points.
        Line(Line<Vec3>) = "line",
        /// A line without ends. Only for an edge of which nothing else is known.
        InfiniteLine(InfiniteLine<Vec3>) = "infinite_line",
        /// A circle. An edge says which piece of it it covers.
        Circle(Circle) = "circle",
        /// A piece of a circle. Only in a 3D sketch.
        Arc(Arc) = "arc",
        /// An ellipse. Only for an edge, which says which piece of it it covers.
        Ellipse(Ellipse) = "ellipse",
        /// A B-spline.
        Spline(Spline<Vec3>) = "spline",
        /// A curve Dutchman could not describe.
        Unread(UnreadShape) = "unread",
    }
}

/// A circle in the model.
///
/// ```
/// use dutchman_module::history::Circle;
/// let text = r#"{"center": [0, 0, 0], "axis": [0, 0, 1], "radius": 2}"#;
/// let circle: Circle = serde_json::from_str(text)?;
/// assert_eq!(circle.x_axis, None); // A 3D sketch need not say where a circle starts.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Circle {
    /// Its center.
    pub center: Vec3,
    /// The normal of its plane, of length 1.
    pub axis: Vec3,
    /// Where angle 0 is, as a direction from the center. `None`: the file doesn't state where the
    /// circle starts, which happens only in a 3D sketch.
    pub x_axis: Option<Vec3>,
    /// Its radius.
    pub radius: f64,
}

/// A piece of a circle in a 3D sketch.
///
/// ```
/// use dutchman_module::history::Arc;
/// let text = r#"{"center": [0, 0, 0], "axis": [0, 0, 1], "x_axis": [1, 0, 0], "radius": 2,
///     "from": 0, "to": 3}"#;
/// let arc: Arc = serde_json::from_str(text)?;
/// assert_eq!(arc.to, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Arc {
    /// The center of its circle.
    pub center: Vec3,
    /// The normal of its plane, of length 1.
    pub axis: Vec3,
    /// Where angle 0 is, as a direction from the center.
    pub x_axis: Vec3,
    /// The radius of its circle.
    pub radius: f64,
    /// Where it begins: an angle from `x_axis`, right-handed about `axis`.
    pub from: f64,
    /// Where it ends. It is above `from`.
    pub to: f64,
}

/// An ellipse in the model.
///
/// ```
/// use dutchman_module::history::Ellipse;
/// let text = r#"{"center": [0, 0, 0], "axis": [0, 0, 1], "x_axis": [1, 0, 0],
///     "major_radius": 4, "minor_radius": 2}"#;
/// let ellipse: Ellipse = serde_json::from_str(text)?;
/// assert_eq!(ellipse.minor_radius, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Ellipse {
    /// Its center.
    pub center: Vec3,
    /// The normal of its plane, of length 1.
    pub axis: Vec3,
    /// The direction of its longer half axis.
    pub x_axis: Vec3,
    /// The length of its longer half axis.
    pub major_radius: f64,
    /// The length of its shorter half axis.
    pub minor_radius: f64,
}

kinds! {
    /// What a constraint does. Flat and 3D sketches share the list.
    ///
    /// ```
    /// use dutchman_module::history::ConstraintKind;
    /// let kind: ConstraintKind = serde_json::from_str(r#"{"kind": "tangent"}"#)?;
    /// assert_eq!(kind, ConstraintKind::Tangent);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ConstraintKind, "a constraint", "kind" {
        /// Two points are one, or a point lies on a curve.
        Coincident = "coincident",
        /// Along the sketch's x axis.
        Horizontal = "horizontal",
        /// Along the sketch's y axis.
        Vertical = "vertical",
        /// Two lines run the same way.
        Parallel = "parallel",
        /// Two lines are at a right angle.
        Perpendicular = "perpendicular",
        /// Two curves touch without a corner.
        Tangent = "tangent",
        /// Two round curves share their center.
        Concentric = "concentric",
        /// Two lines lie on one line.
        Collinear = "collinear",
        /// The first two operands mirror each other about what follows them.
        Symmetric = "symmetric",
        /// Two sizes are the same.
        Equal = "equal",
        /// Two curves meet with the same curvature.
        Curvature = "curvature",
        /// A point is in the middle of a curve.
        Midpoint = "midpoint",
        /// It can't move.
        Fixed = "fixed",
        /// The source keeps the curve as a copy of another one.
        CopyOf = "copy_of",
        /// The length of a curve. Over several curves, it is their total.
        Length = "length",
        /// The distance between two things.
        Distance = "distance",
        /// A distance along the sketch's x axis.
        HorizontalDistance = "horizontal_distance",
        /// A distance along the sketch's y axis.
        VerticalDistance = "vertical_distance",
        /// A radius.
        Radius = "radius",
        /// A diameter.
        Diameter = "diameter",
        /// An angle.
        Angle = "angle",
        /// A line runs along [`Constraint::direction`]. Only in a 3D sketch.
        ParallelToDirection = "parallel_to_direction",
        /// A constraint Dutchman could not describe. [`Constraint::source_kind`] is a label for it.
        Unread = "unread",
        /// The source states `equal_distance`.
        EqualDistance = "equal_distance",
        /// The source states `fixed_length`.
        FixedLength = "fixed_length",
        /// The source states `fixed_angle`.
        FixedAngle = "fixed_angle",
        /// The source states `distance_along`.
        DistanceAlong = "distance_along",
        /// The source states `doubled_distance`.
        DoubledDistance = "doubled_distance",
        /// The source states `major_radius`.
        MajorRadius = "major_radius",
        /// The source states `minor_radius`.
        MinorRadius = "minor_radius",
        /// The source states `arc_angle`.
        ArcAngle = "arc_angle",
        /// The source states `angle_at_point`.
        AngleAtPoint = "angle_at_point",
        /// The source states `offset`.
        Offset = "offset",
        /// The source states `linear_pattern`.
        LinearPattern = "linear_pattern",
        /// The source states `circular_pattern`.
        CircularPattern = "circular_pattern",
        /// The source states `polygon`.
        Polygon = "polygon",
        /// The source states `slot`.
        Slot = "slot",
        /// The source states `pierce`.
        Pierce = "pierce",
        /// The source states `pole_weight`.
        PoleWeight = "pole_weight",
    }
}

/// A constraint or a dimension of a sketch.
///
/// ```
/// use dutchman_module::history::{Constraint, ConstraintKind};
/// let text = r#"{"id": "d1", "kind": "radius", "on": [{"curve": "c1"}],
///     "value": {"value": 3, "unit": "mm"}, "drives": true}"#;
/// let radius: Constraint = serde_json::from_str(text)?;
/// assert_eq!(radius.kind, ConstraintKind::Radius);
/// assert_eq!(radius.value.map(|size| size.value), Some(3.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Constraint {
    /// Its id.
    pub id: Id,
    /// Its name in the source. Only in a 3D sketch.
    pub name: Option<String>,
    /// What it does.
    pub kind: ConstraintKind,
    /// What it acts on.
    pub on: Vec<Operand>,
    /// The direction of a [`ConstraintKind::ParallelToDirection`], of length 1.
    pub direction: Option<Vec3>,
    /// The size of a dimension.
    pub value: Option<Dimension>,
    /// `Some(false)` for a dimension that only measures.
    pub drives: Option<bool>,
    /// `Some(false)` when it is switched off. The document says nothing for the others.
    pub active: Option<bool>,
    /// A label for logs on one that is `unread`. It can change.
    pub source_kind: Option<String>,
    /// The source record for `not_read`. Missing and null stay distinct.
    pub not_read: crate::Field<serde_json::Value>,
    /// The source record for `contact`. Missing and null stay distinct.
    pub contact: crate::Field<serde_json::Value>,
    /// The source record for `along`. Missing and null stay distinct.
    pub along: crate::Field<serde_json::Value>,
    /// The source record for `sector`. Missing and null stay distinct.
    pub sector: crate::Field<serde_json::Value>,
    /// The source record for `pairs`. Missing and null stay distinct.
    pub pairs: crate::Field<serde_json::Value>,
    /// The source record for `runs`. Missing and null stay distinct.
    pub runs: crate::Field<serde_json::Value>,
    /// The source record for `instances`. Missing and null stay distinct.
    pub instances: crate::Field<serde_json::Value>,
    /// The source record for `center`. Missing and null stay distinct.
    pub center: crate::Field<serde_json::Value>,
    /// The source record for `circle`. Missing and null stay distinct.
    pub circle: crate::Field<serde_json::Value>,
    /// The source record for `circle_touches`. Missing and null stay distinct.
    pub circle_touches: crate::Field<serde_json::Value>,
    /// The source record for `slot`. Missing and null stay distinct.
    pub slot: crate::Field<serde_json::Value>,
    /// The source record for `centers`. Missing and null stay distinct.
    pub centers: crate::Field<serde_json::Value>,
    /// The source record for `pole`. Missing and null stay distinct.
    pub pole: crate::Field<serde_json::Value>,
    /// The source record for `weight`. Missing and null stay distinct.
    pub weight: crate::Field<serde_json::Value>,
    /// The source record for `reason`. Missing and null stay distinct.
    pub reason: crate::Field<serde_json::Value>,
    /// The source record for `source_values`. Missing and null stay distinct.
    pub source_values: crate::Field<serde_json::Value>,
}

impl<'de> Deserialize<'de> for Constraint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            #[serde(default)]
            not_read: crate::Field<serde_json::Value>,
            #[serde(default)]
            contact: crate::Field<serde_json::Value>,
            #[serde(default)]
            along: crate::Field<serde_json::Value>,
            #[serde(default)]
            sector: crate::Field<serde_json::Value>,
            #[serde(default)]
            pairs: crate::Field<serde_json::Value>,
            #[serde(default)]
            runs: crate::Field<serde_json::Value>,
            #[serde(default)]
            instances: crate::Field<serde_json::Value>,
            #[serde(default)]
            center: crate::Field<serde_json::Value>,
            #[serde(default)]
            circle: crate::Field<serde_json::Value>,
            #[serde(default)]
            circle_touches: crate::Field<serde_json::Value>,
            #[serde(default)]
            slot: crate::Field<serde_json::Value>,
            #[serde(default)]
            centers: crate::Field<serde_json::Value>,
            #[serde(default)]
            pole: crate::Field<serde_json::Value>,
            #[serde(default)]
            weight: crate::Field<serde_json::Value>,
            #[serde(default)]
            reason: crate::Field<serde_json::Value>,
            #[serde(default)]
            source_values: crate::Field<serde_json::Value>,
            id: Id,
            name: Option<String>,
            on: Vec<Operand>,
            direction: Option<Vec3>,
            value: Option<Dimension>,
            drives: Option<bool>,
            active: Option<bool>,
            source_kind: Option<String>,
        }
        let (beside, kind): (Beside, ConstraintKind) = both(deserializer)?;
        Ok(Self {
            not_read: beside.not_read,
            contact: beside.contact,
            along: beside.along,
            sector: beside.sector,
            pairs: beside.pairs,
            runs: beside.runs,
            instances: beside.instances,
            center: beside.center,
            circle: beside.circle,
            circle_touches: beside.circle_touches,
            slot: beside.slot,
            centers: beside.centers,
            pole: beside.pole,
            weight: beside.weight,
            reason: beside.reason,
            source_values: beside.source_values,
            id: beside.id,
            name: beside.name,
            kind,
            on: beside.on,
            direction: beside.direction,
            value: beside.value,
            drives: beside.drives,
            active: beside.active,
            source_kind: beside.source_kind,
        })
    }
}

/// One thing a constraint acts on: a curve, a point of a curve, or part of the sketch itself.
///
/// ```
/// use dutchman_module::history::{Operand, OperandPlace};
/// let end: Operand = serde_json::from_str(r#"{"curve": "c1", "at": "end"}"#)?;
/// assert_eq!(end.at, Some(OperandPlace::End));
/// let origin: Operand = serde_json::from_str(r#"{"at": "origin"}"#)?;
/// assert_eq!(origin.curve, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Operand {
    /// The curve. `None`: it is part of the sketch itself, or we could not read it.
    pub curve: Option<Id>,
    /// Which point of the curve, or which part of the sketch. `None`: the whole curve.
    pub at: Option<OperandPlace>,
}

words! {
    /// A point of a curve, or a part of the sketch.
    ///
    /// ```
    /// use dutchman_module::history::OperandPlace;
    /// assert_eq!(OperandPlace::XAxis.as_str(), "x_axis");
    /// ```
    OperandPlace {
        /// The start of the curve.
        Start = "start",
        /// The end of the curve.
        End = "end",
        /// The center of the curve.
        Center = "center",
        /// The sketch's origin.
        Origin = "origin",
        /// The sketch's x axis.
        XAxis = "x_axis",
        /// The sketch's y axis.
        YAxis = "y_axis",
        /// Dutchman could not read what it is.
        Unread = "unread",
    }
}

/// Text placed in a flat sketch. Unstated style fields remain null.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SketchText {
    /// The words in the source.
    pub says: String,
    /// The placement point.
    pub at: Vec2,
    /// The rotation in radians.
    pub angle: f64,
    /// The font name, or null when unstated.
    #[serde(deserialize_with = "nullable")]
    pub font: Option<String>,
    /// The height in millimeters.
    pub height: f64,
    /// The font weight, or null when unstated.
    #[serde(deserialize_with = "nullable")]
    pub weight: Option<f64>,
    /// Whether the letters are italic, or null when unstated.
    #[serde(deserialize_with = "nullable")]
    pub italic: Option<bool>,
    /// The width factor, or null when unstated.
    #[serde(deserialize_with = "nullable")]
    pub width_factor: Option<f64>,
    /// Horizontal alignment, including an unknown source word.
    #[serde(deserialize_with = "nullable")]
    pub horizontal: Option<String>,
    /// Vertical alignment, including an unknown source word.
    #[serde(deserialize_with = "nullable")]
    pub vertical: Option<String>,
}
