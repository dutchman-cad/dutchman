//! Feature sizes written as the parameters that drive them.
//!
//! The mappers write each size as the number the source resolved it to. For a size that a
//! formula sets, the design layer also names the parameter behind it ([`drives`]), and this
//! module puts that parameter in place of the number, so that a change to the formula's inputs
//! changes the feature. A number is replaced only when the parameter holds the same value.
//! A formula is one that names other parameters: a size typed into a feature stays a number.

use std::collections::BTreeMap;

use dutchman_core::design_history::drives;
use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::sketch::number;
use super::{describe, operation, Context, Mapped};
use crate::source_params::ParameterValue;

/// How far a size and its parameter may differ, in millimeters or degrees, relative to the
/// larger of the parameter and one.
const SAME: f64 = 1e-9;

/// The parameter of one size.
struct Size {
    /// Its magnitude in millimeters, degrees, or no unit.
    value: f64,
    /// The unit a number of its kind is written with.
    unit: &'static str,
    /// The parameter's name, when a formula sets it: `abs(name)` when its value is negative,
    /// since a feature states its direction separately.
    name: Option<String>,
}

impl Size {
    /// The size as a term of an expression.
    fn text(&self) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("{}{}", self.value, self.unit),
        }
    }

    fn holds(&self, value: f64) -> bool {
        near(self.value, value)
    }
}

fn near(expected: f64, found: f64) -> bool {
    (expected - found).abs() <= SAME * expected.abs().max(1.0)
}

/// The parameters of a feature's sizes, by the names the design layer gives the sizes.
fn sizes(feature: &Value, ctx: &Context) -> BTreeMap<String, Size> {
    let mut out = BTreeMap::new();
    let Some(properties) = feature.get("source_properties").and_then(Value::as_object) else {
        return out;
    };
    let mut stated = properties
        .iter()
        .filter_map(|(key, id)| Some((key.strip_prefix(drives::PREFIX)?, id.as_str()?)))
        .peekable();
    if stated.peek().is_none() {
        return out;
    }
    let Some(model) = ctx.source else {
        return out;
    };
    let parameters = ctx
        .source_parameters
        .get_or_init(|| crate::source_params::of(model));
    for (size, id) in stated {
        let Some(parameter) = parameters.iter().find(|p| p.id.as_str() == id) else {
            continue;
        };
        let (value, unit) = match parameter.value {
            Some(ParameterValue::Length(value)) => (value.get(), " mm"),
            Some(ParameterValue::Angle(value)) => (value.get().to_degrees(), " deg"),
            Some(ParameterValue::Real(value)) => (value.get(), ""),
            Some(ParameterValue::Integer(value)) => (value as f64, ""),
            _ => continue,
        };
        let name = ctx
            .params
            .get(id)
            .filter(|_| !parameter.dependencies.is_empty())
            .map(|name| {
                if value < 0.0 {
                    format!("abs({name})")
                } else {
                    name.clone()
                }
            });
        out.insert(
            size.to_owned(),
            Size {
                value: value.abs(),
                unit,
                name,
            },
        );
    }
    out
}

impl Context<'_> {
    /// The expression of the formula that sets `size` of `feature` to `value` (in millimeters
    /// or degrees). `None` when a number sets it.
    pub(super) fn driven(&self, feature: &Value, size: &str, value: f64) -> Option<String> {
        sizes(feature, self)
            .remove(size)
            .filter(|size| size.holds(value))?
            .name
    }
}

/// `mapped`, with the parameters of its sizes in place of their numbers. The report names each
/// size that a formula sets in the source and a number sets here.
pub(super) fn linked(
    feature: &Value,
    mapped: Result<Mapped, String>,
    ctx: &Context,
    report: &mut Report,
) -> Result<Mapped, String> {
    let mut built = match mapped {
        Ok(Mapped::Feature(built)) => built,
        other => return other,
    };
    let sizes = sizes(feature, ctx);
    if sizes.values().any(|size| size.name.is_some()) {
        if crate::VersionGate::DrivenSizes.supported(ctx.target_version) {
            match built.get("type").and_then(Value::as_str) {
                Some("hole") => hole(operation(feature), &sizes, &mut built),
                Some("pattern") => {
                    if let Some(layout) = built.get_mut("pattern") {
                        pattern(&sizes, layout);
                    }
                }
                Some("revolve") => revolve(&sizes, &mut built),
                _ => {}
            }
        }
        for (key, size) in &sizes {
            let kept = size
                .name
                .as_ref()
                .is_some_and(|name| !mentions(&built, plain(name)));
            if kept {
                report.push(
                    Severity::Degraded,
                    describe(feature),
                    format!(
                        "its {} stays {}{}: linking it to the formula that sets it is not supported yet",
                        label(key),
                        super::helpers::clean(size.value),
                        size.unit
                    ),
                );
            }
        }
    }
    Ok(Mapped::Feature(built))
}

