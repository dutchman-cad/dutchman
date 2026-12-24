//! Parts with several bodies: which bodies a step works on, and the names they keep.
use serde_json::Value;

use crate::assemble::State;
use crate::generate::{string_variable, text, Procedure};

/// More bodies than this in one step's scope are refused.
const MAX_SCOPE: usize = 50;

/// The bodies a saved step is limited to: its targets, else its participants, as SolidCraft
/// reads them. `None` is every body it reaches, which is also how SolidWorks' features reach.
pub(crate) fn scope(row: &Value) -> Option<&[Value]> {
    if !matches!(
        text(row, "type"),
        Some("extrude" | "revolve" | "sweep" | "loft" | "coil")
    ) || matches!(text(row, "operation"), None | Some("new_body"))
    {
        return None;
    }
    let listed = |key: &str| {
        row.get(key)
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty())
    };
    listed("targets")
        .or_else(|| listed("participants"))
        .filter(|list| !matches!(list.as_slice(), [only] if only.as_str() == Some("*")))
        .map(Vec::as_slice)
}

/// Whether a row makes a body of its own.
pub(crate) fn makes_body(row: &Value) -> bool {
    row.get("suppressed").and_then(Value::as_bool) != Some(true)
        && (text(row, "operation") == Some("new_body") && text(row, "type") != Some("sketch")
            || text(row, "type") == Some("import")
            || text(row, "type") == Some("move")
                && row.get("copy").and_then(Value::as_bool) == Some(true))
}

/// What a step's procedure needs beside what its kind writes.
pub(crate) struct Limits {
    bodies: Vec<String>,
    /// The body a fillet, chamfer, shell, or draft says it is on.
    on: Option<String>,
}

impl State {
    /// The row as its kind writes it, without the settings that limit it to bodies, and those
    /// bodies.
    pub(crate) fn limits(&self, row: &Value) -> Result<(Value, Limits), String> {
        let unsupported = |what: &str| format!("{what} are not supported yet in SolidWorks output");
        let mut limits = Limits {
            bodies: Vec::new(),
            on: None,
        };
        let known = |body: &str| self.bodies.iter().any(|known| known == body);
        if let Some(listed) = scope(row) {
            if listed.len() > MAX_SCOPE {
                return Err(unsupported("steps that work on this many bodies"));
            }
            for body in listed {
                let body = body.as_str().filter(|body| known(body)).ok_or_else(|| {
                    unsupported("steps that work on bodies the macro cannot name")
                })?;
                if !limits.bodies.iter().any(|seen| seen == body) {
                    limits.bodies.push(body.to_owned());
                }
            }
            if text(row, "operation") == Some("intersect") && limits.bodies.len() != 1 {
                return Err(unsupported("intersecting steps on several named bodies"));
            }
        }
        if matches!(
            text(row, "type"),
            Some("fillet" | "chamfer" | "shell" | "draft" | "dome")
        ) {
            limits.on = text(row, "body")
                .filter(|body| known(body) && self.bodies.len() > 1)
                .map(str::to_owned);
        }
        // SolidWorks repeats a feature with a scope of its own, which we cannot set.
        if matches!(text(row, "type"), Some("pattern" | "mirror")) {
            let steps = row.get("features").and_then(Value::as_array);
            let limited = steps.into_iter().flatten().any(|step| {
                self.by_step
                    .get(&crate::regions::id_text(step))
                    .is_some_and(|slots| slots.iter().any(|slot| self.limited.contains(slot)))
            });
            if limited {
                return Err(unsupported(
                    "patterns and mirrors of steps limited to some bodies",
                ));
            }
        }
        let mut row = row.clone();
        if matches!(
            text(&row, "type"),
            Some("extrude" | "revolve" | "sweep" | "loft" | "coil")
        ) {
            if let Some(row) = row.as_object_mut() {
                row.remove("targets");
                // What is left of `participants` is every body, which writes as nothing.
                row.remove("participants");
            }
        }
        Ok((row, limits))
    }

