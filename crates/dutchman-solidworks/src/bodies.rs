//! Steps that move, copy, and mirror whole bodies.
use serde_json::Value;

use crate::assemble::State;
use crate::features::only;
use crate::generate::{decimal, quantity, string_variable, text, vector, Procedure};
use crate::planes::{coordinates, model_point, unit};

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// Whether a step refers to bodies by their names, so the macro has to name them.
pub(crate) fn refers_to_bodies(row: &Value) -> bool {
    match text(row, "type") {
        Some("combine" | "move" | "split" | "scale" | "remove") => true,
        Some("pattern" | "mirror") => row
            .get("bodies")
            .and_then(Value::as_array)
            .is_some_and(|bodies| !bodies.is_empty()),
        _ => false,
    }
}

fn identity(matrix: &Value) -> bool {
    matrix.as_array().is_some_and(|rows| {
        rows.len() == 4
            && rows.iter().enumerate().all(|(r, row)| {
                row.as_array().is_some_and(|row| {
                    row.len() == 4
                        && row.iter().enumerate().all(|(c, value)| {
                            value
                                .as_f64()
                                .is_some_and(|v| (v - f64::from(r == c)).abs() < 1e-12)
                        })
                })
            })
    })
}

/// The turn as angles about the X, Y, and Z axes. Only a turn about one of them is written.
fn turn(
    row: &Value,
    parameters: &std::collections::BTreeMap<String, String>,
    what: &str,
) -> Result<Option<[f64; 3]>, String> {
    let degrees = match row.get("angle") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(expression)) => {
            crate::expr::angle(expression, parameters).map_err(|_| unsupported(what))?
        }
        Some(other) => other.as_f64().ok_or_else(|| unsupported(what))?,
    };
    if degrees == 0.0 {
        return Ok(None);
    }
    let axis = match row.get("rotate_axis") {
        Some(Value::String(name)) => match name.as_str() {
            "X" => Some([1.0, 0.0, 0.0]),
            "Y" => Some([0.0, 1.0, 0.0]),
            "Z" => Some([0.0, 0.0, 1.0]),
            _ => None,
        },
        other => vector(other).and_then(unit),
    }
    .ok_or_else(|| unsupported(what))?;
    if axis.iter().filter(|v| v.abs() > 1e-9).count() != 1 {
        return Err(unsupported("turns about an axis off X, Y, and Z"));
    }
    Ok(Some(axis.map(|v| {
        if v.abs() > 1e-9 {
            (degrees * v.signum()).to_radians()
        } else {
            0.0
        }
    })))
}

