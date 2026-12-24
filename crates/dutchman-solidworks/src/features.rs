//! Fillets, chamfers, shells, drafts, combined bodies, patterns, and mirrors.
use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::assemble::parts;
use crate::generate::{
    decimal, meters, origin_plane, quantity, string_variable, text, vector, Plane, Procedure,
};
use crate::planes::{along, coordinates, frame, model_point, unit};

/// More entities than this in one selection are refused.
const MAX_PICKS: usize = 2_000;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// What these features read of the steps before them.
pub(crate) struct Built<'a> {
    pub(crate) parameters: &'a BTreeMap<String, String>,
    /// The `Made` slots of each step, by its name and by its id.
    pub(crate) by_step: &'a HashMap<String, Vec<usize>>,
    /// Bodies by name, in the order they were made.
    pub(crate) bodies: &'a [String],
}

/// Whether a saved design's setting leaves the shape as it is, at this value.
pub(crate) fn bookkeeping(key: &str, value: &Value) -> bool {
    match key {
        // Names for faces, edges, inputs, and bodies; the macro picks by position.
        "edge_names"
        | "face_names"
        | "param_names"
        | "name_kept_by"
        | "body_names"
        | "requested_body_names" => true,
        // How designs saved by older builds number and name the pieces of a split body or
        // face, and read such names; the macro picks by position.
        "shell_piece_order"
        | "kernel_piece_order"
        | "least_face_piece_order"
        | "plain_face_names"
        | "pattern_names_in_order" => true,
        // Which bodies a step may change. `*` is every body, as SolidWorks' features reach; a
        // list of names would leave bodies out.
        "participants" => value
            .as_array()
            .is_some_and(|list| list.iter().all(|body| body.as_str() == Some("*"))),
        // The component a step is in, which the reader has already split the design by.
        "component" | "started_component" => true,
        // Whether the walls swept from joined curve pieces are one face each.
        "join_profile_arcs" | "join_profile_curves" => true,
        // How the blends on pattern copies are computed, not where they are.
        "blend_copies_together" => value.as_bool() == Some(true),
        // What a fillet does where its radius overruns a face; where it fits, both are the
        // same, and where it does not, the check after the step tells.
        "overflow" => matches!(value.as_str(), Some("keep_edges" | "roll_past")),
        // Two rounds meeting at a sharp edge are mitered, as SolidWorks does.
        "turn" => matches!(value.as_str(), Some("auto" | "mitre")),
        // These differ only on knife edges.
        "measure" => matches!(value.as_str(), Some("exact" | "as_before")),
        _ => false,
    }
}

pub(crate) fn only(row: &Value, keys: &[&str], what: &str) -> Result<(), String> {
    let common = ["id", "name", "type", "suppressed", "_of"];
    let extra = row.as_object().and_then(|row| {
        row.iter().find(|(key, value)| {
            !value.is_null()
                && !common.contains(&key.as_str())
                && !keys.contains(&key.as_str())
                && !bookkeeping(key, value)
        })
    });
    match extra {
        None => Ok(()),
        Some((key, _)) => Err(unsupported(&format!("{what} with the setting {key}"))),
    }
}

fn picks(row: &Value, key: &str, what: &str) -> Result<Vec<[f64; 3]>, String> {
    let list = row
        .get(key)
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty() && list.len() <= MAX_PICKS)
        .ok_or_else(|| unsupported(what))?;
    list.iter()
        .map(|point| vector(Some(point)).ok_or_else(|| unsupported(what)))
        .collect()
}

fn positive(row: &Value, key: &str, built: &Built<'_>, what: &str) -> Result<f64, String> {
    let expression = row
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| unsupported(what))?;
    let value = quantity(expression, built.parameters, 0)?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(unsupported(what))
    }
}

fn degrees(row: &Value, key: &str, built: &Built<'_>, what: &str) -> Result<f64, String> {
    let expression = row
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| unsupported(what))?;
    crate::expr::angle(expression, built.parameters).map_err(|_| unsupported(what))
}

