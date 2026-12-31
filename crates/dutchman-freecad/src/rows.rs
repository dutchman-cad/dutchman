//! Puts mapped rows in the terms the macro reads, before its text is made.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::revolve;

/// The most parameters, parentheses, and functions followed inside one quantity.
const DEPTH: usize = 16;

/// Every mapped row prepared, in timeline order.
pub(crate) fn prepared(
    rows: &[Value],
    values: &BTreeMap<String, String>,
) -> Result<Vec<Value>, String> {
    let mut sketches = HashMap::new();
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            prepare(&mut row, &mut sketches, values)?;
            Ok(row)
        })
        .collect()
}

/// One row in timeline order. Sketches are kept in `sketches` for the revolves after them.
/// Refuses a row holding a quantity the macro could not read.
pub(crate) fn prepare(
    row: &mut Value,
    sketches: &mut HashMap<u64, Value>,
    values: &BTreeMap<String, String>,
) -> Result<(), String> {
    let name = row
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("feature")
        .to_owned();
    let named = |why: String| format!("feature {name:?}: {why}");
    quantities(row, values).map_err(named)?;
    match row.get("type").and_then(Value::as_str) {
        Some("sketch") => {
            if let Some(id) = row.get("id").and_then(Value::as_u64) {
                sketches.insert(id, row.clone());
            }
        }
        Some("revolve")
            if row.get("convention").and_then(Value::as_str) == Some("sketch_normal") =>
        {
            // A side that the rows cannot show keeps the axis as mapped; the macro still
            // compares the rebuilt shape with the original.
            revolve::aim(row, sketches, values).map_err(named)?;
        }
        _ => {}
    }
    Ok(())
}

/// The fields of a row that the macro reads as quantities.
fn fields(row: &Value) -> &'static [&'static str] {
    match row.get("type").and_then(Value::as_str) {
        // A through-all extrude has no first distance to read.
        Some("extrude")
            if row.pointer("/extent/through_all").and_then(Value::as_bool) == Some(true) =>
        {
            &["/extent/start_offset", "/extent/distance2"]
        }
        Some("extrude") => &[
            "/extent/start_offset",
            "/extent/distance",
            "/extent/distance2",
        ],
        Some("revolve") => &["/angle"],
        Some("pattern") => &["/pattern/angle", "/pattern/spacing1"],
        Some("hole") => &["/diameter", "/depth", "/hole/tip_angle"],
        Some("coil") => &[
            "/turns",
            "/pitch",
            "/diameter",
            "/section_size",
            "/start_angle",
        ],
        Some("sphere") => &["/radius"],
        Some("torus") => &["/major", "/minor"],
        _ => &[],
    }
}

/// Replaces each quantity the macro cannot read, such as `abs(Name)` or `-(Name)`, with its
/// value. One it can read stays as it is.
fn quantities(row: &mut Value, values: &BTreeMap<String, String>) -> Result<(), String> {
    for pointer in fields(row) {
        let Some(text) = row.pointer(pointer).and_then(Value::as_str) else {
            continue;
        };
        if readable(text, values, 0) {
            continue;
        }
        let value = resolve(text, values, 0)
            .ok_or_else(|| format!("the quantity {text:?} is not supported yet in FreeCAD output"))?
            .text();
        if let Some(slot) = row.pointer_mut(pointer) {
            *slot = Value::from(value);
        }
    }
    Ok(())
}

/// Whether the macro's `quantity` reads `text`: a quantity, a parameter it has the value of,
/// either of them negated by a leading `-`, or one quotient of those.
fn readable(text: &str, values: &BTreeMap<String, String>, depth: usize) -> bool {
    if depth > DEPTH {
        return false;
    }
    // As the macro strips it, which takes parentheses off the ends whether or not they match.
    let bare = text.trim().trim_matches(['(', ')']).trim();
    let name = bare.strip_prefix('-').map_or(bare, str::trim);
    if let Some(value) = values.get(name) {
        return readable(value, values, depth + 1);
    }
    match text.split_once('/') {
        Some((top, under)) => {
            !under.contains('/')
                && readable(top, values, depth + 1)
                && readable(under, values, depth + 1)
        }
        None => literal(bare),
    }
}

/// A number with an optional unit.
fn literal(text: &str) -> bool {
    let text = text.strip_prefix(['-', '+']).unwrap_or(text);
    let digits =
        |text: &str| text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let mut end = digits(text);
    let mut count = end;
    if let Some(fraction) = text.get(end..).and_then(|rest| rest.strip_prefix('.')) {
        let more = digits(fraction);
        count += more;
        end += 1 + more;
    }
    let mut rest = text.get(end..).unwrap_or_default();
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        let length = digits(exponent);
        if length > 0 {
            rest = exponent.get(length..).unwrap_or_default();
        }
    }
    count > 0
        && rest
            .trim_start()
            .chars()
            .all(|c| c.is_alphabetic() || c == '°')
}

/// A literal quantity, or a quotient of two.
struct Quantity {
    top: String,
    under: Option<String>,
}

impl Quantity {
    fn text(self) -> String {
        match self.under {
            Some(under) => format!("({}) / ({under})", self.top),
            None => self.top,
        }
    }
}

