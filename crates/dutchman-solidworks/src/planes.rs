//! Sketch planes: the origin planes, and offset and custom planes, which the macro makes
//! through three points of the model. SolidWorks chooses those sketches' own axes, so their
//! points are written in model space and converted while the macro runs.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::generate::{meters, origin_plane, quantity, text, vector, Plane};

/// How many planes one plane may be built on.
const MAX_BASES: usize = 16;

/// A plane in model space: its origin (mm) and unit axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) origin: [f64; 3],
    pub(crate) x: [f64; 3],
    pub(crate) y: [f64; 3],
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    ax * bx + ay * by + az * bz
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// `a + b * scale`.
pub(crate) fn along(a: [f64; 3], b: [f64; 3], scale: f64) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax + bx * scale, ay + by * scale, az + bz * scale]
}

pub(crate) fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(a, a).sqrt();
    (length > 1e-9 && length.is_finite()).then(|| a.map(|v| v / length))
}

/// Unit axes `x` and `y` of a plane with the given unit normal, `x × y = normal`.
pub(crate) fn axes_for(normal: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    let [_, _, nz] = normal;
    let x = if nz.abs() > 1.0 - 1e-9 {
        [1.0, 0.0, 0.0]
    } else {
        unit(cross([0.0, 0.0, 1.0], normal))?
    };
    Some((x, cross(normal, x)))
}

impl Frame {
    pub(crate) fn of(plane: Plane) -> Self {
        let (x, y) = match plane {
            Plane::Front => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Plane::Top => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            Plane::Right => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        };
        Self {
            origin: [0.0; 3],
            x,
            y,
        }
    }

    pub(crate) fn normal(&self) -> [f64; 3] {
        cross(self.x, self.y)
    }

    /// Where the plane's point (u, v) is in model space.
    pub(crate) fn point(&self, (u, v): (f64, f64)) -> [f64; 3] {
        along(along(self.origin, self.x, u), self.y, v)
    }

    /// The row form of this plane.
    pub(crate) fn row(&self) -> Value {
        serde_json::json!({"type": "custom", "plane": {
            "origin": self.origin, "x_dir": self.x, "y_dir": self.y}})
    }
}

/// A point or direction whose coordinates are numbers or expressions.
pub(crate) fn coordinates(
    value: Option<&Value>,
    parameters: &BTreeMap<String, String>,
) -> Option<[f64; 3]> {
    let one = |value: &Value| match value {
        Value::String(expression) => quantity(expression, parameters, 0).ok(),
        other => other.as_f64(),
    };
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([one(x)?, one(y)?, one(z)?]),
        _ => None,
    }
}

/// The frame a plane reference stands for, when it does not depend on the model's geometry.
pub(crate) fn frame(
    plane: Option<&Value>,
    parameters: &BTreeMap<String, String>,
) -> Result<Frame, String> {
    frame_at(plane, parameters, 0)
}

