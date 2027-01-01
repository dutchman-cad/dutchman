//! How a sheet-metal rule finds the flat length of a bend when it isn't one K-factor: by a table
//! of K-factors, by a bend table, or by formulas. A form with a part we can't read is left out
//! whole, since half a table gives wrong lengths.

use serde_json::{json, Value};

use super::super::super::json::{kind, payload, text};
use super::super::super::ops;
use super::super::Values;
use super::amount;

/// The most rows of a K-factor table, blocks of a bend table, or ranges of a formula.
const MAX_ROWS: usize = 10_000;
/// The most values of one bend table.
const MAX_CELLS: usize = 1_000_000;
/// The longest formula, in bytes.
const MAX_FORMULA: usize = 10_000;

/// The description of an allowance that is not one K-factor. `None` when we can't describe all of
/// it.
pub(super) fn spec(design: &Value, values: &Values<'_>, allowance: &Value) -> Option<Value> {
    let value = payload(allowance);
    match kind(allowance)? {
        "k_factor_table" => k_factor_table(design, value),
        "table" => bend_table(design, value),
        "equations" => formula(values, value),
        _ => None,
    }
}

/// Whether `value` states nothing outside `known`.
fn only(value: &Value, known: &[&str]) -> bool {
    ops::refuse_stated(value, known, &[]).is_ok()
}

/// A word of the design, or `not_stated` when it gives none. `None` for a word we don't know.
fn word(value: &Value, key: &str, known: &[&'static str]) -> Option<&'static str> {
    match value.get(key).filter(|stated| !stated.is_null()) {
        None => Some("not_stated"),
        Some(stated) => {
            let stated = stated.as_str()?;
            known.iter().copied().find(|word| *word == stated)
        }
    }
}

fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// The numbers of one axis of a table, each larger than the one before.
fn axis(value: Option<&Value>) -> Option<Vec<f64>> {
    let numbers = value?
        .as_array()
        .filter(|list| !list.is_empty() && list.len() <= MAX_CELLS)?
        .iter()
        .map(finite)
        .collect::<Option<Vec<f64>>>()?;
    increasing(&numbers).then_some(numbers)
}

fn increasing(numbers: &[f64]) -> bool {
    numbers
        .iter()
        .zip(numbers.iter().skip(1))
        .all(|(one, next)| one < next)
}

fn listed<'a>(value: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    value
        .get(key)?
        .as_array()
        .filter(|list| !list.is_empty() && list.len() <= MAX_ROWS)
}

/// K-factors by the inside radius as a multiple of the thickness.
fn k_factor_table(design: &Value, table: &Value) -> Option<Value> {
    if !only(table, &["rows", "lookup"]) {
        return None;
    }
    let mut ratios = Vec::new();
    let mut rows = Vec::new();
    for row in listed(table, "rows")? {
        if !only(row, &["ratio", "k_factor"]) {
            return None;
        }
        let ratio = finite(row.get("ratio")?).filter(|ratio| *ratio >= 0.0)?;
        let factor = amount(design, row.get("k_factor"))?;
        ratios.push(ratio);
        rows.push(json!({"radius_in_thicknesses": ratio, "k_factor": factor}));
    }
    if !increasing(&ratios) {
        return None;
    }
    Some(json!({"kind": "k_factor_table", "rows": rows,
        "between_rows": word(table, "lookup", &["next_at_or_above", "linear"])?}))
}

/// Where the two flange lengths of a deduction or a compensation run to.
fn flanges(value: &Value) -> Option<&'static str> {
    word(
        value,
        "flanges",
        &["outer_sharp", "outer_sharp_then_tangent"],
    )
}

