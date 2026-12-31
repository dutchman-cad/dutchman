//! Sketch constraints as SolidWorks relations and dimensions, and parameters as global
//! variables. A relation or dimension that SolidWorks refuses, or that moves the sketch, is
//! taken back and counted; it never stops the macro.
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use dutchman_solidcraft::saved::SavedParameter;
use serde_json::Value;

use crate::expr::{self, Dim};
use crate::generate::{decimal, meters, quantity, string_variable, text, Plane};
use crate::planes::{model_point, SketchPlane};

/// The design's parameters as the macro's global variables.
#[derive(Default)]
pub(crate) struct Equations {
    /// The global variables' names.
    defined: BTreeSet<String>,
    /// The macro statements that define them, each after the ones it names.
    pub(crate) statements: Vec<String>,
    /// Model parameters (a dimension's own), by name: their expressions and what they measure.
    model: BTreeMap<String, (String, Dim)>,
}

fn dimension_of(unit: &str) -> Dim {
    match unit.trim() {
        "mm" | "cm" | "m" | "in" => Dim::Length,
        "deg" | "rad" => Dim::Angle,
        _ => Dim::None,
    }
}

/// A name that can stand in a quoted equation term.
fn quotable(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.chars().any(|c| c == '"' || c.is_control())
}

impl Equations {
    pub(crate) fn new(parameters: &[SavedParameter], values: &BTreeMap<String, String>) -> Self {
        let mut equations = Self::default();
        let mut user: BTreeMap<&str, &SavedParameter> = BTreeMap::new();
        for parameter in parameters.iter().take(10_000) {
            if parameter.model {
                equations.model.insert(
                    parameter.name.clone(),
                    (parameter.expression.clone(), dimension_of(&parameter.unit)),
                );
            } else if quotable(&parameter.name) {
                user.insert(&parameter.name, parameter);
            }
        }
        // Define each after the ones it names; one that stays unreadable or in a cycle is
        // written as its value.
        let mut waiting: Vec<&SavedParameter> = user.values().copied().collect();
        let mut forced = false;
        while !waiting.is_empty() {
            let before = waiting.len();
            waiting.retain(|parameter| {
                let want = dimension_of(&parameter.unit);
                let written = expr::parse(&parameter.expression)
                    .ok()
                    .and_then(|node| expr::equation(&node, want, &equations.defined, values));
                let written = written.or_else(|| {
                    let value = parameter.value.filter(|v| v.is_finite() && forced)?;
                    let suffix = match want {
                        Dim::None => "",
                        Dim::Length => "mm",
                        Dim::Angle => "deg",
                    };
                    Some(format!("{}{suffix}", decimal(value)))
                });
                let Some(written) = written else {
                    return true;
                };
                let mut statement =
                    string_variable("Rhs", &format!("\"{}\" = {written}", parameter.name));
                statement.push_str("    AddGlobal Rhs\n");
                equations.statements.push(statement);
                equations.defined.insert(parameter.name.clone());
                false
            });
            if waiting.len() == before {
                if forced {
                    break;
                }
                forced = true;
            }
        }
        equations
    }

    /// The equation side that drives a value written as `expression` in the design, when it
    /// names a global variable.
    pub(crate) fn link(
        &self,
        expression: &str,
        want: Dim,
        values: &BTreeMap<String, String>,
    ) -> Option<String> {
        if self.defined.contains(expression) {
            return Some(format!("\"{expression}\""));
        }
        let (expression, want) = match self.model.get(expression) {
            Some((expression, own)) => (expression.as_str(), *own),
            None => (expression, want),
        };
        let node = expr::parse(expression).ok()?;
        let mut named = BTreeSet::new();
        expr::names(&node, &mut named);
        if named.is_empty() {
            return None;
        }
        expr::equation(&node, want, &self.defined, values)
    }
}

/// One curve of a sketch as relations see it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drawn {
    /// Its end points and center, by point index.
    pub(crate) start: Option<usize>,
    pub(crate) end: Option<usize>,
    pub(crate) center: Option<usize>,
}

/// What relations add to a sketch's procedure.
pub(crate) struct Relations {
    /// Statements run once, before any curve is drawn.
    pub(crate) head: Vec<String>,
    /// Statements run after the curves.
    pub(crate) lines: Vec<String>,
    /// Constraints not written.
    pub(crate) skipped: usize,
}