/// The lines that select the edge or face at each point.
fn select(lines: &mut Vec<String>, kind: &str, picks: &[[f64; 3]], mark: u8) -> Result<(), String> {
    for &point in picks {
        lines.push(format!("    Pick{kind} {}, {mark}\n", model_point(point)?));
    }
    Ok(())
}

/// A procedure that selects, then makes one feature kept in `Made(slot)`.
fn feature(name: &str, slot: usize, mut lines: Vec<String>, make: String) -> Procedure {
    lines.insert(0, "    Part.ClearSelection2 True\n".to_owned());
    let helpers = parts(&mut lines);
    lines.push(string_variable("Title", name));
    lines.push(make);
    lines.push(format!("    Set Made({slot}) = NewFeature(Title)\n"));
    Procedure {
        head: Vec::new(),
        helpers,
        tail: lines,
    }
}

pub(crate) fn fillet(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "fillets with these settings";
    // Which curve a fillet of two distances takes across is the modeler's own, so SolidWorks'
    // would not be the design's.
    let style = row.get("style").and_then(|style| text(style, "type"));
    if style == Some("two_distance") {
        return Err(unsupported("two-distance fillets"));
    }
    only(
        row,
        &["edges", "edge_refs", "radius", "body", "tangent_chain"],
        "fillets",
    )?;
    let radius = positive(row, "radius", built, what)?;
    let mut lines = Vec::new();
    select(&mut lines, "Edge", &picks(row, "edges", what)?, 1)?;
    // 195 carries the radius to tangent edges; 194 keeps to the picked ones.
    let options = if row.get("tangent_chain").and_then(Value::as_bool) == Some(false) {
        194
    } else {
        195
    };
    let make = format!("    MakeFillet Title, {}, {options}\n", meters(radius)?);
    Ok(feature(name, slot, lines, make))
}

pub(crate) fn chamfer(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "chamfers with these settings";
    only(
        row,
        &["edges", "edge_refs", "distance", "body", "tangent_chain"],
        "chamfers",
    )?;
    let distance = positive(row, "distance", built, what)?;
    let mut lines = Vec::new();
    select(&mut lines, "Edge", &picks(row, "edges", what)?, 0)?;
    // swFeatureChamferTangentPropagation is 4; without it only the picked edges are cut.
    let options = if row.get("tangent_chain").and_then(Value::as_bool) == Some(false) {
        0
    } else {
        4
    };
    let make = format!("    MakeChamfer Title, {}, {options}\n", meters(distance)?);
    Ok(feature(name, slot, lines, make))
}

pub(crate) fn shell(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "shells with these settings";
    only(
        row,
        &[
            "faces",
            "face_refs",
            "thickness",
            "body",
            "direction",
            "tangent_chain",
        ],
        "shells",
    )?;
    if row.get("tangent_chain").and_then(Value::as_bool) == Some(true) {
        return Err(unsupported(
            "shells that open tangent faces too (tangent_chain)",
        ));
    }
    let outward = match text(row, "direction") {
        None | Some("" | "inside") => "False",
        Some("outside") => "True",
        Some(_) => return Err(unsupported("shells to both sides")),
    };
    let thickness = positive(row, "thickness", built, what)?;
    let mut lines = Vec::new();
    select(
        &mut lines,
        "Face",
        &picks(row, "faces", "shells with no open face")?,
        1,
    )?;
    let make = format!("    MakeShell Title, {}, {outward}\n", meters(thickness)?);
    Ok(feature(name, slot, lines, make))
}

pub(crate) fn draft(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "drafts with these settings";
    only(
        row,
        &["faces", "face_refs", "angle", "neutral", "pull", "body"],
        "drafts",
    )?;
    let angle = degrees(row, "angle", built, what)?;
    if angle == 0.0 || angle.abs() >= 90.0 {
        return Err(unsupported(what));
    }
    let neutral = frame(row.get("neutral"), built.parameters)?;
    let pull = vector(row.get("pull"))
        .and_then(unit)
        .unwrap_or(neutral.normal());
    // The neutral plane's normal against the pull direction turns the draft over.
    let flip = if crate::planes::dot(pull, neutral.normal()) < 0.0 {
        "True"
    } else {
        "False"
    };
    let mut lines = vec![format!(
        "    PickPlane {}, {}, {}, 1\n",
        model_point(neutral.origin)?,
        model_point(along(neutral.origin, neutral.x, 10.0))?,
        model_point(along(neutral.origin, neutral.y, 10.0))?
    )];
    select(&mut lines, "Face", &picks(row, "faces", what)?, 2)?;
    let make = format!("    MakeDraft Title, {}, {flip}\n", decimal(angle));
    Ok(feature(name, slot, lines, make))
}

