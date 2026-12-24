//! The end of a macro: the result file every macro writes and, when the finished shape is known,
//! measuring the rebuilt part against it and bringing it in from a STEP file beside the macro
//! when a step cannot be rebuilt. A step left out of the macro and a step that fails while it
//! runs end alike.
use std::fmt::Write as _;

use dutchman_solidcraft::saved::{Finished, StepMeasure};
use sha2::{Digest, Sha256};

use crate::assemble::parts;
use crate::generate::{decimal, string_variable};

/// What a history macro falls back to and is checked against.
pub(crate) struct Rescue<'a> {
    pub(crate) finished: &'a Finished,
    /// The STEP file's name, in the macro's folder.
    pub(crate) step_file: &'a str,
    /// The design's steps and why, when its history rows cannot be read and so cannot name them.
    pub(crate) unread: Option<(Vec<Step>, String)>,
}

/// A step of the design as the result file lists it.
#[derive(Clone)]
pub(crate) struct Step {
    pub(crate) id: Option<u64>,
    pub(crate) name: String,
}

/// How far one macro got when it was written.
pub(crate) struct Plan<'a> {
    pub(crate) design: &'a str,
    /// Every step of the design that is not suppressed, in order.
    pub(crate) steps: &'a [Step],
    /// For each step the macro rebuilds, the number of feature procedures up to its end.
    pub(crate) ends: &'a [usize],
    pub(crate) globals: bool,
    /// Whether the macro counts relations, dimensions, and equations it could not add.
    pub(crate) dropping: bool,
    /// The first step the macro cannot rebuild, and why.
    pub(crate) stopped: Option<&'a (String, String)>,
}

/// The `Fail` in the shared prelude, which ends the macro on the spot.
pub(crate) const FAIL_STOPS: &str = r#"Private Sub Fail(ByVal What As String)
    MsgBox "Dutchman's rebuild stopped: " & What & ". The features before it are kept.", vbExclamation
    End
End Sub
"#;

pub(crate) const FAIL_RAISES: &str = r#"Private Sub Fail(ByVal What As String)
    Err.Raise vbObjectError + 513, "Dutchman", What
End Sub
"#;

/// The module declarations of a macro: what its result file is made from and, with the finished
/// shape, the measures to expect.
pub(crate) fn declarations(rescue: Option<&Rescue<'_>>, skipped: usize) -> Result<String, String> {
    let mut out = String::new();
    if rescue.is_some() {
        out.push_str("Dim StepFile As String\n");
    }
    out.push_str("Dim StepName As String\nDim StepTitle As String\nDim StopReason As String\nDim DesignName As String\nDim ResultSteps As String\nDim Rebuilt As Long\n");
    if let Some(rescue) = rescue {
        let finished = rescue.finished;
        let [low, high] = finished.bbox_mm;
        let measures = [("VOLUME", finished.volume_mm3), ("AREA", finished.area_mm2)]
            .into_iter()
            .chain(["LOW_X", "LOW_Y", "LOW_Z"].into_iter().zip(low))
            .chain(["HIGH_X", "HIGH_Y", "HIGH_Z"].into_iter().zip(high));
        for (name, value) in measures {
            if !value.is_finite() {
                return Err("the finished shape has no usable measures".to_owned());
            }
            let _ = writeln!(out, "Const EXPECTED_{name} As Double = {}", decimal(value));
        }
        // A relative volume and a box edge: close enough that a small wrong fillet shows.
        out.push_str("Const VOLUME_TOLERANCE As Double = 0.000001\n");
        out.push_str("Const BOX_TOLERANCE_MM As Double = 0.001\n");
    }
    let _ = writeln!(out, "Const SKIPPED_CONSTRAINTS As Long = {skipped}");
    Ok(out)
}

/// Puts the script's id into `script` at `at`: the SHA-256 of the script without that line.
pub(crate) fn identify(script: &mut String, at: usize) {
    let id = Sha256::digest(script.as_bytes())
        .iter()
        .fold(String::new(), |mut id, byte| {
            let _ = write!(id, "{byte:02x}");
            id
        });
    script.insert_str(
        at,
        &format!("Const SCRIPT_ID As String = \"{id}\" ' DUTCHMAN_SCRIPT_ID\n"),
    );
}