struct Plan<'a> {
    curves: &'a [Option<Drawn>],
    points: &'a [(f64, f64)],
    plane: SketchPlane,
    values: &'a BTreeMap<String, String>,
    equations: &'a Equations,
    /// Points the sketch has a handle for.
    held: HashMap<usize, bool>,
    lines: Vec<String>,
}

impl Plan<'_> {
    fn index(constraint: &Value, key: &str) -> Option<usize> {
        usize::try_from(constraint.get(key)?.as_u64()?).ok()
    }

    fn curve(&self, constraint: &Value, key: &str) -> Option<(usize, Drawn)> {
        let index = Self::index(constraint, key)?;
        Some((index, (*self.curves.get(index)?)?))
    }

    fn segment(&self, constraint: &Value, key: &str) -> Option<String> {
        Some(format!("Segs({})", self.curve(constraint, key)?.0))
    }

    /// A handle for a point, drawing it first when no curve has it.
    fn point(&mut self, index: usize) -> Option<String> {
        if let Entry::Vacant(held) = self.held.entry(index) {
            let position = *self.points.get(index)?;
            let arguments = self.plane.arguments(position).ok()?;
            let call = match self.plane {
                SketchPlane::Origin(_) => {
                    format!("Part.SketchManager.CreatePoint({arguments}, 0)")
                }
                SketchPlane::Made(_) => format!("PointAt({arguments})"),
            };
            self.lines.push(format!("    Set Pts({index}) = {call}\n"));
            held.insert(false);
        }
        Some(format!("Pts({index})"))
    }

    fn of_point(&mut self, constraint: &Value, key: &str) -> Option<String> {
        let index = Self::index(constraint, key)?;
        self.point(index)
    }

    /// The relation for a constraint without a value.
    fn relation(&mut self, kind: &str, c: &Value) -> Option<(&'static str, [String; 3])> {
        let nothing = || "Nothing".to_owned();
        // On the Right plane the sketch's axes are a quarter turn from the history's, and a
        // made plane's are SolidWorks' own choice.
        let plane = self.plane;
        let upright = |horizontal: bool| match plane {
            SketchPlane::Origin(Plane::Front | Plane::Top) => Some(horizontal),
            SketchPlane::Origin(Plane::Right) => Some(!horizontal),
            SketchPlane::Made(_) => None,
        };
        Some(match kind {
            "horizontal" | "vertical" => {
                let kind = if upright(kind == "horizontal")? {
                    "sgHORIZONTAL2D"
                } else {
                    "sgVERTICAL2D"
                };
                (kind, [self.segment(c, "l")?, nothing(), nothing()])
            }
            "horizontal_points" | "vertical_points" => {
                let kind = if upright(kind == "horizontal_points")? {
                    "sgHORIZONTALPOINTS2D"
                } else {
                    "sgVERTICALPOINTS2D"
                };
                (
                    kind,
                    [self.of_point(c, "p")?, self.of_point(c, "q")?, nothing()],
                )
            }
            "coincident" => (
                "sgCOINCIDENT",
                [self.of_point(c, "p")?, self.of_point(c, "q")?, nothing()],
            ),
            "point_on_curve" => (
                "sgCOINCIDENT",
                [self.of_point(c, "p")?, self.segment(c, "c")?, nothing()],
            ),
            "midpoint" => (
                "sgATMIDDLE",
                [self.of_point(c, "p")?, self.segment(c, "l")?, nothing()],
            ),
            "symmetric" => (
                "sgSYMMETRIC",
                [
                    self.of_point(c, "p")?,
                    self.of_point(c, "q")?,
                    self.segment(c, "l")?,
                ],
            ),
            "symmetric_lines" => (
                "sgSYMMETRIC",
                [
                    self.segment(c, "a")?,
                    self.segment(c, "b")?,
                    self.segment(c, "l")?,
                ],
            ),
            "fix" => ("sgFIXED", [self.of_point(c, "p")?, nothing(), nothing()]),
            _ => {
                let kind = match kind {
                    "parallel" => "sgPARALLEL",
                    "perpendicular" => "sgPERPENDICULAR",
                    "tangent" => "sgTANGENT",
                    "equal" | "pattern_radius" => "sgSAMELENGTH",
                    "concentric" => "sgCONCENTRIC",
                    "collinear" => "sgCOLINEAR",
                    _ => return None,
                };
                (
                    kind,
                    [self.segment(c, "a")?, self.segment(c, "b")?, nothing()],
                )
            }
        })
    }

    /// The dimension for a constraint with a value: its form, what it measures, where its
    /// text goes, and its value in SolidWorks' units.
    fn dimension(&mut self, kind: &str, c: &Value) -> Option<String> {
        let value = c.get("value")?.as_f64().filter(|v| v.is_finite())?;
        let at = |plan: &Self, index: usize| plan.points.get(index).copied();
        let ends = |plan: &Self, drawn: Drawn| -> Option<((f64, f64), (f64, f64))> {
            Some((at(plan, drawn.start?)?, at(plan, drawn.end?)?))
        };
        let mut form = 0;
        let mut angle = false;
        let nothing = "Nothing".to_owned();
        let (a, b, from, to) = match kind {
            "length" => {
                let (index, drawn) = self.curve(c, "l")?;
                let (from, to) = ends(self, drawn)?;
                (format!("Segs({index})"), nothing, from, to)
            }
            "radius" | "diameter" => {
                let (index, drawn) = self.curve(c, "c")?;
                let center = at(self, drawn.center?)?;
                let to = (center.0 + value, center.1 + value);
                (format!("Segs({index})"), nothing, center, to)
            }
            "distance" | "distance_x" | "distance_y" => {
                let (p, q) = (Self::index(c, "p")?, Self::index(c, "q")?);
                let (from, to) = (at(self, p)?, at(self, q)?);
                if kind != "distance" {
                    let horizontal = kind == "distance_x";
                    form = match self.plane {
                        SketchPlane::Origin(Plane::Front | Plane::Top) => {
                            if horizontal {
                                1
                            } else {
                                2
                            }
                        }
                        SketchPlane::Origin(Plane::Right) => {
                            if horizontal {
                                2
                            } else {
                                1
                            }
                        }
                        SketchPlane::Made(_) => return None,
                    };
                }
                (self.point(p)?, self.point(q)?, from, to)
            }
            "point_line_distance" => {
                let p = Self::index(c, "p")?;
                let (index, drawn) = self.curve(c, "l")?;
                let from = at(self, p)?;
                let (start, _) = ends(self, drawn)?;
                (self.point(p)?, format!("Segs({index})"), from, start)
            }
            "angle" => {
                angle = true;
                let (first, a) = self.curve(c, "a")?;
                let (second, b) = self.curve(c, "b")?;
                let (from, _) = ends(self, a)?;
                let (_, to) = ends(self, b)?;
                (
                    format!("Segs({first})"),
                    format!("Segs({second})"),
                    from,
                    to,
                )
            }
            _ => return None,
        };
        // Aside of the middle of what is measured, so an aligned distance stays aligned.
        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        let text_at = (
            middle.0 - (to.1 - from.1) * 0.2,
            middle.1 + (to.0 - from.0) * 0.2,
        );
        let position = model_point(self.plane.world(text_at)).ok()?;
        let (value, other) = if angle {
            (value.abs(), std::f64::consts::PI - value.abs())
        } else {
            let other = match kind {
                "radius" => value * 2.0,
                "diameter" => value / 2.0,
                _ => value,
            };
            (value.abs() / 1000.0, other.abs() / 1000.0)
        };
        let want = if angle { Dim::Angle } else { Dim::Length };
        let link = match (text(c, "param"), text(c, "half_of")) {
            (Some(name), _) => self.equations.link(name, want, self.values),
            (None, Some(name)) => self
                .equations
                .link(name, want, self.values)
                .map(|side| format!("({side}) / 2")),
            (None, None) => None,
        };
        let mut statement = string_variable("Rhs", link.as_deref().unwrap_or(""));
        statement.push_str(&format!(
            "    SizeSketch {form}, {a}, {b}, {position}, {}, {}, Rhs\n",
            decimal(value),
            decimal(other)
        ));
        Some(statement)
    }
}

