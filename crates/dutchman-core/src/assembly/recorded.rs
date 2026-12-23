//! The joints an assembly's file states, kept as it states them. [`Assembly::joints`] has the
//! ones a writer can build, changed so that it can.
//!
//! [`Assembly::joints`]: super::Assembly::joints

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{family, Sides};
use crate::placement::{compose, inverse, Placement3x4};

/// A range as stated: its least and its greatest value, each when there is one.
pub type JointRange = (Option<f64>, Option<f64>);

/// One joint the file states.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedJoint {
    /// Its id in the source.
    pub id: Option<String>,
    /// Its name in the source.
    pub name: Option<String>,
    /// Its kind (`fixed`, `revolute`, `cylindrical`, `grounded`…), when that can be told.
    pub kind: Option<String>,
    /// Whether the source suppresses it. `None` when it doesn't say.
    pub suppressed: Option<bool>,
    /// What it states, or why that can't be read.
    pub stated: Result<StatedJoint, String>,
}

/// What a joint states about the two occurrences it joins. Lengths in mm, angles in radians.
#[derive(Clone, Debug, PartialEq)]
pub struct StatedJoint {
    /// The first side: the indices of the placements leading to it, from the top assembly down;
    /// empty for the top assembly itself.
    pub a: Vec<usize>,
    /// The second side, the same way.
    pub b: Vec<usize>,
    /// The joint's frame on the first side, in that side's own part.
    pub frame_a: Placement3x4,
    /// The joint's frame on the second side, in that side's own part.
    pub frame_b: Placement3x4,
    /// The offset between the frames: x, y, and z in the first one.
    pub offset: [f64; 3],
    /// The turn about z between the frames.
    pub offset_angle: f64,
    /// How far it may turn.
    pub turn: Option<JointRange>,
    /// How far it may slide.
    pub slide: Option<JointRange>,
    /// The axis of the first frame a pin slides along: 0 for x, 1 for y.
    pub slot: Option<usize>,
    /// Whether it states a rest position, which isn't kept.
    pub rest: bool,
}

/// Each joint row as it is stated, in the order of the rows.
pub(super) fn read(rows: &[&Value], connected: &[Result<Sides, String>]) -> Vec<RecordedJoint> {
    rows.iter()
        .zip(connected)
        .map(|(row, sides)| {
            record(
                row,
                sides
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|sides| stated(row, sides)),
            )
        })
        .collect()
}

/// A joint the file states in a record of its own that isn't read.
pub(crate) fn unread(id: Option<&str>, kind: Option<&str>, reason: &str) -> RecordedJoint {
    RecordedJoint {
        id: id.map(str::to_owned),
        name: None,
        kind: kind.map(str::to_owned),
        suppressed: None,
        stated: Err(reason.to_owned()),
    }
}

/// Every joint of a design whose joints aren't read at all, each with `reason`.
pub(crate) fn unread_in(ir: &CadIr, reason: &str) -> Vec<RecordedJoint> {
    ir.design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Joint(_)
                    | FeatureOperation::Place(_)
                    | FeatureOperation::RigidGroup(_)
                    | FeatureOperation::Unresolved { .. }
            )
        })
        .filter_map(|feature| serde_json::to_value(feature).ok())
        .flat_map(|feature| {
            let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
            crate::joints::unread_feature(id, &feature, reason)
        })
        .map(|row| record(&row, Err(reason.to_owned())))
        .collect()
}

fn record(row: &Value, stated: Result<StatedJoint, String>) -> RecordedJoint {
    let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let unstated = row.get("suppression_unstated").and_then(Value::as_bool) == Some(true);
    RecordedJoint {
        id: text("id"),
        name: text("name"),
        kind: family(row),
        suppressed: row
            .get("suppressed")
            .and_then(Value::as_bool)
            .filter(|_| !unstated),
        stated,
    }
}

