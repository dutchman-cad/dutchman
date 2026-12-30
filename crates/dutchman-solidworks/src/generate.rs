//! Turns mapped history rows into a SolidWorks VBA macro. Names and sizes are data: names only
//! ever appear inside VBA string literals, sizes only as plain decimal numbers.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use serde_json::Value;

/// More rows than this are refused before any macro text is built.
const MAX_ROWS: usize = 100_000;
/// Sketch entities written per VBA procedure, well under VBA's procedure size limit.
const ENTITIES_PER_SUB: usize = 200;
/// The largest size written, in millimeters (1000 km).
const MAX_SIZE_MM: f64 = 1e9;
/// How deep parameter names may refer to other parameters.
const MAX_PARAMETER_DEPTH: usize = 32;

/// Code every macro shares, after the module declarations: setup, the Front plane lookup and
/// the sketch helpers.
const PRELUDE: &str = r#"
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
const CUT_PRELUDE: &str = r#"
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
const EXTRUDE_ENDS_PRELUDE: &str = r#"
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
const CUT_ENDS_PRELUDE: &str = r#"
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
const PLANES_PRELUDE: &str = r#"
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
const REVOLVE_PRELUDE: &str = r#"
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

/// The optional helper procedures a macro's features call.
#[derive(Default)]
struct Helpers {
    cut: bool,
    extrude_ends: bool,
    cut_ends: bool,
    planes: bool,
}

/// A revolve's axis as its row gives it, before it is placed in the profile sketch.
#[derive(Clone, Debug)]
enum AxisSpec {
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
            _ => None,
        }
    }
}

fn vector(value: Option<&Value>) -> Option<[f64; 3]> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// The axis lines the macro's revolves turn about, numbered as the macro's `Axes` array.
#[derive(Default)]
struct AxisPlan {
    /// Per profile sketch id: the axes drawn in it, with their `Axes` index.
    by_sketch: HashMap<String, Vec<(usize, AxisSpec)>>,
    /// Per revolve row index: its `Axes` index and whether it is a line of the sketch.
    by_row: HashMap<usize, (usize, bool)>,
    count: usize,
}

