//! One macro for a design with several components: each component's steps build a part file of
//! its own, and an assembly takes each part wherever the design has it, fixed.
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use dutchman_core::placement::{column, rigid};
use dutchman_solidcraft::saved::{Finished, SavedPart};
use serde_json::Value;

use crate::assemble::{self, parts, State};
use crate::generate::{decimal, string_variable, text, MAX_ROWS};
use crate::history::{self, Step};
use crate::relations::Equations;

/// The most places an assembly takes.
const MAX_PLACES: usize = 1_000;
/// The most components built one by one.
const MAX_COMPONENTS: usize = 100;
/// How deep a row's references are looked for.
const MAX_NESTING: usize = 32;

const REACHES: &str =
    "steps that reach into another component are not supported yet in SolidWorks output";

/// One component, and what a macro holds it against.
pub(crate) struct Component<'a> {
    pub(crate) part: &'a SavedPart,
    pub(crate) finished: Option<&'a Finished>,
    /// The part file's name without its number or ending.
    pub(crate) stem: String,
    /// The STEP file of the finished shape, in the macro's folder.
    pub(crate) step_file: Option<String>,
}

/// What a component's steps came to.
pub(crate) struct Laid {
    pub(crate) listed: Vec<Step>,
    /// The first step that is not rebuilt, and why, with its id.
    pub(crate) stopped: Option<(String, String)>,
    pub(crate) stopped_id: Option<String>,
    /// The procedures of the component, and the end of each step among them.
    pub(crate) first: usize,
    pub(crate) ends: Vec<usize>,
}

/// The parts of the macro that are the assembly's.
pub(crate) struct Main<'a> {
    pub(crate) components: &'a [Component<'a>],
    pub(crate) laid: &'a [Laid],
    /// For each component, the rotation by columns and the translation in meters of each place.
    places: Vec<Vec<[f64; 12]>>,
    whole: Option<&'a Finished>,
    design: &'a str,
    stem: &'a str,
    /// Sketch constraints left out.
    skipped: usize,
}

/// What the macro was written from.
pub(crate) struct Assembled {
    pub(crate) text: String,
    pub(crate) notes: Vec<(String, String)>,
    pub(crate) laid: Vec<Laid>,
    pub(crate) files: Vec<(String, Vec<u8>)>,
}

/// The names of the bodies a component's steps make.
fn bodies_of(rows: &[Value]) -> HashSet<&str> {
    rows.iter()
        .flat_map(|row| {
            ["body_names", "requested_body_names"]
                .into_iter()
                .filter_map(move |key| row.get(key)?.as_array())
                .flatten()
        })
        .filter_map(Value::as_str)
        // An imported body goes by its step's name.
        .chain(
            rows.iter()
                .filter(|row| text(row, "type") == Some("import"))
                .filter_map(|row| text(row, "name")),
        )
        .collect()
}

/// Whether a value names one of `features` as one it is placed by or repeats.
fn refers(value: &Value, features: &HashSet<u64>, depth: usize) -> bool {
    if depth > MAX_NESTING {
        return true;
    }
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            let named = match key.as_str() {
                "origin_feature" | "feature" => {
                    value.as_u64().is_some_and(|id| features.contains(&id))
                }
                "features" => value.as_array().is_some_and(|ids| {
                    ids.iter()
                        .any(|id| id.as_u64().is_some_and(|id| features.contains(&id)))
                }),
                _ => false,
            };
            named || refers(value, features, depth + 1)
        }),
        Value::Array(items) => items.iter().any(|item| refers(item, features, depth + 1)),
        _ => false,
    }
}

/// Whether a step works on, or is placed by, another component's steps or bodies. A sketch
/// keeps its own plane, whatever it was drawn on.
fn reaches(row: &Value, features: &HashSet<u64>, bodies: &HashSet<&str>) -> bool {
    if text(row, "type") == Some("sketch") {
        return false;
    }
    let listed = ["bodies", "tools", "targets", "participants"]
        .into_iter()
        .filter_map(|key| row.get(key)?.as_array())
        .flatten();
    let single = ["body", "target"]
        .into_iter()
        .filter_map(|key| row.get(key));
    listed
        .chain(single)
        .filter_map(Value::as_str)
        .any(|body| bodies.contains(body))
        || refers(row, features, 0)
}

