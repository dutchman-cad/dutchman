//! FreeCAD expressions as SolidCraft reads them.
//!
//! The two languages look alike and differ in places that change a value without an error:
//! `log` is the natural logarithm in FreeCAD and the logarithm to base 10 in SolidCraft, and
//! `2^3^2` is 64 in one and 512 in the other. [`translate`] rewrites what has an exact
//! equivalent and refuses the rest. [`check`] then holds every written expression to one rule:
//! it has the unit of its property, the value the document stores, and FreeCAD's value after an
//! edit too, or the stored number is written instead.

use std::collections::{BTreeMap, BTreeSet};

use crate::source_params::{DesignParameter, ParameterValue};

use super::expression::{dimension, evaluate};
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
    Ok(powers(&out))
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

/// `expression` with parentheses where the two programs group a power differently. FreeCAD
/// binds a sign tighter than `^` and takes `a^b^c` from the left, so its `-2^2` is `(-2)^2`
/// and its `2^3^2` is `(2^3)^2`. It saves both without the parentheses.
fn powers(expression: &str) -> String {
    /// What the operand of the next `^` holds so far.
    #[derive(Clone, Copy, Default)]
    struct Term {
        start: Option<usize>,
        negated: bool,
        raised: bool,
    }
    let mut open: Vec<Term> = Vec::new();
    let mut term = Term::default();
    let mut inserted: Vec<(usize, char)> = Vec::new();
    let mut before: Option<char> = None;
    // Where the text read so far ends, spaces aside.
    let mut end = 0;
    let mut chars = expression.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        let sign = before.is_none_or(|b| "(+-*/%^,".contains(b));
        let mut last = (at, c);
        match c {
            '(' => {
                term.start.get_or_insert(at);
                open.push(term);
                term = Term::default();
            }
            ')' => term = open.pop().unwrap_or_default(),
            '-' | '+' if sign => {
                term.start.get_or_insert(at);
                term.negated |= c == '-';
            }
            '+' | '-' | '*' | '/' | '%' | ',' | '<' | '>' | '=' | '?' | ':'
                if !(c == '<' && chars.peek().is_some_and(|(_, next)| *next == '<')) =>
            {
                term = Term::default();
            }
            '^' => {
                if let Some(start) = term.start.filter(|_| term.negated || term.raised) {
                    inserted.push((start, '('));
                    inserted.push((end, ')'));
                }
                term.raised = true;
            }
            // A label is one name, whatever it holds.
            '<' => {
                term.start.get_or_insert(at);
                for (next_at, next) in chars.by_ref() {
                    let closed = last.1 == '>' && next == '>';
                    last = (next_at, next);
                    if closed {
                        break;
                    }
                }
            }
            // A number, with the sign of its exponent.
            _ if c.is_ascii_digit() && !before.is_some_and(|b| b.is_alphanumeric() || b == '_') => {
                term.start.get_or_insert(at);
                let mut exponent = false;
                while let Some(&(next_at, next)) = chars.peek() {
                    let part = next.is_ascii_digit()
                        || next == '.'
                        || matches!(next, 'e' | 'E')
                            && expression.get(next_at + 1..).is_some_and(|rest| {
                                rest.trim_start_matches(['+', '-'])
                                    .starts_with(|d: char| d.is_ascii_digit())
                            })
                        || exponent && matches!(next, '+' | '-');
                    if !part {
                        break;
                    }
                    exponent = matches!(next, 'e' | 'E');
                    last = (next_at, next);
                    chars.next();
                }
            }
            _ => {
                term.start.get_or_insert(at);
            }
        }
        before = Some(last.1);
        end = last.0 + last.1.len_utf8();
    }
    inserted.sort_by_key(|(at, _)| *at);
    let mut out = String::with_capacity(expression.len() + inserted.len());
    let mut from = 0;
    for (at, parenthesis) in inserted {
        out.push_str(expression.get(from..at).unwrap_or_default());
        out.push(parenthesis);
        from = at;
    }
    out.push_str(expression.get(from..).unwrap_or_default());
    out
}