/// The relations and dimensions of a sketch whose curves are `curves` and points `points`.
pub(crate) fn write(
    constraints: &[Value],
    curves: &[Option<Drawn>],
    points: &[(f64, f64)],
    fixed: &[bool],
    plane: SketchPlane,
    values: &BTreeMap<String, String>,
    equations: &Equations,
) -> Result<Relations, String> {
    let mut plan = Plan {
        curves,
        points,
        plane,
        values,
        equations,
        held: HashMap::new(),
        lines: Vec::new(),
    };
    let mut relations = Vec::new();
    // Curves that share a point in the history share one in SolidWorks.
    for (index, drawn) in curves.iter().enumerate() {
        let Some(drawn) = drawn else { continue };
        for (point, getter) in [
            (drawn.start, "GetStartPoint2"),
            (drawn.end, "GetEndPoint2"),
            (drawn.center, "GetCenterPoint2"),
        ] {
            let Some(point) = point else { continue };
            let handle = format!("Segs({index}).{getter}");
            if plan.held.insert(point, true).is_some() {
                relations.push(format!(
                    "    Relate \"sgMERGEPOINTS\", Pts({point}), {handle}, Nothing\n"
                ));
            } else {
                plan.lines
                    .push(format!("    Set Pts({point}) = {handle}\n"));
            }
        }
    }
    let mut dimensions = Vec::new();
    let mut skipped = 0;
    for constraint in constraints {
        // A driven dimension only reports a size.
        if constraint.get("driven").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = text(constraint, "type").unwrap_or("unknown");
        if constraint.get("value").is_some() {
            match plan.dimension(kind, constraint) {
                Some(statement) => dimensions.push(statement),
                None => skipped += 1,
            }
        } else {
            match plan.relation(kind, constraint) {
                Some((kind, [a, b, c])) => {
                    relations.push(format!("    Relate \"{kind}\", {a}, {b}, {c}\n"));
                }
                None => skipped += 1,
            }
        }
    }
    for (index, fixed) in fixed.iter().enumerate() {
        if *fixed && plan.held.get(&index) == Some(&false) {
            relations.push(format!(
                "    Relate \"sgFIXED\", Pts({index}), Nothing, Nothing\n"
            ));
        }
    }
    let mut lines = std::mem::take(&mut plan.lines);
    lines.push("    StartRelations\n".to_owned());
    lines.extend(relations);
    lines.extend(dimensions);
    lines.push("    EndRelations\n".to_owned());
    let head = vec![
        format!("    ReDim Segs(0 To {})\n", curves.len().saturating_sub(1)),
        format!("    ReDim Pts(0 To {})\n", points.len().saturating_sub(1)),
    ];
    Ok(Relations {
        head,
        lines,
        skipped,
    })
}