/// The place's rotation by columns, and its translation in meters.
fn place(part: &SavedPart) -> Result<Vec<[f64; 12]>, String> {
    part.placements
        .iter()
        .map(|placement| {
            let (rigid, mirrored) = rigid(&placement.transform).map_err(|_| {
                "scaled or sheared components are not supported yet in SolidWorks output".to_owned()
            })?;
            if mirrored {
                return Err(
                    "mirrored components are not supported yet in SolidWorks output".to_owned(),
                );
            }
            let mut out = [0.0; 12];
            let [x, y, z, shift] = [0, 1, 2, 3].map(|c| column(&rigid, c));
            let meters = shift.map(|v| v / 1000.0);
            for (slot, value) in out.iter_mut().zip([x, y, z, meters].into_iter().flatten()) {
                *slot = value;
            }
            Ok(out)
        })
        .collect()
}

/// Writes the macro that builds the `components` of `design` and puts them in an assembly named
/// for `stem`.
/// `whole` is the finished shape of the design.
pub(crate) fn build<'a>(
    components: &'a [Component<'a>],
    whole: Option<&'a Finished>,
    (design, stem): (&'a str, &'a str),
    values: &BTreeMap<String, String>,
    equations: &Equations,
) -> Result<Assembled, String> {
    if components.len() > MAX_COMPONENTS {
        return Err("more than 100 components are not supported yet in SolidWorks output".into());
    }
    let places = components
        .iter()
        .map(|component| place(component.part))
        .collect::<Result<Vec<_>, _>>()?;
    if places.iter().map(Vec::len).sum::<usize>() > MAX_PLACES {
        return Err("more than 1000 placed components are not supported yet".into());
    }
    let rows: Vec<&[Value]> = components
        .iter()
        .map(|component| {
            let mapping = &component.part.mapping;
            mapping.features.as_deref().unwrap_or(&mapping.sketches)
        })
        .collect();
    if rows.iter().map(|rows| rows.len()).sum::<usize>() > MAX_ROWS {
        return Err("a history this large is not supported yet in SolidWorks output".into());
    }
    let mut state = State::default();
    let mut laid = Vec::new();
    let mut axes = 0;
    for (number, (component, own)) in components.iter().zip(&rows).enumerate() {
        let part = component.part;
        let mine: HashSet<u64> = own
            .iter()
            .filter_map(|row| row.get("id")?.as_u64())
            .collect();
        let made_here = bodies_of(own);
        let others = || {
            rows.iter()
                .enumerate()
                .filter(move |(other, _)| *other != number)
                .map(|(_, rows)| *rows)
        };
        let features: HashSet<u64> = others()
            .flatten()
            .filter_map(|row| row.get("id")?.as_u64())
            .filter(|id| !mine.contains(id))
            .collect();
        let bodies: HashSet<&str> = others()
            .flat_map(bodies_of)
            .filter(|body| !made_here.contains(body))
            .collect();
        state.next_component();
        let notes = state.notes.len();
        let first = state.procedure_count();
        let ends = state.ends().len();
        let refusal = |row: &Value| reaches(row, &features, &bodies).then(|| REACHES.to_owned());
        let mut made = assemble::lay_out(&mut state, own, values, equations, &refusal);
        // A history that cannot be read stops at its start.
        if let Err(why) = &part.mapping.features {
            if component.finished.is_none() {
                return Err(format!("component {:?}: {why}", part.name));
            }
            state.rewind(first, ends);
            made.ends_at_start(why);
        }
        if let Some((step, reason)) = &made.stopped {
            if component.finished.is_none() {
                return Err(format!(
                    "component {:?}, feature {step:?}: {reason}",
                    part.name
                ));
            }
        } else if state.procedure_count() == first {
            return Err(format!(
                "component {:?} has no history to rebuild in SolidWorks",
                part.name
            ));
        }
        for (subject, _) in state.notes.iter_mut().skip(notes) {
            *subject = format!("{}: {subject}", part.name);
        }
        axes = axes.max(made.axes);
        laid.push(Laid {
            listed: made.listed,
            stopped: made.stopped,
            stopped_id: made.stopped_id,
            first,
            ends: state.ends().get(ends..).unwrap_or_default().to_vec(),
        });
    }
    let main = Main {
        components,
        laid: &laid,
        places,
        whole,
        design,
        stem,
        skipped: state.skipped,
    };
    let text = assemble::assembly(&state, axes, equations, &main)?;
    Ok(Assembled {
        text,
        notes: state.notes,
        files: state.files,
        laid,
    })
}