impl AxisPlan {
    /// The axes of every revolve that is not suppressed. A sketch line shared by several
    /// revolves is one axis. Revolves whose axis cannot be read get none, and are refused when
    /// their row is written.
    fn new(rows: &[Value]) -> Self {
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
enum Extent {
    Line((f64, f64), (f64, f64)),
    Round((f64, f64), f64),
}

/// Whether the profile has curves strictly on both sides of the line through `a` and `b`
/// (sketch coordinates, mm). Arcs count as their whole circle, so this may refuse an arc that
/// only nears the axis.
fn crosses(profile: &[Extent], a: (f64, f64), b: (f64, f64)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length <= 0.0 || !length.is_finite() {
        return true;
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
    low < -AXIS_TOLERANCE_MM && high > AXIS_TOLERANCE_MM
}

/// How far a profile may reach past its axis, or an axis off its sketch plane, in mm.
const AXIS_TOLERANCE_MM: f64 = 1e-7;
/// How close to 360 degrees a revolve counts as a full turn.
const FULL_TURN_TOLERANCE_DEG: f64 = 1e-6;

/// The macro for a part's mapped rows, or why they cannot be written yet. Also returns notes for
/// the report: what the macro writes differently from the source.
pub(crate) fn macro_text(
    rows: &[Value],
    parameters: &BTreeMap<String, String>,
) -> Result<(String, Vec<(String, String)>), String> {
    if rows.len() > MAX_ROWS {
        return Err(format!(
            "{} history rows are more than the {MAX_ROWS} SolidWorks output supports yet",
            rows.len()
        ));
    }
    let mut names = BTreeSet::new();
    let mut made = HashMap::new();
    let mut procedures = Vec::new();
    let mut notes = Vec::new();
    let mut solid = false;
    let mut helpers = Helpers::default();
    let plan = AxisPlan::new(rows);
    // Per `Axes` index placed in its sketch: whether the profile lies on both sides of it.
    let mut placed = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        let name = text(row, "name").unwrap_or("unnamed");
        if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
            notes.push((
                name.to_owned(),
                "left out of the SolidWorks macro because it is suppressed".to_owned(),
            ));
            continue;
        }
        if !names.insert(name) {
            return Err(format!(
                "feature {name:?}: duplicate feature names are not supported yet in SolidWorks output"
            ));
        }
        let slot = procedures.len();
        let id = row.get("id").cloned().unwrap_or(Value::Null);
        let kind = text(row, "type").unwrap_or("unknown");
        let body = match kind {
            "sketch" => sketch(
                row,
                name,
                slot,
                plan.by_sketch
                    .get(&id.to_string())
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                &mut placed,
                &mut notes,
                &mut helpers,
            ),
            "extrude" => extrude(row, name, slot, &made, parameters, &mut solid, &mut helpers),
            "revolve" => revolve(
                row,
                name,
                slot,
                &made,
                plan.by_row.get(&index).copied(),
                &placed,
                &mut solid,
            ),
            other => Err(format!(
                "{other} features are not supported yet in SolidWorks output"
            )),
        }
        .map_err(|reason| format!("feature {name:?}: {reason}"))?;
        if kind == "sketch" {
            made.insert(id.to_string(), slot);
        }
        procedures.push(body);
    }
    if procedures.is_empty() {
        return Err("the part has no history to rebuild in SolidWorks".to_owned());
    }
    let mut out = String::new();
    out.push_str("' Dutchman SolidWorks rebuild macro. Run it from Tools > Macro > Run.\n");
    let _ = writeln!(
        out,
        "' It opens a new part and rebuilds {} features from the converted design's history.",
        procedures.len()
    );
    // VBA takes module declarations only before the first procedure.
    out.push_str("Option Explicit\n\nDim swApp As Object\nDim Part As Object\n");
    let _ = writeln!(
        out,
        "Dim Made(0 To {}) As Object",
        procedures.len().saturating_sub(1)
    );
    let revolves = plan.count > 0;
    if revolves {
        let _ = writeln!(out, "Dim Axes(0 To {}) As Object", plan.count - 1);
    }
    out.push_str(PRELUDE);
    for (used, prelude) in [
        (helpers.cut, CUT_PRELUDE),
        (helpers.extrude_ends, EXTRUDE_ENDS_PRELUDE),
        (helpers.cut_ends, CUT_ENDS_PRELUDE),
        (helpers.planes, PLANES_PRELUDE),
        (revolves, REVOLVE_PRELUDE),
    ] {
        if used {
            out.push_str(prelude);
        }
    }
    out.push_str("\nSub main()\n    StartPart\n");
    for index in 0..procedures.len() {
        let _ = writeln!(out, "    Feature{}", index + 1);
    }
    out.push_str("    FinishPart\nEnd Sub\n");
    for (index, body) in procedures.iter().enumerate() {
        let number = index + 1;
        let _ = write!(
            out,
            "\nPrivate Sub Feature{number}()\n    Dim Title As String\n"
        );
        for line in &body.head {
            out.push_str(line);
        }
        for chunk in 1..=body.helpers.len() {
            let _ = writeln!(out, "    Feature{number}Part{chunk}");
        }
        for line in &body.tail {
            out.push_str(line);
        }
        out.push_str("End Sub\n");
        for (chunk, lines) in body.helpers.iter().enumerate() {
            let _ = write!(out, "\nPrivate Sub Feature{number}Part{}()\n", chunk + 1);
            out.push_str(lines);
            out.push_str("End Sub\n");
        }
    }
    Ok((out, notes))
}

/// One feature's procedure: its first lines, helper procedures it calls in order (for long
/// sketches), then its last lines.
struct Procedure {
    head: Vec<String>,
    helpers: Vec<String>,
    tail: Vec<String>,
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn sketch(
    row: &Value,
    name: &str,
    slot: usize,
    axes: &[(usize, AxisSpec)],
    placed: &mut HashMap<usize, bool>,
    notes: &mut Vec<(String, String)>,
    helpers: &mut Helpers,
) -> Result<Procedure, String> {
    let plane = origin_plane(row.get("plane"))?;
    let geometry = row.get("sketch").ok_or("the sketch has no geometry")?;
    let points: Vec<(f64, f64)> = geometry
        .get("points")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|point| {
            let pos = point.get("pos").and_then(Value::as_array);
            let coordinate =
                |index: usize| pos.and_then(|pos| pos.get(index)).and_then(Value::as_f64);
            match (coordinate(0), coordinate(1)) {
                (Some(u), Some(v)) => Ok(plane.sketch_point(u, v)),
                _ => Err("a sketch point has no position".to_owned()),
            }
        })
        .collect::<Result<_, _>>()?;
    let at = |curve: &Value, key: &str| -> Result<(f64, f64), String> {
        curve
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| points.get(index))
            .copied()
            .ok_or_else(|| "a sketch curve refers to a point the sketch does not have".to_owned())
    };
    let point = |curve: &Value, key: &str| -> Result<(String, String), String> {
        let (u, v) = at(curve, key)?;
        Ok((meters(u)?, meters(v)?))
    };
    let mut lines = Vec::new();
    // The closed regions' curves, and the axes drawn so far (sketch coordinates, mm).
    let mut profile = Vec::new();
    let mut drawn = Vec::new();
    for curve in geometry
        .get("curves")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let construction = if curve.get("construction").and_then(Value::as_bool) == Some(true) {
            "True"
        } else {
            "False"
        };
        let axis = curve.get("id").and_then(|id| {
            axes.iter().find_map(|(slot, spec)| {
                matches!(spec, AxisSpec::Curve(curve) if curve == id).then_some(*slot)
            })
        });
        let line = match text(curve, "type").unwrap_or("unknown") {
            "line" => {
                let ((x1, y1), (x2, y2)) = (point(curve, "a")?, point(curve, "b")?);
                let ends = (at(curve, "a")?, at(curve, "b")?);
                if let Some(axis) = axis {
                    drawn.push((axis, ends.0, ends.1));
                    format!(
                        "    Set Axes({axis}) = AxisLine({x1}, {y1}, {x2}, {y2}, {construction})\n"
                    )
                } else {
                    if construction == "False" {
                        profile.push(Extent::Line(ends.0, ends.1));
                    }
                    format!("    AddLine {x1}, {y1}, {x2}, {y2}, {construction}\n")
                }
            }
            "circle" => {
                let (xc, yc) = point(curve, "c")?;
                let radius = curve
                    .get("r")
                    .and_then(Value::as_f64)
                    .ok_or("a sketch circle has no radius")?;
                if construction == "False" {
                    profile.push(Extent::Round(at(curve, "c")?, radius));
                }
                format!(
                    "    AddCircle {xc}, {yc}, {}, {construction}\n",
                    meters(radius)?
                )
            }
            "arc" => {
                let (center, start, end) =
                    (point(curve, "c")?, point(curve, "a")?, point(curve, "b")?);
                if construction == "False" {
                    profile.push(Extent::Round(at(curve, "c")?, radius_mm(curve, &points)?));
                }
                if start == end {
                    // A closed arc is the whole circle through its start point.
                    let radius = radius_mm(curve, &points)?;
                    format!(
                        "    AddCircle {}, {}, {}, {construction}\n",
                        center.0,
                        center.1,
                        meters(radius)?
                    )
                } else {
                    format!(
                        "    AddArc {}, {}, {}, {}, {}, {}, {construction}\n",
                        center.0, center.1, start.0, start.1, end.0, end.1
                    )
                }
            }
            other => {
                return Err(format!(
                    "{other} sketch curves are not supported yet in SolidWorks output"
                ));
            }
        };
        lines.push(line);
    }
    // Axes given as model lines are drawn as construction lines, when they lie in the plane.
    for (axis, spec) in axes {
        let AxisSpec::Line { origin, dir } = spec else {
            continue;
        };
        let Some((a, b)) = plane.axis_points(*origin, *dir) else {
            continue;
        };
        let ((x1, y1), (x2, y2)) = ((meters(a.0)?, meters(a.1)?), (meters(b.0)?, meters(b.1)?));
        lines.push(format!(
            "    Set Axes({axis}) = AxisLine({x1}, {y1}, {x2}, {y2}, True)\n"
        ));
        drawn.push((*axis, a, b));
    }
    for (axis, a, b) in drawn {
        placed.insert(axis, crosses(&profile, a, b));
    }
    if geometry
        .get("constraints")
        .and_then(Value::as_array)
        .is_some_and(|constraints| !constraints.is_empty())
    {
        notes.push((
            name.to_owned(),
            "the SolidWorks macro draws this sketch without its constraints or dimensions"
                .to_owned(),
        ));
    }
    let mut head = vec![match plane {
        Plane::Front => "    OpenSketch\n".to_owned(),
        Plane::Top => "    OpenSketchOn 2\n".to_owned(),
        Plane::Right => "    OpenSketchOn 3\n".to_owned(),
    }];
    helpers.planes |= plane != Plane::Front;
    let mut helpers = Vec::new();
    if lines.len() <= ENTITIES_PER_SUB {
        head.extend(lines);
    } else {
        helpers.extend(lines.chunks(ENTITIES_PER_SUB).map(<[String]>::concat));
    }
    let tail = vec![
        string_variable("Title", name),
        format!("    Set Made({slot}) = CloseSketch(Title)\n"),
    ];
    Ok(Procedure {
        head,
        helpers,
        tail,
    })
}

