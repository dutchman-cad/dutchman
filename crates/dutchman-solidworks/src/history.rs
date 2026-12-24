//! The end of a history macro: measuring the rebuilt part against the converted design, and
//! bringing in the finished shape from a STEP file beside the macro when a step cannot be
//! rebuilt. A step left out of the macro and a step that fails while it runs end alike.
use std::fmt::Write as _;

use dutchman_solidcraft::saved::{Finished, StepMeasure};
use sha2::{Digest, Sha256};

use crate::assemble::{parts, Original};
use crate::generate::{decimal, string_variable};

/// What a history macro falls back to and is checked against.
pub(crate) struct Rescue<'a> {
    pub(crate) finished: &'a Finished,
    /// The STEP file's name, in the macro's folder.
    pub(crate) step_file: &'a str,
    pub(crate) design: &'a str,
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
    /// Every step of the design that is not suppressed, in order.
    pub(crate) steps: &'a [Step],
    /// For each step the macro rebuilds, the number of feature procedures up to its end.
    pub(crate) ends: &'a [usize],
    pub(crate) globals: bool,
    /// The first step the macro cannot rebuild, and why.
    pub(crate) stopped: Option<&'a (String, String)>,
}

/// The `Fail` of a macro that cannot fall back, as the shared prelude writes it.
pub(crate) const FAIL_STOPS: &str = r#"Private Sub Fail(ByVal What As String)
    MsgBox "Dutchman's rebuild stopped: " & What & ". The features before it are kept.", vbExclamation
    End
End Sub
"#;

pub(crate) const NO_PART_RAISES: &str = "If Part Is Nothing Then Fail \"SolidWorks did not open a new part; set a default part template in the system options\"";

/// A history macro's `Fail` raises for its handler, which does not stand yet when no part
/// opens, so that case ends with its message here.
pub(crate) const NO_PART_STOPS: &str = "If Part Is Nothing Then\n        MsgBox \"SolidWorks did not open a new part; set a default part template in the system options.\", vbExclamation\n        End\n    End If";

pub(crate) const FAIL_RAISES: &str = r#"Private Sub Fail(ByVal What As String)
    Err.Raise vbObjectError + 513, "Dutchman", What
End Sub
"#;

/// The module declarations of a history macro: the expected measures and what the result
/// file is made from.
pub(crate) fn declarations(rescue: &Rescue<'_>, skipped: usize) -> Result<String, String> {
    let finished = rescue.finished;
    let [low, high] = finished.bbox_mm;
    let mut out = String::from(
        "Dim StepFile As String\nDim StepName As String\nDim StepTitle As String\nDim StopReason As String\nDim DesignName As String\nDim ResultSteps As String\nDim Rebuilt As Long\n",
    );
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
    out.push_str(TOLERANCES);
    let _ = writeln!(out, "Const EXPECTED_BODIES As Long = {}", finished.bodies);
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

/// The procedures of `PRELUDE` that import a finished shape and check a step.
pub(crate) fn step_prelude() -> &'static str {
    PRELUDE
        .split_once("\n' A JSON number")
        .map_or(PRELUDE, |(steps, _)| steps)
}

/// The procedures of `PRELUDE` that write JSON values and the rows of a result file.
pub(crate) fn rows_prelude() -> &'static str {
    let from = PRELUDE.find("\n' A JSON number").unwrap_or_default();
    let to = PRELUDE
        .find("\nPrivate Function CenterJson")
        .unwrap_or(PRELUDE.len());
    PRELUDE.get(from..to).unwrap_or_default()
}

/// The lines of the procedure that lists `steps` in the result file.
pub(crate) fn step_rows(steps: &[Step]) -> Vec<String> {
    let mut rows = Vec::new();
    for (number, step) in steps.iter().enumerate() {
        let id = step
            .id
            .map_or_else(|| "null".to_owned(), |id| id.to_string());
        rows.push(string_variable("StepTitle", &step.name));
        rows.push(format!("    StepRow {number}, \"{id}\"\n"));
    }
    rows
}

