//! Chamfers with two distances or an angle. Fillets whose radius varies along an edge are
//! refused: every argument shape we have tried of `IFeatureManager::FeatureFillet3` returned
//! no feature for them, as did the feature data route.
use serde_json::Value;

use crate::expr;
use crate::features::{only, Built};
use crate::generate::{decimal, meters, quantity, string_variable, text, vector, Procedure};
use crate::planes::model_point;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// Whether a chamfer is set by more than one distance.
pub(crate) fn uneven(row: &Value) -> bool {
    ["distance2", "angle"]
        .iter()
        .any(|key| row.get(*key).is_some_and(|value| !value.is_null()))
}

pub(crate) const VARIABLE_REFUSAL: &str = "variable fillets are not supported yet in SolidWorks output: no SolidWorks call we have tried builds one";

/// Whether a fillet's radius changes along its edge.
pub(crate) fn varies(row: &Value) -> bool {
    row.get("style").and_then(|style| text(style, "type")) == Some("variable")
}

fn one_edge(row: &Value, what: &str) -> Result<[f64; 3], String> {
    match row
        .get("edges")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([edge]) => vector(Some(edge)).ok_or_else(|| unsupported(what)),
        _ => Err(unsupported(what)),
    }
}

fn length(value: Option<&Value>, built: &Built<'_>, what: &str) -> Result<f64, String> {
    let expression = value
        .and_then(Value::as_str)
        .ok_or_else(|| unsupported(what))?;
    let value = quantity(expression, built.parameters, 0)?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(unsupported(what))
    }
}

fn procedure(name: &str, slot: usize, make: String) -> Procedure {
    Procedure {
        head: Vec::new(),
        helpers: Vec::new(),
        tail: vec![
            "    Part.ClearSelection2 True\n".to_owned(),
            string_variable("Title", name),
            make,
            format!("    Set Made({slot}) = NewFeature(Title)\n"),
        ],
    }
}

/// One edge chamfered with two distances, or with a distance and an angle.
pub(crate) fn chamfer(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "chamfers with these settings";
    only(
        row,
        &[
            "edges",
            "edge_refs",
            "distance",
            "distance2",
            "angle",
            "flip",
            "body",
            "tangent_chain",
        ],
        "chamfers",
    )?;
    let edge = one_edge(row, what)?;
    let distance = length(row.get("distance"), built, what)?;
    let second = row.get("distance2").filter(|value| !value.is_null());
    let angle = row.get("angle").filter(|value| !value.is_null());
    // The chamfer type the call takes (1 is a distance and an angle, 2 two distances), then
    // the second distance or the angle.
    let (kind, other) = match (second, angle) {
        (Some(_), None) => (2, meters(length(second, built, what)?)?),
        (None, Some(Value::String(expression))) => {
            let degrees =
                expr::angle(expression, built.parameters).map_err(|_| unsupported(what))?;
            if !(degrees > 0.0 && degrees < 90.0) {
                return Err(unsupported(what));
            }
            (1, decimal(degrees.to_radians()))
        }
        _ => return Err(unsupported(what)),
    };
    let flip = if row.get("flip").and_then(Value::as_bool) == Some(true) {
        "True"
    } else {
        "False"
    };
    let options = if row.get("tangent_chain").and_then(Value::as_bool) == Some(false) {
        0
    } else {
        4
    };
    let make = format!(
        "    MakeUnevenChamfer Title, {}, {kind}, {}, {other}, {flip}, {options}\n",
        model_point(edge)?,
        meters(distance)?
    );
    Ok(procedure(name, slot, make))
}

/// The function that looks for a point on the finished shape, for a macro that has its STEP
/// file beside it.
pub(crate) fn finished_probe(step_file: &str) -> String {
    let mut out = String::from(
        "\n' Whether a point lies on a face of the finished shape.\nPrivate Function FinishedHas(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Boolean\n    Dim Shape As String\n",
    );
    out.push_str(&string_variable("Shape", step_file));
    out.push_str(FINISHED_PROBE_END);
    out
}

const FINISHED_PROBE_END: &str = r#"    Dim Errors As Long
    Dim Source As Object
    Set Source = swApp.LoadFile4(MacroFolder() & Shape, "r", Nothing, Errors)
    If Source Is Nothing Then Fail "the finished shape could not be read to choose a chamfer's side"
    Dim Bodies As Variant
    Bodies = Source.GetBodies2(0, False)
    If Not IsEmpty(Bodies) Then
        Dim I As Long
        Dim J As Long
        For I = 0 To UBound(Bodies)
            Dim Faces As Variant
            Faces = Bodies(I).GetFaces()
            For J = 0 To UBound(Faces)
                If Near(Faces(J), X, Y, Z) Then FinishedHas = True
            Next J
        Next I
    End If
    swApp.CloseDoc Source.GetTitle
    swApp.ActivateDoc3 Part.GetTitle, False, 0, Errors
End Function
"#;

