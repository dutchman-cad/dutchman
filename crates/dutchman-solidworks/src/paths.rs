//! Sweeps, lofts, coils, and threads.
use serde_json::Value;

use crate::assemble::State;
use crate::features::only;
use crate::generate::{string_variable, text, vector, Procedure};
use crate::planes::model_point;

/// More sections than this in one loft are refused.
const MAX_SECTIONS: usize = 100;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// Whether a profile takes every region of its sketch.
fn whole(profiles: Option<&Value>) -> bool {
    profiles.is_none_or(|profiles| {
        profiles.is_null() || matches!(text(profiles, "type"), Some("all" | "drawn_material"))
    })
}

/// Whether a saved placement of four columns moves nothing.
fn stands_still(frame: &Value) -> bool {
    (0..4_usize).all(|i| {
        (0..4_usize).all(|j| {
            let want = if i == j { 1.0 } else { 0.0 };
            frame
                .get(i)
                .and_then(|line| line.get(j)?.as_f64())
                .is_some_and(|value| (value - want).abs() < 1e-9)
        })
    })
}

impl State {
    /// The `Made` slot of the sketch with this id.
    fn drawn_sketch(&self, id: Option<&Value>) -> Result<usize, String> {
        id.and_then(|id| self.made.get(&id.to_string()))
            .copied()
            .ok_or_else(|| "a sketch is not in the rebuilt history".to_owned())
    }

    /// Whether a boss merges with the part, as its operation says.
    fn boss_merge(&self, row: &Value, what: &str) -> Result<&'static str, String> {
        match text(row, "operation").unwrap_or("new_body") {
            "join" => Ok("True"),
            "new_body" => Ok("False"),
            "cut" => Err(unsupported(&format!("{what} that cut"))),
            "intersect" => Err(unsupported(&format!("intersecting {what}"))),
            other => Err(unsupported(&format!("{other} {what}"))),
        }
    }

    fn boss(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        mut lines: Vec<String>,
        call: String,
    ) -> Procedure {
        self.solid = true;
        lines.push(string_variable("Title", name));
        lines.push(format!("    Set Made({slot}) = {call}\n"));
        self.name_body(row, slot, &mut lines);
        Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: lines,
        }
    }

    /// A sweep of a whole sketch along a whole path sketch, square to the path.
    pub(crate) fn sweep(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
    ) -> Result<Procedure, String> {
        if row.get("path").is_none() {
            return Err(unsupported("sweep features"));
        }
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            // How walls split into faces, and what SolidCraft sweeps along by default.
            plain.remove("whole_curves");
            if plain.get("orientation").and_then(Value::as_str) == Some("perpendicular") {
                plain.remove("orientation");
            }
        }
        only(
            &plain,
            &[
                "sketch",
                "profiles",
                "path_sketch",
                "path",
                "operation",
                "_twist",
            ],
            "sweeps",
        )?;
        if !whole(row.get("profiles")) {
            return Err(unsupported("sweeps of selected sketch regions"));
        }
        let profile = self.drawn_sketch(row.get("sketch"))?;
        let path = self.drawn_sketch(row.get("path_sketch"))?;
        let merge = self.boss_merge(row, "sweeps")?;
        let Some(twist) = row.get("_twist") else {
            self.helpers.sweep = true;
            let call = format!("SweepBoss(Made({profile}), Made({path}), Title, {merge})");
            return Ok(self.boss(row, name, slot, Vec::new(), call));
        };
        let (Some(degrees), Some(at)) = (
            twist.get("degrees").and_then(Value::as_f64),
            vector(twist.get("at")),
        ) else {
            return Err(unsupported("sweeps with this twist"));
        };
        (self.helpers.twist, self.helpers.pick) = (true, true);
        let call = format!(
            "TwistBoss(Made({profile}), Made({path}), Title, {}, {merge}, {})",
            crate::generate::decimal(degrees.to_radians()),
            model_point(at)?
        );
        Ok(self.boss(row, name, slot, Vec::new(), call))
    }

    /// A coil as `Lowering` leaves it: its section swept along a helix from its base circle.
    pub(crate) fn coil(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
    ) -> Result<Procedure, String> {
        let base = self.drawn_sketch(row.get("_base"))?;
        let section = self.drawn_sketch(row.get("_section"))?;
        let merge = self.boss_merge(row, "coils")?;
        let number = |key: &str| row.get(key).and_then(Value::as_f64);
        let (Some(pitch), Some(turns), Some(at)) = (
            number("_pitch"),
            number("_turns_made"),
            vector(row.get("_at")),
        ) else {
            return Err(unsupported("coil features"));
        };
        (self.helpers.coil, self.helpers.sweep, self.helpers.pick) = (true, true, true);
        let call = format!(
            "SweepBoss(Made({section}), Helix(Made({base}), {}, {}), Title, {merge})",
            crate::generate::meters(pitch)?,
            crate::generate::decimal(turns)
        );
        let mut made = self.boss(row, name, slot, Vec::new(), call);
        made.tail
            .push(format!("    RequireWire {}\n", model_point(at)?));
        Ok(made)
    }

    /// A cosmetic thread changes no shape, so there is nothing to build.
    pub(crate) fn thread(&mut self, row: &Value, name: &str) -> Result<Procedure, String> {
        if row.get("modeled").and_then(Value::as_bool) == Some(true) {
            return Err(unsupported("modeled threads"));
        }
        self.notes.push((
            name.to_owned(),
            "a cosmetic thread, which changes no shape, is not added in SolidWorks".to_owned(),
        ));
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: Vec::new(),
        })
    }

    /// A loft through whole sketches.
    pub(crate) fn loft(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
    ) -> Result<Procedure, String> {
        let sections = row
            .get("sections")
            .and_then(Value::as_array)
            .filter(|sections| (2..=MAX_SECTIONS).contains(&sections.len()))
            .ok_or_else(|| unsupported("loft features"))?;
        only(row, &["sections", "operation"], "lofts")?;
        let mut lines = vec!["    Part.ClearSelection2 True\n".to_owned()];
        for section in sections {
            // A point closes the loft: it is selected itself, not its sketch.
            if let Some(tip) = vector(section.get("_tip")) {
                lines.push(format!("    PickTip {}\n", model_point(tip)?));
                self.helpers.tip = true;
                continue;
            }
            let extra = section.as_object().is_some_and(|section| {
                section.iter().any(|(key, value)| {
                    !matches!(key.as_str(), "sketch" | "profiles") && !value.is_null()
                })
            });
            if extra || !whole(section.get("profiles")) {
                return Err(unsupported("lofts with these sections"));
            }
            let sketch = self.drawn_sketch(section.get("sketch"))?;
            lines.push(format!("    PickSection Made({sketch})\n"));
        }
        let merge = self.boss_merge(row, "lofts")?;
        self.helpers.loft = true;
        let call = format!("LoftBoss(Title, {merge})");
        Ok(self.boss(row, name, slot, lines, call))
    }
}

