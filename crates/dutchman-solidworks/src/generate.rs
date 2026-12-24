//! Turns mapped history rows into a SolidWorks VBA macro. Names and sizes are data: names only
//! ever appear inside VBA string literals, sizes only as plain decimal numbers.
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use serde_json::Value;

#[cfg(test)]
use crate::assemble::build;
use crate::expr::{self, Dim};
#[cfg(test)]
use crate::relations::Equations;

/// More rows than this are refused before any macro text is built.
pub(crate) const MAX_ROWS: usize = 100_000;
/// Sketch entities written per VBA procedure, well under VBA's procedure size limit.
pub(crate) const ENTITIES_PER_SUB: usize = 200;
/// The largest size written, in millimeters (1000 km).
const MAX_SIZE_MM: f64 = 1e9;
/// How deep parameter names may refer to other parameters.
pub(crate) const MAX_PARAMETER_DEPTH: usize = 32;

/// Code every macro shares, after the module declarations: setup, the Front plane lookup and
/// the sketch helpers.
pub(crate) const PRELUDE: &str = r#"
Private Sub Fail(ByVal What As String)
    MsgBox "Dutchman's rebuild stopped: " & What & ". The features before it are kept.", vbExclamation
    End
End Sub

Private Sub StartPart()
    Set swApp = Application.SldWorks
    Set Part = swApp.NewPart
    If Part Is Nothing Then Fail "SolidWorks did not open a new part; set a default part template in the system options"
    Part.SketchManager.AddToDB = True
    Part.SketchManager.DisplayWhenAdded = False
End Sub

Private Sub FinishPart()
    Part.SketchManager.AddToDB = False
    Part.SketchManager.DisplayWhenAdded = True
    Part.ClearSelection2 True
    Part.ViewZoomtofit2
End Sub

' The part template's first reference plane, which is its Front plane (normal +Z).
Private Function FrontPlane() As Object
    Dim Feat As Object
    Set Feat = Part.FirstFeature
    Do While Not Feat Is Nothing
        If Feat.GetTypeName2 = "RefPlane" Then
            Set FrontPlane = Feat
            Exit Function
        End If
        Set Feat = Feat.GetNextFeature
    Loop
    Fail "the new part has no reference plane to sketch on"
End Function

Private Sub OpenSketch()
    Part.ClearSelection2 True
    If Not FrontPlane().Select2(False, 0) Then Fail "the Front plane could not be selected"
    Part.SketchManager.InsertSketch True
End Sub

Private Function CloseSketch(ByVal Title As String) As Object
    Part.SketchManager.InsertSketch True
    Dim Feat As Object
    Set Feat = Part.FeatureByPositionReverse(0)
    If Feat Is Nothing Then Fail "sketch " & Title & " was not created"
    Feat.Name = Title
    Set CloseSketch = Feat
End Function

Private Sub Placed(ByVal Seg As Object, ByVal Construction As Boolean)
    If Seg Is Nothing Then Fail "a sketch curve could not be drawn"
    If Construction Then Seg.ConstructionGeometry = True
End Sub

Private Sub AddLine(ByVal X1 As Double, ByVal Y1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Construction As Boolean)
    Placed Part.SketchManager.CreateLine(X1, Y1, 0, X2, Y2, 0), Construction
End Sub

Private Sub AddCircle(ByVal XC As Double, ByVal YC As Double, ByVal R As Double, ByVal Construction As Boolean)
    Placed Part.SketchManager.CreateCircleByRadius(XC, YC, 0, R), Construction
End Sub

' A counterclockwise arc from the first point to the second around the center.
Private Sub AddArc(ByVal XC As Double, ByVal YC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Construction As Boolean)
    Placed Part.SketchManager.CreateArc(XC, YC, 0, X1, Y1, 0, X2, Y2, 0, 1), Construction
End Sub