fn measures(finished: &Finished) -> Result<String, String> {
    let [low, high] = finished.bbox_mm;
    let values: Vec<f64> = std::iter::once(finished.volume_mm3)
        .chain(low)
        .chain(high)
        .collect();
    if !values.iter().all(|value| value.is_finite()) {
        return Err("the finished shape has no usable measures".to_owned());
    }
    Ok(values
        .into_iter()
        .map(decimal)
        .collect::<Vec<_>>()
        .join(", "))
}

impl Main<'_> {
    pub(crate) fn declarations(&self, out: &mut String) {
        let count = self.components.len();
        let _ = writeln!(out, "Dim PartDocs(1 To {count}) As Object");
        let _ = writeln!(out, "Dim PartPaths(1 To {count}) As String");
        out.push_str(
            "Dim Assembly As Object\nDim Summary As String\nDim StepFile As String\nDim StepName As String\nDim StopReason As String\nDim Rebuilt As Long\nDim BoxLow(2) As Double\nDim BoxHigh(2) As Double\nDim Inserted As Long\nDim VolumeSum As Double\n",
        );
        // What the result file needs beside those.
        out.push_str(
            "Dim StepTitle As String\nDim ResultSteps As String\nDim Listed As Long\nDim FellBack As Boolean\nDim AreaSum As Double\nDim FaceSum As Long\nDim Moment(2) As Double\n",
        );
        out.push_str(history::TOLERANCES);
        let _ = writeln!(out, "Const SKIPPED_CONSTRAINTS As Long = {}", self.skipped);
    }

    /// `main`, the procedure of each component, and the assembly's.
    pub(crate) fn procedures(&self, globals: bool) -> Result<String, String> {
        let mut out = String::from(
            "\nSub main()\n    Dim Why As String\n    Set swApp = Application.SldWorks\n    Rebuilt = -1\n    On Error GoTo Halted\n    If MacroFolder() = \"\" Then Fail \"save the macro in a folder of its own, and run it from there\"\n",
        );
        for number in 1..=self.components.len() {
            let _ = writeln!(out, "    Component{number}");
        }
        out.push_str(
            "    BuildAssembly\n    WriteResult True\n    If Dropped > 0 Then Summary = Summary & vbCrLf & Dropped & \" sketch relations, dimensions, or equations could not be added.\"\n    MsgBox Summary, vbInformation\n    Exit Sub\nHalted:\n    Why = Err.Description\n    RestRows\n    WriteResult False\n    MsgBox \"Dutchman's rebuild stopped: \" & Why & \". The files saved before it are kept.\", vbExclamation\nEnd Sub\n",
        );
        for (index, (component, laid)) in self.components.iter().zip(self.laid).enumerate() {
            self.component(&mut out, index + 1, component, laid, globals)?;
        }
        self.rows(&mut out);
        let mut lines = Vec::new();
        for (index, places) in self.places.iter().enumerate() {
            for numbers in places {
                let numbers: Vec<String> = numbers.iter().copied().map(decimal).collect();
                lines.push(format!(
                    "    PlacePart {}, {}\n",
                    index + 1,
                    numbers.join(", ")
                ));
            }
        }
        match self.whole {
            Some(whole) => {
                let center = whole.center_mm.map(decimal).join(", ");
                lines.push(format!("    CheckWhole {}, {center}\n", measures(whole)?));
            }
            None => lines.push(
                "    Summary = Summary & vbCrLf & \"The assembly was not compared: Dutchman had no measured shape of the design.\"\n"
                    .to_owned(),
            ),
        }
        if self.skipped > 0 {
            lines.push(format!(
                "    Summary = Summary & vbCrLf & \"{} sketch constraints were not carried over.\"\n",
                self.skipped
            ));
        }
        // One entry, so that `parts` keeps the name and its use in one procedure.
        let title = string_variable("Title", self.stem);
        lines.push(format!("{title}    SaveAssembly Title\n"));
        let split = parts(&mut lines);
        out.push_str("\nPrivate Sub BuildAssembly()\n    Dim Title As String\n    StartAssembly\n");
        for chunk in 1..=split.len() {
            let _ = writeln!(out, "    BuildAssemblyPart{chunk}");
        }
        out.push_str(&lines.concat());
        out.push_str("End Sub\n");
        for (chunk, lines) in split.iter().enumerate() {
            let _ = write!(out, "\nPrivate Sub BuildAssemblyPart{}()\n", chunk + 1);
            if lines.contains("    Title = ") {
                out.push_str("    Dim Title As String\n");
            }
            out.push_str(lines);
            out.push_str("End Sub\n");
        }
        out.push_str(PRELUDE);
        Ok(out)
    }

    /// The rows of the result file: a procedure for each component, called when its steps are
    /// over, and one for the components a stopped macro did not come to.
    fn rows(&self, out: &mut String) {
        let mut rest = String::from("\nPrivate Sub RestRows()\n");
        for (index, laid) in self.laid.iter().enumerate() {
            let number = index + 1;
            let mut lines = vec![format!("    Listed = {number}\n")];
            if !laid.listed.is_empty() {
                lines.push(
                    "    If ResultSteps <> \"\" Then ResultSteps = ResultSteps & \",\" & vbCrLf\n"
                        .to_owned(),
                );
            }
            lines.extend(history::step_rows(&laid.listed));
            // The next component has not begun.
            lines.push("    Rebuilt = -1\n".to_owned());
            history::procedure(out, &format!("Rows{number}"), lines);
            let _ = writeln!(rest, "    If Listed < {number} Then Rows{number}");
        }
        out.push_str(&rest);
        out.push_str("End Sub\n");
        out.push_str(RESULT_HEAD);
        out.push_str(&string_variable("Design", self.design));
        out.push_str(RESULT_TAIL);
    }

    fn component(
        &self,
        out: &mut String,
        number: usize,
        component: &Component<'_>,
        laid: &Laid,
        globals: bool,
    ) -> Result<(), String> {
        let steps = component
            .finished
            .map_or(&[][..], |finished| finished.steps.as_slice());
        let lines = history::step_lines(
            &laid.listed,
            laid.first,
            &laid.ends,
            steps,
            laid.stopped.as_ref(),
        );
        let _ = write!(
            out,
            "\nPrivate Sub Component{number}()\n    Dim Title As String\n    StartPart\n    On Error GoTo Stopped\n    Rebuilt = 0\n    StepName = \"\"\n"
        );
        if let Some(step_file) = &component.step_file {
            // Whole on one line: `companion_files` looks for the name, and the value is in pieces.
            let _ = writeln!(out, "    ' Finished shape: {step_file}");
            out.push_str(&string_variable("StepFile", step_file));
        }
        if globals {
            out.push_str("    Globals\n");
        }
        let _ = writeln!(out, "    Steps{number}");
        out.push_str(&string_variable("Title", &component.stem));
        // The part is built: a check or a save that fails must not replace it.
        out.push_str("    FinishPart\n    On Error GoTo 0\n");
        let _ = writeln!(out, "    Rows{number}");
        if let Some(finished) = component.finished {
            let _ = writeln!(
                out,
                "    CheckPart Title, {}, {}, {}",
                measures(finished)?,
                decimal(finished.area_mm2),
                finished.bodies
            );
        } else {
            out.push_str(
                "    Summary = Summary & Title & \": every step ran; not compared.\" & vbCrLf\n",
            );
        }
        let _ = write!(
            out,
            "    SavePart {number}, Title\n    Exit Sub\nStopped:\n    StopReason = Err.Description\n    Resume Recover\nRecover:\n    On Error GoTo 0\n"
        );
        match component.finished {
            Some(finished) => {
                out.push_str(&string_variable("Title", &component.stem));
                let _ = write!(
                    out,
                    "    If Not ImportFinished(MacroFolder() & StepFile) Then Fail Title & \": the history ends before \" & StepName & \" (\" & StopReason & \"), and the finished shape could not be read from \" & StepFile\n    Summary = Summary & Title & \": the history ends before \" & StepName & \" (\" & StopReason & \"); its finished shape was brought in.\" & vbCrLf\n    FellBack = True\n    Rows{number}\n    FinishPart\n    CheckPart Title, {}, {}, {}\n    SavePart {number}, Title\nEnd Sub\n",
                    measures(finished)?,
                    decimal(finished.area_mm2),
                    finished.bodies
                );
            }
            None => {
                out.push_str(&string_variable("Title", &component.stem));
                out.push_str(
                    "    Fail Title & \", step \" & StepName & \": \" & StopReason\nEnd Sub\n",
                );
            }
        }
        history::procedure(out, &format!("Steps{number}"), lines);
        Ok(())
    }
}