/// The parameter's name without the `abs()` around it.
fn plain(name: &str) -> &str {
    name.strip_prefix("abs(")
        .and_then(|name| name.strip_suffix(')'))
        .unwrap_or(name)
}

/// A size as the report names it.
fn label(size: &str) -> String {
    match size {
        "first" => "first side".to_owned(),
        "second" => "second side".to_owned(),
        _ => size
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .replace('_', " "),
    }
}

/// Whether an expression of `built` names the parameter `name`.
fn mentions(built: &Value, name: &str) -> bool {
    match built {
        Value::String(text) => text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word == name),
        Value::Array(items) => items.iter().any(|item| mentions(item, name)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, value)| key != "name" && mentions(value, name)),
        _ => false,
    }
}

/// The number a field holds, when it is only that: `"6 mm"`, `"118"`, `"3"`.
fn written(built: &Value, field: &str) -> Option<f64> {
    let mut words = built.pointer(field)?.as_str()?.split_whitespace();
    let number = words.next()?.parse::<f64>().ok()?;
    (matches!(words.next(), None | Some("mm" | "deg")) && words.next().is_none()).then_some(number)
}

fn set(built: &mut Value, field: &str, expression: String) {
    if let Some(slot) = built.pointer_mut(field) {
        *slot = json!(expression);
    }
}

/// Put the formula of `size` in `field`, when the field holds its value.
fn put(built: &mut Value, field: &str, size: Option<&Size>) {
    let Some(size) = size else { return };
    if let Some(name) = &size.name {
        if written(built, field).is_some_and(|value| size.holds(value)) {
            set(built, field, name.clone());
        }
    }
}

