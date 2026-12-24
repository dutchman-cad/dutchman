//! An extrusion step.
use serde_json::Value;

use crate::assemble::{Settings, State};
use crate::expr;
use crate::features::bookkeeping;
use crate::generate::{decimal, meters, quantity, string_variable, text, vector, Procedure};
use crate::planes;
use crate::relations;

/// Extrusions with a draft angle or up to a face, through the same two calls. The face is the
/// one holding the point, selected with mark 1; end condition 4 is up to surface. Unverified:
/// which way the draft flag turns.
pub(crate) const SHAPED_PRELUDE: &str = r#"
Private Function ExtrudeShaped(ByVal Sketch As Object, ByVal Title As String, ByVal IsCut As Boolean, ByVal End1 As Long, ByVal Depth1 As Double, ByVal End2 As Long, ByVal Depth2 As Double, ByVal Reverse As Boolean, ByVal Merge As Boolean, ByVal Tapered As Boolean, ByVal Degrees1 As Double, ByVal Degrees2 As Double) As Object
    If End1 <> 4 Then Part.ClearSelection2 True
    Dim Data As Object
    If Not Sketch.Select2(End1 = 4, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim OneWay As Boolean
    OneWay = End2 < 0
    If OneWay Then End2 = 0
    Dim Angle1 As Double
    Dim Angle2 As Double
    Angle1 = Abs(Degrees1) * Atn(1) / 45
    Angle2 = Abs(Degrees2) * Atn(1) / 45
    Dim Feat As Object
    If IsCut Then
        Set Feat = Part.FeatureManager.FeatureCut3(OneWay, False, Not Reverse, End1, End2, Depth1, Depth2, Tapered, Tapered, Degrees1 < 0, Degrees2 < 0, Angle1, Angle2, False, False, False, False, False, True, True, False, False, False, 0, 0, False)
    Else
        Set Feat = Part.FeatureManager.FeatureExtrusion2(OneWay, False, Reverse, End1, End2, Depth1, Depth2, Tapered, Tapered, Degrees1 < 0, Degrees2 < 0, Angle1, Angle2, False, False, False, False, Merge, True, True, 0, 0, False)
    End If
    If Feat Is Nothing Then Fail "extrusion " & Title & " could not be created"
    Feat.Name = Title
    Set ExtrudeShaped = Feat
End Function
"#;

impl State {
    pub(crate) fn extrude(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        settings: &Settings<'_>,
    ) -> Result<Procedure, String> {
        let parameters = settings.parameters;
        let unsupported = |what: &str| format!("{what} are not supported yet in SolidWorks output");
        if let Some((key, _)) = row.as_object().and_then(|row| {
            row.iter().find(|(key, value)| {
                !matches!(
                    key.as_str(),
                    "id" | "name"
                        | "type"
                        | "suppressed"
                        | "sketch"
                        | "profiles"
                        | "extent"
                        | "operation"
                        | "_of"
                        | "_turns"
                        | "_emboss"
                        | "_note"
                ) && !unset(value)
                    && !bookkeeping(key, value)
            })
        }) {
            let what = match key.as_str() {
                "thin" => "thin extrusions".to_owned(),
                "targets" => "extrusions with chosen target bodies (targets)".to_owned(),
                "target_features" => {
                    "extrusions with chosen target features (target_features)".to_owned()
                }
                other => format!("extrusions with the setting {other}"),
            };
            return Err(unsupported(&what));
        }
        let sketch = row
            .get("sketch")
            .map(Value::to_string)
            .and_then(|id| self.made.get(&id))
            .copied()
            .ok_or("the extrusion's sketch is not in the rebuilt history")?;
        match row.get("profiles") {
            None => {}
            // Selected regions were drawn as their own sketch; these two take what is there.
            Some(profiles) if matches!(text(profiles, "type"), Some("all" | "drawn_material")) => {}
            Some(_) => return Err(unsupported("extrusions of selected sketch regions")),
        }
        let cut = text(row, "operation") == Some("cut");
        let merge = match text(row, "operation").unwrap_or("unknown") {
            "join" => "True",
            "new_body" => "False",
            "cut" if self.solid => "False",
            "cut" => return Err(unsupported("cut extrusions before a solid")),
            "intersect" if self.solid => "False",
            "intersect" => return Err(unsupported("intersecting extrusions before a solid")),
            other => return Err(unsupported(&format!("{other} extrusions"))),
        };
        let extent = row
            .get("extent")
            .and_then(Value::as_object)
            .ok_or("the extrusion has no extent")?;
        if let Some(key) = extent.keys().find(|key| {
            !matches!(
                key.as_str(),
                "direction"
                    | "distance"
                    | "distance2"
                    | "through_all"
                    // Where a through-all join stops; through-all bosses are refused.
                    | "through_all_to_corner"
                    | "through_all_by_direction"
                    // Whether the body a join runs to joins too, which one body cannot show.
                    | "to_body_apart"
                    | "convention"
                    | "taper"
                    | "taper2"
                    | "to"
                    | "to_next"
                    | "to_offset"
            )
        }) {
            let what = match key.as_str() {
                "start_offset" | "from" => "extrusions that start off the sketch plane".to_owned(),
                other => format!("extrusions with the extent setting {other}"),
            };
            return Err(unsupported(&what));
        }
        let direction = extent.get("direction").and_then(Value::as_str);
        let symmetric = direction == Some("symmetric");
        let convention = extent.get("convention").and_then(Value::as_str);
        if symmetric && convention != Some("total_distance") {
            return Err(unsupported(
                "symmetric extrusions not measured by their total distance",
            ));
        }
        // The convention only says how a symmetric distance is measured.
        if !matches!(
            convention,
            None | Some("total_distance" | "legacy_per_side")
        ) {
            return Err(unsupported("extrusions with this distance convention"));
        }
        let through_all = extent.get("through_all").and_then(Value::as_bool) == Some(true);
        // Through all goes to the side a negative saved distance points, unless the design
        // is old enough to take the side from the direction alone.
        let by_direction = extent
            .get("through_all_by_direction")
            .and_then(Value::as_bool)
            == Some(true);
        let backwards = through_all
            && !by_direction
            && match extent.get("distance") {
                Some(Value::String(distance)) => quantity(distance, parameters, 0)? < 0.0,
                Some(distance) => distance.as_f64().is_some_and(|d| d < 0.0),
                None => false,
            };
        let direction = match direction {
            None | Some("positive") if backwards => Some("negative"),
            Some("negative") if backwards => Some("positive"),
            other => other,
        };
        let reverse = match direction {
            None | Some("positive" | "symmetric") => "False",
            Some("negative") => "True",
            Some(other) => return Err(unsupported(&format!("{other} extrusion directions"))),
        };
        // Draft angles in degrees; positive grows away from the sketch.
        let taper = |key: &str| -> Result<Option<f64>, String> {
            let degrees = match extent.get(key) {
                None | Some(Value::Null) => return Ok(None),
                Some(Value::String(expression)) => expr::angle(expression, parameters)
                    .map_err(|_| unsupported("these draft angles"))?,
                Some(other) => other
                    .as_f64()
                    .ok_or_else(|| unsupported("these draft angles"))?,
            };
            if degrees.abs() >= 90.0 {
                return Err(unsupported("these draft angles"));
            }
            Ok(Some(degrees))
        };
        let first_taper = taper("taper")?.unwrap_or(0.0);
        let second_taper = taper("taper2")?.unwrap_or(first_taper);
        let face = match extent.get("to").filter(|to| !to.is_null()) {
            None => None,
            Some(to) => {
                let offset = match extent.get("to_offset") {
                    None | Some(Value::Null) => 0.0,
                    Some(Value::String(expression)) => quantity(expression, parameters, 0)?,
                    Some(other) => other.as_f64().unwrap_or(f64::NAN),
                };
                let two_sided = extent.contains_key("distance2")
                    || extent.get("through_all").and_then(Value::as_bool) == Some(true);
                if offset != 0.0 || two_sided || symmetric {
                    return Err(unsupported("extrusions up to a face with these settings"));
                }
                let point = vector(Some(to)).or_else(|| vector(to.get("pick")));
                Some(point.ok_or_else(|| unsupported("extrusions up to a plane"))?)
            }
        };
        if through_all && !cut {
            return Err(unsupported("through-all boss extrusions"));
        }
        let positive_depth = |key: &str, what: &str| -> Result<String, String> {
            let distance = extent
                .get(key)
                .and_then(Value::as_str)
                .ok_or("the extrusion has no distance")?;
            let depth = quantity(distance, parameters, 0)?;
            if depth <= 0.0 {
                return Err(unsupported(what));
            }
            meters(depth)
        };
        // Up to the next face takes the place of the distance.
        let to_next = extent.get("to_next").and_then(Value::as_bool) == Some(true);
        if to_next
            && (face.is_some()
                || through_all
                || symmetric
                || extent.contains_key("distance2")
                || row.get("thin").is_some_and(|thin| !thin.is_null()))
        {
            return Err(unsupported(
                "extrusions to the next face with these settings",
            ));
        }
        // End conditions as the macro's helpers take them: 0 blind, 1 through all, 6 mid plane,
        // 11 up to the next face (unverified), and -1 for no second direction.
        let (end1, depth1) = if to_next {
            ("11", "0".to_owned())
        } else if face.is_some() {
            ("4", "0".to_owned())
        } else if through_all {
            ("1", "0".to_owned())
        } else {
            let depth = positive_depth("distance", "extrusions without a positive depth")?;
            (if symmetric { "6" } else { "0" }, depth)
        };
        let (end1, end2, depth2) = match (extent.contains_key("distance2"), symmetric, through_all)
        {
            (true, true, _) => {
                return Err(unsupported("symmetric extrusions with a second distance"))
            }
            (true, false, _) if direction == Some("negative") => {
                return Err(unsupported(
                    "two-sided extrusions whose first side runs against the sketch normal",
                ))
            }
            (true, false, _) => (
                end1,
                "0",
                positive_depth(
                    "distance2",
                    "two-sided extrusions without a positive second depth",
                )?,
            ),
            // Through all both ways; the API's mid plane end takes a depth.
            (false, true, true) => ("1", "1", "0".to_owned()),
            (false, _, _) => (end1, "-1", "0".to_owned()),
        };
        // On a made plane, the sketch's own front may face against the design's normal.
        let reverse = match (self.flips.contains(&sketch), reverse) {
            (false, reverse) => reverse.to_owned(),
            (true, "True") => format!("Not Flips({sketch})"),
            (true, _) => format!("Flips({sketch})"),
        };
        // A hole at sketch points cuts whichever way its starts showed.
        let reverse = if row.get("_turns").is_some() {
            format!("({reverse}) Xor (DrillSide < 0)")
        } else {
            reverse
        };
        // An emboss runs out of its face or into it, which way the face looks says.
        let emboss = row.get("_emboss");
        let reverse = match emboss {
            Some(emboss) if emboss.get("cut").and_then(Value::as_bool) == Some(true) => {
                format!("({reverse}) Xor (FaceSide > 0)")
            }
            Some(_) => format!("({reverse}) Xor (FaceSide < 0)"),
            None => reverse,
        };
        let tapered = first_taper != 0.0 || second_taper != 0.0;
        let blind = end1 == "0" && end2 == "-1";
        let mut lines = Vec::new();
        if let Some(emboss) = emboss {
            let what = "an emboss has no face";
            let at = vector(emboss.get("at")).ok_or(what)?;
            let [x, y, z] = vector(emboss.get("normal")).ok_or(what)?;
            (self.helpers.pick, self.helpers.flat) = (true, true);
            lines.push(format!(
                "    RequireFlat {}, {}, {}, {}\n",
                planes::model_point(at)?,
                decimal(x),
                decimal(y),
                decimal(z)
            ));
            let points = emboss.get("points").and_then(Value::as_array);
            for point in points.into_iter().flatten() {
                let point = vector(Some(point)).ok_or(what)?;
                lines.push(format!(
                    "    RequireOnFace {}\n",
                    planes::model_point(point)?
                ));
            }
        }
        let call = if tapered || face.is_some() {
            self.helpers.shaped = true;
            self.helpers.pick = true;
            if let Some(point) = face {
                lines.push("    Part.ClearSelection2 True\n".to_owned());
                lines.push(format!("    PickFace {}, 1\n", planes::model_point(point)?));
            }
            let is_cut = if cut { "True" } else { "False" };
            let drafted = if tapered { "True" } else { "False" };
            format!(
            "ExtrudeShaped(Made({sketch}), Title, {is_cut}, {end1}, {depth1}, {end2}, {depth2}, {reverse}, {merge}, {drafted}, {}, {})",
            decimal(first_taper),
            decimal(second_taper)
        )
        } else {
            match (cut, blind) {
                (true, true) => {
                    self.helpers.cut = true;
                    format!("Cut(Made({sketch}), Title, {depth1}, {reverse})")
                }
                (false, true) => {
                    format!("Extrude(Made({sketch}), Title, {depth1}, {reverse}, {merge})")
                }
                (true, false) => {
                    self.helpers.cut_ends = true;
                    format!(
                    "CutEnds(Made({sketch}), Title, {end1}, {depth1}, {end2}, {depth2}, {reverse})"
                )
                }
                (false, false) => {
                    self.helpers.extrude_ends = true;
                    format!(
                    "ExtrudeEnds(Made({sketch}), Title, {end1}, {depth1}, {end2}, {depth2}, {reverse}, {merge})"
                )
                }
            }
        };
        self.solid = true;
        lines.push(string_variable("Title", name));
        lines.push(format!("    Set Made({slot}) = {call}\n"));
        let link = extent
            .get("distance")
            .and_then(Value::as_str)
            .filter(|_| end1 == "0" && end2 == "-1")
            .and_then(|distance| relations::depth_link(distance, settings.equations, parameters));
        if let Some(link) = link {
            self.helpers.links = true;
            lines.push(string_variable("Rhs", &link));
            lines.push(format!("    LinkDepth Made({slot}), Rhs\n"));
        }
        self.name_body(row, slot, &mut lines);
        if text(row, "operation") == Some("intersect") {
            lines.push("    KeepCommon\n".to_owned());
            self.helpers.common = true;
        }
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail: lines,
        })
    }
}

/// Whether a setting is saved without saying anything.
fn unset(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

/// Unverified: `IFace2::Normal` of a flat face points out of its body, and is zero for a curved
/// one. Uses the module variables `FlatFace` and `FaceSide`.
pub(crate) const FLAT_PRELUDE: &str = r#"
Private Sub RequireFlat(ByVal X As Double, ByVal Y As Double, ByVal Z As Double, ByVal NX As Double, ByVal NY As Double, ByVal NZ As Double)
    Part.ClearSelection2 True
    PickFace X, Y, Z, 0
    Set FlatFace = Part.SelectionManager.GetSelectedObject6(1, -1)
    Part.ClearSelection2 True
    Dim F As Variant
    F = FlatFace.Normal
    Dim Along As Double
    Along = F(0) * NX + F(1) * NY + F(2) * NZ
    If Abs(Abs(Along) - 1) > 0.000000001 Then Fail "an emboss on a face that is not flat along its sketch is not supported yet"
    FaceSide = Sgn(Along)
End Sub

Private Sub RequireOnFace(ByVal X As Double, ByVal Y As Double, ByVal Z As Double)
    If Not Near(FlatFace, X, Y, Z) Then Fail "an emboss that runs off its face is not supported yet"
End Sub
"#;