/// Unverified: `IModelDocExtension::SaveAs`, `ISldWorks::GetUserPreferenceStringValue` with 9
/// for the assembly template, `ISldWorks::NewDocument`, `IAssemblyDoc::AddComponent5`,
/// `UnfixComponent`, and `FixComponent`, `IComponent2::Select4`, `SetTransformAndSolve2`, and
/// `Transform2`, the order of `IMathUtility::CreateTransform`'s sixteen numbers, and a mass
/// property of an assembly.
const PRELUDE: &str = r#"
' A file beside the macro that is not there yet: nothing is written over.
Private Function FreeName(ByVal Stem As String, ByVal Ending As String) As String
    Dim Folder As String
    Folder = MacroFolder()
    Dim Path As String
    Path = Folder & Stem & Ending
    Dim Number As Long
    For Number = 2 To 100
        If Dir(Path) = "" Then
            FreeName = Path
            Exit Function
        End If
        Path = Folder & Stem & " " & Number & Ending
    Next Number
    Fail "every name for " & Stem & Ending & " is taken in " & Folder
End Function

Private Sub SaveDocument(ByVal Document As Object, ByVal Path As String)
    Dim Errors As Long
    Dim Warnings As Long
    If Not Document.Extension.SaveAs(Path, 0, 1, Nothing, Errors, Warnings) Then Fail Path & " could not be saved"
