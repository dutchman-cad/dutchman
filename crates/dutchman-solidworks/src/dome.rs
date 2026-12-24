//! A dome on a flat round face: its half section turned about the face's axis and joined to the
//! face's body. SolidCraft's two shapes are a quarter ellipse and the sphere through the rim and
//! the top, so both are exact.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::features::only;
use crate::generate::{meters, quantity, string_variable, text, vector, Procedure};
use crate::planes::model_point;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

pub(crate) fn dome(
    row: &Value,
    name: &str,
    slot: usize,
    parameters: &BTreeMap<String, String>,
) -> Result<Procedure, String> {
    let what = "domes with these settings";
    only(
        row,
        &["face", "height", "shape", "body", "reverse"],
        "domes",
    )?;
    if row.get("reverse").and_then(Value::as_bool) == Some(true) {
        return Err(unsupported("domes cut into their body"));
    }
    let spherical = match text(row, "shape") {
        None | Some("elliptical") => "False",
        Some("spherical") => "True",
        Some(_) => return Err(unsupported(what)),
    };
    let face = vector(row.get("face")).ok_or_else(|| unsupported(what))?;
    let height = text(row, "height").ok_or_else(|| unsupported(what))?;
    let height = quantity(height, parameters, 0)?;
    if height <= 0.0 {
        return Err(unsupported("domes without a positive height"));
    }
    Ok(Procedure {
        head: Vec::new(),
        helpers: Vec::new(),
        tail: vec![
            "    Part.ClearSelection2 True\n".to_owned(),
            string_variable("Title", name),
            format!(
                "    Set Made({slot}) = MakeDome(Title, {}, {}, {spherical})\n",
                model_point(face)?,
                meters(height)?
            ),
        ],
    })
}

/// Unverified: `ISketchManager::CreateEllipticalArc` (center, both axis ends, start, end, and
/// direction), and `FeatureRevolve2` limited to a body selected with mark 8.
pub(crate) const PRELUDE: &str = r#"
Private Function MakeDome(ByVal Title As String, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Height As Double, ByVal Spherical As Boolean) As Object
    PickFace X, Y, Z, 0
    Dim Face As Object
    Set Face = Part.SelectionManager.GetSelectedObject6(1, -1)
    Dim F As Variant
    F = Face.Normal
    If Abs(F(0) * F(0) + F(1) * F(1) + F(2) * F(2) - 1) > 0.000001 Then Fail "a dome on a curved face is not supported yet"
    Dim Edges As Variant
    Edges = Face.GetEdges()
    Dim CX As Double
    Dim CY As Double
    Dim CZ As Double
    Dim R As Double
    Dim I As Long
    For I = 0 To UBound(Edges)
        Dim Curve As Object
        Set Curve = Edges(I).GetCurve()
        If Not Curve.IsCircle() Then Fail "a dome on a face that is not round is not supported yet"
        Dim C As Variant
        C = Curve.CircleParams
        If I = 0 Then
            CX = C(0)
            CY = C(1)
            CZ = C(2)
            R = C(6)
        ElseIf Abs(C(0) - CX) + Abs(C(1) - CY) + Abs(C(2) - CZ) + Abs(C(6) - R) > 0.0000003 Then
            Fail "a dome on a face that is not a whole disk is not supported yet"
        End If
    Next I
    If Spherical And Height > R Then Fail "a spherical dome taller than its radius is not supported yet"
    Dim Body As Object
    Set Body = Face.GetBody()
    Dim Before As Long
    Before = UBound(Part.GetBodies2(0, False))
    ' A direction across the face, from whichever of X and Y lies further off its normal.
    Dim UX As Double
    Dim UY As Double
    Dim UZ As Double
    If Abs(F(0)) < 0.9 Then
        UX = 1 - F(0) * F(0)
        UY = -F(0) * F(1)
        UZ = -F(0) * F(2)
    Else
        UX = -F(1) * F(0)
        UY = 1 - F(1) * F(1)
        UZ = -F(1) * F(2)
    End If
    Dim Size As Double
    Size = Sqr(UX * UX + UY * UY + UZ * UZ)
    Dim RX As Double
    Dim RY As Double
    Dim RZ As Double
    RX = CX + R * UX / Size
    RY = CY + R * UY / Size
    RZ = CZ + R * UZ / Size
    Dim TX As Double
    Dim TY As Double
    Dim TZ As Double
    TX = CX + Height * F(0)
    TY = CY + Height * F(1)
    TZ = CZ + Height * F(2)
    Dim Plane As Object
    Set Plane = PlaneThrough(CX, CY, CZ, RX, RY, RZ, TX, TY, TZ)
    If Not Plane.Select2(False, 0) Then Fail "a reference plane could not be selected"
    Part.SketchManager.InsertSketch True
    Dim Rim As Object
    Set Rim = LineSegAt(CX, CY, CZ, RX, RY, RZ, False)
    Dim Axis As Object
    Set Axis = LineSegAt(CX, CY, CZ, TX, TY, TZ, False)
    Dim OU As Double
    Dim OV As Double
    Dim AU As Double
    Dim AV As Double
    Dim BU As Double
    Dim BV As Double
    ToSketch CX, CY, CZ, OU, OV
    ToSketch RX, RY, RZ, AU, AV
    ToSketch TX, TY, TZ, BU, BV
    Dim Seg As Object
    If Spherical Then
        ' The center is on the axis, as far from the rim as from the top.
        Dim Rise As Double
        Rise = (Height * Height - R * R) / (2 * Height)
        Dim Ball As Double
        Ball = Height - Rise
        Dim SU As Double
        Dim SV As Double
        SU = OU + Rise * (BU - OU) / Height
        SV = OV + Rise * (BV - OV) / Height
        Dim MU As Double
        Dim MV As Double
        MU = AU + BU - 2 * SU
        MV = AV + BV - 2 * SV
        Size = Sqr(MU * MU + MV * MV)
        Set Seg = Part.SketchManager.Create3PointArc(AU, AV, 0, BU, BV, 0, SU + Ball * MU / Size, SV + Ball * MV / Size, 0)
    Else
        Dim Way As Integer
        Way = 1
        If (AU - OU) * (BV - OV) - (AV - OV) * (BU - OU) < 0 Then Way = -1
        Set Seg = Part.SketchManager.CreateEllipticalArc(OU, OV, 0, AU, AV, 0, BU, BV, 0, AU, AV, 0, BU, BV, 0, Way)
    End If
    Placed Seg, False
    Part.SketchManager.InsertSketch True
    Dim Drawn As Object
    Set Drawn = Part.FeatureByPositionReverse(0)
    Part.ClearSelection2 True
    If Not Drawn.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = 16
    If Not Axis.Select4(True, Data) Then Fail "the axis for " & Title & " could not be selected"
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = 8
    If Not Body.Select2(True, Data) Then Fail "the body under " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureRevolve2(True, True, False, False, False, False, 0, 0, 8 * Atn(1), 0, False, False, 0, 0, 0, 0, 0, True, True, False)
    If Feat Is Nothing Then Fail "dome " & Title & " could not be created"
    Feat.Name = Title
    If UBound(Part.GetBodies2(0, False)) <> Before Then Fail "dome " & Title & " did not join the body under it"
    Set MakeDome = Feat
    Part.ClearSelection2 True
End Function
"#;