/// Whether `expression` is a whole number after every edit too: a number, or the name of a
/// whole-number parameter. FreeCAD rounds anything else it puts in a whole-number property.
fn stays_whole(expression: &str, parameters: &[&DesignParameter], names: &[String]) -> bool {
    let text = expression.trim();
    let text = text.strip_prefix('-').unwrap_or(text);
    text.parse::<f64>().is_ok()
        || parameters.iter().zip(names).any(|(parameter, name)| {
            name == text && matches!(parameter.value, Some(ParameterValue::Integer(_)))
        })
}

/// Keep the stored value of each FreeCAD parameter whose expression gives another value or
/// unit in SolidCraft, or none. Returns the names of those written with no stored value to
/// compare with.
///
/// `expressions` are those [`super::settle`] left, so none depends on itself.
pub(super) fn check(
    parameters: &[&DesignParameter],
    names: &[String],
    references: &[BTreeSet<String>],
    units: &BTreeMap<String, String>,
    expressions: &mut [Result<String, String>],
) -> BTreeSet<String> {
    let mut unchecked = BTreeSet::new();
    if !parameters.iter().any(|parameter| is(parameter)) {
        return unchecked;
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
        // FreeCAD rounds what it puts in a whole-number property.
        let whole = matches!(parameter.value, Some(ParameterValue::Integer(_))) && is(parameter);
        if let Some(text) = expression
            .as_mut()
            .ok()
            .filter(|text| whole && !stays_whole(text, parameters, names))
        {
            *text = format!("round({text})");
        }
        let given = expression
            .as_ref()
            .ok()
            .and_then(|text| evaluate(text, &known, units, &values));
        let other_unit = is(parameter)
            && expression.as_ref().is_ok_and(|text| {
                parameter.value.as_ref().is_some_and(|value| {
                    let found = dimension(text, &known, units);
                    // A plain result is read in the property's unit.
                    found != of(value) && found != Some((0.0, 0.0))
                })
            });
        if other_unit {
            *expression =
                Err("SolidCraft gives its result another unit than the property has".to_owned());
        } else if expression.is_ok() && is(parameter) {
            match (stored, given) {
                (Some(stored), Some(given)) if near(stored, given) => {}
                (Some(_), Some(given)) => {
                    *expression = Err(format!(
                        "SolidCraft gives {} for it",
                        super::super::helpers::clean(given)
                    ));
                }
                (None, Some(_)) => {
                    unchecked.insert(name.clone());
                }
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
    unchecked
}

/// The powers of length and angle of a numeric value.
fn of(value: &ParameterValue) -> Option<(f64, f64)> {
    match value {
        ParameterValue::Length(_) => Some((1.0, 0.0)),
        ParameterValue::Angle(_) => Some((0.0, 1.0)),
        ParameterValue::Real(_) | ParameterValue::Integer(_) => Some((0.0, 0.0)),
        ParameterValue::Boolean(_) | ParameterValue::String(_) => None,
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
            // FreeCAD saves `(-2)^2` and `(2^3)^2` without their parentheses.
            ("-2 ^ 2", "(-2) ^ 2"),
            ("2 ^ 3 ^ 2", "(2 ^ 3) ^ 2"),
            ("5 * -Width^2", "5 * (-Width)^2"),
            ("2 ^ -2 ^ 2", "(2 ^ -2) ^ 2"),
            ("-2^3^2", "((-2)^3)^2"),
            ("1 - 3^2", "1 - 3^2"),
            ("-sin(x)^2", "(-sin(x))^2"),
            ("max(-x^2; 1)", "max((-x)^2, 1)"),
            ("-<<My-sheet>>.x^2", "(-<<My-sheet>>.x)^2"),
            ("-1e-3^2", "(-1e-3)^2"),
        ] {
            assert_eq!(translate(source).unwrap(), expected, "{source}");
        }
    }

    #[test]
    fn what_solidcraft_reads_as_another_value_is_refused() {
        for (source, reason) in [
            ("mod(-7; 3)", "another sign"),
            ("sqrt(16 mm ^ 2)", "raises only the unit"),
            ("min(1,5; 2)", "two ways"),
        ] {
            let why = translate(source).unwrap_err();
            assert!(why.contains(reason), "{source}: {why}");
        }
    }
}