/// A blind extrusion's depth, in meters, and the link to its expression.
pub(crate) fn depth_link(
    expression: &str,
    equations: &Equations,
    values: &BTreeMap<String, String>,
) -> Option<String> {
    let millimeters = quantity(expression, values, 0).ok()?;
    meters(millimeters).ok()?;
    equations.link(expression, Dim::Length, values)
}

/// Global variables and links to them, through the public `IEquationMgr::Add2`.
pub(crate) const EQUATIONS_PRELUDE: &str = r#"
Private Sub AddGlobal(ByVal Equation As String)
    Dim Manager As Object
    Set Manager = Part.GetEquationMgr()
    If Manager.Add2(Manager.GetCount(), Equation, True) < 0 Then Dropped = Dropped + 1
End Sub

' Links a feature's first dimension (an extrusion's depth) to its expression.
Private Sub LinkDepth(ByVal Feat As Object, ByVal Link As String)
    Dim Shown As Object
    Set Shown = Feat.GetFirstDisplayDimension()
    If Shown Is Nothing Then
        Dropped = Dropped + 1
        Exit Sub
    End If
    AddGlobal Chr(34) & Shown.GetDimension2(0).FullName & Chr(34) & " = " & Link
End Sub
"#;

/// Relations through `IModelDoc2::SketchAddConstraints` and dimensions through
/// `IModelDoc2::AddDimension2`.
pub(crate) const PRELUDE: &str = r#"
Private Function LineSeg(ByVal X1 As Double, ByVal Y1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Construction As Boolean) As Object
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateLine(X1, Y1, 0, X2, Y2, 0)
    Placed Seg, Construction
    Set LineSeg = Seg
End Function

Private Function CircleSeg(ByVal XC As Double, ByVal YC As Double, ByVal R As Double, ByVal Construction As Boolean) As Object
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateCircleByRadius(XC, YC, 0, R)
    Placed Seg, Construction
    Set CircleSeg = Seg
End Function

Private Function ArcSeg(ByVal XC As Double, ByVal YC As Double, ByVal X1 As Double, ByVal Y1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Construction As Boolean) As Object
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateArc(XC, YC, 0, X1, Y1, 0, X2, Y2, 0, 1)
    Placed Seg, Construction
    Set ArcSeg = Seg
End Function

' Where the points are before any relation: the design's own positions.
Private Sub StartRelations()
    Part.SketchManager.AddToDB = False
    InputDims = swApp.GetUserPreferenceToggle(10)
    swApp.SetUserPreferenceToggle 10, False
    ReDim WantX(0 To UBound(Pts))
    ReDim WantY(0 To UBound(Pts))
    On Error Resume Next
    Dim I As Long
    For I = 0 To UBound(Pts)
        WantX(I) = Pts(I).X
        WantY(I) = Pts(I).Y
    Next I
End Sub

Private Function Moved() As Boolean
    On Error Resume Next
    Dim I As Long
    Dim X As Double
    Dim Y As Double
    For I = 0 To UBound(Pts)
        X = WantX(I)
        Y = WantY(I)
        X = Pts(I).X
        Y = Pts(I).Y
        If Abs(X - WantX(I)) + Abs(Y - WantY(I)) > 0.000001 Then Moved = True
    Next I
End Function

Private Sub EndRelations()
    Part.ClearSelection2 True
    swApp.SetUserPreferenceToggle 10, InputDims
    Part.SketchManager.AddToDB = True
End Sub

' A relation between sketch entities. One that is refused, or that moves the sketch, is
' undone and counted. Unverified: that one EditUndo2 takes back one relation.
Private Sub Relate(ByVal Kind As String, ByVal A As Object, ByVal B As Object, ByVal C As Object)
    On Error Resume Next
    Part.ClearSelection2 True
    Dim Ok As Boolean
    Ok = A.Select4(False, Nothing)
    If Not B Is Nothing Then Ok = B.Select4(True, Nothing) And Ok
    If Not C Is Nothing Then Ok = C.Select4(True, Nothing) And Ok
    If Ok Then
        Err.Clear
        Part.SketchAddConstraints Kind
        If Err.Number <> 0 Then
            Dropped = Dropped + 1
        ElseIf Moved() Then
            Part.ClearSelection2 True
            Part.EditUndo2 1
            Dropped = Dropped + 1
        End If
    Else
        Dropped = Dropped + 1
    End If
    Part.ClearSelection2 True
End Sub

' A dimension (Form 1 horizontal, 2 vertical, 0 as placed) set to the value it has in the
' design: Value, or Other when SolidWorks measures the other form, such as a diameter for a
' radius. Link drives it from the global variables.
Private Sub SizeSketch(ByVal Form As Long, ByVal A As Object, ByVal B As Object, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Value As Double, ByVal Other As Double, ByVal Link As String)
    On Error Resume Next
    Part.ClearSelection2 True
    Dim Ok As Boolean
    Ok = A.Select4(False, Nothing)
    If Not B Is Nothing Then Ok = B.Select4(True, Nothing) And Ok
    Dim Shown As Object
    If Ok Then
        If Form = 1 Then
            Set Shown = Part.AddHorizontalDimension2(X, Y, Z)
        ElseIf Form = 2 Then
            Set Shown = Part.AddVerticalDimension2(X, Y, Z)
        Else
            Set Shown = Part.AddDimension2(X, Y, Z)
        End If
    End If
    If Shown Is Nothing Then
        Dropped = Dropped + 1
        Exit Sub
    End If
    Dim Size As Object
    Set Size = Shown.GetDimension2(0)
    Dim Chosen As Double
    Chosen = Value
    If Abs(Size.SystemValue - Other) < Abs(Size.SystemValue - Value) Then Chosen = Other
    Size.SystemValue = Chosen
    If Moved() Then
        ' The dimension and its value are one or two steps back.
        Dim Undone As Long
        For Undone = 1 To 2
            Part.ClearSelection2 True
            Part.EditUndo2 1
            If Not Moved() Then Exit For
        Next Undone
        Dropped = Dropped + 1
        Exit Sub
    End If
    If Link = "" Then Exit Sub
    Dim Side As String
    If Abs(Chosen - Value) <= 0.000000001 Then
        Side = Link
    ElseIf Abs(Chosen - 2 * Value) <= 0.000000001 Then
        Side = "2 * (" & Link & ")"
    ElseIf Abs(2 * Chosen - Value) <= 0.000000001 Then
        Side = "(" & Link & ") / 2"
    End If
    If Side <> "" Then AddGlobal Chr(34) & Size.FullName & Chr(34) & " = " & Side
End Sub
"#;
