//! FreeCAD expressions as SolidCraft reads them.
//!
//! The two languages look alike and differ in places that change a value without an error:
//! `log` is the natural logarithm in FreeCAD and the logarithm to base 10 in SolidCraft, and
//! `2^3^2` is 64 in one and 512 in the other. [`translate`] rewrites what has an exact
//! equivalent and refuses the rest. [`check`] then compares the value of every expression with
//! the one the document stores, so a difference we do not know of keeps the stored number.

use std::collections::{BTreeMap, BTreeSet};

use crate::source_params::{DesignParameter, ParameterValue};

use super::expression::evaluate;
use super::{follows_number, words, UNITS};

/// Whether a parameter comes from a FreeCAD document.
pub(super) fn is(parameter: &DesignParameter) -> bool {
    parameter.id.as_str().starts_with("fcstd:")
}

/// Whether a FreeCAD cell holds a formula or a number, not text. The reader states a cell's
/// content without the `=` the sheet shows.
pub(super) fn formula(parameter: &DesignParameter) -> bool {
    let expression = parameter.expression.trim_start();
    is(parameter) && !expression.is_empty() && !expression.starts_with(['\'', '"'])
}

/// The text of a FreeCAD expression in SolidCraft's syntax, before its references are bound.
pub(super) fn translate(expression: &str) -> Result<String, String> {
    let mut out = String::with_capacity(expression.len());
    let mut end = 0;
    for (start, stop, word) in words(expression) {
        out.push_str(&separators(expression.get(end..start).unwrap_or_default())?);
        let rest = expression.get(stop..).unwrap_or_default().trim_start();
        let called = rest.starts_with('(');
        if called && word == "mod" {
            return Err(
                "`mod` of a negative number has another sign in FreeCAD than in SolidCraft"
                    .to_owned(),
            );
        }
        if rest.starts_with('^') && UNITS.contains(&word) && follows_number(expression, start) {
            return Err(
                "a power after a unit raises only the unit in FreeCAD, and the whole size in SolidCraft"
                    .to_owned(),
            );
        }
        if called && word == "log" {
            out.push_str("ln");
        } else {
            out.push_str(expression.get(start..stop).unwrap_or(word));
        }
        end = stop;
    }
    out.push_str(&separators(expression.get(end..).unwrap_or_default())?);
    powers(&out)?;
    Ok(out)
}

/// The text between two words, with FreeCAD's `;` between arguments as `,`. A comma between
/// digits is a decimal comma or a separator, and the text does not say which.
fn separators(text: &str) -> Result<String, String> {
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ','
            && before.is_some_and(|b: char| b.is_ascii_digit())
            && chars.peek().is_some_and(char::is_ascii_digit)
        {
            return Err("a comma between digits can be read in two ways".to_owned());
        }
        before = Some(c);
    }
    Ok(text.replace(';', ","))
}

/// Refuse a power the two programs group differently: `-a^b`, and `a^b^c`.
fn powers(expression: &str) -> Result<(), String> {
    #[derive(Clone, Copy, Default)]
    struct Term {
        negated: bool,
        raised: bool,
    }
    let mut open: Vec<Term> = Vec::new();
    let mut term = Term::default();
    let mut before: Option<char> = None;
    for c in expression.chars().filter(|c| !c.is_whitespace()) {
        let sign = before.is_none_or(|b| "(+-*/^,".contains(b));
        match c {
            '(' => {
                open.push(term);
                term = Term::default();
            }
            ')' => term = open.pop().unwrap_or_default(),
            '-' if sign => term.negated = true,
            '+' if sign => {}
            '+' | '-' | '*' | '/' | ',' => term = Term::default(),
            '^' if term.negated || term.raised => {
                return Err(
                    "FreeCAD and SolidCraft group its powers and signs differently".to_owned(),
                );
            }
            '^' => term.raised = true,
            _ => {}
        }
        before = Some(c);
    }
    Ok(())
}