fn frame_at(
    plane: Option<&Value>,
    parameters: &BTreeMap<String, String>,
    depth: usize,
) -> Result<Frame, String> {
    let off = || {
        "sketches off the origin planes (XY, XZ, and YZ) are not supported yet in SolidWorks output"
            .to_owned()
    };
    if depth > MAX_BASES {
        return Err(off());
    }
    let plane = plane.ok_or_else(off)?;
    let made = match text(plane, "type") {
        Some("origin") => return Ok(Frame::of(origin_plane(Some(plane))?)),
        Some("offset") => {
            let base = frame_at(plane.get("base"), parameters, depth + 1)?;
            let distance = quantity(text(plane, "distance").ok_or_else(off)?, parameters, 0)?;
            Frame {
                origin: along(base.origin, base.normal(), distance),
                ..base
            }
        }
        Some("flipped") => {
            let base = frame_at(plane.get("base"), parameters, depth + 1)?;
            if plane.get("about_y").and_then(Value::as_bool) == Some(true) {
                Frame {
                    x: base.x.map(|v| -v),
                    ..base
                }
            } else {
                Frame {
                    y: base.y.map(|v| -v),
                    ..base
                }
            }
        }
        Some("placed") => Frame {
            origin: coordinates(plane.get("origin"), parameters).ok_or_else(off)?,
            x: vector(plane.get("x_dir")).ok_or_else(off)?,
            y: vector(plane.get("y_dir")).ok_or_else(off)?,
        },
        None | Some("custom") => {
            let inner = plane.get("plane").ok_or_else(off)?;
            Frame {
                origin: vector(inner.get("origin")).ok_or_else(off)?,
                x: vector(inner.get("x_dir")).ok_or_else(off)?,
                y: vector(inner.get("y_dir")).ok_or_else(off)?,
            }
        }
        Some("midplane") => {
            let a = frame_at(plane.get("a"), parameters, depth + 1)?;
            let b = frame_at(plane.get("b"), parameters, depth + 1)?;
            let old = plane.get("old_frame").and_then(Value::as_bool) == Some(true);
            midway(a, b, old)?
        }
        Some("at_angle") => at_angle(plane, parameters, depth)?,
        Some(other) => {
            return Err(format!(
                "sketches on {other} planes are not supported yet in SolidWorks output"
            ))
        }
    };
    let x = unit(made.x).ok_or_else(off)?;
    let y = unit(made.y).ok_or_else(off)?;
    if dot(x, y).abs() > 1e-9 || made.origin.iter().any(|v| !v.is_finite()) {
        return Err(off());
    }
    Ok(Frame { x, y, ..made })
}

/// Whether two unit directions run the same or the opposite way.
fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    let across = cross(a, b);
    dot(across, across).sqrt() < 1e-9
}

/// The plane midway between two parallel planes. SolidCraft gives it the axes of the origin
/// plane it is parallel to, and otherwise those of the first plane.
fn midway(a: Frame, b: Frame, old_frame: bool) -> Result<Frame, String> {
    let normal = a.normal();
    if !parallel(normal, b.normal()) {
        return Err(
            "midplanes between planes that meet are not supported yet in SolidWorks output"
                .to_owned(),
        );
    }
    let apart = dot(along(b.origin, a.origin, -1.0), normal);
    let origin = along(a.origin, normal, apart / 2.0);
    let world = [Plane::Front, Plane::Right, Plane::Top]
        .into_iter()
        .map(Frame::of)
        .find(|world| parallel(normal, world.normal()));
    Ok(match world {
        Some(world) if !old_frame => {
            let normal = world.normal();
            Frame {
                origin: along(world.origin, normal, dot(origin, normal)),
                ..world
            }
        }
        _ => Frame { origin, ..a },
    })
}

/// A plane turned about a line by an angle, by the right-hand rule, its axes turning with it.
fn at_angle(
    plane: &Value,
    parameters: &BTreeMap<String, String>,
    depth: usize,
) -> Result<Frame, String> {
    let refused = |what: &str| format!("{what} are not supported yet in SolidWorks output");
    let what = "planes at an angle with these settings";
    let set = |key: &str| {
        plane
            .get(key)
            .is_some_and(|value| !value.is_null() && value.as_bool() != Some(false))
    };
    if set("line") || set("pivot") || set("direction_only") {
        return Err(refused("planes at an angle about a line of the model"));
    }
    let base = frame_at(plane.get("base"), parameters, depth + 1)?;
    let start = coordinates(plane.get("axis_origin"), parameters).ok_or_else(|| refused(what))?;
    let axis = vector(plane.get("axis_dir"))
        .and_then(unit)
        .ok_or_else(|| refused(what))?;
    // Going through the axis moves a base that does not hold it, which is not rebuilt.
    let holds = dot(base.normal(), axis).abs() < 1e-9
        && dot(along(start, base.origin, -1.0), base.normal()).abs() < 1e-9;
    if set("through_axis") && !holds {
        return Err(refused("planes at an angle moved onto their axis"));
    }
    let degrees = text(plane, "angle")
        .and_then(|angle| crate::expr::angle(angle, parameters).ok())
        .filter(|angle| angle.is_finite())
        .ok_or_else(|| refused(what))?;
    let (sine, cosine) = degrees.to_radians().sin_cos();
    let turned = |v: [f64; 3]| {
        let swung = along(v.map(|c| c * cosine), cross(axis, v), sine);
        along(swung, axis, dot(axis, v) * (1.0 - cosine))
    };
    Ok(Frame {
        origin: along(start, turned(along(base.origin, start, -1.0)), 1.0),
        x: turned(base.x),
        y: turned(base.y),
    })
}