fn stated(row: &Value, sides: &Sides) -> Result<StatedJoint, String> {
    if sides.a.own == sides.b.own {
        return Err("it joins a component to itself".to_owned());
    }
    let mut out = StatedJoint {
        a: sides.a.own.clone(),
        b: sides.b.own.clone(),
        frame_a: compose(&inverse(&sides.a_at), &sides.a_frame),
        frame_b: compose(&inverse(&sides.b_at), &sides.b_frame),
        offset: [0.0; 3],
        offset_angle: 0.0,
        turn: None,
        slide: None,
        slot: None,
        rest: row.get("rest_unread").is_some(),
    };
    if sides.grounded {
        return Ok(out);
    }
    if row
        .get("drives")
        .and_then(Value::as_array)
        .is_some_and(|drives| !drives.is_empty())
    {
        return Err("it is driven by a motion, which isn't described yet".to_owned());
    }
    if row.get("limits_unread").is_some() {
        return Err("the file states limits for it that we can't read yet".to_owned());
    }
    let kind = row
        .pointer("/operands/value/kind")
        .ok_or("its kind is not stated")?;
    let name = kind.get("kind").and_then(Value::as_str).unwrap_or("");
    let (turns, slides) = match name {
        "fixed" | "ball" => (false, false),
        "revolute" | "planar" => (true, false),
        "slider" => (false, true),
        "cylindrical" | "pin_slot" => (true, true),
        _ => return Err("joints of its kind aren't described yet".to_owned()),
    };
    if name == "pin_slot" {
        out.slot = Some(match kind.get("slide").and_then(Value::as_str) {
            Some("x") => 0,
            Some("y") => 1,
            _ => return Err("the file doesn't say which way its slot runs".to_owned()),
        });
    }
    // A missing number is zero, as in the joints that are written.
    let number = |value: Option<&Value>| match value {
        None | Some(Value::Null) => Ok(0.0),
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or("its offset can't be read"),
    };
    let shift = |axis: usize| number(kind.pointer(&format!("/translation_offset/{axis}")));
    out.offset = [
        shift(0)?,
        shift(1)?,
        shift(2)? + number(kind.get("distance"))?,
    ];
    out.offset_angle = number(kind.get("angle"))?;
    out.turn = range(kind.get("angular_limits"))?;
    out.slide = range(kind.get("linear_limits"))?;
    if (out.turn.is_some() && !turns) || (out.slide.is_some() && (!slides || out.slot.is_some())) {
        return Err("it states limits for a motion its kind doesn't have".to_owned());
    }
    let [_, _, along] = out.offset;
    if (out.turn.is_some() && out.offset_angle != 0.0) || (out.slide.is_some() && along != 0.0) {
        return Err(
            "it states limits and an offset for the same motion, and we can't say yet where the limits count from"
                .to_owned(),
        );
    }
    Ok(out)
}