/// Keep the stored value of each FreeCAD parameter whose expression gives another one in
/// SolidCraft, or none.
///
/// `expressions` are those [`super::settle`] left, so none depends on itself.
pub(super) fn check(
    parameters: &[&DesignParameter],
    names: &[String],
    references: &[BTreeSet<String>],
    units: &BTreeMap<String, String>,
    expressions: &mut [Result<String, String>],
) {
    if !parameters.iter().any(|parameter| is(parameter)) {
        return;
    }
    let known: BTreeSet<String> = names.iter().cloned().collect();
    let positions: BTreeMap<&str, usize> = parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| (parameter.id.as_str(), index))
        .collect();
    // The parameters each expression waits for, and the ones that wait for each parameter.
    let mut waiting: Vec<usize> = Vec::with_capacity(parameters.len());
    let mut users: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, (expression, named)) in expressions.iter().zip(references).enumerate() {
        let mut count = 0usize;
        if expression.is_ok() {
            for from in named.iter().filter_map(|id| positions.get(id.as_str())) {
                users.entry(*from).or_default().push(index);
                count = count.saturating_add(1);
            }
        }
        waiting.push(count);
    }
    let mut ready: Vec<usize> = waiting
        .iter()
        .enumerate()
        .filter(|(_, count)| **count == 0)
        .map(|(index, _)| index)
        .collect();
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    while let Some(index) = ready.pop() {
        for user in users.get(&index).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(*user) {
                *count = count.saturating_sub(1);
            }
        }
        let (Some(parameter), Some(name), Some(expression)) = (
            parameters.get(index),
            names.get(index),
            expressions.get_mut(index),
        ) else {
            continue;
        };
        let stored = parameter.value.as_ref().and_then(amount);
        let given = expression
            .as_ref()
            .ok()
            .and_then(|text| evaluate(text, &known, units, &values));
        if expression.is_ok() && is(parameter) {
            match (stored, given) {
                (Some(stored), Some(given)) if near(stored, given) => {}
                (Some(_), Some(given)) => {
                    *expression = Err(format!(
                        "SolidCraft gives {} for it",
                        super::super::helpers::clean(given)
                    ));
                }
                (None, Some(_)) => {}
                (_, None) => {
                    *expression =
                        Err("SolidCraft gives no value for it that we can check".to_owned());
                }
            }
        }
        if let Some(value) = stored.or(given) {
            values.insert(name.clone(), value);
        }
        for user in users.get(&index).into_iter().flatten() {
            if waiting.get(*user) == Some(&0) {
                ready.push(*user);
            }
        }
    }
}

/// A numeric value in millimeters, degrees, or no unit.
fn amount(value: &ParameterValue) -> Option<f64> {
    match value {
        ParameterValue::Length(value) | ParameterValue::Real(value) => Some(value.get()),
        ParameterValue::Angle(value) => Some(value.get().to_degrees()),
        ParameterValue::Integer(value) => Some(*value as f64),
        ParameterValue::Boolean(_) | ParameterValue::String(_) => None,
    }
}

/// The tolerance the replay check allows a named parameter.
fn near(stored: f64, given: f64) -> bool {
    (stored - given).abs() <= crate::tolerances::PARAMETER_RELATIVE * stored.abs().max(1.0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn what_has_an_equivalent_is_rewritten() {
        for (source, expected) in [
            ("min(3 mm; 1 mm; 2 mm)", "min(3 mm, 1 mm, 2 mm)"),
            ("log(Sizes.Width / 1 mm)", "ln(Sizes.Width / 1 mm)"),
            ("log10(100)", "log10(100)"),
            ("<<My; sheet>>.log * 2", "<<My; sheet>>.log * 2"),
            ("2 * -3", "2 * -3"),
            ("-2 * Width^2", "-2 * Width^2"),
            ("5 - Width^2 + Depth^2", "5 - Width^2 + Depth^2"),
            ("(2^3)^2", "(2^3)^2"),
            ("2^-1", "2^-1"),
            ("(-2)^2", "(-2)^2"),
        ] {
            assert_eq!(translate(source).unwrap(), expected, "{source}");
        }
    }

    #[test]
    fn what_solidcraft_reads_as_another_value_is_refused() {
        for (source, reason) in [
            ("mod(-7; 3)", "another sign"),
            ("2^3^2", "group its powers"),
            ("-2^2", "group its powers"),
            ("5 * -Width^2", "group its powers"),
            ("sqrt(16 mm ^ 2)", "raises only the unit"),
            ("min(1,5; 2)", "two ways"),
        ] {
            let why = translate(source).unwrap_err();
            assert!(why.contains(reason), "{source}: {why}");
        }
    }
}