/// The start face of a hole that may drill either way: a point on it, and the axis the macro
/// drills along when `DrillSide` is 1.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turns {
    pub(crate) at: [f64; 3],
    pub(crate) along: [f64; 3],
}

/// The plane a sketch is drawn on.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SketchPlane {
    Origin(Plane),
    Made(Frame),
}

impl SketchPlane {
    pub(crate) fn read(
        plane: Option<&Value>,
        parameters: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        match origin_plane(plane) {
            Ok(plane) => Ok(Self::Origin(plane)),
            Err(_) => frame(plane, parameters).map(Self::Made),
        }
    }

    /// A point of the history's sketch, in the axes this plane's points are kept in: the
    /// template plane's sketch axes, or the history's own on a made plane.
    pub(crate) fn sketch_point(self, u: f64, v: f64) -> (f64, f64) {
        match self {
            Self::Origin(plane) => plane.sketch_point(u, v),
            Self::Made(_) => (u, v),
        }
    }

    /// Where a kept point is in model space (mm).
    pub(crate) fn world(self, (a, b): (f64, f64)) -> [f64; 3] {
        match self {
            Self::Origin(Plane::Front) => [a, b, 0.0],
            Self::Origin(Plane::Top) => [a, 0.0, -b],
            Self::Origin(Plane::Right) => [0.0, b, -a],
            Self::Made(frame) => frame.point((a, b)),
        }
    }

    /// The VBA arguments for a kept point: sketch coordinates on a template plane, model
    /// coordinates on a made one.
    pub(crate) fn arguments(self, point: (f64, f64)) -> Result<String, String> {
        match self {
            Self::Origin(_) => Ok(format!("{}, {}", meters(point.0)?, meters(point.1)?)),
            Self::Made(frame) => model_point(frame.point(point)),
        }
    }

    /// [`Self::arguments`] in a sketch of a hole that may drill either way: what a point
    /// stands off the start face, along the axis, is multiplied by the macro's `DrillSide`.
    pub(crate) fn turned_arguments(
        self,
        (u, v): (f64, f64),
        turns: Option<Turns>,
    ) -> Result<String, String> {
        let Some(turns) = turns else {
            return self.arguments((u, v));
        };
        let depth = dot(along(self.world((u, v)), turns.at, -1.0), turns.along);
        if depth.abs() <= 1e-6 {
            return self.arguments((u, v));
        }
        let zero = self.world((0.0, 0.0));
        let lean = |point| dot(along(self.world(point), zero, -1.0), turns.along);
        let base = (u - depth * lean((1.0, 0.0)), v - depth * lean((0.0, 1.0)));
        let numbers = |point: (f64, f64)| match self {
            Self::Origin(_) => vec![point.0, point.1],
            Self::Made(frame) => frame.point(point).to_vec(),
        };
        let arguments = numbers((u, v))
            .into_iter()
            .zip(numbers(base))
            .map(|(whole, base)| {
                let turned = meters(whole - base)?;
                let base = meters(base)?;
                Ok(if turned == "0" {
                    base
                } else {
                    format!("{base} + DrillSide * {turned}")
                })
            })
            .collect::<Result<Vec<String>, String>>()?;
        Ok(arguments.join(", "))
    }