fn hole(definition: &Value, sizes: &BTreeMap<String, Size>, built: &mut Value) {
    for (field, size) in [
        ("/diameter", "diameter"),
        ("/hole/cb_diameter", "head_diameter"),
        ("/hole/cb_depth", "head_depth"),
        ("/hole/cs_diameter", "head_diameter"),
        ("/hole/cs_angle", "head_angle"),
        ("/hole/tip_angle", "tip_angle"),
    ] {
        put(built, field, sizes.get(size));
    }
    let bottom = definition.get("bottom");
    let to_tip = bottom
        .and_then(|bottom| bottom.get("depth_to_tip"))
        .and_then(Value::as_bool)
        == Some(true);
    if !to_tip {
        put(built, "/depth", sizes.get("depth"));
        return;
    }
    // The source measures to the tip and SolidCraft to the shoulder, so the depth also
    // follows the diameter and the angle of the tip.
    let (Some(depth), Some(length), Some(diameter), Some(angle)) = (
        written(built, "/depth"),
        number(definition.pointer("/extent/length")),
        number(definition.pointer("/shape/diameter")),
        number(bottom.and_then(|bottom| bottom.get("included_angle"))),
    ) else {
        return;
    };
    if !near(depth, length - diameter / 2.0 / (angle / 2.0).tan()) {
        return;
    }
    let field = |field: &str| {
        built
            .pointer(field)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let (Some(across), Some(tip)) = (field("/diameter"), field("/hole/tip_angle")) else {
        return;
    };
    let total = sizes
        .get("depth")
        .filter(|size| size.holds(length))
        .map_or_else(|| format!("{length} mm"), Size::text);
    let formula = ["depth", "diameter", "tip_angle"]
        .iter()
        .any(|size| sizes.get(*size).is_some_and(|size| size.name.is_some()));
    if formula {
        set(
            built,
            "/depth",
            format!("{total} - {across} / 2 / tan({tip} / 2)"),
        );
    }
}

fn pattern(sizes: &BTreeMap<String, Size>, layout: &mut Value) {
    match layout.get("type").and_then(Value::as_str) {
        Some("rectangular") => {
            row(sizes, layout, ["count1", "spacing1", "span1"]);
            row(sizes, layout, ["count2", "spacing2", "span2"]);
        }
        Some("path") => row(sizes, layout, ["count", "spacing", "span"]),
        Some("circular") => turn(sizes, layout),
        _ => {}
    }
}

/// The count of a pattern as it is written, and as a formula or that same number.
fn count(sizes: &BTreeMap<String, Size>, layout: &Value, key: &str) -> Option<(f64, Size)> {
    let count = written(layout, &format!("/{key}"))?;
    let name = sizes
        .get(key)
        .filter(|size| size.holds(count))
        .and_then(|size| size.name.clone());
    Some((
        count,
        Size {
            value: count,
            unit: "",
            name,
        },
    ))
}

/// Copies along a line or a path. SolidCraft states the distance between two copies. A source
/// that states the whole length instead has that distance depend on the count as well.
fn row(
    sizes: &BTreeMap<String, Size>,
    layout: &mut Value,
    [count_key, pitch_key, span_key]: [&str; 3],
) {
    let step_field = format!("/{pitch_key}");
    let Some((copies, count)) = count(sizes, layout, count_key) else {
        return;
    };
    let Some(step) = written(layout, &step_field) else {
        return;
    };
    let spacing = match (sizes.get(pitch_key), sizes.get(span_key)) {
        (Some(pitch), None) if pitch.holds(step) => pitch.name.clone(),
        (None, Some(span)) if copies > 1.0 && near(span.value / (copies - 1.0), step) => {
            (span.name.is_some() || count.name.is_some())
                .then(|| format!("{} / ({} - 1)", span.text(), count.text()))
        }
        // The count alone could move the copies to other places than the source would.
        _ => return,
    };
    if let Some(name) = count.name {
        set(layout, &format!("/{count_key}"), name);
    }
    if let Some(spacing) = spacing {
        set(layout, &step_field, spacing);
    }
}

/// Copies around an axis. SolidCraft states the angle from the first copy to the last, and a
/// full turn has the copies divide it evenly.
fn turn(sizes: &BTreeMap<String, Size>, layout: &mut Value) {
    let Some((copies, count)) = count(sizes, layout, "count") else {
        return;
    };
    let Some(angle) = written(layout, "/angle") else {
        return;
    };
    let full = near(360.0, angle);
    let formula = match (sizes.get("spacing"), sizes.get("span")) {
        (Some(pitch), None)
            if copies > 1.0
                && (near(pitch.value * (copies - 1.0), angle)
                    || full && near(pitch.value * copies, 360.0)) =>
        {
            (pitch.name.is_some() || count.name.is_some())
                .then(|| format!("{} * ({} - 1)", pitch.text(), count.text()))
        }
        (None, Some(span)) if span.holds(angle) => span.name.clone(),
        (None, None) if full => None,
        _ => return,
    };
    if let Some(name) = count.name {
        set(layout, "/count", name);
    }
    if let Some(formula) = formula {
        set(layout, "/angle", formula);
    }
}

/// The side a full turn starts from is not known, so its angle stays a number.
fn revolve(sizes: &BTreeMap<String, Size>, built: &mut Value) {
    let Some(angle) = written(built, "/angle").filter(|angle| !near(360.0, angle.abs())) else {
        return;
    };
    let name = sizes
        .get("first")
        .filter(|size| size.holds(angle.abs()))
        .and_then(|size| size.name.as_ref());
    if let Some(name) = name {
        let expression = if angle < 0.0 {
            format!("-({name})")
        } else {
            name.clone()
        };
        set(built, "/angle", expression);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn length(value: f64, name: Option<&str>) -> Size {
        Size {
            value,
            unit: " mm",
            name: name.map(str::to_owned),
        }
    }

    fn angle(value: f64, name: Option<&str>) -> Size {
        Size {
            unit: " deg",
            ..length(value, name)
        }
    }

    fn plain_number(value: f64, name: Option<&str>) -> Size {
        Size {
            unit: "",
            ..length(value, name)
        }
    }

    fn held(rows: Vec<(&str, Size)>) -> BTreeMap<String, Size> {
        rows.into_iter()
            .map(|(key, size)| (key.to_owned(), size))
            .collect()
    }

    #[test]
    fn a_hole_takes_the_formula_of_each_size() {
        let sizes = held(vec![
            ("diameter", length(6.0, Some("Bore"))),
            ("head_diameter", length(12.0, Some("Head"))),
            ("head_depth", length(2.0, None)),
            ("depth", length(10.0, Some("Drill"))),
        ]);
        let mut built = json!({"type": "hole", "diameter": "6 mm", "depth": "10 mm",
            "hole": {"type": "counterbore", "cb_diameter": "12 mm", "cb_depth": "2 mm", "tip_angle": "180"}});
        hole(&json!({"bottom": {"kind": "flat"}}), &sizes, &mut built);
        assert_eq!(built["diameter"], "Bore");
        assert_eq!(built["depth"], "Drill");
        assert_eq!(built["hole"]["cb_diameter"], "Head");
        // A typed size stays a number.
        assert_eq!(built["hole"]["cb_depth"], "2 mm");
    }

    #[test]
    fn a_depth_to_the_tip_follows_the_diameter_and_the_angle() {
        let definition = json!({"shape": {"diameter": 6.0}, "extent": {"length": 10.0},
            "bottom": {"kind": "angled", "included_angle": 90_f64.to_radians(), "depth_to_tip": true}});
        let mut built = json!({"type": "hole", "diameter": "6 mm", "depth": "7 mm",
            "hole": {"type": "drilled", "tip_angle": "90"}});
        let sizes = held(vec![
            ("diameter", length(6.0, Some("Bore"))),
            ("depth", length(10.0, None)),
            ("tip_angle", angle(90.0, Some("Tip"))),
        ]);
        hole(&definition, &sizes, &mut built);
        assert_eq!(built["depth"], "10 mm - Bore / 2 / tan(Tip / 2)");
        assert_eq!(built["hole"]["tip_angle"], "Tip");
        // A shoulder depth that is not the stated one is left as it is.
        built["depth"] = json!("8 mm");
        hole(&definition, &sizes, &mut built);
        assert_eq!(built["depth"], "8 mm");
    }

    #[test]
    fn a_row_takes_its_spacing_or_its_length() {
        let layout = || json!({"type": "rectangular", "count1": "4", "spacing1": "20 mm"});
        let linked = |rows: Vec<(&str, Size)>| {
            let mut out = layout();
            pattern(&held(rows), &mut out);
            (out["count1"].clone(), out["spacing1"].clone())
        };
        let count = || ("count1", plain_number(4.0, Some("Count")));
        assert_eq!(
            linked(vec![count(), ("spacing1", length(20.0, Some("Pitch")))]),
            (json!("Count"), json!("Pitch"))
        );
        assert_eq!(
            linked(vec![count(), ("spacing1", length(20.0, None))]),
            (json!("Count"), json!("20 mm"))
        );
        // The length of the row stays when only the count changes.
        assert_eq!(
            linked(vec![count(), ("span1", length(60.0, None))]),
            (json!("Count"), json!("60 mm / (Count - 1)"))
        );
        assert_eq!(
            linked(vec![("span1", length(60.0, Some("Row")))]),
            (json!("4"), json!("Row / (4 - 1)"))
        );
        // With neither, or a value the pattern does not have, nothing says how copies move.
        assert_eq!(linked(vec![count()]), (json!("4"), json!("20 mm")));
        assert_eq!(
            linked(vec![count(), ("spacing1", length(21.0, Some("Pitch")))]),
            (json!("4"), json!("20 mm"))
        );
    }

    #[test]
    fn a_circle_takes_its_angle_and_count() {
        let linked = |stated: &str, rows: Vec<(&str, Size)>| {
            let mut out = json!({"type": "circular", "count": "4", "angle": stated});
            pattern(&held(rows), &mut out);
            (out["count"].clone(), out["angle"].clone())
        };
        let count = || ("count", plain_number(4.0, Some("Count")));
        assert_eq!(
            linked("360 deg", vec![count()]),
            (json!("Count"), json!("360 deg"))
        );
        assert_eq!(
            linked(
                "90 deg",
                vec![count(), ("span", angle(90.0, Some("Sweep")))]
            ),
            (json!("Count"), json!("Sweep"))
        );
        assert_eq!(
            linked("90 deg", vec![count(), ("spacing", angle(30.0, None))]),
            (json!("Count"), json!("30 deg * (Count - 1)"))
        );
        assert_eq!(
            linked("360 deg", vec![count(), ("spacing", angle(90.0, None))]),
            (json!("Count"), json!("90 deg * (Count - 1)"))
        );
        assert_eq!(
            linked("90 deg", vec![count()]),
            (json!("4"), json!("90 deg"))
        );
    }

    #[test]
    fn a_revolve_keeps_the_side_it_turns_to() {
        let sizes = held(vec![("first", angle(90.0, Some("Turn")))]);
        for (stated, expected) in [
            ("90 deg", "Turn"),
            ("-90 deg", "-(Turn)"),
            ("360 deg", "360 deg"),
            ("Other", "Other"),
        ] {
            let mut built = json!({ "angle": stated });
            revolve(&sizes, &mut built);
            assert_eq!(built["angle"], expected);
        }
    }

    #[test]
    fn a_name_counts_only_as_a_whole_word_outside_the_feature_name() {
        let built = json!({"name": "Bore", "depth": "Bore_2 / 2"});
        assert!(!mentions(&built, "Bore"));
        assert!(mentions(&built, "Bore_2"));
        assert_eq!(plain("abs(Bore)"), "Bore");
    }
}