impl State {
    /// Bodies made larger or smaller about a point, by one factor or one for each axis.
    pub(crate) fn scale(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        parameters: &std::collections::BTreeMap<String, String>,
    ) -> Result<Procedure, String> {
        let what = "scales with these settings";
        only(row, &["bodies", "factor", "factors", "origin"], "scales")?;
        let number = |value: &Value| -> Result<f64, String> {
            let factor = match value {
                Value::String(expression) => quantity(expression, parameters, 0)?,
                other => other.as_f64().ok_or_else(|| unsupported(what))?,
            };
            if factor > 0.0 && factor <= 1000.0 {
                Ok(factor)
            } else {
                Err(unsupported(what))
            }
        };
        // Factors for each axis replace the one factor.
        let factors = match row.get("factors").and_then(Value::as_array) {
            Some(factors) => match factors.as_slice() {
                [x, y, z] => [number(x)?, number(y)?, number(z)?],
                _ => return Err(unsupported(what)),
            },
            None => [number(row.get("factor").ok_or_else(|| unsupported(what))?)?; 3],
        };
        let origin = match row.get("origin") {
            None | Some(Value::Null) => [0.0; 3],
            other => coordinates(other, parameters).ok_or_else(|| unsupported(what))?,
        };
        let bodies = row
            .get("bodies")
            .and_then(Value::as_array)
            .filter(|bodies| !bodies.is_empty() && bodies.len() <= 50)
            .ok_or_else(|| unsupported("scales of anything but named bodies"))?;
        // SolidWorks scales about the part's origin; the move after puts `origin` back.
        let [fx, fy, fz] = factors;
        let [ox, oy, oz] = origin;
        let shift = model_point([ox * (1.0 - fx), oy * (1.0 - fy), oz * (1.0 - fz)])?;
        let by = format!("{}, {}, {}", decimal(fx), decimal(fy), decimal(fz));
        let mut lines = vec!["    Dim Source As String\n".to_owned()];
        for (number, body) in bodies.iter().enumerate() {
            let body = body
                .as_str()
                .filter(|body| self.bodies.iter().any(|known| known.as_str() == *body))
                .ok_or_else(|| unsupported("scaling bodies the macro cannot name"))?;
            lines.push(string_variable("Source", body));
            lines.push(format!("    ScaleBody Source, {by}, {shift}\n"));
            let title = if number == 0 {
                name.to_owned()
            } else {
                format!("{name} body {}", number + 1)
            };
            lines.push(string_variable("Title", &title));
            if number == 0 {
                lines.push(format!("    Set Made({slot}) = NewFeature(Title)\n"));
            } else {
                lines.push("    NewFeature Title\n".to_owned());
            }
        }
        (
            self.helpers.bodies,
            self.helpers.combine,
            self.helpers.scale,
        ) = (true, true, true);
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: lines,
        })
    }

    /// Bodies deleted from the part.
    pub(crate) fn remove_bodies(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
    ) -> Result<Procedure, String> {
        only(row, &["bodies"], "removed bodies")?;
        let bodies = row
            .get("bodies")
            .and_then(Value::as_array)
            .filter(|bodies| !bodies.is_empty() && bodies.len() <= 50)
            .ok_or_else(|| unsupported("removals of anything but named bodies"))?;
        let mut lines = vec!["    Dim Source As String\n".to_owned()];
        for (number, body) in bodies.iter().enumerate() {
            let position = body
                .as_str()
                .and_then(|body| self.bodies.iter().position(|known| known.as_str() == body))
                .ok_or_else(|| unsupported("removing bodies the macro cannot name"))?;
            let body = self.bodies.remove(position);
            lines.push(string_variable("Source", &body));
            lines.push("    DropBody Source\n".to_owned());
            let title = if number == 0 {
                name.to_owned()
            } else {
                format!("{name} body {}", number + 1)
            };
            lines.push(string_variable("Title", &title));
            if number == 0 {
                lines.push(format!("    Set Made({slot}) = NewFeature(Title)\n"));
            } else {
                lines.push("    NewFeature Title\n".to_owned());
            }
        }
        (
            self.helpers.bodies,
            self.helpers.combine,
            self.helpers.remove,
        ) = (true, true, true);
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: lines,
        })
    }

    /// One body turned and then moved, or a copy of it.
    pub(crate) fn move_body(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        parameters: &std::collections::BTreeMap<String, String>,
    ) -> Result<Procedure, String> {
        let what = "moves with these settings";
        only(
            row,
            &[
                "bodies",
                "translate",
                "rotate_axis",
                "origin",
                "angle",
                "copy",
                "copy_frames",
            ],
            "moves",
        )?;
        if row
            .get("copy_frames")
            .and_then(Value::as_array)
            .is_some_and(|frames| !frames.iter().all(identity))
        {
            return Err(unsupported("copies placed in another component"));
        }
        let source = match row
            .get("bodies")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            Some([Value::String(body)]) if self.bodies.contains(body) => body.clone(),
            Some([_]) => return Err(unsupported("moving bodies the macro cannot name")),
            _ => return Err(unsupported("moves of several bodies")),
        };
        let translate =
            coordinates(row.get("translate"), parameters).ok_or_else(|| unsupported(what))?;
        let pivot = match row.get("origin") {
            None | Some(Value::Null) => [0.0; 3],
            other => coordinates(other, parameters).ok_or_else(|| unsupported(what))?,
        };
        let angles = turn(row, parameters, what)?;
        let copy = row.get("copy").and_then(Value::as_bool) == Some(true);
        let moves = translate.iter().any(|v| *v != 0.0);
        let named = if copy {
            row.get("body_names")
                .and_then(Value::as_array)
                .and_then(|names| names.first())
                .and_then(Value::as_str)
                .map_or_else(|| format!("Body{}", self.bodies.len() + 1), str::to_owned)
        } else {
            source.clone()
        };
        let mut lines = vec![
            "    Dim Source As String\n    Dim Named As String\n".to_owned(),
            string_variable("Source", &source),
            string_variable("Named", &named),
        ];
        let zero = "0, 0, 0";
        let turned = match angles {
            Some([x, y, z]) => Some(format!(
                "{}, {}, {}, {}",
                model_point(pivot)?,
                decimal(x),
                decimal(y),
                decimal(z)
            )),
            None => None,
        };
        let shift = model_point(translate)?;
        match (turned, moves) {
            (Some(turned), true) => {
                let first = if copy { "True" } else { "False" };
                lines.push(format!(
                    "    MoveBody Source, Named, {zero}, {turned}, {first}\n"
                ));
                lines.push(format!(
                    "    MoveBody Named, Named, {shift}, {zero}, {zero}, False\n"
                ));
            }
            (turned, _) => {
                let turned = turned.unwrap_or_else(|| format!("{zero}, {zero}"));
                if angles.is_none() && !moves && !copy {
                    return Err(unsupported("moves that move nothing"));
                }
                let copies = if copy { "True" } else { "False" };
                lines.push(format!(
                    "    MoveBody Source, Named, {shift}, {turned}, {copies}\n"
                ));
            }
        }
        lines.push(string_variable("Title", name));
        lines.push(format!("    Set Made({slot}) = NewFeature(Title)\n"));
        if copy {
            self.bodies.push(named);
        }
        (self.helpers.bodies, self.helpers.combine) = (true, true);
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: lines,
        })
    }
}