    /// The suffix of the drawing helpers that take [`Self::arguments`].
    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::Origin(_) => "",
            Self::Made(_) => "At",
        }
    }

    /// Two points 10 mm apart on a model-space line (mm), as kept points, or `None` when the
    /// line is not in the plane.
    pub(crate) fn axis_points(
        self,
        origin: [f64; 3],
        dir: [f64; 3],
    ) -> Option<((f64, f64), (f64, f64))> {
        let frame = match self {
            Self::Origin(plane) => return plane.axis_points(origin, dir),
            Self::Made(frame) => frame,
        };
        let from = along(origin, frame.origin, -1.0);
        let dir = unit(dir)?;
        let in_plane = dot(from, frame.normal()).abs() <= crate::generate::AXIS_TOLERANCE_MM
            && dot(dir, frame.normal()).abs() <= 1e-9;
        if !in_plane {
            return None;
        }
        let start = (dot(from, frame.x), dot(from, frame.y));
        Some((
            start,
            (
                start.0 + 10.0 * dot(dir, frame.x),
                start.1 + 10.0 * dot(dir, frame.y),
            ),
        ))
    }
}

/// A model point (mm) as three VBA arguments in meters.
pub(crate) fn model_point([x, y, z]: [f64; 3]) -> Result<String, String> {
    Ok(format!("{}, {}, {}", meters(x)?, meters(y)?, meters(z)?))
}

/// The call that opens a sketch on a made plane.
pub(crate) fn open_call(frame: Frame, turns: Option<Turns>) -> Result<String, String> {
    let plane = SketchPlane::Made(frame);
    Ok(format!(
        "    OpenSketchAt {}, {}, {}\n",
        plane.turned_arguments((0.0, 0.0), turns)?,
        plane.turned_arguments((10.0, 0.0), turns)?,
        plane.turned_arguments((0.0, 10.0), turns)?
    ))
}

/// Made planes and drawing on them. Uses `PlaneThrough`'s three 3D sketch points and the
/// public `ISketch::ModelToSketchTransform`.
pub(crate) const PRELUDE: &str = r#"
' A reference plane through three points of the model, drawn in a 3D sketch.
Private Function PlaneThrough(ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal QX As Double, ByVal QY As Double, ByVal QZ As Double) As Object
    Part.ClearSelection2 True
    Part.SketchManager.Insert3DSketch True
    Dim P0 As Object
    Dim P1 As Object
    Dim P2 As Object
    Set P0 = Part.SketchManager.CreatePoint(OX, OY, OZ)
    Set P1 = Part.SketchManager.CreatePoint(PX, PY, PZ)
    Set P2 = Part.SketchManager.CreatePoint(QX, QY, QZ)
    Part.SketchManager.Insert3DSketch True
    Part.ClearSelection2 True
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = 0
    If Not P0.Select4(False, Data) Then Fail "a plane's first point could not be selected"
    Data.Mark = 1
    If Not P1.Select4(True, Data) Then Fail "a plane's second point could not be selected"
    Data.Mark = 2
    If Not P2.Select4(True, Data) Then Fail "a plane's third point could not be selected"
    If Part.FeatureManager.InsertRefPlane(4, 0, 4, 0, 4, 0) Is Nothing Then Fail "a reference plane could not be created"
    Set PlaneThrough = Part.FeatureByPositionReverse(0)
    Part.ClearSelection2 True
End Function

' A model point in the open sketch's own coordinates.
Private Sub ToSketch(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByRef SX As Double, ByRef SY As Double)
    Dim Given(2) As Double
    Given(0) = X
    Given(1) = Y
    Given(2) = Z
    Dim Point As Object
    Set Point = swApp.GetMathUtility().CreatePoint(Given)
    Set Point = Point.MultiplyTransform(Part.SketchManager.ActiveSketch.ModelToSketchTransform)
    Dim Values As Variant
    Values = Point.ArrayData
    If Abs(Values(2)) > 0.000001 Then Fail "a sketch plane is not where the design has it"
    SX = Values(0)
    SY = Values(1)
