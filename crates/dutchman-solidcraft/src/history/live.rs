//! Feature values the design binds to a parameter, written as that parameter's name, so editing
//! the parameter changes the feature.
//!
//! The binding is the stored operation's own dimension. A value the design states as a number
//! stays a number, whatever parameter happens to hold the same one.

use serde_json::Value;

use super::Context;

/// A feature value that can follow a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    FilletRadius,
    ChamferDistance,
    ShellThickness,
    RevolveAngle,
}

fn tag(value: &Value) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

/// The stored dimensions of `slot` in `operation`. A feature can state several: one per edge
/// group, or one per side.
fn dimensions(operation: &Value, slot: Slot) -> Vec<&Value> {
    let Some(value) = operation.get("value") else {
        return Vec::new();
    };
    let expected = match slot {
        Slot::FilletRadius => "fillet",
        Slot::ChamferDistance => "chamfer",
        Slot::ShellThickness => "shell",
        Slot::RevolveAngle => "revolve",
    };
    if tag(operation) != Some(expected) {
        return Vec::new();
    }
    let sets = || {
        value
            .get("sets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    match slot {
        Slot::FilletRadius => sets()
            .filter_map(|set| set.pointer("/section/size"))
            .filter(|size| tag(size) == Some("radius"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ChamferDistance => sets()
            .filter_map(|set| set.get("size"))
            .filter(|size| tag(size) == Some("distance"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ShellThickness => value
            .get("thickness")
            .and_then(|thickness| match tag(thickness) {
                Some("one_side") => thickness.pointer("/value/value"),
                Some("symmetric") => thickness.get("value"),
                _ => None,
            })
            .into_iter()
            .collect(),
        Slot::RevolveAngle => {
            let Some(span) = value.get("span") else {
                return Vec::new();
            };
            match tag(span) {
                Some("symmetric") => span.get("amount").into_iter().collect(),
                Some("between") => ["start", "end"]
                    .into_iter()
                    .filter_map(|side| span.get(side))
                    .filter(|limit| tag(limit) == Some("amount"))
                    .filter_map(|limit| limit.get("value"))
                    .collect(),
                _ => Vec::new(),
            }
        }
    }
}

/// A stored dimension: its value in design units (mm, radians), and the parameter it binds.
struct Stated<'a> {
    value: f64,
    bound: Option<(&'a Value, &'a str, bool)>,
}

fn stated<'a>(design: &'a Value, dimension: &'a Value) -> Option<Stated<'a>> {
    let payload = dimension.get("value")?;
    let negated = match dimension.get("kind")?.as_str()? {
        "literal" => {
            return Some(Stated {
                value: payload.as_f64()?,
                bound: None,
            })
        }
        "parameter" => false,
        "negated" => true,
        _ => return None,
    };
    let id = payload.as_str()?;
    let mut rows = design
        .get("parameters")?
        .as_array()?
        .iter()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id));
    let (row, None) = (rows.next()?, rows.next()) else {
        return None;
    };
    let value = row.pointer("/value/value")?.as_f64()?;
    Some(Stated {
        value: if negated { -value } else { value },
        bound: Some((row, id, negated)),
    })
}

/// Whether the parameter `row` declares the quantity `slot` takes.
fn takes(row: &Value, slot: Slot) -> bool {
    let power = |name: &str| {
        row.pointer("/kind/value")
            .and_then(|quantity| quantity.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let (length, angle) = match slot {
        Slot::RevolveAngle => (0, 1),
        _ => (1, 0),
    };
    row.pointer("/kind/kind").and_then(Value::as_str) == Some("quantity")
        && (
            power("length"),
            power("angle"),
            power("mass"),
            power("time"),
        ) == (length, angle, 0, 0)
}

/// The expression for `feature`'s `slot`, whose number is `magnitude` (mm or radians), where
/// the design binds that number to a parameter the history writes: the parameter's written
/// name, inside `abs()` when the parameter is signed, since the feature states its direction
/// separately. `None` keeps the number: no binding, a parameter left out or holding another
/// value, or a second dimension of the feature with this number and another source.
pub(super) fn expression(
    ctx: &Context,
    feature: &Value,
    slot: Slot,
    magnitude: f64,
) -> Option<String> {
    let id = feature.get("id")?.as_str()?;
    let mut records = ctx
        .design
        .get("features")?
        .as_array()?
        .iter()
        .filter(|record| record.get("id").and_then(Value::as_str) == Some(id));
    let (record, None) = (records.next()?, records.next()) else {
        return None;
    };
    let operation = record.pointer("/definition/operation")?;
    let mut found = None;
    for dimension in dimensions(operation, slot) {
        // A dimension that cannot be read could be the one this number came from.
        let stated = stated(ctx.design, dimension)?;
        if (stated.value.abs() - magnitude).abs() > 1e-9 * magnitude.max(1.0) {
            continue;
        }
        let (row, parameter, negated) = stated.bound?;
        if !takes(row, slot) {
            return None;
        }
        // The parameter's own sign, whichever way the dimension reads it.
        let signed = stated.value.is_sign_negative() != negated;
        if found.is_some_and(|other| other != (parameter, negated, signed)) {
            return None;
        }
        found = Some((parameter, negated, signed));
    }
    let (parameter, _, signed) = found?;
    let name = ctx.params.get(parameter)?;
    Some(if signed {
        format!("abs({name})")
    } else {
        name.clone()
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::{json, Value};

    use super::{expression, Slot};
    use crate::history::{Context, History};

    const SLOTS: [Slot; 4] = [
        Slot::FilletRadius,
        Slot::ChamferDistance,
        Slot::ShellThickness,
        Slot::RevolveAngle,
    ];

    fn bound(id: &str) -> Value {
        json!({"kind": "parameter", "value": id})
    }

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn operation(slot: Slot, dimension: &Value) -> Value {
        match slot {
            Slot::FilletRadius => json!({"kind": "fillet", "value": {"sets": [
                {"kind": "edges", "section": {"size": {"kind": "radius", "value": dimension}}}]}}),
            Slot::ChamferDistance => json!({"kind": "chamfer", "value": {"sets": [
                {"size": {"kind": "distance", "value": dimension}}]}}),
            Slot::ShellThickness => json!({"kind": "shell", "value": {"thickness":
                {"kind": "one_side", "value": {"value": dimension}}}}),
            Slot::RevolveAngle => json!({"kind": "revolve", "value": {"span": {"kind": "between",
                "start": {"kind": "at_origin"},
                "end": {"kind": "amount", "value": dimension}}}}),
        }
    }

    fn parameter(id: &str, slot: Slot, value: f64) -> Value {
        let (length, angle) = match slot {
            Slot::RevolveAngle => (0, 1),
            _ => (1, 0),
        };
        json!({"id": id, "kind": {"kind": "quantity",
                "value": {"length": length, "mass": 0, "angle": angle, "time": 0}},
            "value": {"kind": "number", "value": value}})
    }

    /// The expression of `slot` for a feature whose operation is `operation`, in a history
    /// that wrote the parameters `written` under the names given.
    fn written(
        slot: Slot,
        operation: &Value,
        parameters: Vec<Value>,
        written: &[(&str, &str)],
        magnitude: f64,
    ) -> Option<String> {
        let design = json!({"features": [{"id": "f", "definition": {"operation": operation}}],
            "parameters": parameters});
        let wire = json!({});
        let mut ctx = Context::new(&wire);
        ctx.design = &design;
        ctx.params = written
            .iter()
            .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
            .collect::<BTreeMap<_, _>>();
        expression(&ctx, &json!({"id": "f"}), slot, magnitude)
    }

    #[test]
    fn each_feature_value_is_written_as_its_parameter() {
        for slot in SLOTS {
            let found = written(
                slot,
                &operation(slot, &bound("p")),
                vec![parameter("p", slot, 2.0)],
                &[("p", "d5")],
                2.0,
            );
            assert_eq!(found.as_deref(), Some("d5"), "{slot:?}");
        }
    }

    #[test]
    fn a_renamed_parameter_is_written_by_its_new_name() {
        let slot = Slot::FilletRadius;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, 2.0)],
            &[("p", "p_mm")],
            2.0,
        );
        assert_eq!(found.as_deref(), Some("p_mm"));
    }

    #[test]
    fn a_signed_parameter_gives_its_magnitude() {
        let slot = Slot::RevolveAngle;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, -1.0)],
            &[("p", "turn")],
            1.0,
        );
        assert_eq!(found.as_deref(), Some("abs(turn)"));
    }

    #[test]
    fn a_number_stays_a_number() {
        for slot in SLOTS {
            let held = vec![parameter("p", slot, 2.0)];
            let names = [("p", "d5")];
            let stated = operation(slot, &literal(2.0));
            assert_eq!(written(slot, &stated, held.clone(), &names, 2.0), None);
            let follows = operation(slot, &bound("p"));
            // The parameter was left out of the history.
            assert_eq!(written(slot, &follows, held.clone(), &[], 2.0), None);
            // The feature's number is not the parameter's.
            assert_eq!(written(slot, &follows, held, &names, 3.0), None);
        }
    }

    #[test]
    fn a_second_dimension_with_the_same_number_keeps_the_number() {
        let slot = Slot::FilletRadius;
        let mut stated = operation(slot, &bound("p"));
        let other = json!({"kind": "edges",
            "section": {"size": {"kind": "radius", "value": literal(2.0)}}});
        stated["value"]["sets"].as_array_mut().unwrap().push(other);
        let held = vec![parameter("p", slot, 2.0)];
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn a_parameter_of_another_quantity_keeps_the_number() {
        let slot = Slot::ShellThickness;
        let held = vec![parameter("p", Slot::RevolveAngle, 2.0)];
        let stated = operation(slot, &bound("p"));
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn feature_sizes_follow_a_renaming() {
        let mut history = History {
            params: vec![json!({"name": "d5", "expr": "2 mm"})],
            features: ["radius", "distance", "thickness"]
                .into_iter()
                .zip(1..)
                .map(|(key, id)| json!({"id": id, key: "d5"}))
                .collect(),
            ..History::default()
        };
        let mut taken = BTreeSet::from(["d5".to_owned()]);
        history.relocate(10, 1, "part", &mut taken);
        assert_eq!(history.features[0]["radius"], "part_d5");
        assert_eq!(history.features[1]["distance"], "part_d5");
        assert_eq!(history.features[2]["thickness"], "part_d5");
    }
}