End Sub

Private Sub SavePart(ByVal Index As Long, ByVal Stem As String)
    Dim Path As String
    Path = FreeName(Stem, ".SLDPRT")
    SaveDocument Part, Path
    Set PartDocs(Index) = Part
    PartPaths(Index) = Path
End Sub

' A component against its own finished shape.
Private Sub CheckPart(ByVal Title As String, ByVal Volume As Double, ByVal LowX As Double, ByVal LowY As Double, ByVal LowZ As Double, ByVal HighX As Double, ByVal HighY As Double, ByVal HighZ As Double, ByVal Area As Double, ByVal Bodies As Long)
    Dim Found As Double
    Dim Surface As Double
    Dim Low(2) As Double
    Dim High(2) As Double
    If Not Measure(Found, Surface, Low, High) Then
        Summary = Summary & Title & ": could not be measured." & vbCrLf
        Exit Sub
    End If
    Dim Same As Boolean
    Same = Agrees(Found, Volume) And Agrees(Surface, Area) And BodyCount() = Bodies
    Same = Same And Reaches(Low(0), LowX) And Reaches(Low(1), LowY) And Reaches(Low(2), LowZ)
    Same = Same And Reaches(High(0), HighX) And Reaches(High(1), HighY) And Reaches(High(2), HighZ)
    If Same Then
        Summary = Summary & Title & ": bodies, volume, area, and box match." & vbCrLf
    Else
        Summary = Summary & Title & ": bodies, volume, area, or box DIFFER from the design." & vbCrLf
    End If
End Sub

Private Sub StartAssembly()
    Dim Template As String
    Template = swApp.GetUserPreferenceStringValue(9)
    Set Assembly = swApp.NewDocument(Template, 0, 0, 0)
    If Assembly Is Nothing Then Fail "SolidWorks did not open a new assembly; set a default assembly template in the system options"
    Inserted = 0
    VolumeSum = 0
End Sub