fn radius_mm(curve: &Value, points: &[(f64, f64)]) -> Result<f64, String> {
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
enum Plane {
    /// XY, normal +Z; its sketch axes are +X and +Y.
    Front,
    /// XZ, normal +Y; its sketch axes are +X and -Z, as the history's XZ plane.
    Top,
    /// YZ, normal +X; its sketch axes are -Z and +Y, where the history's are +Y and +Z.
    Right,
}

impl Plane {
    /// A point of the history's sketch, in this plane's sketch axes.
    fn sketch_point(self, u: f64, v: f64) -> (f64, f64) {
        match self {
            Self::Front | Self::Top => (u, v),
            // A quarter turn about the shared normal: history u (+Y) is sketch y, and
            // history v (+Z) is sketch -x.
            Self::Right => (-v, u),
        }
    }

    /// Two points 10 mm apart on a model-space line (mm), in this plane's sketch axes, or
    /// `None` when the line is not in the plane.
    fn axis_points(self, origin: [f64; 3], dir: [f64; 3]) -> Option<((f64, f64), (f64, f64))> {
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
fn origin_plane(plane: Option<&Value>) -> Result<Plane, String> {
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

fn extrude(
    row: &Value,
    name: &str,
    slot: usize,
    made: &HashMap<String, usize>,
    parameters: &BTreeMap<String, String>,
    solid: &mut bool,
    helpers: &mut Helpers,
) -> Result<Procedure, String> {
    let unsupported = |what: &str| format!("{what} are not supported yet in SolidWorks output");
    let sketch = row
        .get("sketch")
        .map(Value::to_string)
        .and_then(|id| made.get(&id))
        .ok_or("the extrusion's sketch is not in the rebuilt history")?;
    match row.get("profiles") {
        None => {}
        Some(profiles) if text(profiles, "type") == Some("all") => {}
        Some(_) => return Err(unsupported("extrusions of selected sketch regions")),
    }
    let cut = text(row, "operation") == Some("cut");
    let merge = match text(row, "operation").unwrap_or("unknown") {
        "join" => "True",
        "new_body" if !*solid => "False",
        "new_body" => return Err(unsupported("extrusions that start a second body")),
        "cut" if *solid => "False",
        "cut" => return Err(unsupported("cut extrusions before a solid")),
        "intersect" => return Err(unsupported("intersecting extrusions")),
        other => return Err(unsupported(&format!("{other} extrusions"))),
    };
    let extent = row
        .get("extent")
        .and_then(Value::as_object)
        .ok_or("the extrusion has no extent")?;
    if let Some(key) = extent.keys().find(|key| {
        !matches!(
            key.as_str(),
            "direction" | "distance" | "distance2" | "through_all" | "convention"
        )
    }) {
        let what = match key.as_str() {
            "taper" | "taper2" => "tapered extrusions",
            "start_offset" | "from" => "extrusions that start off the sketch plane",
            "to" | "to_offset" => "extrusions up to a face or plane",
            _ => "these extrusion extents",
        };
        return Err(unsupported(what));
    }
    let direction = extent.get("direction").and_then(Value::as_str);
    let symmetric = direction == Some("symmetric");
    let convention = extent.get("convention").and_then(Value::as_str);
    if symmetric && convention != Some("total_distance") {
        return Err(unsupported(
            "symmetric extrusions not measured by their total distance",
        ));
    }
    if !symmetric && extent.contains_key("convention") {
        return Err(unsupported("these extrusion extents"));
    }
    let reverse = match direction {
        None | Some("positive" | "symmetric") => "False",
        Some("negative") => "True",
        Some(other) => return Err(unsupported(&format!("{other} extrusion directions"))),
    };
    let through_all = extent.get("through_all").and_then(Value::as_bool) == Some(true);
    if through_all && !cut {
        return Err(unsupported("through-all boss extrusions"));
    }
    let positive_depth = |key: &str, what: &str| -> Result<String, String> {
        let distance = extent
            .get(key)
            .and_then(Value::as_str)
            .ok_or("the extrusion has no distance")?;
        let depth = quantity(distance, parameters, 0)?;
        if depth <= 0.0 {
            return Err(unsupported(what));
        }
        meters(depth)
    };
    // End conditions as the macro's helpers take them: 0 blind, 1 through all, 6 mid plane,
    // and -1 for no second direction.
    let (end1, depth1) = if through_all {
        ("1", "0".to_owned())
    } else {
        let depth = positive_depth("distance", "extrusions without a positive depth")?;
        (if symmetric { "6" } else { "0" }, depth)
    };
    let (end1, end2, depth2) = match (extent.contains_key("distance2"), symmetric, through_all) {
        (true, true, _) => return Err(unsupported("symmetric extrusions with a second distance")),
        (true, false, _) if direction == Some("negative") => {
            return Err(unsupported(
                "two-sided extrusions whose first side runs against the sketch normal",
            ))
        }
        (true, false, _) => (
            end1,
            "0",
            positive_depth(
                "distance2",
                "two-sided extrusions without a positive second depth",
            )?,
        ),
        // Through all both ways; the API's mid plane end takes a depth.
        (false, true, true) => ("1", "1", "0".to_owned()),
        (false, _, _) => (end1, "-1", "0".to_owned()),
    };
    let call = match (cut, end1 == "0" && end2 == "-1") {
        (true, true) => {
            helpers.cut = true;
            format!("Cut(Made({sketch}), Title, {depth1}, {reverse})")
        }
        (false, true) => format!("Extrude(Made({sketch}), Title, {depth1}, {reverse}, {merge})"),
        (true, false) => {
            helpers.cut_ends = true;
            format!("CutEnds(Made({sketch}), Title, {end1}, {depth1}, {end2}, {depth2}, {reverse})")
        }
        (false, false) => {
            helpers.extrude_ends = true;
            format!(
                "ExtrudeEnds(Made({sketch}), Title, {end1}, {depth1}, {end2}, {depth2}, {reverse}, {merge})"
            )
        }
    };
    *solid = true;
    Ok(Procedure {
        head: Vec::new(),
        helpers: Vec::new(),
        tail: vec![
            string_variable("Title", name),
            format!("    Set Made({slot}) = {call}\n"),
        ],
    })
}

/// A revolve of a whole sketch, turned a full turn or symmetrically about the sketch plane: the
/// two forms whose result does not depend on which way the axis points.
fn revolve(
    row: &Value,
    name: &str,
    slot: usize,
    made: &HashMap<String, usize>,
    axis: Option<(usize, bool)>,
    placed: &HashMap<usize, bool>,
    solid: &mut bool,
) -> Result<Procedure, String> {
    let unsupported = |what: &str| format!("{what} are not supported yet in SolidWorks output");
    if let Some(object) = row.as_object() {
        if let Some(key) = object.keys().find(|key| {
            !matches!(
                key.as_str(),
                "id" | "name"
                    | "type"
                    | "suppressed"
                    | "sketch"
                    | "profiles"
                    | "axis"
                    | "angle"
                    | "operation"
                    | "convention"
                    | "symmetric"
                    | "body_names"
            )
        }) {
            let what = match key.as_str() {
                "curves" => "revolves of open sketch curves",
                "_face_side" => "revolves of a face",
                _ => "these revolve settings",
            };
            return Err(unsupported(what));
        }
    }
    let sketch = row
        .get("sketch")
        .map(Value::to_string)
        .and_then(|id| made.get(&id))
        .ok_or("the revolve's sketch is not in the rebuilt history")?;
    match row.get("profiles") {
        None | Some(Value::Null) => {}
        Some(profiles) if text(profiles, "type") == Some("all") => {}
        Some(_) => return Err(unsupported("revolves of selected sketch regions")),
    }
    if text(row, "convention") != Some("sketch_normal") {
        return Err(unsupported("these revolve angle conventions"));
    }
    let (axis, is_curve) = axis.ok_or_else(|| unsupported("these revolve axes"))?;
    match placed.get(&axis) {
        None if is_curve => {
            return Err(unsupported(
                "revolves about a curve that is not a line of their sketch",
            ))
        }
        None => return Err(unsupported("revolves about an axis off their sketch plane")),
        Some(true) => return Err(unsupported("revolves whose profile crosses the axis")),
        Some(false) => {}
    }
    let cut = text(row, "operation") == Some("cut");
    let merge = match text(row, "operation").unwrap_or("unknown") {
        "join" => "True",
        "new_body" if !*solid => "False",
        "new_body" => return Err(unsupported("revolves that start a second body")),
        "cut" if *solid => "False",
        "cut" => return Err(unsupported("cut revolves before a solid")),
        "intersect" => return Err(unsupported("intersecting revolves")),
        other => return Err(unsupported(&format!("{other} revolves"))),
    };
    let degrees = text(row, "angle")
        .and_then(|angle| angle.trim().strip_suffix("deg"))
        .and_then(|number| number.trim().parse::<f64>().ok())
        .filter(|degrees| degrees.is_finite())
        .ok_or_else(|| unsupported("revolve angles set by a parameter"))?;
    let full = (degrees - 360.0).abs() <= FULL_TURN_TOLERANCE_DEG;
    let symmetric = row.get("symmetric").and_then(Value::as_bool) == Some(true);
    // End conditions as the macro's helper takes them: 0 one way, 6 mid plane.
    let (end, degrees) = match (symmetric, full) {
        (_, true) => ("0", "360".to_owned()),
        (true, false) if degrees > 0.0 && degrees < 360.0 => ("6", decimal(degrees)),
        (true, false) if degrees > 0.0 => {
            return Err(unsupported("symmetric revolves beyond a full turn"))
        }
        (true, false) => return Err(unsupported("revolves without a positive angle")),
        (false, false) => return Err(unsupported("one-sided revolves of less than a full turn")),
    };
    let is_cut = if cut { "True" } else { "False" };
    *solid = true;
    Ok(Procedure {
        head: Vec::new(),
        helpers: Vec::new(),
        tail: vec![
            string_variable("Title", name),
            format!(
                "    Set Made({slot}) = Revolve(Made({sketch}), Axes({axis}), Title, {end}, {degrees}, {is_cut}, {merge})\n"
            ),
        ],
    })
}

/// A plain decimal VBA literal, with at most 12 decimal places.
fn decimal(value: f64) -> String {
    let text = format!("{value:.12}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" | "" => "0".to_owned(),
        text => text.to_owned(),
    }
}

/// A size the mapper wrote, in millimeters. Mirrors the FreeCAD macro's reading: a leading minus
/// negates, a parameter name is its solved value, and one `/` divides.
pub(crate) fn quantity(
    value: &str,
    parameters: &BTreeMap<String, String>,
    depth: usize,
) -> Result<f64, String> {
    if depth > MAX_PARAMETER_DEPTH {
        return Err("parameters that refer to each other this deeply are not supported yet in SolidWorks output".to_owned());
    }
    // The mapper takes the size of a parameter that holds a negative number.
    if let Some(inner) = value
        .trim()
        .strip_prefix("abs(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return Ok(quantity(inner, parameters, depth + 1)?.abs());
    }
    let text = value.trim().trim_matches(|c| c == '(' || c == ')').trim();
    let (sign, name) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest.trim()),
        None => (1.0, text),
    };
    let name = name.trim_matches(|c| c == '(' || c == ')').trim();
    if let Some(solved) = parameters.get(name) {
        return Ok(sign * quantity(solved, parameters, depth + 1)?);
    }
    if let Some((first, second)) = value.split_once('/') {
        let divisor = quantity(second, parameters, depth + 1)?;
        if divisor == 0.0 {
            return Err(format!("the size {value:?} divides by zero"));
        }
        return Ok(quantity(first, parameters, depth + 1)? / divisor);
    }
    let split = name
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(name.len());
    let (number, unit) = name.split_at(split);
    let number: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("the size {value:?} is not supported yet in SolidWorks output"))?;
    let scale = match unit.trim() {
        "" | "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" => 25.4,
        _ => {
            return Err(format!(
                "the size {value:?} is not supported yet in SolidWorks output"
            ));
        }
    };
    let mm = sign * number * scale;
    if mm.is_finite() {
        Ok(mm)
    } else {
        Err(format!(
            "the size {value:?} is not supported yet in SolidWorks output"
        ))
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
    for (index, chunk) in chars.chunks(32).enumerate() {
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