/// The check after a step that SolidCraft measured.
fn step_check(measure: &StepMeasure) -> Option<String> {
    let [low, high] = measure.bbox_mm;
    let values: Vec<f64> = std::iter::once(measure.volume_mm3)
        .chain(low)
        .chain(high)
        .collect();
    values.iter().all(|value| value.is_finite()).then(|| {
        let values: Vec<String> = values.into_iter().map(decimal).collect();
        format!("    StepCheck {}, {}\n", measure.bodies, values.join(", "))
    })
}

/// Appends `lines` as `Sub {name}()`, in parts when they are too many for one procedure.
fn procedure(out: &mut String, name: &str, mut lines: Vec<String>) {
    let split = parts(&mut lines);
    let _ = write!(out, "\nPrivate Sub {name}()\n");
    for chunk in 1..=split.len() {
        let _ = writeln!(out, "    {name}Part{chunk}");
    }
    out.push_str(&lines.concat());
    out.push_str("End Sub\n");
    for (chunk, lines) in split.iter().enumerate() {
        let _ = write!(
            out,
            "\nPrivate Sub {name}Part{}()\n{lines}End Sub\n",
            chunk + 1
        );
    }
}

/// `main` of a macro, the steps it runs, and the rows of its result file.
pub(crate) fn main_sub(plan: &Plan<'_>, rescue: Option<&Rescue<'_>>) -> String {
    let mut run = Vec::new();
    let mut first = 0;
    for (number, (step, &end)) in plan.steps.iter().zip(plan.ends).enumerate() {
        run.push(string_variable("StepName", &step.name));
        for feature in first..end {
            run.push(format!("    Feature{}\n", feature + 1));
        }
        first = end;
        let check = step.id.and_then(|id| {
            let measured = rescue?.finished.steps.iter().find(|m| m.id == id)?;
            step_check(measured)
        });
        run.extend(check);
        run.push(format!("    Rebuilt = {}\n", number + 1));
    }
    if let Some((name, reason)) = plan.stopped {
        run.push(string_variable("StepName", name));
        run.push(string_variable("StopReason", reason));
        run.push("    Err.Raise vbObjectError + 513, \"Dutchman\", StopReason\n".to_owned());
    }
    let split = parts(&mut run);
    let mut out = String::from("\nSub main()\n");
    out.push_str(if rescue.is_some() {
        "    StartPart\n    On Error GoTo Stopped\n"
    } else {
        "    On Error GoTo Stopped\n    StartPart\n"
    });
    if plan.globals {
        out.push_str("    Globals\n");
    }
    for chunk in 1..=split.len() {
        let _ = writeln!(out, "    RunSteps{chunk}");
    }
    out.push_str(&run.concat());
    if let Some(rescue) = rescue {
        out.push_str(
            "    FinishPart\n    Conclude False, False\n    Exit Sub\nStopped:\n    StopReason = Err.Description\n    Resume Recover\nRecover:\n    On Error GoTo 0\n",
        );
        out.push_str(&string_variable("StepFile", rescue.step_file));
        out.push_str(
            "    Dim Imported As Boolean\n    Imported = ImportFinished(MacroFolder() & StepFile)\n    FinishPart\n    Conclude True, Imported\nEnd Sub\n",
        );
    } else {
        out.push_str("    FinishPart\n    WriteResult False\n");
        if plan.dropping {
            out.push_str("    ReportDropped\n");
        }
        // Without a part there is nothing to measure, and the message says why.
        out.push_str(
            "    Exit Sub\nStopped:\n    StopReason = Err.Description\n    Resume Recover\nRecover:\n    On Error GoTo 0\n    If Not Part Is Nothing Then\n        FinishPart\n        WriteResult False\n    End If\n    MsgBox \"Dutchman's rebuild stopped: \" & StopReason & \". The features before it are kept.\", vbExclamation\nEnd Sub\n",
        );
    }
    // Errors in these reach the handler of `main`.
    for (chunk, lines) in split.iter().enumerate() {
        let _ = write!(
            out,
            "\nPrivate Sub RunSteps{}()\n{lines}End Sub\n",
            chunk + 1
        );
    }
    let mut rows = vec![string_variable("DesignName", plan.design)];
    for (number, step) in plan.steps.iter().enumerate() {
        let id = step
            .id
            .map_or_else(|| "null".to_owned(), |id| id.to_string());
        rows.push(string_variable("StepTitle", &step.name));
        rows.push(format!("    StepRow {number}, \"{id}\"\n"));
    }
    procedure(&mut out, "StepRows", rows);
    out
}