' A part at its place, fixed. The numbers are the part's X, Y, and Z axes, then where its
' origin stands, in meters.
Private Sub PlacePart(ByVal Index As Long, ByVal A0 As Double, ByVal A1 As Double, ByVal A2 As Double, ByVal A3 As Double, ByVal A4 As Double, ByVal A5 As Double, ByVal A6 As Double, ByVal A7 As Double, ByVal A8 As Double, ByVal A9 As Double, ByVal A10 As Double, ByVal A11 As Double)
    Dim Data(15) As Double
    Data(0) = A0
    Data(1) = A1
    Data(2) = A2
    Data(3) = A3
    Data(4) = A4
    Data(5) = A5
    Data(6) = A6
    Data(7) = A7
    Data(8) = A8
    Data(9) = A9
    Data(10) = A10
    Data(11) = A11
    Data(12) = 1
    Dim Numbers As Variant
    Numbers = Data
    Dim Item As Object
    Set Item = Assembly.AddComponent5(PartPaths(Index), 0, "", False, "", 0, 0, 0)
    If Item Is Nothing Then Fail PartPaths(Index) & " could not be put in the assembly"
    Assembly.ClearSelection2 True
    Item.Select4 False, Nothing, False
    Assembly.UnfixComponent
    If Not Item.SetTransformAndSolve2(swApp.GetMathUtility().CreateTransform(Numbers)) Then Fail PartPaths(Index) & " could not be moved to its place"
    Assembly.ClearSelection2 True
    Item.Select4 False, Nothing, False
    Assembly.FixComponent
    Assembly.ClearSelection2 True
    Dim Stands As Variant
    Stands = Item.Transform2.ArrayData
    Dim I As Long
    For I = 0 To 11
        If Abs(Stands(I) - Data(I)) > 0.000001 Then Fail PartPaths(Index) & " does not stand where the design has it"
    Next I
    AddPlaced Index, Stands
End Sub