/// A body the macro named when it made it.
fn known_body<'a>(value: Option<&'a Value>, built: &Built<'_>) -> Result<&'a str, String> {
    value
        .and_then(Value::as_str)
        .filter(|body| built.bodies.iter().any(|known| known.as_str() == *body))
        .ok_or_else(|| unsupported("combining bodies the macro cannot name"))
}

pub(crate) fn combine(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "combined bodies with these settings";
    only(
        row,
        &["target", "tools", "operation", "keep_tools", "_keep_name"],
        "combined bodies",
    )?;
    let keep = row.get("keep_tools").and_then(Value::as_bool) == Some(true);
    // swBodyOperationType_e: add, cut, intersect.
    let operation = match text(row, "operation") {
        Some("join") => 15903,
        Some("cut") => 15902,
        Some("intersect") => 15901,
        _ => return Err(unsupported(what)),
    };
    let target = known_body(row.get("target"), built)?;
    let tools = row
        .get("tools")
        .and_then(Value::as_array)
        // Kept in one procedure, so bounded well under VBA's procedure size limit.
        .filter(|tools| !tools.is_empty() && tools.len() <= 50)
        .ok_or_else(|| unsupported(what))?;
    let mut lines = vec![format!("    ReDim Tools(0 To {})\n", tools.len() - 1)];
    for (number, tool) in tools.iter().enumerate() {
        let mut line = string_variable("Title", known_body(Some(tool), built)?);
        if keep {
            // The combine consumes a copy, moved by nothing, and the tool stays.
            line.push_str(&format!(
                "    Set Tools({number}) = MoveBody(Title, \"\", 0, 0, 0, 0, 0, 0, 0, 0, 0, True)\n"
            ));
        } else {
            line.push_str(&format!("    Set Tools({number}) = BodyNamed(Title)\n"));
        }
        lines.push(line);
    }
    let mut make = string_variable("Target", target);
    make.push_str(&format!("    MakeCombine {operation}, BodyNamed(Target)\n"));
    // The body's name is its own variable, so that `Title` stays the feature's.
    lines.insert(0, "    Dim Target As String\n".to_owned());
    let mut made = feature(name, slot, lines, make);
    // Where the selection is split up, the declaration stays with the procedure that reads it.
    if let Some(first) = made.helpers.first_mut() {
        *first = first.replacen("    Dim Target As String\n", "", 1);
        made.head.push("    Dim Target As String\n".to_owned());
    }
    // A split names its pieces, which a combine would rename.
    if let Some(kept) = text(row, "_keep_name") {
        made.tail.push(string_variable("Title", kept));
        made.tail
            .push(format!("    NameBody Made({slot}), Title\n"));
    }
    Ok(made)
}

/// The lines that select what a pattern or mirror repeats: whole bodies, with mark 256, or the
/// features of the steps it names, with `mark`.
fn seeds(row: &Value, built: &Built<'_>, what: &str, mark: u8) -> Result<Vec<String>, String> {
    let list = |key: &str| {
        row.get(key)
            .and_then(Value::as_array)
            .filter(|list| !list.is_empty())
    };
    if list("faces").is_some() {
        return Err(unsupported(what));
    }
    if let Some(bodies) = list("bodies") {
        if list("features").is_some() || bodies.len() > 50 {
            return Err(unsupported(what));
        }
        let mut out = Vec::new();
        for body in bodies {
            let body = body
                .as_str()
                .filter(|body| built.bodies.iter().any(|known| known.as_str() == *body))
                .ok_or_else(|| unsupported("repeating bodies the macro cannot name"))?;
            let mut line = string_variable("Title", body);
            line.push_str("    SelectBody Title, 256, True\n");
            out.push(line);
        }
        return Ok(out);
    }
    let steps = list("features")
        .filter(|steps| steps.len() <= MAX_PICKS)
        .ok_or_else(|| unsupported(what))?;
    let mut out = Vec::new();
    for step in steps {
        let slots = built
            .by_step
            .get(&crate::regions::id_text(step))
            .ok_or_else(|| unsupported("patterns of steps the macro did not make"))?;
        out.extend(
            slots
                .iter()
                .map(|slot| format!("    PickSeed Made({slot}), {mark}\n")),
        );
    }
    if out.is_empty() {
        return Err(unsupported("patterns of steps that make no feature"));
    }
    Ok(out)
}