impl State {
    /// An imported body, brought in from a STEP file beside the macro. The steps after it are
    /// built on it.
    pub(crate) fn import(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
    ) -> Result<Procedure, String> {
        // The reader puts the file's text into `step`, and leaves the blob's name when it cannot.
        if row.get("step_blob").is_some_and(|blob| !blob.is_null()) {
            return Err(unsupported("imported bodies whose file could not be read"));
        }
        let moved = row
            .get("components")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|component| component.get("transform"))
            .any(|frame| !stands_still(frame));
        if moved {
            return Err(unsupported("imported bodies placed elsewhere"));
        }
        only(
            row,
            &[
                "file",
                "step",
                "step_blob",
                "components",
                "made_component",
                "body_names",
            ],
            "imported bodies",
        )?;
        let step = text(row, "step")
            .filter(|step| step.trim_start().starts_with("ISO-10303-21"))
            .ok_or_else(|| unsupported("imported bodies without their STEP text"))?;
        let file = format!("imported-body-{}.step", crate::content_hash(step));
        // The comment names the file in one piece, which is how it is found to be written.
        let mut tail = vec![
            format!("    ' Body file: {file}\n"),
            string_variable("Title", name),
        ];
        tail.push(string_variable("Path", &file));
        tail.push(format!("    Set Made({slot}) = ImportBody(Path, Title)\n"));
        // One body with its saved name can be named for the steps that refer to it.
        if let Some([Value::String(body)]) = row
            .get("body_names")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            if self.names_bodies {
                tail.push(string_variable("Title", body));
                tail.push(format!("    NameBody Made({slot}), Title\n"));
                self.bodies.push(body.clone());
                self.helpers.name_body = true;
            }
        }
        self.files.push((file, step.as_bytes().to_vec()));
        (self.solid, self.helpers.import) = (true, true);
        Ok(Procedure {
            head: vec!["    Dim Path As String\n".to_owned()],
            helpers: Vec::new(),
            tail,
        })
    }
}