    /// Adds to a step's procedure the bodies it is limited to, and keeps the bodies' names
    /// where a later step needs them.
    pub(crate) fn limit(&mut self, row: &Value, slot: usize, limits: Limits, made: &mut Procedure) {
        let shapes = matches!(
            text(row, "type"),
            Some("extrude" | "revolve" | "sweep" | "loft" | "coil")
        );
        let operation = text(row, "operation").unwrap_or("new_body");
        let changes = shapes && operation != "new_body"
            || matches!(
                text(row, "type"),
                Some("fillet" | "chamfer" | "shell" | "draft" | "offset_face" | "dome")
            );
        // In a part with several bodies a join that touches nothing would add one.
        let keep = changes
            && (self.names_bodies || self.several_bodies && operation == "join")
            && !self.bodies.is_empty();
        if keep {
            made.head.push("    HoldNames\n".to_owned());
            self.helpers.keep_names = true;
            self.helpers.combine = true;
        }
        if let Some(body) = &limits.on {
            made.head.push(string_variable("PickIn", body));
            made.tail.push("    PickIn = \"\"\n".to_owned());
            self.helpers.pick_in = true;
        }
        if !limits.bodies.is_empty() {
            self.limited.insert(slot);
            self.helpers.combine = true;
        }
        match (operation, limits.bodies.as_slice()) {
            ("intersect", [target]) => {
                made.tail.retain(|line| line != "    KeepCommon\n");
                made.tail.push(string_variable("Title", target));
                made.tail
                    .push(format!("    KeepCommonWith Title, Made({slot})\n"));
                self.helpers.common_with = true;
            }
            (_, []) => {}
            (_, bodies) => {
                made.head.push("    ScopeCount = 0\n".to_owned());
                for body in bodies {
                    made.head.push(string_variable("Title", body));
                    made.head.push("    AddScope Title\n".to_owned());
                }
                made.tail.push("    ScopeCount = 0\n".to_owned());
                self.helpers.scoped = true;
            }
        }
        if keep {
            made.tail.push("    Order = \"\"\n".to_owned());
            for body in &self.bodies {
                made.tail.push(string_variable("Title", body));
                made.tail
                    .push("    Order = Order & Title & vbLf\n".to_owned());
            }
            let joined = if shapes && operation == "join" {
                format!("Made({slot})")
            } else {
                "Nothing".to_owned()
            };
            made.tail.push(format!("    KeepNames {joined}, Order\n"));
        }
    }
}

/// `prelude` with its feature calls limited to the bodies in `Scope`, where there are any: the
/// bodies are selected with mark 8 and the call's automatic selection is off. Our builder has
/// run this with `FeatureCut4`; unverified with the calls here.
pub(crate) fn scoped(prelude: &str) -> String {
    let mut out = prelude.to_owned();
    for failure in [
        "Then Fail \"the sketch for \" & Title & \" could not be selected\"\n",
        "Then Fail \"the path for \" & Title & \" could not be selected\"\n",
    ] {
        out = out.replace(failure, &format!("{failure}    SelectScope\n"));
    }
    let loft = "    Set Feat = Part.FeatureManager.InsertProtrusionBlend2(";
    out = out.replace(loft, &format!("    SelectScope\n{loft}"));
    // Each call's `UseAutoSelect`, by the arguments around it.
    for (from, to) in [
        // FeatureCut3.
        (
            "True, True, False, False, False, 0, 0, False)",
            "True, ScopeCount = 0, False, False, False, 0, 0, False)",
        ),
        // FeatureExtrusion2.
        (
            "Merge, True, True, 0, 0, False)",
            "Merge, True, ScopeCount = 0, 0, 0, False)",
        ),
        // FeatureRevolve2.
        ("Merge, True, True)", "Merge, True, ScopeCount = 0)"),
        // InsertProtrusionSwept3.
        (
            "Merge, True, True, 0, True)",
            "Merge, True, ScopeCount = 0, 0, True)",
        ),
        // InsertProtrusionSwept3 with a twist.
        (
            "Merge, True, True, Angle, True)",
            "Merge, True, ScopeCount = 0, Angle, True)",
        ),
        // InsertProtrusionBlend2.
        ("Merge, True, True, 0)", "Merge, True, ScopeCount = 0, 0)"),
    ] {
        out = out.replace(from, to);
    }
    out
}

/// The picking helpers, taking the body `PickIn` names where several bodies hold a point.
pub(crate) fn picking_in(prelude: &str) -> String {
    let count = "                Count = Count + 1\n";
    let check = "    If Count <> 1 Then Fail";
    prelude
        .replace(
            "    Dim Count As Long\n",
            "    Dim Count As Long\n    Dim Mine As Object\n    Dim Named As Long\n",
        )
        .replace(
            count,
            &format!(
                "{count}                If Bodies(I).Name = PickIn Then\n                    Set Mine = Entities(J)\n                    Named = Named + 1\n                End If\n"
            ),
        )
        .replace(
            check,
            &format!(
                "    If Count > 1 And Named = 1 Then\n        Set Found = Mine\n        Count = 1\n    End If\n{check}"
            ),
        )
}