fn count(value: Option<&Value>, built: &Built<'_>, what: &str) -> Result<u32, String> {
    let number = match value {
        Some(Value::String(expression)) => quantity(expression, built.parameters, 0)?,
        Some(other) => other.as_f64().ok_or_else(|| unsupported(what))?,
        None => return Err(unsupported(what)),
    };
    if number.fract() == 0.0 && (1.0..=10_000.0).contains(&number) {
        Ok(number as u32)
    } else {
        Err(unsupported("patterns without a whole count"))
    }
}

pub(crate) fn pattern(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "patterns with these settings";
    only(row, &["features", "pattern", "faces", "bodies"], "patterns")?;
    let seeds = seeds(row, built, what, 4)?;
    let pattern = row.get("pattern").ok_or_else(|| unsupported(what))?;
    let mut lines = Vec::new();
    let make = match text(pattern, "type") {
        Some("rectangular") => {
            only(
                pattern,
                &["dir1", "count1", "spacing1", "dir2", "count2", "spacing2"],
                "patterns",
            )?;
            let mut settings = Vec::new();
            for (number, mark) in [(1, 1), (2, 2)] {
                let key = |stem: &str| format!("{stem}{number}");
                let direction = pattern.get(key("dir").as_str()).filter(|d| !d.is_null());
                if direction.is_none() && number == 2 {
                    settings.push(("1".to_owned(), "0".to_owned(), "False"));
                    continue;
                }
                let direction = vector(direction)
                    .and_then(unit)
                    .ok_or_else(|| unsupported(what))?;
                let number_of = count(pattern.get(key("count").as_str()), built, what)?;
                let spacing = pattern
                    .get(key("spacing").as_str())
                    .and_then(Value::as_str)
                    .ok_or_else(|| unsupported(what))?;
                let spacing = quantity(spacing, built.parameters, 0)?;
                lines.push(format!(
                    "    PickAxis 0, 0, 0, {}, {mark}\n",
                    model_point(direction.map(|v| v * 10.0))?
                ));
                settings.push((
                    number_of.to_string(),
                    meters(spacing.abs())?,
                    if spacing < 0.0 { "True" } else { "False" },
                ));
            }
            let [(n1, s1, f1), (n2, s2, f2)] =
                <[_; 2]>::try_from(settings).map_err(|_| unsupported(what))?;
            format!("    MakeLinearPattern Title, {n1}, {s1}, {f1}, {n2}, {s2}, {f2}\n")
        }
        Some("circular") => {
            only(pattern, &["origin", "axis", "count", "angle"], "patterns")?;
            let origin = coordinates(pattern.get("origin"), built.parameters)
                .ok_or_else(|| unsupported(what))?;
            let axis = vector(pattern.get("axis"))
                .and_then(unit)
                .ok_or_else(|| unsupported(what))?;
            let number_of = count(pattern.get("count"), built, what)?;
            let angle = degrees(pattern, "angle", built, what)?;
            if angle == 0.0 || angle.abs() > 360.0 + 1e-6 {
                return Err(unsupported(what));
            }
            lines.push(format!(
                "    PickAxis {}, {}, 1\n",
                model_point(origin)?,
                model_point(along(origin, axis, 10.0))?
            ));
            // Equal spacing takes the total angle, which SolidWorks divides as the design does.
            let flip = if angle < 0.0 { "True" } else { "False" };
            format!(
                "    MakeCircularPattern Title, {number_of}, {}, {flip}\n",
                decimal(angle.abs())
            )
        }
        _ => return Err(unsupported("patterns along a path or with other layouts")),
    };
    lines.extend(seeds);
    Ok(feature(name, slot, lines, make))
}