/// The value of `text`: literals, parameters, parentheses, `-`, `abs()`, and quotients.
fn resolve(text: &str, values: &BTreeMap<String, String>, depth: usize) -> Option<Quantity> {
    if depth > DEPTH {
        return None;
    }
    let text = unwrapped(text);
    if let Some((top, under)) = quotient(text) {
        let top = resolve(top, values, depth + 1)?;
        let under = resolve(under, values, depth + 1)?;
        return (top.under.is_none() && under.under.is_none()).then_some(Quantity {
            top: top.top,
            under: Some(under.top),
        });
    }
    if let Some(rest) = text.strip_prefix('-') {
        let mut value = resolve(rest, values, depth + 1)?;
        value.top = match value.top.strip_prefix('-') {
            Some(positive) => positive.trim().to_owned(),
            None => format!("-{}", value.top.trim_start_matches('+')),
        };
        return Some(value);
    }
    if let Some(inner) = text
        .strip_prefix("abs")
        .map(str::trim_start)
        .filter(|call| call.starts_with('(') && unwrapped(call) != *call)
    {
        let value = resolve(inner, values, depth + 1)?;
        let magnitude = |part: String| part.trim_start_matches('-').trim().to_owned();
        return Some(Quantity {
            top: magnitude(value.top),
            under: value.under.map(magnitude),
        });
    }
    if let Some(value) = values.get(text) {
        return resolve(value, values, depth + 1);
    }
    literal(text).then(|| Quantity {
        top: text.to_owned(),
        under: None,
    })
}

/// `text` without the parentheses that wrap the whole of it.
fn unwrapped(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        // `(a) / (b)` starts and ends with parentheses that do not match each other.
        let mut open = 0_i32;
        for c in inner.chars() {
            open += i32::from(c == '(') - i32::from(c == ')');
            if open < 0 {
                return text;
            }
        }
        text = inner.trim();
    }
    text
}

/// The two sides of the first `/` outside parentheses.
fn quotient(text: &str) -> Option<(&str, &str)> {
    let mut open = 0_i32;
    for (at, c) in text.char_indices() {
        match c {
            '(' => open += 1,
            ')' => open -= 1,
            '/' if open == 0 => return Some((text.get(..at)?, text.get(at + 1..)?)),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn values() -> BTreeMap<String, String> {
        [
            ("Depth", "-5 mm"),
            ("Turn", "90 deg"),
            ("Turns", "3"),
            ("Pitch", "abs(Depth)"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
    }

    fn extrude(distance: &str) -> Result<String, String> {
        let row = json!({"name": "Pad", "type": "extrude", "extent": {"distance": distance}});
        prepared(&[row], &values())
            .map(|rows| rows[0]["extent"]["distance"].as_str().unwrap().to_owned())
    }

    #[test]
    fn forms_the_macro_cannot_read_become_their_values() {
        for (form, value) in [
            ("abs(Depth)", "5 mm"),
            ("-(Depth)", "5 mm"),
            ("-abs(Depth)", "-5 mm"),
            ("-(abs(Depth))", "-5 mm"),
            ("abs(-(abs(Depth)))", "5 mm"),
            ("((abs(Depth)))", "5 mm"),
            ("abs((Depth) / 2)", "(5 mm) / (2)"),
            ("(abs(Depth)) / (Turns)", "(5 mm) / (3)"),
            ("Pitch", "5 mm"),
        ] {
            assert_eq!(extrude(form).as_deref(), Ok(value), "{form}");
        }
    }

    #[test]
    fn readable_quantities_stay_as_written() {
        for form in [
            "5 mm",
            "-2.5e-3 mm",
            "Depth",
            "-Depth",
            "(Depth) / 2",
            "(10 mm) / (Turns)",
        ] {
            assert_eq!(extrude(form).as_deref(), Ok(form), "{form}");
        }
    }

    #[test]
    fn a_quantity_without_a_value_refuses_the_step_by_name() {
        for form in [
            "abs(Missing)",
            "Missing",
            "Depth + 1 mm",
            "sqrt(Depth)",
            "((Depth) / 2) / (Turns)",
        ] {
            let why = extrude(form).unwrap_err();
            assert!(why.starts_with("feature \"Pad\": the quantity"), "{why}");
        }
    }

    #[test]
    fn every_kind_of_row_is_read() {
        let row = json!({"name": "F", "type": "coil", "turns": "abs(Turns)",
            "pitch": "-(Depth)", "diameter": "abs(Depth)", "section_size": "1 mm",
            "start_angle": "-(Turn)"});
        let rows = prepared(&[row], &values()).unwrap();
        assert_eq!(rows[0]["turns"], "3");
        assert_eq!(rows[0]["pitch"], "5 mm");
        assert_eq!(rows[0]["diameter"], "5 mm");
        assert_eq!(rows[0]["start_angle"], "-90 deg");
        let row = json!({"name": "F", "type": "pattern",
            "pattern": {"type": "circular", "angle": "abs(Turn)"}});
        assert_eq!(
            prepared(&[row], &values()).unwrap()[0]["pattern"]["angle"],
            "90 deg"
        );
    }
}