/// Brings in the finished shape.
///
/// Unverified: `ISldWorks::GetCurrentMacroPathName`, `LoadFile4`,
/// `IPartDoc::CreateFeatureFromBody3`, `IMassProperty2::SurfaceArea` and `CenterOfMass`, and
/// deleting bodies with `IFeatureManager::InsertDeleteBody2`.
const IMPORT: &str = r#"
Private Function MacroFolder() As String
    Dim Path As String
    Path = swApp.GetCurrentMacroPathName()
    MacroFolder = Left(Path, InStrRev(Path, "\"))
End Function

' Takes the partly rebuilt bodies out of the way.
Private Sub DropBodies(ByVal Bodies As Variant)
    On Error Resume Next
    If IsEmpty(Bodies) Then Exit Sub
    Dim I As Long
    For I = 0 To UBound(Bodies)
        Dim Body As Object
        Set Body = Bodies(I)
        Part.ClearSelection2 True
        Body.Select2 False, Nothing
        Dim Removed As Object
        Set Removed = Nothing
        Set Removed = Part.FeatureManager.InsertDeleteBody2(False)
        If Removed Is Nothing Then Body.HideBody True
    Next I
    Part.ClearSelection2 True
End Sub

' The partly rebuilt bodies go only once every body of the STEP file is in the part.
Private Function ImportFinished(ByVal Path As String) As Boolean
    On Error GoTo Failed
    If Not Part.SketchManager.ActiveSketch Is Nothing Then Part.SketchManager.InsertSketch True
    Dim Errors As Long
    Dim Source As Object
    Set Source = swApp.LoadFile4(Path, "r", Nothing, Errors)
    If Source Is Nothing Then Exit Function
    Dim Bodies As Variant
    Bodies = Source.GetBodies2(0, False)
    If IsEmpty(Bodies) Then Exit Function
    Dim Partly As Variant
    Partly = Part.GetBodies2(0, False)
    Dim I As Long
    For I = 0 To UBound(Bodies)
        Dim Body As Object
        Set Body = Bodies(I).Copy
        If Part.CreateFeatureFromBody3(Body, False, 0) Is Nothing Then Exit Function
    Next I
    swApp.CloseDoc Source.GetTitle
    DropBodies Partly
    ImportFinished = True
Failed:
End Function
"#;

/// Measures the part.
const MEASURE: &str = r#"
' Volume (mm3), area (mm2), and tight box (mm) of the visible solid bodies.
Private Function Measure(ByRef Volume As Double, ByRef Area As Double, ByRef Low() As Double, ByRef High() As Double) As Boolean
    On Error GoTo Missing
    Dim Mass As Object
    Set Mass = Part.Extension.CreateMassProperty2()
    Mass.UseSystemUnits = True
    Volume = Mass.Volume * 1000000000#
    Area = Mass.SurfaceArea * 1000000#
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, True)
    Dim I As Long
    Dim K As Long
    Dim Side As Long
    Dim X As Double
    Dim Y As Double
    Dim Z As Double
    For I = 0 To UBound(Bodies)
        Dim Body As Object
        Set Body = Bodies(I)
        For K = 0 To 2
            For Side = -1 To 1 Step 2
                Body.GetExtremePoint IIf(K = 0, Side, 0), IIf(K = 1, Side, 0), IIf(K = 2, Side, 0), X, Y, Z
                Dim Reach As Double
                Reach = 1000 * Choose(K + 1, X, Y, Z)
                If Side < 0 Then
                    If I = 0 Or Reach < Low(K) Then Low(K) = Reach
                Else
                    If I = 0 Or Reach > High(K) Then High(K) = Reach
                End If
            Next Side
        Next K
    Next I
    Measure = True
Missing:
End Function
"#;

/// Compares measures with the finished shape.
const COMPARE: &str = r#"
Private Function Agrees(ByVal Found As Double, ByVal Wanted As Double) As Boolean
    Agrees = Abs(Found - Wanted) <= VOLUME_TOLERANCE * Abs(Wanted) + 0.000001
End Function

Private Function Reaches(ByVal Found As Double, ByVal Wanted As Double) As Boolean
    Reaches = Abs(Found - Wanted) <= BOX_TOLERANCE_MM
End Function
"#;

/// Counts the bodies.
const COUNT: &str = r#"
Private Function BodyCount() As Long
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, True)
    If Not IsEmpty(Bodies) Then BodyCount = UBound(Bodies) + 1