' Adds a placed part's volume and tight box to the whole's.
Private Sub AddPlaced(ByVal Index As Long, ByVal Stands As Variant)
    Dim Bodies As Variant
    Bodies = PartDocs(Index).GetBodies2(0, True)
    If IsEmpty(Bodies) Then Fail PartPaths(Index) & " holds no body"
    Dim I As Long
    Dim J As Long
    Dim K As Long
    Dim Side As Long
    Dim P(2) As Double
    Dim Reach As Double
    For I = 0 To UBound(Bodies)
        Dim Properties As Variant
        Properties = Bodies(I).GetMassProperties(1#)
        VolumeSum = VolumeSum + Properties(3) * 1000000000#
        AreaSum = AreaSum + Properties(4) * 1000000#
        FaceSum = FaceSum + UBound(Bodies(I).GetFaces()) + 1
        For K = 0 To 2
            Reach = Stands(9 + K)
            For J = 0 To 2
                Reach = Reach + Properties(J) * Stands(3 * J + K)
            Next J
            Moment(K) = Moment(K) + 1000 * Reach * Properties(3) * 1000000000#
            For Side = -1 To 1 Step 2
                ' The world's direction K, as the part's own axes see it.
                Bodies(I).GetExtremePoint Side * Stands(K), Side * Stands(3 + K), Side * Stands(6 + K), P(0), P(1), P(2)
                Reach = Stands(9 + K)
                For J = 0 To 2
                    Reach = Reach + P(J) * Stands(3 * J + K)
                Next J
                Reach = 1000 * Reach
                If Side < 0 Then
                    If Inserted = 0 Or Reach < BoxLow(K) Then BoxLow(K) = Reach
                Else
                    If Inserted = 0 Or Reach > BoxHigh(K) Then BoxHigh(K) = Reach
                End If
            Next Side
        Next K
        Inserted = Inserted + 1
    Next I
End Sub

' The placed whole against the finished shape of the design.
Private Sub CheckWhole(ByVal Volume As Double, ByVal LowX As Double, ByVal LowY As Double, ByVal LowZ As Double, ByVal HighX As Double, ByVal HighY As Double, ByVal HighZ As Double, ByVal CenterX As Double, ByVal CenterY As Double, ByVal CenterZ As Double)
    Assembly.ForceRebuild3 False
    Dim Mass As Object
    Set Mass = Assembly.Extension.CreateMassProperty2()
    Mass.UseSystemUnits = True
    Dim Center As Variant
    Center = Mass.CenterOfMass
    Dim Same As Boolean
    Same = Agrees(VolumeSum, Volume) And Agrees(Mass.Volume * 1000000000#, Volume)
    Same = Same And Reaches(BoxLow(0), LowX) And Reaches(BoxLow(1), LowY) And Reaches(BoxLow(2), LowZ)
    Same = Same And Reaches(BoxHigh(0), HighX) And Reaches(BoxHigh(1), HighY) And Reaches(BoxHigh(2), HighZ)
    Same = Same And Reaches(1000 * Center(0), CenterX) And Reaches(1000 * Center(1), CenterY) And Reaches(1000 * Center(2), CenterZ)
    If Same Then
        Summary = Summary & "The assembly's volume, box, and center of mass match the design." & vbCrLf
    Else
        Summary = Summary & "The assembly's volume, box, or center of mass DIFFERS from the design." & vbCrLf
    End If
End Sub

Private Sub SaveAssembly(ByVal Stem As String)
    Dim Path As String
    Path = FreeName(Stem, ".SLDASM")
    SaveDocument Assembly, Path
    Summary = Summary & "Saved " & Path
End Sub
"#;

/// The result file of a macro with several components. Unverified: `IBody2::GetMassProperties`
/// giving the center of mass first and the area fifth.
const RESULT_HEAD: &str = r#"
' The result for unattended runs: dutchman.rebuild-result/1, beside the macro. The measures are
' those of the placed parts together.
Private Sub WriteResult(ByVal Complete As Boolean)
    On Error Resume Next
    Dim Design As String
"#;

const RESULT_TAIL: &str = r#"    Dim Sizes As String
    Sizes = """volume_mm3"":null,""area_mm2"":null,""bbox_mm"":null,""center_mm"":null,""bodies"":null,""faces"":null"
    If Complete And VolumeSum > 0 Then
        Sizes = """volume_mm3"":" & JsonNumber(VolumeSum) & ",""area_mm2"":" & JsonNumber(AreaSum)
        Sizes = Sizes & ",""bbox_mm"":[" & JsonPoint(BoxLow(0), BoxLow(1), BoxLow(2)) & "," & JsonPoint(BoxHigh(0), BoxHigh(1), BoxHigh(2)) & "]"
        Sizes = Sizes & ",""center_mm"":" & JsonPoint(Moment(0) / VolumeSum, Moment(1) / VolumeSum, Moment(2) / VolumeSum)
        Sizes = Sizes & ",""bodies"":" & Inserted & ",""faces"":" & FaceSum
    End If
    Dim Channel As Integer
    Channel = FreeFile
    Open swApp.GetCurrentMacroPathName() & "-result.json" For Output As #Channel
    Print #Channel, "{""schema"":""dutchman.rebuild-result/1"",""target"":""solidworks"","
    Print #Channel, """design"":" & JsonText(Design) & ",""script_id"":""" & SCRIPT_ID & ""","
    Print #Channel, """steps"":["
    Print #Channel, ResultSteps
    Print #Channel, "],""finished_shape"":" & IIf(FellBack, "true", "false") & ","
    Print #Channel, Sizes & ","
    Print #Channel, """dropped_constraints"":" & (Dropped + SKIPPED_CONSTRAINTS) & "}"
    Close #Channel
End Sub
"#;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::json;

    use super::reaches;

    #[test]
    fn steps_on_another_components_steps_or_bodies_reach_into_it() {
        let features = HashSet::from([1_u64]);
        let bodies = HashSet::from(["Body1"]);
        let reaching = [
            json!({"type": "combine", "target": "Body2", "tools": ["Body1"]}),
            json!({"type": "fillet", "body": "Body1"}),
            json!({"type": "mirror", "features": [1]}),
            json!({"type": "extrude", "extent": {"to": {"type": "face",
                "anchor": {"target": {"origin_feature": 1}}}}}),
        ];
        for row in reaching {
            assert!(reaches(&row, &features, &bodies), "{row}");
        }
        let own = json!({"type": "combine", "target": "Body2", "tools": ["Body3"]});
        assert!(!reaches(&own, &features, &bodies));
        let sketch = json!({"type": "sketch", "plane": {"type": "face",
            "anchor": {"target": {"origin_feature": 1}}}});
        assert!(!reaches(&sketch, &features, &bodies));
    }
}