/// Unverified: `IBody2::Select2`, `IBody2::GetVertices`, the argument order of
/// `IFeatureManager::InsertMoveCopyBody2` (distances, point, and angles about X, Y, and Z), a
/// copy moved by nothing, and `IFeatureManager::InsertMirrorFeature` for bodies (mark 256).
pub(crate) const PRELUDE: &str = r#"
Private Sub SelectBody(ByVal Title As String, ByVal Mark As Long, ByVal More As Boolean)
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = Mark
    If Not BodyNamed(Title).Select2(More, Data) Then Fail "body " & Title & " could not be selected"
End Sub

' Moves or copies one body, names the result, and checks where its corners went. The turn is
' about one axis through (PX, PY, PZ).
Private Function MoveBody(ByVal Source As String, ByVal Named As String, ByVal TX As Double, ByVal TY As Double, ByVal TZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal AX As Double, ByVal AY As Double, ByVal AZ As Double, ByVal Copy As Boolean) As Object
    Dim Bodies As Variant
    Dim I As Long
    Dim Before As String
    Before = "|"
    Bodies = Part.GetBodies2(0, False)
    For I = 0 To UBound(Bodies)
        Before = Before & Bodies(I).Name & "|"
    Next I
    Dim Corners As Variant
    Corners = BodyNamed(Source).GetVertices()
    Dim Spots() As Double
    Dim Count As Long
    Count = 0
    If Not IsEmpty(Corners) Then
        Count = UBound(Corners) + 1
        If Count > 200 Then Count = 200
        ReDim Spots(0 To Count - 1, 0 To 2)
        For I = 0 To Count - 1
            Dim P As Variant
            P = Corners(I).GetPoint()
            Dim X As Double
            Dim Y As Double
            Dim Z As Double
            Dim Held As Double
            X = P(0) - PX
            Y = P(1) - PY
            Z = P(2) - PZ
            Held = Y
            Y = Y * Cos(AX) - Z * Sin(AX)
            Z = Held * Sin(AX) + Z * Cos(AX)
            Held = Z
            Z = Z * Cos(AY) - X * Sin(AY)
            X = Held * Sin(AY) + X * Cos(AY)
            Held = X
            X = X * Cos(AZ) - Y * Sin(AZ)
            Y = Held * Sin(AZ) + Y * Cos(AZ)
            Spots(I, 0) = X + PX + TX
            Spots(I, 1) = Y + PY + TY
            Spots(I, 2) = Z + PZ + TZ
        Next I
    End If
    Part.ClearSelection2 True
    SelectBody Source, 1, False
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertMoveCopyBody2(TX, TY, TZ, 0, PX, PY, PZ, AX, AY, AZ, Copy, 1)
    If Feat Is Nothing Then Fail "body " & Source & " could not be moved"
    Dim Result As Object
    Bodies = Part.GetBodies2(0, False)
    For I = 0 To UBound(Bodies)
        If InStr(Before, "|" & Bodies(I).Name & "|") = 0 Then Set Result = Bodies(I)
    Next I
    If Result Is Nothing Then
        If Copy Then Fail "the copy of body " & Source & " is not in the part"
        Set Result = BodyNamed(Source)
    End If
    Corners = Result.GetVertices()
    Dim J As Long
    Dim Found As Boolean
    For I = 0 To Count - 1
        Found = False
        For J = 0 To UBound(Corners)
            Dim Q As Variant
            Q = Corners(J).GetPoint()
            If Abs(Q(0) - Spots(I, 0)) + Abs(Q(1) - Spots(I, 1)) + Abs(Q(2) - Spots(I, 2)) < 0.000001 Then Found = True
        Next J
        If Not Found Then Fail "body " & Source & " did not move to where the design puts it"
    Next I
    If Named <> "" Then Result.Name = Named
    Set MoveBody = Result
    Part.ClearSelection2 True
