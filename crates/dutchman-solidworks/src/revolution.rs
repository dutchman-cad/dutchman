//! A revolve step.
use serde_json::Value;

use crate::assemble::{Settings, State};
use crate::expr;
use crate::features::bookkeeping;
use crate::generate::{decimal, string_variable, text, Procedure, Side, FULL_TURN_TOLERANCE_DEG};

/// Revolves of less than a full turn one way, or two ways by different angles. Unverified:
/// which way SolidWorks turns about a sketch line before it is reversed.
pub(crate) const TURN_PRELUDE: &str = r#"
' Degrees turns from the sketch plane; Degrees2, when not zero, turns the other way.
Private Function RevolveTurn(ByVal Sketch As Object, ByVal Axis As Object, ByVal Title As String, ByVal Degrees As Double, ByVal Degrees2 As Double, ByVal Reversed As Boolean, ByVal IsCut As Boolean, ByVal Merge As Boolean) As Object
    Part.ClearSelection2 True
    If Not Sketch.Select2(False, 0) Then Fail "the sketch for " & Title & " could not be selected"
    Dim Data As Object
    Set Data = Part.SelectionManager.CreateSelectData
    Data.Mark = 16
    If Not Axis.Select4(True, Data) Then Fail "the axis for " & Title & " could not be selected"
    Dim Feat As Object
    Set Feat = Part.FeatureManager.FeatureRevolve2(Degrees2 = 0, True, False, IsCut, Reversed, False, 0, 0, Degrees * Atn(1) / 45, Degrees2 * Atn(1) / 45, False, False, 0, 0, 0, 0, 0, Merge, True, True)
    If Feat Is Nothing Then Fail "revolve " & Title & " could not be created"
    Feat.Name = Title
    Set RevolveTurn = Feat
End Function
"#;

impl State {
    /// A revolve of a whole sketch: a full turn, symmetric about the sketch plane, or turned
    /// one or two ways from it.
    pub(crate) fn revolve(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        axis: Option<(usize, bool)>,
        settings: &Settings<'_>,
    ) -> Result<Procedure, String> {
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
                        | "axis"
                        | "angle"
                        | "operation"
                        | "convention"
                        | "symmetric"
                        | "angle2"
                        | "_of"
                        | "_turns"
                ) && !value.is_null()
                    && !bookkeeping(key, value)
            })
        }) {
            let what = match key.as_str() {
                "curves" => "revolves of open sketch curves".to_owned(),
                "_face_side" => "revolves of a face".to_owned(),
                other => format!("revolves with the setting {other}"),
            };
            return Err(unsupported(&what));
        }
        let sketch = row
            .get("sketch")
            .map(Value::to_string)
            .and_then(|id| self.made.get(&id))
            .copied()
            .ok_or("the revolve's sketch is not in the rebuilt history")?;
        match row.get("profiles") {
            None | Some(Value::Null) => {}
            Some(profiles) if matches!(text(profiles, "type"), Some("all" | "drawn_material")) => {}
            Some(_) => return Err(unsupported("revolves of selected sketch regions")),
        }
        if text(row, "convention") != Some("sketch_normal") {
            return Err(unsupported("these revolve angle conventions"));
        }
        let (axis, is_curve) = axis.ok_or_else(|| unsupported("these revolve axes"))?;
        let side = match self.placed.get(&axis) {
            None if is_curve => {
                return Err(unsupported(
                    "revolves about a curve that is not a line of their sketch",
                ))
            }
            None => return Err(unsupported("revolves about an axis off their sketch plane")),
            Some(Side::Both) => return Err(unsupported("revolves whose profile crosses the axis")),
            Some(&side) => side,
        };
        let cut = text(row, "operation") == Some("cut");
        let merge = match text(row, "operation").unwrap_or("unknown") {
            "join" => "True",
            "new_body" => "False",
            "cut" if self.solid => "False",
            "cut" => return Err(unsupported("cut revolves before a solid")),
            "intersect" if self.solid => "False",
            "intersect" => return Err(unsupported("intersecting revolves before a solid")),
            other => return Err(unsupported(&format!("{other} revolves"))),
        };
        let angle = |key: &str| -> Result<f64, String> {
            text(row, key)
                .and_then(|angle| expr::angle(angle, settings.parameters).ok())
                .ok_or_else(|| unsupported("revolve angles set by a parameter"))
        };
        let degrees = angle("angle")?;
        let second = match row.get("angle2") {
            None | Some(Value::Null) => 0.0,
            Some(_) => angle("angle2")?,
        };
        let full = (degrees.abs() - 360.0).abs() <= FULL_TURN_TOLERANCE_DEG && second == 0.0;
        let symmetric = row.get("symmetric").and_then(Value::as_bool) == Some(true);
        let is_cut = if cut { "True" } else { "False" };
        let call = if full || symmetric {
            // End conditions as the macro's helper takes them: 0 one way, 6 mid plane.
            let (end, degrees) = match full {
                true => ("0", "360".to_owned()),
                false if second != 0.0 => {
                    return Err(unsupported("symmetric revolves with a second angle"))
                }
                false if degrees > 0.0 && degrees < 360.0 => ("6", decimal(degrees)),
                false if degrees > 0.0 => {
                    return Err(unsupported("symmetric revolves beyond a full turn"))
                }
                false => return Err(unsupported("revolves without a positive angle")),
            };
            format!(
                "Revolve(Made({sketch}), Axes({axis}), Title, {end}, {degrees}, {is_cut}, {merge})"
            )
        } else {
            if degrees == 0.0 || degrees.abs() + second.abs() >= 360.0 {
                return Err(unsupported("revolves with these angles"));
            }
            if second != 0.0 && (second < 0.0 || degrees < 0.0) {
                return Err(unsupported("two-sided revolves with a negative angle"));
            }
            // A right-hand turn about the axis lifts a profile on its positive side toward the
            // sketch normal, which a positive angle asks for.
            let reversed = if (side == Side::Negative) != (degrees < 0.0) {
                "True"
            } else {
                "False"
            };
            self.helpers.turn = true;
            format!(
            "RevolveTurn(Made({sketch}), Axes({axis}), Title, {}, {}, {reversed}, {is_cut}, {merge})",
            decimal(degrees.abs()),
            decimal(second)
        )
        };
        self.solid = true;
        let mut tail = vec![
            string_variable("Title", name),
            format!("    Set Made({slot}) = {call}\n"),
        ];
        self.name_body(row, slot, &mut tail);
        if text(row, "operation") == Some("intersect") {
            tail.push("    KeepCommon\n".to_owned());
            self.helpers.common = true;
        }
        Ok(Procedure {
            head: Vec::new(),
            helpers: Vec::new(),
            tail,
        })
    }
}