/// A sweep through `IFeatureManager::InsertProtrusionSwept3`: the profile with mark 1, the path
/// with mark 4.
pub(crate) const SWEEP_PRELUDE: &str = r#"
Private Function SweepBoss(ByVal Profile As Object, ByVal Path As Object, ByVal Title As String, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Profile.Select2(False, 1) Then Fail "the profile for " & Title & " could not be selected"
    If Not Path.Select2(True, 4) Then Fail "the path for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertProtrusionSwept3(False, False, 0, False, False, 0, 0, False, 0, 0, 0, 0, Merge, True, True, 0, True)
    If Feat Is Nothing Then Fail "sweep " & Title & " could not be created"
    Feat.Name = Title
    Set SweepBoss = Feat
End Function
"#;

/// A loft through `IFeatureManager::InsertProtrusionBlend2`: the sections with mark 1.
pub(crate) const LOFT_PRELUDE: &str = r#"
Private Sub PickSection(ByVal Sketch As Object)
    If Not Sketch.Select2(True, 1) Then Fail "a loft section could not be selected"
End Sub

Private Function LoftBoss(ByVal Title As String, ByVal Merge As Boolean) As Object
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertProtrusionBlend2(False, True, False, 1, 0, 0, 1, 1, True, True, False, 0, 0, 0, Merge, True, True, 0)
    If Feat Is Nothing Then Fail "loft " & Title & " could not be created"
    Feat.Name = Title
    Set LoftBoss = Feat
End Function
"#;

/// Unverified: `IModelDoc2::InsertHelix`, its hand and where it starts.
pub(crate) const COIL_PRELUDE: &str = r#"
' A helix from a circle sketch: counterclockwise and rising, by its pitch and turns.
Private Function Helix(ByVal Ring As Object, ByVal Pitch As Double, ByVal Turns As Double) As Object
    Part.ClearSelection2 True
    If Not Ring.Select2(False, 0) Then Fail "a coil's base circle could not be selected"
    Part.InsertHelix False, False, False, False, 0, Pitch * Turns, Pitch, Turns, 0, 0
    Dim Wound As Object
    Set Wound = Part.FeatureByPositionReverse(0)
    If Wound.GetTypeName2 <> "Helix" Then Fail "a helix could not be created"
    Set Helix = Wound
    Part.ClearSelection2 True
End Function

' The outside of the coil a quarter turn on, which a helix of the other hand or start misses.
Private Sub RequireWire(ByVal X As Double, ByVal Y As Double, ByVal Z As Double)
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Bodies)
        Dim Faces As Variant
        Faces = Bodies(I).GetFaces()
        For J = 0 To UBound(Faces)
            If Near(Faces(J), X, Y, Z) Then Exit Sub
        Next J
    Next I
    Fail "the coil does not wind as the design's does"
End Sub
"#;

/// Unverified: twist control 8 (constant twist along the path) of `InsertProtrusionSwept3`, its
/// angle in radians, and which way it turns. The macro looks for a corner where the design has
/// it, and turns the other way when it is not there.
pub(crate) const TWIST_PRELUDE: &str = r#"
Private Function TwistOnce(ByVal Profile As Object, ByVal Path As Object, ByVal Title As String, ByVal Angle As Double, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Profile.Select2(False, 1) Then Fail "the profile for " & Title & " could not be selected"
    If Not Path.Select2(True, 4) Then Fail "the path for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertProtrusionSwept3(False, False, 8, False, False, 0, 0, False, 0, 0, 0, 0, Merge, True, True, Angle, True)
    If Feat Is Nothing Then Fail "sweep " & Title & " could not be created"
    Set TwistOnce = Feat
End Function

Private Function OnFace(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Boolean
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Bodies)
        Dim Faces As Variant
        Faces = Bodies(I).GetFaces()
        For J = 0 To UBound(Faces)
            If Near(Faces(J), X, Y, Z) Then
                OnFace = True
                Exit Function
            End If
        Next J
    Next I
End Function

Private Function TwistBoss(ByVal Profile As Object, ByVal Path As Object, ByVal Title As String, ByVal Angle As Double, ByVal Merge As Boolean, ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Object
    Dim Feat As Object
    Set Feat = TwistOnce(Profile, Path, Title, Angle, Merge)
    If Not OnFace(X, Y, Z) Then
        Part.ClearSelection2 True
        If Not Feat.Select2(False, 0) Then Fail "sweep " & Title & " could not be selected"
        Part.EditDelete
        Set Feat = TwistOnce(Profile, Path, Title, -Angle, Merge)
        If Not OnFace(X, Y, Z) Then Fail "sweep " & Title & " does not twist as the design's does"
    End If
    Feat.Name = Title
    Set TwistBoss = Feat
End Function
"#;

/// Unverified: `IModelDocExtension::SelectByID2` of a sketch point by its place.
pub(crate) const TIP_PRELUDE: &str = r#"
Private Sub PickTip(ByVal X As Double, ByVal Y As Double, ByVal Z As Double)
    If Not Part.Extension.SelectByID2("", "EXTSKETCHPOINT", X, Y, Z, True, 1, Nothing, 0) Then Fail "a loft's end point could not be selected"
End Sub
"#;

/// Unverified: `ISketchManager::CreatePoint`.
pub(crate) const DOT_PRELUDE: &str = r#"
Private Sub AddDot(ByVal X As Double, ByVal Y As Double)
    If Part.SketchManager.CreatePoint(X, Y, 0) Is Nothing Then Fail "a sketch point could not be drawn"
End Sub
"#;

pub(crate) const DOT_AT_PRELUDE: &str = r#"
Private Sub AddDotAt(ByVal X As Double, ByVal Y As Double, ByVal Z As Double)
    Dim SX As Double
    Dim SY As Double
    ToSketch X, Y, Z, SX, SY
    AddDot SX, SY
End Sub
"#;