fn range(limits: Option<&Value>) -> Result<Option<JointRange>, &'static str> {
    const UNREAD: &str = "its limits can't be read";
    let Some(limits) = limits.filter(|limits| !limits.is_null()) else {
        return Ok(None);
    };
    let bound = |key: &str| match limits.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite())
            .map(Some)
            .ok_or(UNREAD),
    };
    match (bound("minimum")?, bound("maximum")?) {
        (None, None) => Err(UNREAD),
        (Some(min), Some(max)) if min > max => Err(UNREAD),
        range => Ok(Some(range)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::Located;
    use super::*;
    use crate::placement::IDENTITY;
    use serde_json::json;

    fn sides(grounded: bool) -> Sides {
        let side = |index: usize| Located {
            own: vec![index],
            ..Located::default()
        };
        Sides {
            grounded,
            a: side(0),
            a_frame: IDENTITY,
            a_at: IDENTITY,
            b: side(1),
            b_frame: IDENTITY,
            b_at: IDENTITY,
        }
    }

    fn row(kind: Value) -> Value {
        json!({"id": "synthetic:test:joint#1", "name": "Hinge", "suppressed": false,
            "operands": {"kind": "pair", "value": {"kind": kind}}})
    }

    fn said(row: &Value) -> RecordedJoint {
        read(&[row], &[Ok(sides(false))]).remove(0)
    }

    #[test]
    fn a_joint_keeps_its_name_limits_and_offset() {
        let joint = said(&row(
            json!({"kind": "cylindrical", "angle": 0.0, "distance": 0.0,
            "translation_offset": [0.0, 0.0, 0.0],
            "angular_limits": {"minimum": -1.0}, "linear_limits": {"minimum": 0.0, "maximum": 5.0}}),
        ));
        assert_eq!(joint.id.as_deref(), Some("synthetic:test:joint#1"));
        assert_eq!(joint.name.as_deref(), Some("Hinge"));
        assert_eq!(joint.kind.as_deref(), Some("cylindrical"));
        assert_eq!(joint.suppressed, Some(false));
        let stated = joint.stated.unwrap();
        assert_eq!(stated.a, [0]);
        assert_eq!(stated.b, [1]);
        assert_eq!(stated.turn, Some((Some(-1.0), None)));
        assert_eq!(stated.slide, Some((Some(0.0), Some(5.0))));
        // A slider's offset along its axis is its distance.
        let stated = said(&row(json!({"kind": "slider", "distance": 3.0,
            "translation_offset": [1.0, 2.0, 0.0]})))
        .stated
        .unwrap();
        assert_eq!(stated.offset, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn a_pin_slot_says_which_way_its_slot_runs() {
        let stated = said(&row(json!({"kind": "pin_slot", "slide": "y"}))).stated;
        assert_eq!(stated.unwrap().slot, Some(1));
        let stated = said(&row(json!({"kind": "pin_slot"}))).stated;
        assert!(stated.unwrap_err().contains("which way its slot runs"));
    }

    #[test]
    fn what_is_not_stated_exactly_is_a_reason() {
        for (kind, word) in [
            (json!({"kind": "gears"}), "kind"),
            (
                json!({"kind": "fixed", "angular_limits": {"minimum": 0.0}}),
                "doesn't have",
            ),
            (
                json!({"kind": "slider", "linear_limits": {"minimum": 2.0, "maximum": 1.0}}),
                "limits can't be read",
            ),
            (
                json!({"kind": "slider", "linear_limits": {}}),
                "limits can't be read",
            ),
            (
                json!({"kind": "revolute", "angle": 0.5, "angular_limits": {"maximum": 1.0}}),
                "where the limits count from",
            ),
            (
                json!({"kind": "slider", "distance": 1.0, "linear_limits": {"maximum": 1.0}}),
                "where the limits count from",
            ),
        ] {
            let reason = said(&row(kind.clone())).stated.unwrap_err();
            assert!(reason.contains(word), "{kind}: {reason}");
        }
        let mut driven = row(json!({"kind": "revolute"}));
        driven["drives"] = json!([{"name": "Motor"}]);
        assert!(said(&driven).stated.unwrap_err().contains("driven"));
        let mut limited = row(json!({"kind": "revolute"}));
        limited["limits_unread"] = json!(true);
        assert!(said(&limited).stated.unwrap_err().contains("limits"));
    }

    #[test]
    fn an_unstated_suppression_and_a_rest_position_are_said() {
        let mut joint = row(json!({"kind": "revolute"}));
        joint["suppression_unstated"] = json!(true);
        joint["rest_unread"] = json!(true);
        let joint = said(&joint);
        assert_eq!(joint.suppressed, None);
        assert!(joint.stated.unwrap().rest);
    }

    #[test]
    fn a_joint_whose_sides_are_unknown_keeps_its_id_and_the_reason() {
        let row = json!({"id": "synthetic:test:joint#1", "name": "Hinge"});
        let read = read(&[&row], &[Err("it is malformed".to_owned())]);
        assert_eq!(read[0].id.as_deref(), Some("synthetic:test:joint#1"));
        assert_eq!(read[0].suppressed, None);
        assert_eq!(read[0].stated, Err("it is malformed".to_owned()));
    }

    #[test]
    fn a_grounding_has_no_kind_of_motion_to_read() {
        let row = json!({"id": "synthetic:test:ground", "suppressed": false,
            "operands": {"kind": "grounded", "value": {}}});
        let read = read(&[&row], &[Ok(sides(true))]);
        assert_eq!(read[0].kind.as_deref(), Some("grounded"));
        assert!(read[0].stated.is_ok());
    }
}