pub(crate) fn mirror(
    row: &Value,
    name: &str,
    slot: usize,
    built: &Built<'_>,
) -> Result<Procedure, String> {
    let what = "mirrors with these settings";
    // `combine` joins mirrored bodies with their originals.
    only(
        row,
        &["features", "plane", "bodies", "placements", "combine"],
        "mirrors",
    )?;
    if row
        .get("placements")
        .and_then(Value::as_array)
        .is_some_and(|list| !list.is_empty())
    {
        return Err(unsupported(what));
    }
    let seeds = seeds(row, built, what, 1)?;
    let mut lines = Vec::new();
    match origin_plane(row.get("plane")) {
        Ok(plane) => {
            let index = match plane {
                Plane::Front => 1,
                Plane::Top => 2,
                Plane::Right => 3,
            };
            lines.push(format!("    PickOriginPlane {index}, 2\n"));
        }
        Err(_) => {
            let plane = frame(row.get("plane"), built.parameters)?;
            lines.push(format!(
                "    PickPlane {}, {}, {}, 2\n",
                model_point(plane.origin)?,
                model_point(along(plane.origin, plane.x, 10.0))?,
                model_point(along(plane.origin, plane.y, 10.0))?
            ));
        }
    }
    lines.extend(seeds);
    let make = if crate::bodies::refers_to_bodies(row) {
        let merge = if row.get("combine").and_then(Value::as_bool) == Some(true) {
            "True"
        } else {
            "False"
        };
        format!("    MakeBodyMirror Title, {merge}\n")
    } else {
        "    MakeMirror Title\n".to_owned()
    };
    Ok(feature(name, slot, lines, make))
}

/// What every one of these features calls.
pub(crate) const PRELUDE: &str = r#"
' The feature just made, under the design's name.
Private Function NewFeature(ByVal Title As String) As Object
    Dim Feat As Object
    Set Feat = Part.FeatureByPositionReverse(0)
    If Feat Is Nothing Then Fail Title & " could not be created"
    If Feat.Name = LastName Then Fail Title & " could not be created"
    Feat.Name = Title
    LastName = Title
    Set NewFeature = Feat
    Part.ClearSelection2 True
End Function

Private Sub PickSeed(ByVal Feat As Object, ByVal Mark As Long)
    If Not Feat.Select2(True, Mark) Then Fail "a step to repeat could not be selected"
End Sub
"#;

/// Edges and faces by a point on them. Uses `IEdge::GetClosestPointOn` and
/// `IFace2::GetClosestPointOn`; exactly one entity of the solid bodies must hold the point.
pub(crate) const PICK_PRELUDE: &str = r#"
Private Function Near(ByVal Entity As Object, ByVal X As Double, ByVal Y As Double, ByVal Z As Double) As Boolean
    Dim Found As Variant
    Found = Entity.GetClosestPointOn(X, Y, Z)
    Near = Abs(Found(0) - X) + Abs(Found(1) - Y) + Abs(Found(2) - Z) < 0.0000003
End Function

Private Sub PickAt(ByVal Faces As Boolean, ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Mark As Long)
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim Found As Object
    Dim Count As Long
    Dim I As Long
    Dim J As Long
    For I = 0 To UBound(Bodies)
        Dim Entities As Variant
        If Faces Then
            Entities = Bodies(I).GetFaces()
        Else
            Entities = Bodies(I).GetEdges()
        End If
        For J = 0 To UBound(Entities)
            If Near(Entities(J), X, Y, Z) Then
                Set Found = Entities(J)
                Count = Count + 1
            End If
        Next J
    Next I
    If Count <> 1 Then Fail "no single edge or face is where the design picks one"
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = Mark
    If Not Found.Select4(True, Data) Then Fail "an edge or face could not be selected"