End Sub

' Turned: the sketch is seen from behind the design's plane, so arcs run the other way and
' extrusions start out against the design's normal.
Private Sub OpenSketchAt(ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal QX As Double, ByVal QY As Double, ByVal QZ As Double)
    Dim Plane As Object
    Set Plane = PlaneThrough(OX, OY, OZ, PX, PY, PZ, QX, QY, QZ)
    If Not Plane.Select2(False, 0) Then Fail "a reference plane could not be selected"
    Part.SketchManager.InsertSketch True
    Dim AX As Double
    Dim AY As Double
    Dim BX As Double
    Dim BY_ As Double
    Dim CX As Double
    Dim CY As Double
    ToSketch OX, OY, OZ, AX, AY
    ToSketch PX, PY, PZ, BX, BY_
    ToSketch QX, QY, QZ, CX, CY
    Turned = (BX - AX) * (CY - AY) - (BY_ - AY) * (CX - AX) < 0
End Sub

Private Sub AddLineAt(ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean)
    Dim AX As Double
    Dim AY As Double
    Dim BX As Double
    Dim BY_ As Double
    ToSketch X1, Y1, Z1, AX, AY
    ToSketch X2, Y2, Z2, BX, BY_
    AddLine AX, AY, BX, BY_, Construction
End Sub

Private Sub AddCircleAt(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal R As Double, ByVal Construction As Boolean)
    Dim AX As Double
    Dim AY As Double
    ToSketch X, Y, Z, AX, AY
    AddCircle AX, AY, R, Construction
End Sub

Private Function ArcSegAt(ByVal XC As Double, ByVal YC As Double, ByVal ZC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean) As Object
    Dim CX As Double
    Dim CY As Double
    Dim AX As Double
    Dim AY As Double
    Dim BX As Double
    Dim BY_ As Double
    ToSketch XC, YC, ZC, CX, CY
    ToSketch X1, Y1, Z1, AX, AY
    ToSketch X2, Y2, Z2, BX, BY_
    Dim Way As Integer
    Way = 1
    If Turned Then Way = -1
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateArc(CX, CY, 0, AX, AY, 0, BX, BY_, 0, Way)
    Placed Seg, Construction
    Set ArcSegAt = Seg
End Function

Private Sub AddArcAt(ByVal XC As Double, ByVal YC As Double, ByVal ZC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean)
    Dim Seg As Object
    Set Seg = ArcSegAt(XC, YC, ZC, X1, Y1, Z1, X2, Y2, Z2, Construction)
End Sub

Private Function LineSegAt(ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean) As Object
    Dim AX As Double
    Dim AY As Double
    Dim BX As Double
    Dim BY_ As Double
    ToSketch X1, Y1, Z1, AX, AY
    ToSketch X2, Y2, Z2, BX, BY_
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateLine(AX, AY, 0, BX, BY_, 0)
    Placed Seg, Construction
    Set LineSegAt = Seg
End Function

Private Function CircleSegAt(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal R As Double, ByVal Construction As Boolean) As Object
    Dim AX As Double
    Dim AY As Double
    ToSketch X, Y, Z, AX, AY
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateCircleByRadius(AX, AY, 0, R)
    Placed Seg, Construction
    Set CircleSegAt = Seg
End Function

Private Function AxisLineAt(ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Construction As Boolean) As Object
    Set AxisLineAt = LineSegAt(X1, Y1, Z1, X2, Y2, Z2, Construction)
End Function

Private Function PointAt(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Object
    Dim AX As Double
    Dim AY As Double
    ToSketch X, Y, Z, AX, AY
    Set PointAt = Part.SketchManager.CreatePoint(AX, AY, 0)
End Function
"#;