/// The bodies the next feature call is limited to.
pub(crate) const SCOPE_PRELUDE: &str = r#"
Private Sub AddScope(ByVal Title As String)
    ReDim Preserve Scope(0 To ScopeCount)
    Set Scope(ScopeCount) = BodyNamed(Title)
    ScopeCount = ScopeCount + 1
End Sub

Private Sub SelectScope()
    Dim I As Long
    Dim Data As Object
    For I = 0 To ScopeCount - 1
        Set Data = Part.SelectionManager.CreateSelectData
        Data.Mark = 8
        If Not Scope(I).Select2(True, Data) Then Fail "a body a step works on could not be selected"
    Next I
End Sub
"#;

/// Keeps body names through a step. Unverified: whether SolidWorks renames a body a feature
/// changes.
pub(crate) const KEEP_NAMES_PRELUDE: &str = r#"
' The names of the bodies before a step.
Private Sub HoldNames()
    Held = vbLf
    HeldCount = 0
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    If IsEmpty(Bodies) Then Exit Sub
    Dim I As Long
    For I = 0 To UBound(Bodies)
        Held = Held & Bodies(I).Name & vbLf
        HeldCount = HeldCount + 1
    Next I
End Sub

' After a step: each body keeps its name. Oldest lists the design's names, oldest first. Joined
' is a join's feature, whose body takes the oldest name it took in, as in the design.
Private Sub KeepNames(ByVal Joined As Object, ByVal Oldest As String)
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim Here As String
    Here = vbLf
    Dim Fresh As Object
    Dim FreshCount As Long
    Dim Count As Long
    Dim I As Long
    If Not IsEmpty(Bodies) Then
        For I = 0 To UBound(Bodies)
            Count = Count + 1
            Here = Here & Bodies(I).Name & vbLf
            If InStr(Held, vbLf & Bodies(I).Name & vbLf) = 0 Then
                Set Fresh = Bodies(I)
                FreshCount = FreshCount + 1
            End If
        Next I
    End If
    Dim Names As Variant
    Names = Split(Oldest, vbLf)
    Dim Lost As String
    Dim LostCount As Long
    For I = 0 To UBound(Names)
        If Names(I) <> "" Then
            If InStr(Held, vbLf & Names(I) & vbLf) > 0 And InStr(Here, vbLf & Names(I) & vbLf) = 0 Then
                If LostCount = 0 Then Lost = Names(I)
                LostCount = LostCount + 1
            End If
        End If
    Next I
    If Joined Is Nothing Then
        If FreshCount = 0 Then Exit Sub
        If FreshCount <> 1 Or LostCount <> 1 Then Fail "which body keeps which name after this step cannot be told"
        Fresh.Name = Lost
        Exit Sub
    End If
    If Count > HeldCount Then Fail "this step joins nothing: the design keeps it in one body with its target, which SolidWorks cannot"
    Dim Faces As Variant
    Faces = Joined.GetFaces()
    Dim Body As Object
    Set Body = Faces(0).GetBody()
    If LostCount = 0 Then Exit Sub
    For I = 1 To UBound(Faces)
        If Faces(I).GetBody().Name <> Body.Name Then Fail "which body keeps which name after this step cannot be told"
    Next I
    Dim Kept As String
    Kept = Lost
    Dim Place As Long
    Place = InStr(vbLf & Oldest, vbLf & Body.Name & vbLf)
    If Place > 0 And InStr(Held, vbLf & Body.Name & vbLf) > 0 Then
        If Place < InStr(vbLf & Oldest, vbLf & Lost & vbLf) Then Kept = Body.Name
    End If
    Body.Name = Kept
End Sub
"#;

/// Unverified: `IFeatureManager::InsertCombineFeature` for the common volume of two bodies.
pub(crate) const COMMON_WITH_PRELUDE: &str = r#"
' Keeps what the body Title shares with the body an intersecting step made.
Private Sub KeepCommonWith(ByVal Title As String, ByVal Newest As Object)
    Dim Faces As Variant
    Faces = Newest.GetFaces()
    Dim Both(1) As Object
    Set Both(0) = BodyNamed(Title)
    Set Both(1) = Faces(0).GetBody()
    Dim I As Long
    For I = 1 To UBound(Faces)
        If Faces(I).GetBody().Name <> Both(1).Name Then Fail "an intersecting step of several separate pieces is not supported yet"
    Next I
    Part.ClearSelection2 True
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertCombineFeature(15901, Nothing, Both)
    If Feat Is Nothing Then Fail "the common volume could not be kept"
    Faces = Feat.GetFaces()
    Faces(0).GetBody().Name = Title
End Sub
"#;
