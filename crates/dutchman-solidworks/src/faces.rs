//! Steps that split or offset a face, and the body an intersecting step keeps.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::assemble::State;
use crate::features::only;
use crate::generate::{decimal, meters, quantity, string_variable, text, vector, Procedure};
use crate::planes::{frame, model_point};

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

fn one_face(row: &Value, what: &str) -> Result<[f64; 3], String> {
    match row
        .get("faces")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([face]) => vector(Some(face)).ok_or_else(|| unsupported(what)),
        _ => Err(unsupported(&format!("{what} of several faces"))),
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

impl State {
    /// One flat face split along the line where a plane crosses it.
    pub(crate) fn split_face(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        parameters: &BTreeMap<String, String>,
    ) -> Result<Procedure, String> {
        let what = "face splits with these settings";
        only(row, &["faces", "face_refs", "plane", "body"], "face splits")?;
        let face = one_face(row, "face splits")?;
        let plane = frame(row.get("plane"), parameters).map_err(|_| unsupported(what))?;
        (self.helpers.split_face, self.helpers.pick) = (true, true);
        self.helpers.made_planes = true;
        let make = format!(
            "    SplitFaceAt Title, {}, {}, {}\n",
            model_point(face)?,
            model_point(plane.origin)?,
            // A direction, given as meters so that it reads as the other two do.
            model_point(plane.normal().map(|v| v * 1000.0))?
        );
        Ok(procedure(name, slot, make))
    }

    /// One flat face among square walls moved out or in: a boss or a cut of its outline.
    pub(crate) fn offset_face(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        parameters: &BTreeMap<String, String>,
    ) -> Result<Procedure, String> {
        let what = "face offsets with these settings";
        only(
            row,
            &["faces", "face_refs", "distance", "body"],
            "face offsets",
        )?;
        let face = one_face(row, "face offsets")?;
        let distance = row
            .get("distance")
            .and_then(Value::as_str)
            .ok_or_else(|| unsupported(what))?;
        let distance = quantity(distance, parameters, 0)?;
        if distance == 0.0 {
            return Err(unsupported(what));
        }
        (self.helpers.face_sketch, self.helpers.pick) = (true, true);
        let sketch = format!("FaceOutline({})", model_point(face)?);
        let depth = meters(distance.abs())?;
        let call = if distance > 0.0 {
            format!("Extrude({sketch}, Title, {depth}, False, True)")
        } else {
            self.helpers.cut = true;
            // The face's sketch looks out of the part, so a cut into it runs reversed.
            format!("Cut({sketch}, Title, {depth}, True)")
        };
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: vec![
                string_variable("Title", name),
                format!("    Set Made({slot}) = {call}\n"),
            ],
        })
    }

    /// A flat face replaced by a plane parallel to it moves to that plane.
    pub(crate) fn replace_face(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        parameters: &BTreeMap<String, String>,
    ) -> Result<Procedure, String> {
        let what = "replaced faces of this kind";
        only(row, &["faces", "face_refs", "target"], "replaced faces")?;
        let face = one_face(row, "replaced faces")?;
        let target = row
            .get("target")
            .filter(|target| matches!(text(target, "type"), None | Some("custom" | "offset")))
            .ok_or_else(|| unsupported(what))?;
        let target = frame(Some(target), parameters)?;
        let [x, y, z] = target.normal();
        (self.helpers.face_sketch, self.helpers.pick) = (true, true);
        (self.helpers.cut, self.helpers.replace) = (true, true);
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: vec![
                string_variable("Title", name),
                format!(
                    "    Set Made({slot}) = ReplaceFace(Title, {}, {}, {}, {}, {})\n",
                    model_point(face)?,
                    model_point(target.origin)?,
                    decimal(x),
                    decimal(y),
                    decimal(z)
                ),
            ],
        })
    }
}

/// Unverified: `IFeatureManager::InsertCombineFeature` for the common volume of two bodies.
pub(crate) const COMMON_PRELUDE: &str = r#"
' Keeps what an intersecting step's body shares with the part.
Private Sub KeepCommon()
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    If UBound(Bodies) <> 1 Then Fail "an intersecting step needs one body to intersect with"
    Dim Both(1) As Object
    Set Both(0) = Bodies(0)
    Set Both(1) = Bodies(1)
    Part.ClearSelection2 True
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertCombineFeature(15901, Nothing, Both)
    If Feat Is Nothing Then Fail "the common volume could not be kept"
End Sub
"#;