/// The lines that run a history's steps, each checked where SolidCraft measured it, up to the
/// step it stops at.
pub(crate) fn step_lines(
    steps: &[Step],
    mut first: usize,
    ends: &[usize],
    measured: &[StepMeasure],
    stopped: Option<&(String, String)>,
) -> Vec<String> {
    let mut run = Vec::new();
    for (number, (step, &end)) in steps.iter().zip(ends).enumerate() {
        run.push(string_variable("StepName", &step.name));
        for feature in first..end {
            run.push(format!("    Feature{}\n", feature + 1));
        }
        first = end;
        let check = step.id.and_then(|id| {
            let measure = measured.iter().find(|m| m.id == id)?;
            step_check(measure)
        });
        run.extend(check);
        run.push(format!("    Rebuilt = {}\n", number + 1));
    }
    if let Some((name, reason)) = stopped {
        run.push(string_variable("StepName", name));
        run.push(string_variable("StopReason", reason));
        run.push("    Err.Raise vbObjectError + 513, \"Dutchman\", StopReason\n".to_owned());
    }
    run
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
pub(crate) fn procedure(out: &mut String, name: &str, mut lines: Vec<String>) {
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

/// `main` of a history macro, the steps it runs, and the rows of its result file.
pub(crate) fn main_sub(plan: &Plan<'_>, rescue: &Rescue<'_>) -> String {
    let mut run = step_lines(
        plan.steps,
        0,
        plan.ends,
        &rescue.finished.steps,
        plan.stopped,
    );
    let split = parts(&mut run);
    let mut out = String::from("\nSub main()\n    StartPart\n    On Error GoTo Stopped\n");
    // Read by the fallback, and to compare the bodies of a part that has several.
    out.push_str(&string_variable("StepFile", rescue.step_file));
    if plan.globals {
        out.push_str("    Globals\n");
    }
    for chunk in 1..=split.len() {
        let _ = writeln!(out, "    RunSteps{chunk}");
    }
    out.push_str(&run.concat());
    out.push_str(
        "    FinishPart\n    Conclude False, False\n    Exit Sub\nStopped:\n    StopReason = Err.Description\n    Resume Recover\nRecover:\n    On Error GoTo 0\n",
    );
    out.push_str(
        "    Dim Imported As Boolean\n    Imported = ImportFinished(MacroFolder() & StepFile)\n    FinishPart\n    Conclude True, Imported\nEnd Sub\n",
    );
    // Errors in these reach the handler of `main`.
    for (chunk, lines) in split.iter().enumerate() {
        let _ = write!(
            out,
            "\nPrivate Sub RunSteps{}()\n{lines}End Sub\n",
            chunk + 1
        );
    }
    let mut rows = vec![string_variable("DesignName", rescue.design)];
    rows.extend(step_rows(plan.steps));
    procedure(&mut out, "StepRows", rows);
    out
}

/// Volume, area, and box of the part, and the folder the macro reads its files from. Unverified:
/// `ISldWorks::GetCurrentMacroPathName`, `IMassProperty2::SurfaceArea`, and
/// `IBody2::GetExtremePoint`.
pub(crate) const MEASURE_PRELUDE: &str = r#"
Private Function MacroFolder() As String
    Dim Path As String
    Path = swApp.GetCurrentMacroPathName()
    MacroFolder = Left(Path, InStrRev(Path, "\"))
End Function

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

Private Function Agrees(ByVal Found As Double, ByVal Wanted As Double) As Boolean
    Agrees = Abs(Found - Wanted) <= VOLUME_TOLERANCE * Abs(Wanted) + 0.000001
End Function

Private Function Reaches(ByVal Found As Double, ByVal Wanted As Double) As Boolean
    Reaches = Abs(Found - Wanted) <= BOX_TOLERANCE_MM
End Function

' The number of visible solid bodies, and each one's volume (mm3), smallest first.
Private Function BodyVolumes(ByRef Sizes() As Double) As Long
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, True)
    If IsEmpty(Bodies) Then Exit Function
    ReDim Sizes(0 To UBound(Bodies))
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Bodies)
        Dim Properties As Variant
        Properties = Bodies(I).GetMassProperties(1#)
        Dim Volume As Double
        Volume = Properties(3) * 1000000000#
        J = I
        Do While J > 0
            If Sizes(J - 1) <= Volume Then Exit Do
            Sizes(J) = Sizes(J - 1)
            J = J - 1
        Loop
        Sizes(J) = Volume
    Next I
    BodyVolumes = UBound(Bodies) + 1
End Function

' Whether each body has the volume of one body of the other shape.
Private Function SameSizes(ByRef Found() As Double, ByRef Wanted() As Double, ByVal Count As Long) As Boolean
    Dim I As Long
    For I = 0 To Count - 1
        If Not Agrees(Found(I), Wanted(I)) Then Exit Function
    Next I
    SameSizes = True
End Function
"#;

/// Brings an imported body in from its STEP file. Unverified: `ISldWorks::LoadFile4`,
/// `IPartDoc::CreateFeatureFromBody3`, and renaming the feature it returns.
pub(crate) const IMPORT_PRELUDE: &str = r#"
' Every solid body of a STEP file beside the macro, as imported features.
Private Function ImportBody(ByVal Path As String, ByVal Title As String) As Object
    Dim Errors As Long
    Dim Source As Object
    Set Source = swApp.LoadFile4(MacroFolder() & Path, "r", Nothing, Errors)
    If Source Is Nothing Then Fail "the body of " & Title & " could not be read from " & Path & "; keep that file beside the macro"
    Dim Bodies As Variant
    Bodies = Source.GetBodies2(0, False)
    If IsEmpty(Bodies) Then Fail Path & " holds no solid body"
    Dim I As Long
    For I = 0 To UBound(Bodies)
        Dim Body As Object
        Set Body = Bodies(I).Copy
        Dim Feat As Object
        Set Feat = Part.CreateFeatureFromBody3(Body, False, 0)
        If Feat Is Nothing Then Fail "the body of " & Title & " could not be imported"
        If I = 0 Then
            Feat.Name = Title
            Set ImportBody = Feat
        End If
    Next I
    swApp.CloseDoc Source.GetTitle
    swApp.ActivateDoc3 Part.GetTitle, False, 0, Errors
    Part.ClearSelection2 True
End Function
"#;

/// How close a rebuilt part has to come: a relative volume and a box edge, close enough that a
/// small wrong fillet shows.
pub(crate) const TOLERANCES: &str =
    "Const VOLUME_TOLERANCE As Double = 0.000001\nConst BOX_TOLERANCE_MM As Double = 0.001\n";

/// The one message a macro without a fallback ends with. With the original geometry, it
/// compares the part with it, measured the same way.
pub(crate) fn closing(original: Option<&Original<'_>>, skipped: usize) -> String {
    let mut out = String::from("\nPrivate Sub TellResult()\n    Dim Message As String\n");
    match original {
        Some(original) => {
            // The file name is made of safe characters only.
            let _ = writeln!(out, "    Message = \"{}\"", original.step_file);
            out.push_str("    Message = Compared(Message)\n");
        }
        None => out.push_str(
            "    Message = \"Every step ran. Nothing was compared: Dutchman had no measured shape of this design. Check its volume, area, and box against the original.\"\n",
        ),
    }
    if skipped > 0 {
        let _ = writeln!(
            out,
            "    Message = Message & vbCrLf & \"{skipped} sketch constraints were not carried over.\""
        );
    }
    out.push_str(
        "    If Dropped > 0 Then Message = Message & vbCrLf & Dropped & \" sketch relations, dimensions, or equations could not be added.\"\n    MsgBox Message, vbInformation\nEnd Sub\n",
    );
    if original.is_some() {
        out.push_str(COMPARED);
    }
    out
}

/// Unverified: that `IModelDoc2::ActivateDoc3` returns to the part after the original was read.
const COMPARED: &str = r#"
' What to say of the part beside the original shape in a STEP file beside the macro.
Private Function Compared(ByVal Shape As String) As String
    Compared = "Every step ran, but nothing was compared: " & Shape & " could not be read and measured. Keep that file beside the macro."
    On Error GoTo Missing
    Dim Volume As Double
    Dim Area As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    If Not Measure(Volume, Area, Low, High) Then
        Compared = "Every step ran, but the part could not be measured, so nothing was compared."
        Exit Function
    End If
    Dim Sizes() As Double
    Dim Count As Long
    Count = BodyVolumes(Sizes)
    Dim Errors As Long
    Dim Source As Object
    Set Source = swApp.LoadFile4(MacroFolder() & Shape, "r", Nothing, Errors)
    If Source Is Nothing Then Exit Function
    Dim Kept As Object
    Set Kept = Part
    Set Part = Source
    Dim Wanted As Double
    Dim Surface As Double
    Dim Least(2) As Double
    Dim Most(2) As Double
    Dim Known As Boolean
    Known = Measure(Wanted, Surface, Least, Most)
    Dim Others() As Double
    Dim Expected As Long
    If Known Then Expected = BodyVolumes(Others)
    Set Part = Kept
    swApp.CloseDoc Source.GetTitle
    swApp.ActivateDoc3 Part.GetTitle, False, 0, Errors
    If Not Known Then Exit Function
    Dim Same As Boolean
    Same = Agrees(Volume, Wanted) And Agrees(Area, Surface)
    Dim K As Long
    For K = 0 To 2
        Same = Same And Reaches(Low(K), Least(K)) And Reaches(High(K), Most(K))
    Next K
    If Count <> Expected Then
        Same = False
    ElseIf Count > 1 Then
        If Not SameSizes(Sizes, Others, Count) Then Same = False
    End If
    If Same Then
        Compared = "The history was rebuilt, and its bodies, volume, area, and box match the original."
    Else
        Compared = "The history was rebuilt, but its bodies, volume, area, or box differ from the original."
    End If
    Compared = Compared & vbCrLf & "Bodies " & Count & " (original " & Expected & ")."
    Compared = Compared & vbCrLf & "Volume " & Volume & " mm3 (original " & Wanted & "), area " & Area & " mm2 (original " & Surface & ")."
    Exit Function
Missing:
    If Not Kept Is Nothing Then Set Part = Kept
End Function
"#;

/// Unverified: `ISldWorks::LoadFile4`,
/// `IPartDoc::CreateFeatureFromBody3`, `IMassProperty2::SurfaceArea` and `CenterOfMass`, and
/// deleting bodies with `IFeatureManager::InsertDeleteBody2`.
pub(crate) const PRELUDE: &str = r#"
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

Private Function BodyCount() As Long
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, True)
    If Not IsEmpty(Bodies) Then BodyCount = UBound(Bodies) + 1
End Function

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

' The body volumes of the finished shape in its STEP file, or -1 when it cannot be read.
Private Function StepVolumes(ByRef Sizes() As Double) As Long
    StepVolumes = -1
    On Error GoTo Missing
    Dim Errors As Long
    Dim Source As Object
    Set Source = swApp.LoadFile4(MacroFolder() & StepFile, "r", Nothing, Errors)
    If Source Is Nothing Then Exit Function
    Dim Kept As Object
    Set Kept = Part
    Set Part = Source
    StepVolumes = BodyVolumes(Sizes)
    Set Part = Kept
    swApp.CloseDoc Source.GetTitle
    swApp.ActivateDoc3 Part.GetTitle, False, 0, Errors
    Exit Function
Missing:
    If Not Kept Is Nothing Then Set Part = Kept
    StepVolumes = -1
End Function

' One message, and the result file.
Private Sub Conclude(ByVal FellBack As Boolean, ByVal Imported As Boolean)
    Dim Volume As Double
    Dim Area As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    Dim Same As Boolean
    Dim Measured As Boolean
    Measured = Measure(Volume, Area, Low, High)
    If Measured Then
        Same = Agrees(Volume, EXPECTED_VOLUME) And Agrees(Area, EXPECTED_AREA)
        Same = Same And Reaches(Low(0), EXPECTED_LOW_X) And Reaches(High(0), EXPECTED_HIGH_X)
        Same = Same And Reaches(Low(1), EXPECTED_LOW_Y) And Reaches(High(1), EXPECTED_HIGH_Y)
        Same = Same And Reaches(Low(2), EXPECTED_LOW_Z) And Reaches(High(2), EXPECTED_HIGH_Z)
    End If
    Dim Sizes() As Double
    Dim Count As Long
    If Measured Then Count = BodyVolumes(Sizes)
    If Count <> EXPECTED_BODIES Then Same = False
    ' With several bodies, each is also compared with one of the finished shape's.
    Dim Unsized As Boolean
    If Not FellBack And Same And Count > 1 Then
        Dim Others() As Double
        Dim Theirs As Long
        Theirs = StepVolumes(Others)
        If Theirs = Count Then
            If Not SameSizes(Sizes, Others, Count) Then Same = False
        Else
            Unsized = True
        End If
    End If
    Dim Message As String
    If FellBack Then
        Message = "The history ends before " & StepName & " (" & StopReason & "). "
        If Imported Then
            Message = Message & "The finished shape was brought in from the STEP file."
        Else
            Message = Message & "The finished shape could not be read from " & StepFile & ". Keep that file beside the macro."
        End If
    ElseIf Not Measured Then
        Message = "The history was rebuilt, but the part could not be measured, so nothing was compared with the design."
    ElseIf Not Same Then
        Message = "The history was rebuilt, but its bodies, volume, area, or box differ from the design."
    ElseIf Unsized Then
        Message = "The history was rebuilt, and its body count, volume, area, and box match the design. The bodies' own volumes could not be compared."
    Else
        Message = "The history was rebuilt, and its bodies, volume, area, and box match the design."
    End If
    If Measured Then
        Message = Message & vbCrLf & "Volume " & Volume & " mm3 (design " & EXPECTED_VOLUME & "), area " & Area & " mm2 (design " & EXPECTED_AREA & ")."
        Message = Message & vbCrLf & "Bodies " & Count & " (design " & EXPECTED_BODIES & ")."
    Else
        Message = Message & vbCrLf & "The design has volume " & EXPECTED_VOLUME & " mm3 and area " & EXPECTED_AREA & " mm2."
    End If
    If Dropped > 0 Then Message = Message & vbCrLf & Dropped & " sketch relations, dimensions, or equations could not be added."
    WriteResult Imported
    MsgBox Message, vbInformation
End Sub
"#;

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
