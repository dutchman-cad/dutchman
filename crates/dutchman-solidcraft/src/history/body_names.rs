//! Body names as SolidCraft's Import keeps them.
//!
//! An Import drops the white space around the names it is given, and numbers a name that is
//! then taken. A look, a hidden body, or a later step that still uses the name with its space
//! finds nothing. So the source's body names are settled here, before anything reads them.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// Settles the names of the bodies in a design's wire form.
pub(super) fn settle(document: &mut Value) {
    if let Some(rows) = document
        .pointer_mut("/geometry/bodies")
        .and_then(Value::as_array_mut)
    {
        settle_rows(rows);
    }
}

/// Trims the name of each body row and numbers it when another body has the trimmed name. A
/// blank name becomes no name. Names without white space around them stay as they are, also
/// where two bodies share one.
pub(super) fn settle_rows(rows: &mut [Value]) {
    let padded = |row: &Value| {
        row.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.trim().len() != name.len())
    };
    if !rows.iter().any(padded) {
        return;
    }
    // A body of free edges is never written as a named body, so it takes no name.
    let mut taken: BTreeSet<String> = rows
        .iter()
        .filter(|row| !padded(row) && row.get("kind").and_then(Value::as_str) != Some("wire"))
        .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    // The next number to try for each name, so many bodies of one name stay quick.
    let mut next: BTreeMap<String, u32> = BTreeMap::new();
    for row in rows.iter_mut().filter(|row| padded(row)) {
        let Some(name) = row.get_mut("name") else {
            continue;
        };
        let base = name.as_str().unwrap_or_default().trim().to_owned();
        if base.is_empty() {
            *name = Value::Null;
            continue;
        }
        let number = next.entry(base.clone()).or_insert(2);
        let mut settled = base.clone();
        while !taken.insert(settled.clone()) {
            settled = format!("{base} ({number})");
            *number = number.saturating_add(1);
        }
        *name = Value::String(settled);
    }
}

/// The body rows of a design reference, `{"bodies": [..], "ir": ..}`, under the names the
/// referenced design's own bodies settle to. Its rows can be in another order than its bodies,
/// and which body gets a number depends on the order.
pub(super) fn settled_reference(reference: &Value) -> Vec<Value> {
    let rows = |at: &str| {
        reference
            .pointer(at)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut bodies = rows("/bodies");
    let given = rows("/ir/geometry/bodies");
    let mut settled = given.clone();
    settle_rows(&mut settled);
    for body in &mut bodies {
        let Some(name) = body.get_mut("name") else {
            continue;
        };
        let own = given
            .iter()
            .position(|row| row.get("name") == Some(&*name))
            .and_then(|at| settled.get(at)?.get("name"));
        if let Some(own) = own {
            *name = own.clone();
        }
    }
    bodies
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    fn settled(names: &[&str]) -> Vec<Value> {
        let mut rows: Vec<Value> = names.iter().map(|name| json!({"name": name})).collect();
        super::settle_rows(&mut rows);
        rows.iter().map(|row| row["name"].clone()).collect()
    }

    #[test]
    fn padded_names_are_trimmed_and_numbered_around_the_names_that_stay() {
        assert_eq!(
            settled(&["Rib ", "Rib", " Rib", "Rib (2)", "\u{a0}Lid\t", "  "]),
            [
                json!("Rib (3)"),
                json!("Rib"),
                json!("Rib (4)"),
                json!("Rib (2)"),
                json!("Lid"),
                Value::Null
            ]
        );
    }

    #[test]
    fn a_reference_in_another_order_names_the_bodies_as_its_design_does() {
        let reference = json!({
            "bodies": [{"id": "b", "name": " Rib"}, {"id": "a", "name": "Rib "}],
            "ir": {"geometry": {"bodies": [{"name": "Rib "}, {"name": " Rib"}]}}});
        assert_eq!(
            super::settled_reference(&reference),
            [
                json!({"id": "b", "name": "Rib (2)"}),
                json!({"id": "a", "name": "Rib"})
            ]
        );
    }

    #[test]
    fn names_without_padding_stay_even_when_shared() {
        assert_eq!(settled(&["Rib", "Rib", "A  b"]), ["Rib", "Rib", "A  b"]);
    }
}
