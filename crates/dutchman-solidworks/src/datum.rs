//! Construction planes, and starts on a face.
use std::collections::HashMap;

use serde_json::Value;

use crate::assemble::{Settings, State};
use crate::features::only;
use crate::generate::{string_variable, text, Procedure};
use crate::planes::{self, along, model_point};

/// How many planes one plane reference may be built on.
const MAX_BASES: usize = 16;

/// `plane` with every reference to a construction plane of `made` (by step id) written out.
pub(crate) fn resolved(plane: &Value, made: &HashMap<String, Value>, depth: usize) -> Value {
    if depth > MAX_BASES {
        return plane.clone();
    }
    if text(plane, "type") == Some("construction")
        && plane.get("placement").is_none_or(Value::is_null)
    {
        return plane
            .get("feature")
            .and_then(|id| made.get(&id.to_string()))
            .cloned()
            .unwrap_or_else(|| plane.clone());
    }
    let mut out = plane.clone();
    if let Some(out) = out.as_object_mut() {
        for key in ["base", "a", "b"] {
            if let Some(base) = plane.get(key) {
                out.insert(key.to_owned(), resolved(base, made, depth + 1));
            }
        }
    }
    out
}

impl State {
    /// A reference plane of its own, through three points of the model.
    pub(crate) fn construction_plane(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        settings: &Settings<'_>,
    ) -> Result<Procedure, String> {
        only(row, &["plane"], "construction planes")?;
        let plane = planes::frame(row.get("plane"), settings.parameters)?;
        self.helpers.made_planes = true;
        self.helpers.plane_step = true;
        let tail = vec![
            string_variable("Title", name),
            format!(
                "    Set Made({slot}) = MakePlane(Title, {}, {}, {})\n",
                model_point(plane.origin)?,
                model_point(along(plane.origin, plane.x, 10.0))?,
                model_point(along(plane.origin, plane.y, 10.0))?
            ),
        ];
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail,
        })
    }
}

/// A construction plane step, and sketches on it.
pub(crate) const PLANE_STEP_PRELUDE: &str = r#"
Private Function MakePlane(ByVal Title As String, ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal QX As Double, ByVal QY As Double, ByVal QZ As Double) As Object
    Dim Plane As Object
    Set Plane = PlaneThrough(OX, OY, OZ, PX, PY, PZ, QX, QY, QZ)
    Plane.Name = Title
    Set MakePlane = Plane
End Function

Private Sub OpenSketchOnPlane(ByVal Plane As Object, ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal QX As Double, ByVal QY As Double, ByVal QZ As Double)
    Part.ClearSelection2 True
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
"#;

/// An extrusion that starts on a face is written from a plane through that face.
pub(crate) const START_FACE_PRELUDE: &str = r#"
Private Sub RequireStart(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal NX As Double, ByVal NY As Double, ByVal NZ As Double)
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    If Not IsEmpty(Bodies) Then
        Dim I As Long
        Dim J As Long
        For I = 0 To UBound(Bodies)
            Dim Faces As Variant
            Faces = Bodies(I).GetFaces()
            For J = 0 To UBound(Faces)
                If Near(Faces(J), X, Y, Z) Then
                    Dim Outward As Variant
                    Outward = Faces(J).Normal
                    If Abs(Outward(0) * NX + Outward(1) * NY + Outward(2) * NZ) > 0.999999 Then Exit Sub
                End If
            Next J
        Next I
    End If
    Fail "an extrusion does not start on a flat face parallel to its sketch"
End Sub
"#;