End Sub

Private Sub PickEdge(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Mark As Long)
    PickAt False, X, Y, Z, Mark
End Sub

Private Sub PickFace(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal Mark As Long)
    PickAt True, X, Y, Z, Mark
End Sub
"#;

/// Unverified: `ICurve::IsLine` and `ICurve::LineParams` (a point, then the unit direction).
pub(crate) const DISTANCE_PRELUDE: &str = r#"
' A hole placed from a straight edge has to sit at its distance from that edge's line.
Private Sub RequireDistance(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal CX As Double, ByVal CY As Double, ByVal CZ As Double, ByVal Distance As Double)
    Part.ClearSelection2 True
    PickEdge X, Y, Z, 0
    Dim Edge As Object
    Set Edge = Part.SelectionManager.GetSelectedObject6(1, -1)
    Part.ClearSelection2 True
    Dim Curve As Object
    Set Curve = Edge.GetCurve()
    If Not Curve.IsLine() Then Fail "a hole placed from an edge that is not straight is not supported yet"
    Dim Run As Variant
    Run = Curve.LineParams
    Dim DX As Double
    Dim DY As Double
    Dim DZ As Double
    DX = CX - Run(0)
    DY = CY - Run(1)
    DZ = CZ - Run(2)
    Dim Reach As Double
    Reach = DX * Run(3) + DY * Run(4) + DZ * Run(5)
    Dim Across As Double
    Across = DX * DX + DY * DY + DZ * DZ - Reach * Reach
    If Across < 0 Then Across = 0
    If Abs(Sqr(Across) - Distance) > 0.0000001 Then Fail "a hole is not at its distance from its reference edge"
End Sub
"#;

pub(crate) const FILLET_PRELUDE: &str = r#"
' A constant radius on the selected edges (mark 1), through IFeatureManager::FeatureFillet3.
Private Sub MakeFillet(ByVal Title As String, ByVal Radius As Double, ByVal Options As Long)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureFillet3(Options, Radius, 0, 0, 0, 0, 0, Empty, Empty, Empty, Empty, Empty, Empty, Empty)
    If Feat Is Nothing Then Fail "fillet " & Title & " could not be created"
End Sub
"#;

pub(crate) const CHAMFER_PRELUDE: &str = r#"
' An equal distance on both faces of the selected edges.
Private Sub MakeChamfer(ByVal Title As String, ByVal Distance As Double, ByVal Options As Long)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertFeatureChamfer(Options, 2, Distance, 0, Distance, Distance, Distance, 0)
    If Feat Is Nothing Then Fail "chamfer " & Title & " could not be created"
End Sub
"#;

pub(crate) const SHELL_PRELUDE: &str = r#"
' Opens the selected faces (mark 1), through IModelDoc2::InsertFeatureShell.
Private Sub MakeShell(ByVal Title As String, ByVal Thickness As Double, ByVal Outward As Boolean)
    Part.InsertFeatureShell Thickness, Outward
    If Part.FeatureByPositionReverse(0).GetTypeName2 <> "Shell" Then Fail "shell " & Title & " could not be created"
End Sub
"#;

/// Unverified: the argument order of `IFeatureManager::InsertMultiFaceDraft` and its marks.
pub(crate) const DRAFT_PRELUDE: &str = r#"
' A neutral plane draft: the plane with mark 1, the faces with mark 2.
Private Sub MakeDraft(ByVal Title As String, ByVal Degrees As Double, ByVal Flip As Boolean)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertMultiFaceDraft(Degrees * Atn(1) / 45, Flip, False, 0, False, False)
    If Feat Is Nothing Then Fail "draft " & Title & " could not be created"
End Sub
"#;

/// Unverified: `IFeatureManager::InsertCombineFeature` and renaming a body.
pub(crate) const COMBINE_PRELUDE: &str = r#"
Private Function BodyNamed(ByVal Title As String) As Object
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    Dim I As Long
    For I = 0 To UBound(Bodies)
        If Bodies(I).Name = Title Then
            Set BodyNamed = Bodies(I)
            Exit Function
        End If
    Next I
    Fail "body " & Title & " is not in the part"