End Function

Private Sub MakeBodyMirror(ByVal Title As String, ByVal Merge As Boolean)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertMirrorFeature(True, False, Merge, False)
    If Feat Is Nothing Then Fail "mirror " & Title & " could not be created"
End Sub
"#;

/// Scales one body about the part's origin, moves it, and checks where its corners went.
/// Unverified: `IFeatureManager::InsertScale` with type 1 (about the origin) and the selected
/// body, and the name SolidWorks gives the scaled body.
pub(crate) const SCALE_PRELUDE: &str = r#"
Private Sub ScaleBody(ByVal Source As String, ByVal FX As Double, ByVal FY As Double, ByVal FZ As Double, ByVal TX As Double, ByVal TY As Double, ByVal TZ As Double)
    Dim Bodies As Variant
    Dim I As Long
    Dim Before As String
    Before = "|"
    Bodies = Part.GetBodies2(0, False)
    For I = 0 To UBound(Bodies)
        Before = Before & Bodies(I).Name & "|"
    Next I
    Dim Corners As Variant
    Corners = BodyNamed(Source).GetVertices()
    Dim Spots() As Double
    Dim Count As Long
    Dim P As Variant
    Count = 0
    If Not IsEmpty(Corners) Then
        Count = UBound(Corners) + 1
        If Count > 200 Then Count = 200
        ReDim Spots(0 To Count - 1, 0 To 2)
        For I = 0 To Count - 1
            P = Corners(I).GetPoint()
            Spots(I, 0) = P(0) * FX + TX
            Spots(I, 1) = P(1) * FY + TY
            Spots(I, 2) = P(2) * FZ + TZ
        Next I
    End If
    Part.ClearSelection2 True
    SelectBody Source, 1, False
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertScale(1, FX = FY And FY = FZ, FX, FY, FZ)
    If Feat Is Nothing Then Fail "body " & Source & " could not be scaled"
    Dim Result As Object
    Bodies = Part.GetBodies2(0, False)
    For I = 0 To UBound(Bodies)
        If InStr(Before, "|" & Bodies(I).Name & "|") = 0 Then Set Result = Bodies(I)
    Next I
    If Not Result Is Nothing Then Result.Name = Source
    If Abs(TX) + Abs(TY) + Abs(TZ) > 0.000000001 Then
        MoveBody Source, Source, TX, TY, TZ, 0, 0, 0, 0, 0, 0, False
    End If
    Corners = BodyNamed(Source).GetVertices()
    Dim J As Long
    Dim Found As Boolean
    For I = 0 To Count - 1
        Found = False
        For J = 0 To UBound(Corners)
            P = Corners(J).GetPoint()
            If Abs(P(0) - Spots(I, 0)) + Abs(P(1) - Spots(I, 1)) + Abs(P(2) - Spots(I, 2)) < 0.000001 Then Found = True
        Next J
        If Not Found Then Fail "body " & Source & " was not scaled to where the design puts it"
    Next I
    Part.ClearSelection2 True
End Sub
"#;

/// Unverified: `IFeatureManager::InsertDeleteBody2`, whose argument keeps the selected bodies
/// rather than deleting them.
pub(crate) const REMOVE_PRELUDE: &str = r#"
Private Sub DropBody(ByVal Title As String)
    Part.ClearSelection2 True
    SelectBody Title, 0, False
    If Part.FeatureManager.InsertDeleteBody2(False) Is Nothing Then Fail "body " & Title & " could not be deleted"
End Sub
"#;