/// Flat lengths by thickness, inside radius, and angle.
fn bend_table(design: &Value, table: &Value) -> Option<Value> {
    if !only(table, &["blocks", "angle", "value", "lookup"]) {
        return None;
    }
    let mut cells = 0_usize;
    let mut thicknesses = Vec::new();
    let mut blocks = Vec::new();
    for block in listed(table, "blocks")? {
        if !only(block, &["thickness", "radii", "angles", "values"]) {
            return None;
        }
        let thickness = finite(block.get("thickness")?).filter(|size| *size > 0.0)?;
        let radii = axis(block.get("radii"))?;
        let angles = axis(block.get("angles"))?;
        cells = radii
            .len()
            .checked_mul(angles.len())
            .and_then(|more| cells.checked_add(more))
            .filter(|cells| *cells <= MAX_CELLS)?;
        let lines = block
            .get("values")?
            .as_array()
            .filter(|lines| lines.len() == angles.len())?
            .iter()
            .map(|line| {
                line.as_array()
                    .filter(|line| line.len() == radii.len())?
                    .iter()
                    .map(finite)
                    .collect::<Option<Vec<f64>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        thicknesses.push(thickness);
        blocks.push(
            json!({"thickness": thickness, "inside_radii": radii, "angles": angles,
            "values": lines}),
        );
    }
    if !increasing(&thicknesses) {
        return None;
    }
    let value = table.get("value")?;
    let gives = match kind(value)? {
        "deduction" if only(value, &["kind", "flanges"]) => {
            json!({"kind": "deduction", "flange_lengths_to": flanges(value)?})
        }
        "allowance" if only(value, &["kind"]) => json!({"kind": "allowance"}),
        "k_factor" if only(value, &["kind"]) => json!({"kind": "k_factor"}),
        _ => return None,
    };
    let lookup = table.get("lookup").filter(|lookup| lookup.is_object())?;
    if !only(lookup, &["thickness", "radius", "angle", "outside"]) {
        return None;
    }
    let between = |key: &str| word(lookup, key, &["exact", "linear"]);
    let outside = match lookup.get("outside").filter(|outside| !outside.is_null()) {
        None => json!({"kind": "not_stated"}),
        Some(outside)
            if kind(outside) == Some("backup_k_factor") && only(outside, &["kind", "k_factor"]) =>
        {
            json!({"kind": "k_factor", "k_factor": amount(design, outside.get("k_factor"))})
        }
        Some(_) => return None,
    };
    Some(
        json!({"kind": "bend_table", "gives": gives, "angle": angle(table)?, "blocks": blocks,
        "between": {"thickness": between("thickness")?, "inside_radius": between("radius")?,
            "angle": between("angle")?},
        "outside": outside}),
    )
}

/// What the angle of a table or a formula is.
fn angle(value: &Value) -> Option<&'static str> {
    word(value, "angle", &["deflection", "opening"])
}

/// Flat lengths by formulas of the bend's own angle, radius, and thickness.
fn formula(values: &Values<'_>, stated: &Value) -> Option<Value> {
    if !only(stated, &["yields", "angle", "ranges"]) {
        return None;
    }
    let yields = stated.get("yields")?;
    let value = payload(yields);
    let gives = match kind(yields)? {
        kind @ ("compensation" | "deduction") if only(value, &["flanges"]) => {
            json!({"kind": kind, "flange_lengths_to": flanges(value)?})
        }
        kind @ ("allowance" | "k_factor") => json!({"kind": kind}),
        _ => return None,
    };
    let mut last: Option<(f64, bool)> = None;
    let mut ranges = Vec::new();
    for range in listed(stated, "ranges")? {
        let known = ["from", "from_inclusive", "to", "to_inclusive", "value"];
        if !only(range, &known) {
            return None;
        }
        let from = finite(range.get("from")?)?;
        let to = finite(range.get("to")?).filter(|to| *to > from)?;
        let from_included = range.get("from_inclusive")?.as_bool()?;
        let to_included = range.get("to_inclusive")?.as_bool()?;
        // Two ranges that share an angle would give one bend two lengths.
        if last
            .is_some_and(|(end, included)| from < end || (from == end && included && from_included))
        {
            return None;
        }
        last = Some((to, to_included));
        let (formula, reads) = expression(values, range.get("value")?)?;
        ranges.push(
            json!({"from": from, "from_included": from_included, "to": to,
            "to_included": to_included, "formula": formula, "reads": reads}),
        );
    }
    Some(json!({"kind": "formula", "gives": gives, "angle": angle(stated)?, "ranges": ranges}))
}

/// The text of a formula, and the ids of the parameters it reads, in the order of `$0`, `$1`, and
/// so on. `None` for a formula in the source's own words, or one that reads something else.
fn expression<'a>(values: &Values<'_>, stated: &'a Value) -> Option<(&'a str, Vec<&'a str>)> {
    if kind(stated) != Some("neutral") {
        return None;
    }
    let neutral = payload(stated);
    if !only(neutral, &["text", "refs"]) {
        return None;
    }
    let written = text(neutral, "text").filter(|t| !t.is_empty() && t.len() <= MAX_FORMULA)?;
    // A measure, a string, or the position along a curve has no value in a bend.
    let foreign = written.contains(['@', '"'])
        || written
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "t");
    if foreign {
        return None;
    }
    let reads = neutral
        .get("refs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|reference| {
            let target = reference
                .get("target")
                .filter(|_| only(reference, &["target"]))
                .filter(|target| kind(target) == Some("parameter"))?;
            payload(target)
                .as_str()
                .filter(|id| values.contains_key(*id))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((written, reads))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::rule_rows;
    use super::super::tests::lit;
    use super::*;

    const STATES: &str = "bend_allowance_spec";

    /// The row of a rule with `allowance`, in a design whose parameter `p` is 0.25.
    fn row(allowance: &Value) -> Value {
        let design = json!({
            "parameters": [{"id": "p", "name": "p", "kind": {"kind": "quantity", "value": {
                "length": 0, "mass": 0, "angle": 0, "time": 0}},
                "value": {"kind": "real", "value": 0.25}}],
            "sheet_metal_rules": [{"id": "r", "bend": {}, "allowance": allowance,
                "native_options": {}, "source_settings": {}}]});
        rule_rows(&design, &BTreeMap::from([("p", 0.25)])).remove(0)
    }

    /// An allowance we can't describe is written as it was before there were descriptions.
    fn refused(allowance: &Value) {
        let row = row(allowance);
        assert_eq!(row["bend_allowance"], "not_described", "{allowance}");
        assert_eq!(row["k_factor"], Value::Null);
        assert!(row.get(STATES).is_none(), "{allowance}");
    }

    fn factors() -> Value {
        json!({"kind": "k_factor_table", "value": {"lookup": "linear", "rows": [
            {"ratio": 0.5, "k_factor": lit(0.33)}, {"ratio": 2.0, "k_factor": lit(0.42)}]}})
    }

    #[test]
    fn a_table_of_k_factors_states_each_row() {
        let out = row(&factors());
        assert_eq!(out["bend_allowance"], "not_described");
        assert_eq!(out["k_factor"], Value::Null);
        assert_eq!(
            out[STATES],
            json!({"kind": "k_factor_table", "between_rows": "linear", "rows": [
                {"radius_in_thicknesses": 0.5, "k_factor": 0.33},
                {"radius_in_thicknesses": 2.0, "k_factor": 0.42}]})
        );
        let mut open = factors();
        open["value"].as_object_mut().unwrap().remove("lookup");
        assert_eq!(row(&open)[STATES]["between_rows"], "not_stated");
    }

    #[test]
    fn a_table_of_k_factors_with_a_part_we_cannot_read_is_not_described() {
        let mut empty = factors();
        empty["value"]["rows"] = json!([]);
        refused(&empty);
        let mut order = factors();
        order["value"]["rows"][1]["ratio"] = json!(0.5);
        refused(&order);
        let mut factor = factors();
        factor["value"]["rows"][0]["k_factor"] = json!({"kind": "parameter", "value": "gone"});
        refused(&factor);
        let mut lookup = factors();
        lookup["value"]["lookup"] = json!("nearest");
        refused(&lookup);
        let mut more = factors();
        more["value"]["other"] = json!(1);
        refused(&more);
    }

    fn table() -> Value {
        json!({"kind": "table", "value": {
            "blocks": [{"thickness": 1.5, "radii": [1.0, 2.0], "angles": [0.5, 1.5],
                "values": [[0.6, 0.7], [2.6, 2.9]]}],
            "angle": "deflection", "value": {"kind": "deduction", "flanges": "outer_sharp"},
            "lookup": {"thickness": "exact", "radius": "linear", "angle": "linear",
                "outside": {"kind": "backup_k_factor", "k_factor": lit(0.4)}}}})
    }

    #[test]
    fn a_bend_table_states_its_values_and_how_it_is_read() {
        assert_eq!(
            row(&table())[STATES],
            json!({"kind": "bend_table",
                "gives": {"kind": "deduction", "flange_lengths_to": "outer_sharp"},
                "angle": "deflection",
                "blocks": [{"thickness": 1.5, "inside_radii": [1.0, 2.0], "angles": [0.5, 1.5],
                    "values": [[0.6, 0.7], [2.6, 2.9]]}],
                "between": {"thickness": "exact", "inside_radius": "linear", "angle": "linear"},
                "outside": {"kind": "k_factor", "k_factor": 0.4}})
        );
        let mut open = table();
        open["value"]["lookup"] = json!({});
        open["value"]["value"] = json!({"kind": "deduction"});
        open["value"].as_object_mut().unwrap().remove("angle");
        let out = row(&open);
        assert_eq!(out[STATES]["angle"], "not_stated");
        assert_eq!(out[STATES]["gives"]["flange_lengths_to"], "not_stated");
        assert_eq!(out[STATES]["outside"], json!({"kind": "not_stated"}));
        assert_eq!(out[STATES]["between"]["inside_radius"], "not_stated");
        let mut backup = table();
        backup["value"]["lookup"]["outside"] = json!({"kind": "backup_k_factor"});
        assert_eq!(
            row(&backup)[STATES]["outside"],
            json!({"kind": "k_factor", "k_factor": null})
        );
    }

    #[test]
    fn a_bend_table_with_a_part_we_cannot_read_is_not_described() {
        for (pointer, value) in [
            ("/value/blocks", json!([])),
            ("/value/blocks/0/thickness", json!(0.0)),
            ("/value/blocks/0/radii", json!([2.0, 1.0])),
            ("/value/blocks/0/values", json!([[0.6, 0.7]])),
            ("/value/blocks/0/values/1", json!([2.6])),
            ("/value/blocks/0/values/1/1", json!("2.9")),
            ("/value/angle", json!("other")),
            ("/value/value/kind", json!("other")),
            ("/value/value/flanges", json!("other")),
            ("/value/lookup/radius", json!("other")),
            ("/value/lookup/outside/kind", json!("other")),
        ] {
            let mut other = table();
            *other.pointer_mut(pointer).unwrap() = value;
            refused(&other);
        }
        let mut twice = table();
        let block = twice["value"]["blocks"][0].clone();
        twice["value"]["blocks"].as_array_mut().unwrap().push(block);
        refused(&twice);
    }

    fn equations() -> Value {
        let formula = |text: &str, refs: Value| json!({"kind": "neutral", "value": {"text": text, "refs": refs, "measures": []}});
        json!({"kind": "equations", "value": {
            "yields": {"kind": "allowance"}, "angle": "deflection", "ranges": [
                {"from": 0.0, "from_inclusive": false, "to": 1.5, "to_inclusive": true,
                    "value": formula("bendangle * (bendradius + $0 * bendthickness)",
                        json!([{"target": {"kind": "parameter", "value": "p"}}]))},
                {"from": 1.5, "from_inclusive": false, "to": 3.0, "to_inclusive": true,
                    "value": formula("2.5[mm]", json!([]))}]}})
    }

    #[test]
    fn a_formula_states_its_ranges_and_the_parameters_it_reads() {
        assert_eq!(
            row(&equations())[STATES],
            json!({"kind": "formula", "gives": {"kind": "allowance"}, "angle": "deflection",
                "ranges": [
                    {"from": 0.0, "from_included": false, "to": 1.5, "to_included": true,
                        "formula": "bendangle * (bendradius + $0 * bendthickness)",
                        "reads": ["p"]},
                    {"from": 1.5, "from_included": false, "to": 3.0, "to_included": true,
                        "formula": "2.5[mm]", "reads": []}]})
        );
        let mut added = equations();
        added["value"]["yields"] =
            json!({"kind": "compensation", "value": {"flanges": "outer_sharp_then_tangent"}});
        assert_eq!(
            row(&added)[STATES]["gives"],
            json!({"kind": "compensation", "flange_lengths_to": "outer_sharp_then_tangent"})
        );
    }

    #[test]
    fn a_formula_with_a_part_we_cannot_read_is_not_described() {
        for (pointer, value) in [
            ("/value/yields", json!({"kind": "native", "value": "x"})),
            ("/value/angle", json!("other")),
            ("/value/ranges", json!([])),
            ("/value/ranges/0/to", json!(0.0)),
            // The first two ranges share an angle.
            ("/value/ranges/1/from_inclusive", json!(true)),
            ("/value/ranges/1/value/kind", json!("source")),
            ("/value/ranges/1/value/value/text", json!("@0")),
            ("/value/ranges/1/value/value/text", json!("t * 2[mm]")),
            (
                "/value/ranges/1/value/value/measures",
                json!([{}, {"kind": "x"}]),
            ),
            (
                "/value/ranges/0/value/value/refs/0/target/value",
                json!("gone"),
            ),
            (
                "/value/ranges/0/value/value/refs/0/target/kind",
                json!("external"),
            ),
            (
                "/value/ranges/0/value/value/refs/0",
                json!({"target": {"kind": "parameter", "value": "p"}, "through": ["x"]}),
            ),
        ] {
            let mut other = equations();
            *other.pointer_mut(pointer).unwrap() = value;
            refused(&other);
        }
    }
}