End Function
"#;

/// Checks the part after a step.
const STEP_CHECK: &str = r#"
' The part right after a step, against the design right after the same step.
Private Sub StepCheck(ByVal Bodies As Long, ByVal Volume As Double, ByVal LowX As Double, ByVal LowY As Double, ByVal LowZ As Double, ByVal HighX As Double, ByVal HighY As Double, ByVal HighZ As Double)
    If BodyCount() <> Bodies Then Fail "after this step the part has " & BodyCount() & " bodies, and the design " & Bodies
    If Bodies = 0 Then Exit Sub
    Dim Found As Double
    Dim Area As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    If Not Measure(Found, Area, Low, High) Then Fail "the part could not be measured after this step"
    If Not Agrees(Found, Volume) Then Fail "after this step the volume is " & Found & " mm3, and the design's " & Volume
    Dim Same As Boolean
    Same = Reaches(Low(0), LowX) And Reaches(Low(1), LowY) And Reaches(Low(2), LowZ)
    Same = Same And Reaches(High(0), HighX) And Reaches(High(1), HighY) And Reaches(High(2), HighZ)
    If Not Same Then Fail "after this step the part's box differs from the design's"
End Sub
"#;

/// Writes the result file.
const RESULT: &str = r#"
' A JSON number: a period in every locale, and a digit before it.
Private Function JsonNumber(ByVal Value As Double) As String
    Dim Text As String
    Text = Trim(Str(Value))
    If Left(Text, 1) = "." Then Text = "0" & Text
    If Left(Text, 2) = "-." Then Text = "-0" & Mid(Text, 2)
    JsonNumber = Text
End Function