End Function

Private Sub MakeCombine(ByVal Operation As Long, ByVal Target As Object)
    Part.ClearSelection2 True
    Dim Feat As Object
    If Operation = 15903 Or Operation = 15901 Then
        ' Adding and intersecting take every body in one list.
        ReDim Preserve Tools(0 To UBound(Tools) + 1)
        Set Tools(UBound(Tools)) = Target
        Set Feat = Part.FeatureManager.InsertCombineFeature(Operation, Nothing, Tools)
    Else
        Set Feat = Part.FeatureManager.InsertCombineFeature(Operation, Target, Tools)
    End If
    If Feat Is Nothing Then Fail "the bodies could not be combined"
End Sub
"#;

/// Names the body a feature made, for a later combine.
pub(crate) const NAME_BODY_PRELUDE: &str = r#"
Private Sub NameBody(ByVal Feat As Object, ByVal Title As String)
    Dim Faces As Variant
    Faces = Feat.GetFaces()
    Faces(0).GetBody().Name = Title
End Sub
"#;

/// Construction axes through two points, and the repeats about them. Unverified:
/// `IRefAxis::GetRefAxisParams`. Uses `IModelDoc2::InsertAxis2`, `FeatureLinearPattern3`, and `FeatureCircularPattern4`.
pub(crate) const AXIS_PRELUDE: &str = r#"
' Which way SolidWorks made the axis is read back, so the pattern can be turned to match.
Private Sub PickAxis(ByVal X1 As Double, ByVal Y1 As Double, ByVal Z1 As Double, ByVal X2 As Double, ByVal Y2 As Double, ByVal Z2 As Double, ByVal Mark As Long)
    Dim Count As Long
    Count = Part.SelectionManager.GetSelectedObjectCount2(-1)
    Dim Kept(1) As Object
    Dim Marks(1) As Long
    Dim I As Long
    For I = 1 To Count
        Set Kept(I - 1) = Part.SelectionManager.GetSelectedObject6(I, -1)
        Marks(I - 1) = Part.SelectionManager.GetSelectedObjectMark(I)
    Next I
    Part.ClearSelection2 True
    Part.SketchManager.Insert3DSketch True
    Dim Seg As Object
    Set Seg = Part.SketchManager.CreateLine(X1, Y1, Z1, X2, Y2, Z2)
    Seg.ConstructionGeometry = True
    Part.SketchManager.Insert3DSketch True
    Part.ClearSelection2 True
    If Not Seg.Select4(False, Nothing) Then Fail "an axis line could not be selected"
    If Not Part.InsertAxis2(True) Then Fail "a reference axis could not be created"
    Dim Axis As Object
    Set Axis = Part.FeatureByPositionReverse(0)
    Dim Ends As Variant
    Ends = Axis.GetSpecificFeature2().GetRefAxisParams()
    AxisBackwards(Mark) = (Ends(3) - Ends(0)) * (X2 - X1) + (Ends(4) - Ends(1)) * (Y2 - Y1) + (Ends(5) - Ends(2)) * (Z2 - Z1) < 0
    Part.ClearSelection2 True
    For I = 1 To Count
        Kept(I - 1).Select2 True, Marks(I - 1)
    Next I
    If Not Axis.Select2(True, Mark) Then Fail "a reference axis could not be selected"
End Sub
"#;

pub(crate) const LINEAR_PRELUDE: &str = r#"
Private Sub MakeLinearPattern(ByVal Title As String, ByVal N1 As Long, ByVal S1 As Double, ByVal F1 As Boolean, ByVal N2 As Long, ByVal S2 As Double, ByVal F2 As Boolean)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureLinearPattern3(N1, S1, N2, S2, F1 Xor AxisBackwards(1), F2 Xor AxisBackwards(2), "", "", False, False)
    If Feat Is Nothing Then Fail "pattern " & Title & " could not be created"
End Sub
"#;