/// Unverified: `IModelDoc2::InsertSplitLineProject` and its selection marks.
pub(crate) const SPLIT_FACE_PRELUDE: &str = r#"
' Splits the flat face at (X, Y, Z) where the plane through (OX, OY, OZ) with normal
' (NX, NY, NZ) crosses it.
Private Sub SplitFaceAt(ByVal Title As String, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal NX As Double, ByVal NY As Double, ByVal NZ As Double)
    PickFace X, Y, Z, 0
    Dim Face As Object
    Set Face = Part.SelectionManager.GetSelectedObject6(1, -1)
    Dim F As Variant
    F = Face.Normal
    If Abs(F(0) * F(0) + F(1) * F(1) + F(2) * F(2) - 1) > 0.000001 Then Fail "splitting a curved face is not supported yet"
    Dim Lean As Double
    Dim MX As Double
    Dim MY As Double
    Dim MZ As Double
    Lean = NX * F(0) + NY * F(1) + NZ * F(2)
    MX = NX - Lean * F(0)
    MY = NY - Lean * F(1)
    MZ = NZ - Lean * F(2)
    Dim Rise As Double
    Rise = MX * NX + MY * NY + MZ * NZ
    If Rise < 0.000001 Then Fail "a splitting plane does not cross its face"
    Dim Far As Double
    Far = ((OX - X) * NX + (OY - Y) * NY + (OZ - Z) * NZ) / Rise
    Dim AX As Double
    Dim AY As Double
    Dim AZ As Double
    AX = X + MX * Far
    AY = Y + MY * Far
    AZ = Z + MZ * Far
    Dim DX As Double
    Dim DY As Double
    Dim DZ As Double
    DX = F(1) * NZ - F(2) * NY
    DY = F(2) * NX - F(0) * NZ
    DZ = F(0) * NY - F(1) * NX
    Dim Before As Long
    Before = Face.GetBody().GetFaceCount()
    Dim Body As String
    Body = Face.GetBody().Name
    Part.SketchManager.InsertSketch True
    Dim U1 As Double
    Dim V1 As Double
    Dim U2 As Double
    Dim V2 As Double
    ToSketch AX - 10 * DX, AY - 10 * DY, AZ - 10 * DZ, U1, V1
    ToSketch AX + 10 * DX, AY + 10 * DY, AZ + 10 * DZ, U2, V2
    If Part.SketchManager.CreateLine(U1, V1, 0, U2, V2, 0) Is Nothing Then Fail "a splitting line could not be drawn"
    Part.SketchManager.InsertSketch True
    Dim Drawn As Object
    Set Drawn = Part.FeatureByPositionReverse(0)
    Part.ClearSelection2 True
    If Not Drawn.Select2(False, 4) Then Fail "a splitting line could not be selected"
    PickFace X, Y, Z, 1
    Part.InsertSplitLineProject False, False
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim I As Long
    For I = 0 To UBound(Bodies)
        If Bodies(I).Name = Body Then
            If Bodies(I).GetFaceCount() = Before + 1 Then Exit Sub
        End If
    Next I
    Fail "face split " & Title & " did not split its face"
End Sub
"#;

/// Unverified: `ISketchManager::SketchUseEdge3` of a selected face.
pub(crate) const FACE_OUTLINE_PRELUDE: &str = r#"
' A sketch of the outline of the flat face at (X, Y, Z), whose walls stand square to it.
Private Function FaceOutline(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Object
    Part.ClearSelection2 True
    PickFace X, Y, Z, 0
    Dim Face As Object
    Set Face = Part.SelectionManager.GetSelectedObject6(1, -1)
    Dim F As Variant
    F = Face.Normal
    If Abs(F(0) * F(0) + F(1) * F(1) + F(2) * F(2) - 1) > 0.000001 Then Fail "offsetting a curved face is not supported yet"
    Dim Edges As Variant
    Edges = Face.GetEdges()
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Edges)
        Dim Sides As Variant
        Sides = Edges(I).GetTwoAdjacentFaces2()
        For J = 0 To 1
            Dim N As Variant
            N = Sides(J).Normal
            Dim Along As Double
            Along = Abs(N(0) * F(0) + N(1) * F(1) + N(2) * F(2))
            If Abs(N(0) * N(0) + N(1) * N(1) + N(2) * N(2) - 1) > 0.000001 Or (Along > 0.000001 And Along < 0.999999) Then Fail "offsetting a face whose walls lean or curve is not supported yet"
        Next J
    Next I
    Part.SketchManager.InsertSketch True
    Part.ClearSelection2 True
    PickFace X, Y, Z, 0
    Part.SketchManager.SketchUseEdge3 False, False
    Part.SketchManager.InsertSketch True
    Set FaceOutline = Part.FeatureByPositionReverse(0)
    Part.ClearSelection2 True
End Function
"#;

/// Unverified: `IFace2::Normal` of a flat face points out of its body.
pub(crate) const REPLACE_PRELUDE: &str = r#"
' Moves a flat face to a parallel plane, as a boss or a cut of its outline.
Private Function ReplaceFace(ByVal Title As String, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal TX As Double, ByVal TY As Double, ByVal TZ As Double, ByVal NX As Double, ByVal NY As Double, ByVal NZ As Double) As Object
    Part.ClearSelection2 True
    PickFace X, Y, Z, 0
    Dim Face As Object
    Set Face = Part.SelectionManager.GetSelectedObject6(1, -1)
    Part.ClearSelection2 True
    Dim F As Variant
    F = Face.Normal
    If Abs(Abs(F(0) * NX + F(1) * NY + F(2) * NZ) - 1) > 0.000000001 Then Fail "a face replaced by a plane at an angle to it is not supported yet"
    Dim Rise As Double
    Rise = (TX - X) * F(0) + (TY - Y) * F(1) + (TZ - Z) * F(2)
    If Abs(Rise) < 0.0000001 Then Fail "a face replaced by its own plane is not supported yet"
    If Rise > 0 Then
        Set ReplaceFace = Extrude(FaceOutline(X, Y, Z), Title, Rise, False, True)
    Else
        Set ReplaceFace = Cut(FaceOutline(X, Y, Z), Title, -Rise, True)
    End If
End Function
"#;