/// A macro without the finished shape cannot choose between two faces that face up alike.
pub(crate) const NO_PROBE_PRELUDE: &str = r#"
Private Function FinishedHas(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Boolean
    Fail "which face takes a chamfer's first distance cannot be told without the finished shape"
End Function
"#;

/// Unverified: `IEdge::GetTwoAdjacentFaces2`, and that `IModelDoc2::ActivateDoc3` returns to
/// the part after the finished shape was read.
pub(crate) const CHAMFER_PRELUDE: &str = r#"
' How far from (X, Y, Z) the flat face through that point with this normal now starts.
Private Function Setback(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal NX As Double, ByVal NY As Double, ByVal NZ As Double) As Double
    Setback = -1
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Bodies)
        Dim Faces As Variant
        Faces = Bodies(I).GetFaces()
        For J = 0 To UBound(Faces)
            Dim N As Variant
            N = Faces(J).Normal
            If N(0) * NX + N(1) * NY + N(2) * NZ > 0.999999 Then
                Dim Q As Variant
                Q = Faces(J).GetClosestPointOn(X, Y, Z)
                If Abs((Q(0) - X) * NX + (Q(1) - Y) * NY + (Q(2) - Z) * NZ) < 0.0000003 Then
                    Dim Far As Double
                    Far = Sqr((Q(0) - X) ^ 2 + (Q(1) - Y) ^ 2 + (Q(2) - Z) ^ 2)
                    If Setback < 0 Or Far < Setback Then Setback = Far
                End If
            End If
        Next J
    Next I
End Function

' A chamfer of one edge between two flat faces square to each other. Kind 1 takes a distance
' and an angle, 2 two distances. The first distance runs along the face facing up most (the
' other with Flipped); where both face up alike, along the face the finished shape shows.
Private Sub MakeUnevenChamfer(ByVal Title As String, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Kind As Long, ByVal D1 As Double, ByVal D2 As Double, ByVal Flipped As Boolean, ByVal Options As Long)
    PickEdge X, Y, Z, 0
    Dim Edge As Object
    Set Edge = Part.SelectionManager.GetSelectedObject6(1, -1)
    Dim Sides As Variant
    Sides = Edge.GetTwoAdjacentFaces2()
    Dim N0 As Variant
    Dim N1 As Variant
    N0 = Sides(0).Normal
    N1 = Sides(1).Normal
    If Abs(N0(0) * N1(0) + N0(1) * N1(1) + N0(2) * N1(2)) > 0.000001 Then Fail "unequal chamfers between faces that are not square to each other are not supported yet"
    Dim S1 As Double
    Dim S2 As Double
    S1 = D1
    If Kind = 1 Then
        S2 = D1 * Tan(D2)
    Else
        S2 = D2
    End If
    ' A face runs from the edge against the other face's normal, or along it at an inner corner.
    Dim Run As Double
    Run = -1
    If Not Near(Sides(0), X - 0.00001 * N1(0), Y - 0.00001 * N1(1), Z - 0.00001 * N1(2)) Then Run = 1
    Dim First As Long
    If Abs(N0(2) - N1(2)) > 0.000001 Then
        First = 0
        If N1(2) > N0(2) Then First = 1
        If Flipped Then First = 1 - First
    Else
        Dim Holds(1) As Boolean
        Dim Side As Long
        For Side = 0 To 1
            Dim A As Variant
            Dim B As Variant
            If Side = 0 Then
                A = N1
                B = N0
            Else
                A = N0
                B = N1
            End If
            Holds(Side) = FinishedHas(X + Run * (A(0) * S1 + B(0) * S2) / 2, Y + Run * (A(1) * S1 + B(1) * S2) / 2, Z + Run * (A(2) * S1 + B(2) * S2) / 2)
        Next Side
        If Holds(0) = Holds(1) And Abs(S1 - S2) > 0.000000001 Then Fail "the finished shape does not show which face takes a chamfer's first distance"
        First = 0
        If Not Holds(0) Then First = 1
    End If
    Dim Kept As Variant
    If First = 0 Then
        Kept = N0
    Else
        Kept = N1
    End If
    Dim Attempt As Long
    For Attempt = 0 To 1
        Part.ClearSelection2 True
        PickEdge X, Y, Z, 0
        Dim Feat As Object
        If Kind = 1 Then
            Set Feat = Part.FeatureManager.InsertFeatureChamfer(Options + Attempt, 1, D1, D2, 0, 0, 0, 0)
        Else
            Set Feat = Part.FeatureManager.InsertFeatureChamfer(Options + Attempt, 2, D1, 0, D2, D1, D2, 0)
        End If
        If Feat Is Nothing Then Fail "chamfer " & Title & " could not be created"
        If Abs(Setback(X, Y, Z, Kept(0), Kept(1), Kept(2)) - S1) < 0.000001 Then Exit Sub
        If Attempt = 0 Then
            Part.ClearSelection2 True
            If Not Feat.Select2(False, 0) Then Fail "a chamfer on the wrong face could not be selected"
            If Not Part.Extension.DeleteSelection2(0) Then Fail "a chamfer on the wrong face could not be removed"
        End If
    Next Attempt
    Fail "the chamfer distances do not run along the saved faces"
End Sub
"#;