pub(crate) const CIRCULAR_PRELUDE: &str = r#"
Private Sub MakeCircularPattern(ByVal Title As String, ByVal Count As Long, ByVal Degrees As Double, ByVal Flip As Boolean)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureCircularPattern4(Count, Degrees * Atn(1) / 45, Flip Xor AxisBackwards(1), "", False, True, False)
    If Feat Is Nothing Then Fail "pattern " & Title & " could not be created"
End Sub
"#;

pub(crate) const MIRROR_PRELUDE: &str = r#"
Private Sub MakeMirror(ByVal Title As String)
    Dim Feat As Object
    Set Feat = Part.FeatureManager.InsertMirrorFeature(False, False, False, False)
    If Feat Is Nothing Then Fail "mirror " & Title & " could not be created"
End Sub
"#;

/// A hole starts on a face. SolidCraft moves a start along the axis onto the first face; the
/// macro does not, so it stops where the saved start is off every face.
pub(crate) const ON_FACE_PRELUDE: &str = r#"
Private Sub RequireFace(ByVal X As Double, ByVal Y As Double, ByVal Z As Double)
    Dim Bodies As Variant
    Bodies = Part.GetBodies2(0, False)
    If Not IsEmpty(Bodies) Then
        Dim I As Long
        Dim J As Long
        For I = 0 To UBound(Bodies)
            Dim Faces As Variant
            Faces = Bodies(I).GetFaces()
            For J = 0 To UBound(Faces)
                If Near(Faces(J), X, Y, Z) Then Exit Sub
            Next J
        Next I
    End If
    Fail "a hole does not start on a face of the part"
End Sub
"#;

/// A hole's start, where its drill direction also has to lead into the part.
pub(crate) const ENTRY_PRELUDE: &str = r#"
' A hole drilling along (DX, DY, DZ) must start on a flat face that looks against it, so that
' the part lies ahead.
Private Sub RequireEntry(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal DX As Double, ByVal DY As Double, ByVal DZ As Double)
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
                    If Outward(0) * DX + Outward(1) * DY + Outward(2) * DZ < -0.000001 Then Exit Sub
                End If
            Next J
        Next I
    End If
    Fail "a hole would not drill into the part from its start"
End Sub
"#;

/// Which side the holes at a step's sketch points drill to.
pub(crate) const SIDE_PRELUDE: &str = r#"
' DrillSide is 1 when the part lies along (DX, DY, DZ) from the start, a flat face, and -1 when
' it lies the other way. SolidCraft takes one side for all of a step's holes.
Private Sub TakeSide(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal DX As Double, ByVal DY As Double, ByVal DZ As Double)
    Dim Ahead As Boolean
    Dim Behind As Boolean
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
                    Dim Lean As Double
                    Lean = Outward(0) * DX + Outward(1) * DY + Outward(2) * DZ
                    If Lean < -0.000001 Then Ahead = True
                    If Lean > 0.000001 Then Behind = True
                End If
            Next J
        Next I
    End If
    If Ahead = Behind Then Fail "the part lies on both sides of a hole's start, or on neither"
    Dim Side As Long
    Side = 1
    If Behind Then Side = -1
    If DrillSide <> 0 And DrillSide <> Side Then Fail "the holes of one step would drill opposite ways"
    DrillSide = Side
End Sub
"#;

pub(crate) const PLANE_PICK_PRELUDE: &str = r#"
Private Sub PickPlane(ByVal OX As Double, ByVal OY As Double, ByVal OZ As Double, ByVal PX As Double, ByVal PY As Double, ByVal PZ As Double, ByVal QX As Double, ByVal QY As Double, ByVal QZ As Double, ByVal Mark As Long)
    Dim Plane As Object
    Set Plane = PlaneThrough(OX, OY, OZ, PX, PY, PZ, QX, QY, QZ)
    If Not Plane.Select2(True, Mark) Then Fail "a reference plane could not be selected"
End Sub
"#;

pub(crate) const ORIGIN_PICK_PRELUDE: &str = r#"
Private Sub PickOriginPlane(ByVal Index As Long, ByVal Mark As Long)
    If Not OriginPlane(Index).Select2(True, Mark) Then Fail "a reference plane could not be selected"
End Sub
"#;