Private Function JsonPoint(ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As String
    JsonPoint = "[" & JsonNumber(X) & "," & JsonNumber(Y) & "," & JsonNumber(Z) & "]"
End Function

' A JSON string of printable ASCII; everything else is escaped.
Private Function JsonText(ByVal Text As String) As String
    Dim Out As String
    Dim I As Long
    Dim Code As Long
    For I = 1 To Len(Text)
        Code = AscW(Mid(Text, I, 1))
        If Code < 0 Then Code = Code + 65536
        If Code = 34 Or Code = 92 Then
            Out = Out & "\" & ChrW(Code)
        ElseIf Code < 32 Or Code > 126 Then
            Out = Out & "\u" & Right("000" & Hex(Code), 4)
        Else
            Out = Out & ChrW(Code)
        End If
    Next I
    JsonText = """" & Out & """"
End Function

' One step of the result file; the step after the last one rebuilt is the one that failed.
Private Sub StepRow(ByVal Index As Long, ByVal Id As String)
    Dim Outcome As String
    Dim Reason As String
    Reason = "null"
    If Index < Rebuilt Then
        Outcome = "rebuilt"
    ElseIf Index = Rebuilt Then
        Outcome = "failed"
        Reason = JsonText(StopReason)
    Else
        Outcome = "not_run"
    End If
    If Index > 0 Then ResultSteps = ResultSteps & "," & vbCrLf
    ResultSteps = ResultSteps & "{""id"":" & Id & ",""name"":" & JsonText(StepTitle) & ",""outcome"":""" & Outcome & """,""reason"":" & Reason & "}"
End Sub

Private Function CenterJson() As String
    CenterJson = "null"
    On Error GoTo Missing
    Dim Mass As Object
    Set Mass = Part.Extension.CreateMassProperty2()
    Mass.UseSystemUnits = True
    Dim Center As Variant
    Center = Mass.CenterOfMass
    CenterJson = JsonPoint(1000 * Center(0), 1000 * Center(1), 1000 * Center(2))
Missing:
End Function

Private Function FaceCount() As String
    FaceCount = "null"
    On Error GoTo Missing
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, True)
    Dim Count As Long
    Dim I As Long
    If Not IsEmpty(Bodies) Then
        For I = 0 To UBound(Bodies)
            Count = Count + UBound(Bodies(I).GetFaces()) + 1
        Next I
    End If
    FaceCount = CStr(Count)
Missing:
End Function

' The result for unattended runs: dutchman.rebuild-result/1, beside the macro.
Private Sub WriteResult(ByVal Imported As Boolean)
    On Error Resume Next
    ResultSteps = ""
    StepRows
    Dim Volume As Double
    Dim Area As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    Dim Sizes As String
    Sizes = """volume_mm3"":null,""area_mm2"":null,""bbox_mm"":null"
    If Measure(Volume, Area, Low, High) Then
        Sizes = """volume_mm3"":" & JsonNumber(Volume) & ",""area_mm2"":" & JsonNumber(Area) & ",""bbox_mm"":[" & JsonPoint(Low(0), Low(1), Low(2)) & "," & JsonPoint(High(0), High(1), High(2)) & "]"
    End If
    Dim Channel As Integer
    Channel = FreeFile
    Open swApp.GetCurrentMacroPathName() & "-result.json" For Output As #Channel
    Print #Channel, "{""schema"":""dutchman.rebuild-result/1"",""target"":""solidworks"","
    Print #Channel, """design"":" & JsonText(DesignName) & ",""script_id"":""" & SCRIPT_ID & ""","
    Print #Channel, """steps"":["
    Print #Channel, ResultSteps
    Print #Channel, "],""finished_shape"":" & IIf(Imported, "true", "false") & ","
    Print #Channel, Sizes & ","
    Print #Channel, """center_mm"":" & CenterJson() & ",""bodies"":" & BodyCount() & ",""faces"":" & FaceCount() & ","
    Print #Channel, """dropped_constraints"":" & (Dropped + SKIPPED_CONSTRAINTS) & "}"
    Close #Channel
End Sub
"#;

/// Checks the finished part and says how the rebuild went.
const CONCLUDE: &str = r#"
' One message, and the result file.
Private Sub Conclude(ByVal FellBack As Boolean, ByVal Imported As Boolean)
    Dim Volume As Double
    Dim Area As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    Dim Same As Boolean
    If Measure(Volume, Area, Low, High) Then
        Same = Agrees(Volume, EXPECTED_VOLUME) And Agrees(Area, EXPECTED_AREA)
        Same = Same And Reaches(Low(0), EXPECTED_LOW_X) And Reaches(High(0), EXPECTED_HIGH_X)
        Same = Same And Reaches(Low(1), EXPECTED_LOW_Y) And Reaches(High(1), EXPECTED_HIGH_Y)
        Same = Same And Reaches(Low(2), EXPECTED_LOW_Z) And Reaches(High(2), EXPECTED_HIGH_Z)
    End If
    Dim Message As String
    If FellBack Then
        Message = "The history ends before " & StepName & " (" & StopReason & "). "
        If Imported Then
            Message = Message & "The finished shape was brought in from the STEP file."
        Else
            Message = Message & "The finished shape could not be read from " & StepFile & ". Keep that file beside the macro."
        End If
    ElseIf Same Then
        Message = "The history was rebuilt, and its volume, area, and box match the design."
    Else
        Message = "The history was rebuilt, but its volume, area, or box differs from the design."
    End If
    Message = Message & vbCrLf & "Volume " & Volume & " mm3 (design " & EXPECTED_VOLUME & "), area " & Area & " mm2 (design " & EXPECTED_AREA & ")."
    If Dropped > 0 Then Message = Message & vbCrLf & Dropped & " sketch relations, dimensions, or equations could not be added."
    WriteResult Imported
    MsgBox Message, vbInformation
End Sub
"#;

/// The helpers of a macro's end, and whether only a macro with a finished shape needs them.
pub(crate) const PRELUDES: [(bool, &str); 7] = [
    (true, IMPORT),
    (false, MEASURE),
    (true, COMPARE),
    (false, COUNT),
    (true, STEP_CHECK),
    (false, RESULT),
    (true, CONCLUDE),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_id_is_the_hash_of_the_script_without_its_line() {
        let mut script = "one\ntwo\n".to_owned();
        identify(&mut script, 4);
        let (with_id, without): (Vec<&str>, Vec<&str>) = script
            .split_inclusive('\n')
            .partition(|line| line.contains("DUTCHMAN_SCRIPT_ID"));
        assert_eq!(without.concat(), "one\ntwo\n");
        assert_eq!(with_id.len(), 1);
        // SHA-256 of "one\ntwo\n".
        assert!(with_id.concat().contains(HASH));
    }

    const HASH: &str = "c3f9c8c283a2b1f2f1896f27a01cbe3cddc0c9d93f752e4639035a0f5b36f6e8";
}
