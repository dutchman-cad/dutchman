//! What formulas over driven dimensions come to in a source that reads such a dimension by its
//! displayed number.
//!
//! In the Fusion files measured so far, a driven dimension (one with a value and no expression)
//! is stored in full, but a formula that names it has the value it gives with the dimension
//! rounded to ten decimals of its display unit. For a dimension in inches, the stored result is
//! then up to about 1e-9 mm from what the same formula gives in SolidCraft, which reads the
//! dimension as written, with 12 significant digits.

use std::collections::{HashMap, HashSet};

use super::expr::{self, Source};

/// A written parameter and the source's value of it.
pub(crate) struct Row<'a> {
    pub(crate) name: &'a str,
    pub(crate) expression: &'a str,
    pub(crate) unit: &'a str,
    /// The source's value in millimeters, degrees, or as a plain number, when the parameter is a
    /// driven dimension: one the source gives no expression.
    pub(crate) driven: Option<f64>,
}

/// A formula that names a driven dimension, directly or through other formulas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Formula {
    /// Its value with each driven dimension rounded as the source displays it.
    pub(crate) displayed: f64,
    /// Its value as written, which SolidCraft evaluates.
    pub(crate) written: f64,
}

/// The formulas in `rows` whose value changes when the driven dimensions they name are rounded,
/// by name. One that cannot be evaluated is absent.
pub(crate) fn formulas(rows: &[Row<'_>]) -> HashMap<String, Formula> {
    let mut driven = HashSet::new();
    let mut written = Vec::with_capacity(rows.len());
    let mut displayed = Vec::with_capacity(rows.len());
    for row in rows {
        let source = |expression: String| Source {
            name: row.name.to_owned(),
            expression,
            unit: row.unit.to_owned(),
            model: true,
            refused: None,
        };
        written.push(source(row.expression.to_owned()));
        displayed.push(source(match row.driven {
            Some(value) => {
                driven.insert(row.name);
                shown(value, row.unit)
            }
            None => row.expression.to_owned(),
        }));
    }
    if driven.is_empty() {
        return HashMap::new();
    }
    // The scale only reads bare numbers of a parameter without a unit.
    let written = expr::resolve(&written, 1.0);
    let displayed = expr::resolve(&displayed, 1.0);
    rows.iter()
        .filter(|row| !driven.contains(row.name))
        .filter_map(|row| {
            let value = |values: &HashMap<String, Result<expr::Value, String>>| {
                let value = values.get(row.name)?.as_ref().ok()?;
                Some(expr::unrounded(*value, expr::kind_of_unit(row.unit)))
            };
            let formula = Formula {
                displayed: value(&displayed)?,
                written: value(&written)?,
            };
            (formula.displayed != formula.written).then(|| (row.name.to_owned(), formula))
        })
        .collect()
}

/// `value`, in millimeters, degrees, or a plain number, as an expression with ten decimals of
/// `unit`.
fn shown(value: f64, unit: &str) -> String {
    let scale = match expr::kind_of_unit(unit) {
        expr::InputKind::Length => expr::length_scale(unit),
        _ => 1.0,
    };
    format!("{:.10} {unit}", value / scale)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn row<'a>(name: &'a str, expression: &'a str, unit: &'a str, driven: Option<f64>) -> Row<'a> {
        Row {
            name,
            expression,
            unit,
            driven,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-14 * a.abs().max(1.0)
    }

    #[test]
    fn a_formula_reads_a_driven_dimension_at_ten_decimals_of_its_unit() {
        // 10 mm is 0.393700787401574... in.
        let found = formulas(&[
            row("wide", "10 mm", "in", Some(10.0)),
            row("same", "wide", "in", None),
            row("part", "-wide / 4", "in", None),
            row("chain", "same + 1 in", "in", None),
            row("free", "2 in", "in", None),
        ]);
        let shown = 0.3937007874 * 25.4;
        assert!(close(found["same"].displayed, shown), "{found:?}");
        assert!(close(found["same"].written, 10.0), "{found:?}");
        assert!(close(found["part"].displayed, -shown / 4.0), "{found:?}");
        assert!(close(found["chain"].displayed, shown + 25.4), "{found:?}");
        assert!(close(found["chain"].written, 35.4), "{found:?}");
        // The dimension itself and a formula without one are read in full.
        assert_eq!(found.len(), 3, "{found:?}");
    }

    #[test]
    fn a_driven_angle_is_rounded_in_degrees_and_a_ratio_as_a_number() {
        let third = 100.0 / 3.0;
        let angle = format!("{third} deg");
        let ratio = format!("{third}");
        let found = formulas(&[
            row("lean", &angle, "deg", Some(third)),
            row("tilt", "lean * 2", "deg", None),
            row("ratio", &ratio, "", Some(third)),
            row("twice", "ratio * 2", "", None),
        ]);
        for name in ["tilt", "twice"] {
            assert!((found[name].displayed - 66.6666666666).abs() < 1e-12);
            assert!((found[name].written - 200.0 / 3.0).abs() < 1e-12);
        }
    }

    #[test]
    fn nothing_is_found_without_a_driven_dimension_or_a_value() {
        assert!(formulas(&[
            row("wide", "10 mm", "in", None),
            row("same", "wide", "in", None),
        ])
        .is_empty());
        assert!(formulas(&[
            row("wide", "10 mm", "in", Some(10.0)),
            row("loop", "wide + loop", "in", None),
            row("lost", "wide + other", "in", None),
        ])
        .is_empty());
        // Ten decimals of a millimeter hold this length.
        assert!(formulas(&[
            row("wide", "12.5 mm", "mm", Some(12.5)),
            row("same", "wide", "mm", None),
        ])
        .is_empty());
    }
}
