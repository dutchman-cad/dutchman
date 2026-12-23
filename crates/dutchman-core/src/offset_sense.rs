//! A plane offset from a reference that faces the other way states `reversed` beside its
//! distance. CADIR admits that on no `Offset` input: the distance is along the reference's
//! normal, and a turned normal is a `Flip` step. Where the stored frames prove the distance is
//! along the plane's own normal, the turn moves onto the reference as that step.

use serde_json::{json, Value};

/// The check's message for the form restated here.
pub(crate) const FINDING: &str = "a Offset input states reversed";

/// The most a stored frame component may differ from the one the construction gives.
const TOLERANCE: f64 = 1e-6;

/// The design with each such plane restated; `None` when none qualifies.
pub(crate) fn restate(ir: &cadmpeg_ir::CadIr) -> Option<cadmpeg_ir::CadIr> {
    let mut features = serde_json::to_value(&ir.design.features).ok()?;
    let mut changed = false;
    for feature in features.as_array_mut()? {
        changed |= restate_feature(feature).is_some();
    }
    if !changed {
        return None;
    }
    let mut candidate = ir.clone();
    candidate.design.features = serde_json::from_value(features).ok()?;
    Some(candidate)
}

/// Restate one feature, or leave it unchanged and return `None`.
fn restate_feature(feature: &mut Value) -> Option<()> {
    let operation = feature.pointer_mut("/definition/operation")?;
    if operation.get("kind")?.as_str()? != "datum"
        || operation.pointer("/value/element/kind")?.as_str()? != "plane"
    {
        return None;
    }
    let plane = operation.pointer_mut("/value/element/value")?;
    if !plane.get("after")?.as_array()?.is_empty() {
        return None;
    }
    let [input] = plane.get("inputs")?.as_array()?.as_slice() else {
        return None;
    };
    if input.pointer("/role/subject")?.as_str()? != "whole"
        || input.pointer("/role/relation/kind")?.as_str()? != "offset"
        || input.get("reversed")?.as_bool() != Some(true)
        || input.pointer("/value/kind")?.as_str()? != "length"
        || input.pointer("/value/value/kind")?.as_str()? != "literal"
        || input.pointer("/reference/kind")?.as_str()? != "built"
        || input.pointer("/reference/value/kind")?.as_str()? != "plane"
    {
        return None;
    }
    let distance = input.pointer("/value/value/value")?.as_f64()?;
    let result = plane.get("resolved")?;
    let support = input.pointer("/reference/value/resolved")?;
    let normal = triple(result.get("normal")?)?;
    let against = triple(support.get("normal")?)?;
    let origin = triple(result.get("origin")?)?;
    let from = triple(support.get("origin")?)?;
    let x_axis = triple(support.get("x_axis")?)?;
    let opposed = normal
        .iter()
        .zip(against)
        .all(|(a, b)| (a + b).abs() <= TOLERANCE);
    let along = origin
        .iter()
        .zip(from)
        .zip(normal)
        .all(|((end, start), step)| (end - start - distance * step).abs() <= TOLERANCE);
    if !opposed || !along {
        return None;
    }
    let input = plane.pointer_mut("/inputs/0")?.as_object_mut()?;
    input.remove("reversed");
    let support = input.get_mut("reference")?.pointer_mut("/value")?;
    // A half turn about the frame's Y axis reverses its Z and X axes.
    support.get_mut("after")?.as_array_mut()?.push(json!(
        {"kind": "flip", "value": {"kind": "literal", "value": true}}
    ));
    let frame = support.get_mut("resolved")?.as_object_mut()?;
    for (key, axis) in [("normal", against), ("x_axis", x_axis)] {
        let [x, y, z] = axis.map(|c| 0.0 - c);
        frame.insert(key.to_owned(), json!({"x": x, "y": y, "z": z}));
    }
    Some(())
}

fn triple(value: &Value) -> Option<[f64; 3]> {
    Some([
        value.get("x")?.as_f64()?,
        value.get("y")?.as_f64()?,
        value.get("z")?.as_f64()?,
    ])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    /// A plane `distance` along `+z` from the face at z = 5 whose outward normal is `-z`.
    fn feature(distance: f64, origin_z: f64) -> Value {
        let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let support = json!({"kind": "plane", "inputs": [], "after": [], "resolved_in": {},
            "resolved": {"origin": xyz(0.0, 0.0, 5.0), "normal": xyz(0.0, 0.0, -1.0),
                "x_axis": xyz(1.0, 0.0, 0.0)}});
        json!({"definition": {"operation": {"kind": "datum", "value": {
            "element": {"kind": "plane", "value": {
                "inputs": [{"role": {"subject": "whole", "relation": {"kind": "offset"}},
                    "reference": {"kind": "built", "value": support},
                    "value": {"kind": "length",
                        "value": {"kind": "literal", "value": distance}},
                    "reversed": true}],
                "after": [], "resolved_in": {}, "resolved": {
                    "origin": xyz(0.0, 0.0, origin_z), "normal": xyz(0.0, 0.0, 1.0),
                    "x_axis": xyz(1.0, 0.0, 0.0)}}},
            "native_options": {}, "source_settings": {}}}}})
    }

    const INPUT: &str = "/definition/operation/value/element/value/inputs/0";

    #[test]
    fn the_turn_moves_onto_the_reference() {
        for (distance, origin) in [(0.0, 5.0), (2.0, 7.0), (-2.0, 3.0)] {
            let mut row = feature(distance, origin);
            let before = row.clone();
            assert!(restate_feature(&mut row).is_some(), "{distance}");
            let input = row.pointer(INPUT).unwrap();
            assert!(input.get("reversed").is_none());
            assert_eq!(input["value"]["value"]["value"], distance);
            let support = &input["reference"]["value"];
            assert_eq!(support["after"][0]["kind"], "flip");
            assert_eq!(support["resolved"]["normal"]["z"], 1.0);
            assert_eq!(support["resolved"]["x_axis"]["x"], -1.0);
            // The plane itself is where it was.
            let resolved = "/definition/operation/value/element/value/resolved";
            assert_eq!(row.pointer(resolved), before.pointer(resolved));
            let datum = row.pointer("/definition/operation/value").cloned().unwrap();
            serde_json::from_value::<cadmpeg_ir::design::ops::datum::Datum>(datum).unwrap();
        }
    }

    #[test]
    fn a_distance_the_frames_do_not_prove_is_left_alone() {
        // The origin lies on the other side of the face from the stated distance.
        let mut row = feature(2.0, 3.0);
        let before = row.clone();
        assert!(restate_feature(&mut row).is_none());
        assert_eq!(row, before);
    }
}