' A blind extrusion of every closed region of the sketch.
Private Function Extrude(ByVal Sketch As Object, ByVal Title As String, ByVal Depth As Double, ByVal Reverse As Boolean, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureExtrusion2(True, False, Reverse, 0, 0, Depth, 0, False, False, False, False, 0, 0, False, False, False, False, Merge, True, True, 0, 0, False)
    If Feat Is Nothing Then Fail "extrusion " & Title & " could not be created"
    Feat.Name = Title
    Set Extrude = Feat
End Function
"#;

/// Public IFeatureManager::FeatureCut3 API, with blind ends and automatic body scope.
/// Keep this separate so macros without cuts retain their existing text.
pub(crate) const CUT_PRELUDE: &str = r#"
' Cut's default direction is into the sketch plane; invert it to follow the profile normal.
Private Function Cut(ByVal Sketch As Object, ByVal Title As String, ByVal Depth As Double, ByVal Reverse As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureCut3(True, False, Not Reverse, 0, 0, Depth, 0, False, False, False, False, 0, 0, False, False, False, False, False, True, True, False, False, False, 0, 0, False)
    If Feat Is Nothing Then Fail "cut " & Title & " could not be created"
    Feat.Name = Title
    Set Cut = Feat
End Function
"#;

/// Extrusions with other end conditions, through the same IFeatureManager::FeatureExtrusion2
/// call. Kept separate so macros with only one-sided blind extrusions retain their text.
pub(crate) const EXTRUDE_ENDS_PRELUDE: &str = r#"
' End conditions passed to the API: 0 blind, 1 through all, 6 mid plane (Depth1 is then the
' total depth). End2 -1 extrudes one way; otherwise direction 2 runs opposite direction 1.
Private Function ExtrudeEnds(ByVal Sketch As Object, ByVal Title As String, ByVal End1 As Long, ByVal Depth1 As Double, ByVal End2 As Long, ByVal Depth2 As Double, ByVal Reverse As Boolean, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim OneWay As Boolean
    OneWay = End2 < 0
    If OneWay Then End2 = 0
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureExtrusion2(OneWay, False, Reverse, End1, End2, Depth1, Depth2, False, False, False, False, 0, 0, False, False, False, False, Merge, True, True, 0, 0, False)
    If Feat Is Nothing Then Fail "extrusion " & Title & " could not be created"
    Feat.Name = Title
    Set ExtrudeEnds = Feat
End Function
"#;

/// Cuts with other end conditions, through the same IFeatureManager::FeatureCut3 call. Kept
/// separate so macros with only one-sided blind cuts retain their text.
pub(crate) const CUT_ENDS_PRELUDE: &str = r#"
' End conditions as for ExtrudeEnds. Direction 1 follows the profile normal unless reversed.
Private Function CutEnds(ByVal Sketch As Object, ByVal Title As String, ByVal End1 As Long, ByVal Depth1 As Double, ByVal End2 As Long, ByVal Depth2 As Double, ByVal Reverse As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim OneWay As Boolean
    OneWay = End2 < 0
    If OneWay Then End2 = 0
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureCut3(OneWay, False, Not Reverse, End1, End2, Depth1, Depth2, False, False, False, False, 0, 0, False, False, False, False, False, True, True, False, False, False, 0, 0, False)
    If Feat Is Nothing Then Fail "cut " & Title & " could not be created"
    Feat.Name = Title
    Set CutEnds = Feat
End Function
"#;

/// Sketches on the template's Top and Right planes, found by their order among its reference
/// planes rather than by name, which SolidWorks translates. Kept separate so macros with only
/// XY sketches retain their text.
pub(crate) const PLANES_PRELUDE: &str = r#"
' The part template's reference planes in order: 1 Front (XY), 2 Top (XZ), 3 Right (YZ).
Private Function OriginPlane(ByVal Index As Long) As Object
    Dim Feat As Object
    Dim Found As Long
    Set Feat = Part.FirstFeature
    Do While Not Feat Is Nothing
        If Feat.GetTypeName2 = "RefPlane" Then
            Found = Found + 1
            If Found = Index Then
                Set OriginPlane = Feat
                Exit Function
            End If
        End If
        Set Feat = Feat.GetNextFeature
    Loop
    Fail "the new part has fewer than three reference planes to sketch on"
End Function

Private Sub OpenSketchOn(ByVal Index As Long)
    Part.ClearSelection2 True
    If Not OriginPlane(Index).Select2(False, 0) Then Fail "a reference plane could not be selected"
    Part.SketchManager.InsertSketch True
End Sub
"#;

/// Revolves through the public IFeatureManager::FeatureRevolve2 API, about a line the macro
/// draws in (or picks from) the profile sketch and keeps in `Axes`. Kept separate so macros
/// without revolves retain their text.
pub(crate) const REVOLVE_PRELUDE: &str = r#"
' A sketch line kept as the axis of a later revolve.
Private Function AxisLine(ByVal X1 As Double, ByVal Y1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Construction As Boolean) As Object
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateLine(X1, Y1, 0, X2, Y2, 0)
    Placed Seg, Construction
    Set AxisLine = Seg
End Function

' A revolve of every closed region of the sketch about the axis line, selected with mark 16.
' End 0 turns Degrees one way (only full turns are written so); 6 is mid plane, where Degrees
' is the total angle, split evenly about the sketch plane. The API takes radians.
Private Function Revolve(ByVal Sketch As Object, ByVal Axis As Object, ByVal Title As String, ByVal EndType As Long, ByVal Degrees As Double, ByVal IsCut As Boolean, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = 16
    If Not Axis.Select4(True, Data) Then Fail "the axis for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureRevolve2(True, True, False, IsCut, False, False, EndType, 0, Degrees * Atn(1) / 45, 0, False, False, 0, 0, 0, 0, 0, Merge, True, True)
    If Feat Is Nothing Then Fail "revolve " & Title & " could not be created"
    Feat.Name = Title
    Set Revolve = Feat
End Function
"#;

/// A revolve's axis as its row gives it, before it is placed in the profile sketch.
#[derive(Clone, Debug)]
pub(crate) enum AxisSpec {
    /// A line of the profile sketch, by curve id.
    Curve(Value),
    /// A line in model space (mm), which must lie in the sketch plane.
    Line { origin: [f64; 3], dir: [f64; 3] },
}

impl AxisSpec {
    fn read(axis: Option<&Value>) -> Option<Self> {
        let axis = axis?;
        match text(axis, "type")? {
            "sketch_line" => Some(Self::Curve(axis.get("curve")?.clone())),
            "line" => Some(Self::Line {
                origin: vector(axis.get("origin"))?,
                dir: vector(axis.get("dir"))?,
            }),
            // A model axis through the origin, by name.
            "world" => {
                let dir = match text(axis, "axis")? {
                    "X" | "x" => [1.0, 0.0, 0.0],
                    "Y" | "y" => [0.0, 1.0, 0.0],
                    "Z" | "z" => [0.0, 0.0, 1.0],
                    _ => return None,
                };
                Some(Self::Line {
                    origin: [0.0; 3],
                    dir,
                })
            }
            _ => None,
        }
    }
}

pub(crate) fn vector(value: Option<&Value>) -> Option<[f64; 3]> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// The axis lines the macro's revolves turn about, numbered as the macro's `Axes` array.
#[derive(Default)]
pub(crate) struct AxisPlan {
    /// Per profile sketch id: the axes drawn in it, with their `Axes` index.
    pub(crate) by_sketch: HashMap<String, Vec<(usize, AxisSpec)>>,
    /// Per revolve row index: its `Axes` index and whether it is a line of the sketch.
    pub(crate) by_row: HashMap<usize, (usize, bool)>,
    pub(crate) count: usize,
}

impl AxisPlan {
    /// The axes of every revolve that is not suppressed. A sketch line shared by several
    /// revolves is one axis. Revolves whose axis cannot be read get none, and are refused when
    /// their row is written.
    pub(crate) fn new(rows: &[Value]) -> Self {
        let mut plan = Self::default();
        for (index, row) in rows.iter().enumerate() {
            if text(row, "type") != Some("revolve")
                || row.get("suppressed").and_then(Value::as_bool) == Some(true)
            {
                continue;
            }
            let (Some(sketch), Some(spec)) = (
                row.get("sketch").map(Value::to_string),
                AxisSpec::read(row.get("axis")),
            ) else {
                continue;
            };
            let axes = plan.by_sketch.entry(sketch).or_default();
            let is_curve = matches!(spec, AxisSpec::Curve(_));
            let shared = match &spec {
                AxisSpec::Curve(id) => axes.iter().find_map(|(slot, known)| {
                    matches!(known, AxisSpec::Curve(other) if other == id).then_some(*slot)
                }),
                AxisSpec::Line { .. } => None,
            };
            let slot = shared.unwrap_or_else(|| {
                let slot = plan.count;
                plan.count += 1;
                axes.push((slot, spec));
                slot
            });
            plan.by_row.insert(index, (slot, is_curve));
        }
        plan
    }
}

/// What a sketch's closed regions extend over, for the side of an axis they lie on.
pub(crate) enum Extent {
    Line((f64, f64), (f64, f64)),
    Round((f64, f64), f64),
}

/// Where a profile lies of its axis: left of the line from its first point to its second, seen
/// along the plane's normal, is positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Side {
    Both,
    Positive,
    Negative,
}

/// Which sides of the line through `a` and `b` (sketch coordinates, mm) the profile reaches.
/// Arcs count as their whole circle, so this may refuse an arc that only nears the axis.
pub(crate) fn crosses(profile: &[Extent], a: (f64, f64), b: (f64, f64)) -> Side {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length <= 0.0 || !length.is_finite() {
        return Side::Both;
    }
    let side = |p: (f64, f64)| (dx * (p.1 - a.1) - dy * (p.0 - a.0)) / length;
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for extent in profile {
        let (lo, hi) = match extent {
            Extent::Line(p, q) => {
                let (s, t) = (side(*p), side(*q));
                (s.min(t), s.max(t))
            }
            Extent::Round(c, r) => (side(*c) - r.abs(), side(*c) + r.abs()),
        };
        low = low.min(lo);
        high = high.max(hi);
    }
    match (low < -AXIS_TOLERANCE_MM, high > AXIS_TOLERANCE_MM) {
        (true, true) => Side::Both,
        (true, false) => Side::Negative,
        _ => Side::Positive,
    }
}

/// How far a profile may reach past its axis, or an axis off its sketch plane, in mm.
pub(crate) const AXIS_TOLERANCE_MM: f64 = 1e-7;
/// How close to 360 degrees a revolve counts as a full turn.
pub(crate) const FULL_TURN_TOLERANCE_DEG: f64 = 1e-6;

/// The macro for a part's mapped rows, or why they cannot be written yet. Also returns notes for
/// the report: what the macro writes differently from the source.
#[cfg(test)]
pub(crate) fn macro_text(
    rows: &[Value],
    parameters: &BTreeMap<String, String>,
) -> Result<(String, Vec<(String, String)>), String> {
    let written = build(rows, parameters, &Equations::default(), None, None)?;
    Ok((written.text, written.notes))
}

/// One feature's procedure: its first lines, helper procedures it calls in order (for long
/// sketches), then its last lines.
pub(crate) struct Procedure {
    pub(crate) head: Vec<String>,
    pub(crate) helpers: Vec<String>,
    pub(crate) tail: Vec<String>,
}

pub(crate) fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

pub(crate) fn radius_mm(curve: &Value, points: &[(f64, f64)]) -> Result<f64, String> {
    let at = |key: &str| {
        curve
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| points.get(index))
            .copied()
            .ok_or("a sketch curve refers to a point the sketch does not have")
    };
    let (center, start) = (at("c")?, at("a")?);
    Ok((start.0 - center.0).hypot(start.1 - center.1))
}

/// The template plane a sketch is drawn on. Each has the same normal as the origin plane it
/// stands for, so extrusion directions carry over unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Plane {
    /// XY, normal +Z; its sketch axes are +X and +Y.
    Front,
    /// XZ, normal +Y; its sketch axes are +X and -Z, as the history's XZ plane.
    Top,
    /// YZ, normal +X; its sketch axes are -Z and +Y, where the history's are +Y and +Z.
    Right,
}

impl Plane {
    /// A point of the history's sketch, in this plane's sketch axes.
    pub(crate) fn sketch_point(self, u: f64, v: f64) -> (f64, f64) {
        match self {
            Self::Front | Self::Top => (u, v),
            // A quarter turn about the shared normal: history u (+Y) is sketch y, and
            // history v (+Z) is sketch -x.
            Self::Right => (-v, u),
        }
    }

    /// Two points 10 mm apart on a model-space line (mm), in this plane's sketch axes, or
    /// `None` when the line is not in the plane.
    pub(crate) fn axis_points(
        self,
        origin: [f64; 3],
        dir: [f64; 3],
    ) -> Option<((f64, f64), (f64, f64))> {
        // History (u, v, normal) components of a model vector, as `origin_plane` reads them.
        let history = |[x, y, z]: [f64; 3]| match self {
            Self::Front => (x, y, z),
            Self::Top => (x, -z, y),
            Self::Right => (y, z, x),
        };
        let (ou, ov, on) = history(origin);
        let (du, dv, dn) = history(dir);
        let length = du.hypot(dv);
        // Written so that a NaN anywhere leaves the line unplaced.
        let in_plane = on.abs() <= AXIS_TOLERANCE_MM
            && dn.abs() <= 1e-9
            && length > 1e-9
            && length.is_finite()
            && ou.is_finite()
            && ov.is_finite();
        if !in_plane {
            return None;
        }
        let (du, dv) = (10.0 * du / length, 10.0 * dv / length);
        Some((
            self.sketch_point(ou, ov),
            self.sketch_point(ou + du, ov + dv),
        ))
    }
}

/// The origin plane a sketch is on: XY, XZ or YZ, by name or as an explicit frame equal to one.
pub(crate) fn origin_plane(plane: Option<&Value>) -> Result<Plane, String> {
    let unsupported = || {
        "sketches off the origin planes (XY, XZ, and YZ) are not supported yet in SolidWorks output"
            .to_owned()
    };
    let named = |name: Option<&str>| match name {
        Some("XY") => Some(Plane::Front),
        Some("XZ") => Some(Plane::Top),
        Some("YZ") => Some(Plane::Right),
        _ => None,
    };
    let plane = plane.ok_or_else(unsupported)?;
    if text(plane, "type") == Some("origin") {
        return named(text(plane, "name")).ok_or_else(unsupported);
    }
    let frame = plane.get("plane").ok_or_else(unsupported)?;
    let is = |key: &str, expected: [f64; 3]| {
        frame
            .get(key)
            .and_then(Value::as_array)
            .filter(|values| values.len() == 3)
            .is_some_and(|values| {
                values.iter().zip(expected).all(|(value, expected)| {
                    value.as_f64().is_some_and(|v| (v - expected).abs() < 1e-12)
                })
            })
    };
    if !is("origin", [0.0; 3]) {
        return Err(unsupported());
    }
    // Each origin plane's axes, as the history mapper writes them.
    [
        ("XY", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ("XZ", [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ("YZ", [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    ]
    .into_iter()
    .find(|(_, x, y)| is("x_dir", *x) && is("y_dir", *y))
    .and_then(|(name, _, _)| named(Some(name)))
    .ok_or_else(unsupported)
}

/// A plain decimal VBA literal, with at most 12 decimal places.
pub(crate) fn decimal(value: f64) -> String {
    let text = format!("{value:.12}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" | "" => "0".to_owned(),
        text => text.to_owned(),
    }
}

/// A size the mapper wrote, in millimeters: a number with its unit, a parameter name, or
/// arithmetic on them.
pub(crate) fn quantity(
    value: &str,
    parameters: &BTreeMap<String, String>,
    depth: usize,
) -> Result<f64, String> {
    match expr::evaluate(value, parameters, depth)? {
        (mm, Dim::None | Dim::Length) => Ok(mm),
        _ => Err(format!(
            "the size {value:?} is not supported yet in SolidWorks output"
        )),
    }
}

/// Millimeters as a VBA literal in meters, the unit SolidWorks' API takes.
pub(crate) fn meters(mm: f64) -> Result<String, String> {
    if !mm.is_finite() || mm.abs() > MAX_SIZE_MM {
        return Err("sizes beyond 1000 km are not supported yet in SolidWorks output".to_owned());
    }
    let text = format!("{:.12}", mm / 1000.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Ok(match text {
        "-0" | "" => "0".to_owned(),
        text => text.to_owned(),
    })
}

/// VBA statements that set `variable` to `value`, in short pieces so no line nears VBA's
/// line length limit however long or unusual the name.
pub(crate) fn string_variable(variable: &str, value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    if chars.is_empty() {
        let _ = writeln!(out, "    {variable} = \"\"");
    }
    for (index, chunk) in pieces(&chars).into_iter().enumerate() {
        if index == 0 {
            let _ = write!(out, "    {variable} = ");
        } else {
            let _ = write!(out, "    {variable} = {variable} & ");
        }
        out.push_str(&quoted(chunk));
        out.push('\n');
    }
    out
}

/// `chars` cut into pieces of at most 32 characters whose VBA spelling also fits a line: VBA
/// takes 1023 characters a line, and a character outside printable ASCII takes many.
fn pieces(chars: &[char]) -> Vec<&[char]> {
    const MAX_SPELLED: usize = 900;
    let spelled = |c: char| match c {
        '"' => 2,
        ' '..='~' => 1,
        // `" & ChrW(65535) & "` for each UTF-16 unit.
        other => 19 * other.len_utf16(),
    };
    let mut out = Vec::new();
    let mut rest = chars;
    while !rest.is_empty() {
        let mut length = 0;
        let cut = rest
            .iter()
            .take(32)
            .take_while(|&&c| {
                length += spelled(c);
                length <= MAX_SPELLED
            })
            .count();
        let (piece, after) = rest.split_at(cut.max(1).min(rest.len()));
        out.push(piece);
        rest = after;
    }
    out
}

/// A VBA string expression for `chars`. Printable ASCII stays literal (quotes doubled); anything
/// else is spelled with `ChrW`, so no character can end the string or the line.
fn quoted(chars: &[char]) -> String {
    let mut out = String::from("\"");
    for &c in chars {
        match c {
            '"' => out.push_str("\"\""),
            ' '..='~' => out.push(c),
            other => {
                let mut units = [0u16; 2];
                for unit in other.encode_utf16(&mut units) {
                    let _ = write!(out, "\" & ChrW({unit}) & \"");
                }
            }
        }
    }
    out.push('"');
    out
}
