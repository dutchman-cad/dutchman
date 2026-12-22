//! Unit declarations in the STEP exchange payload retained by an Import.
//!
//! Geometry and scale conversion remain in cadmpeg. This check describes the
//! payload's assigned units and says when one has no established length scale.
use super::split::statements;
use dutchman_core::{Error, Report, Severity};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    Atom(&'a str),
    Text(&'a str),
    Reference(u64),
    Symbol(char),
}

fn tokens(mut text: &str) -> Option<Vec<Token<'_>>> {
    let mut result = Vec::new();
    while !text.is_empty() {
        text = text.trim_start();
        if text.is_empty() {
            break;
        }
        if let Some(comment) = text.strip_prefix("/*") {
            text = comment.split_once("*/")?.1;
            continue;
        }
        let first = text.chars().next()?;
        if first == '\'' {
            let tail = text.get(1..)?;
            let mut chars = tail.char_indices().peekable();
            let end = loop {
                let (at, ch) = chars.next()?;
                if ch == '\'' {
                    if chars.peek().is_some_and(|(_, next)| *next == '\'') {
                        chars.next();
                    } else {
                        break at;
                    }
                }
            };
            result.push(Token::Text(tail.get(..end)?));
            text = tail.get(end.checked_add(1)?..)?;
        } else if let Some(tail) = text.strip_prefix('#') {
            let end = tail
                .find(|ch: char| !ch.is_ascii_digit())
                .unwrap_or(tail.len());
            result.push(Token::Reference(tail.get(..end)?.parse().ok()?));
            text = tail.get(end..)?;
        } else if matches!(first, '(' | ')' | ',' | '=') {
            result.push(Token::Symbol(first));
            text = text.get(first.len_utf8()..)?;
        } else {
            let end = text
                .find(|ch: char| {
                    ch.is_whitespace() || matches!(ch, '(' | ')' | ',' | '=' | '\'' | '#' | '/')
                })
                .unwrap_or(text.len());
            if end == 0 {
                return None;
            }
            result.push(Token::Atom(text.get(..end)?));
            text = text.get(end..)?;
        }
        if result.len() > 4096 {
            return None;
        }
    }
    Some(result)
}

fn atom_is(token: &Token<'_>, name: &str) -> bool {
    matches!(token, Token::Atom(value) if value.eq_ignore_ascii_case(name))
}

fn arguments<'a, 'b>(record: &'b [Token<'a>], name: &str) -> Option<&'b [Token<'a>]> {
    let at = record.iter().position(|token| atom_is(token, name))?;
    let tail = record.get(at.checked_add(1)?..)?;
    let [Token::Symbol('('), tail @ ..] = tail else {
        return None;
    };
    let mut depth = 0_usize;
    for (at, token) in tail.iter().enumerate() {
        match token {
            Token::Symbol('(') => depth = depth.checked_add(1)?,
            Token::Symbol(')') if depth == 0 => return tail.get(..at),
            Token::Symbol(')') => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

fn unsupported(name: &str) -> Error {
    let name: String = name.chars().take(120).collect();
    Error::Encode(format!(
        "reading the size of the STEP length unit {name:?} is not supported yet; check the size of the converted design, or export it in millimeters and convert again"
    ))
}

fn length_unit(
    id: u64,
    records: &BTreeMap<u64, Vec<Token<'_>>>,
    depth: usize,
) -> Result<String, Error> {
    if depth > 16 {
        return Err(unsupported("a cyclic or deeply nested conversion unit"));
    }
    let record = records
        .get(&id)
        .ok_or_else(|| unsupported(&format!("#{id}")))?;
    if let Some(args) = arguments(record, "CONTEXT_DEPENDENT_UNIT") {
        let name = args.iter().find_map(|token| match token {
            Token::Text(name) => Some(*name),
            _ => None,
        });
        return Err(unsupported(name.unwrap_or("context-dependent unit")));
    }
    if let Some(args) = arguments(record, "SI_UNIT") {
        let [Token::Atom(prefix), Token::Symbol(','), Token::Atom(base)] = args else {
            return Err(unsupported("an unrecognized SI length unit"));
        };
        if !base.eq_ignore_ascii_case(".METRE.") {
            return Err(unsupported(base));
        }
        let prefix = match prefix.to_ascii_uppercase().as_str() {
            "$" => "",
            ".EXA." => "exa",
            ".PETA." => "peta",
            ".TERA." => "tera",
            ".GIGA." => "giga",
            ".MEGA." => "mega",
            ".KILO." => "kilo",
            ".HECTO." => "hecto",
            ".DECA." => "deca",
            ".DECI." => "deci",
            ".CENTI." => "centi",
            ".MILLI." => "milli",
            ".MICRO." => "micro",
            ".NANO." => "nano",
            ".PICO." => "pico",
            ".FEMTO." => "femto",
            ".ATTO." => "atto",
            _ => return Err(unsupported(prefix)),
        };
        return Ok(format!("{prefix}meters"));
    }
    if let Some(args) = arguments(record, "CONVERSION_BASED_UNIT") {
        let [Token::Text(name), Token::Symbol(','), Token::Reference(measure)] = args else {
            return Err(unsupported("an unrecognized conversion-based unit"));
        };
        let measure = records.get(measure).ok_or_else(|| unsupported(name))?;
        let args = arguments(measure, "LENGTH_MEASURE_WITH_UNIT")
            .filter(|args| !args.is_empty())
            .or_else(|| arguments(measure, "MEASURE_WITH_UNIT"))
            .ok_or_else(|| unsupported(name))?;
        let [Token::Atom(kind), Token::Symbol('('), Token::Atom(value), Token::Symbol(')'), Token::Symbol(','), Token::Reference(base)] =
            args
        else {
            return Err(unsupported(name));
        };
        let factor = value.parse::<f64>().map_err(|_| unsupported(name))?;
        if !kind.eq_ignore_ascii_case("LENGTH_MEASURE") || !factor.is_finite() || factor <= 0.0 {
            return Err(unsupported(name));
        }
        length_unit(*base, records, depth.saturating_add(1)).map_err(|_| unsupported(name))?;
        return Ok((*name).to_owned());
    }
    Err(unsupported(&format!("#{id}")))
}

/// Names each assigned length unit in the report. The STEP text goes to SolidCraft unchanged
/// either way, so a unit this check cannot read is reported and never stops the conversion.
pub(crate) fn note(text: &str, report: &mut Report) {
    if let Err(err) = note_units(text, report) {
        push(report, err.to_string());
    }
}

fn push(report: &mut Report, detail: String) {
    report.push_coded(
        Severity::Info,
        "STEP length units",
        "step/source.length-unit",
        detail,
    );
}

fn note_units(text: &str, report: &mut Report) -> Result<(), Error> {
    let spans = statements(text).ok_or_else(|| unsupported("unreadable unit declarations"))?;
    let mut records = BTreeMap::new();
    for span in spans {
        let Some(statement) = text.get(span) else {
            continue;
        };
        // Only unit/context records are inspected; large geometry records are not tokenized.
        let upper = statement.to_ascii_uppercase();
        if !upper.contains("UNIT") && !upper.contains("MEASURE_WITH_UNIT") {
            continue;
        }
        let record =
            tokens(statement).ok_or_else(|| unsupported("unreadable unit declarations"))?;
        if let [Token::Reference(id), Token::Symbol('='), definition @ ..] = record.as_slice() {
            records.insert(*id, definition.to_vec());
        }
    }
    let mut names = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    for record in records.values() {
        let Some(args) = arguments(record, "GLOBAL_UNIT_ASSIGNED_CONTEXT") else {
            continue;
        };
        for token in args {
            let Token::Reference(id) = token else {
                continue;
            };
            if records
                .get(id)
                .is_some_and(|record| arguments(record, "LENGTH_UNIT").is_some())
            {
                match length_unit(*id, &records, 0) {
                    Ok(name) => names.insert(name),
                    Err(err) => unknown.insert(err.to_string()),
                };
            }
        }
    }
    for name in names {
        push(report, format!("the STEP length unit is {name}; the converted design retains the original STEP unit declaration"));
    }
    for detail in unknown {
        push(report, detail);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_length_unit_contexts_ignore_comments_strings_and_unused_units() {
        let text = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
            #2=(CONTEXT_DEPENDENT_UNIT('unused') LENGTH_UNIT() NAMED_UNIT(*));
            #3=PRODUCT('GLOBAL_UNIT_ASSIGNED_CONTEXT((#2))','','',());
            /* GLOBAL_UNIT_ASSIGNED_CONTEXT((#2)); */
            #4=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('',''));";
        let mut report = Report::default();
        note(text, &mut report);
        assert_eq!(report.losses().len(), 1);
        assert!(report
            .losses()
            .iter()
            .all(|loss| loss.detail.contains("millimeters")));
    }

    #[test]
    fn step_length_unit_conversion_names_do_not_require_a_name_table() {
        let text = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
            #2=(LENGTH_MEASURE_WITH_UNIT() MEASURE_WITH_UNIT(LENGTH_MEASURE(201168.),#1));
            #3=(CONVERSION_BASED_UNIT('furlong',#2) LENGTH_UNIT() NAMED_UNIT(*));
            #4=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)) REPRESENTATION_CONTEXT('',''));";
        let mut report = Report::default();
        note(text, &mut report);
        assert_eq!(report.losses().len(), 1);
        assert!(report
            .losses()
            .iter()
            .all(|loss| loss.detail.contains("furlong")));
    }

    #[test]
    fn step_length_unit_cycles_stop_and_name_the_unit() {
        let text = "#1=(CONVERSION_BASED_UNIT('loop unit',#2) LENGTH_UNIT() NAMED_UNIT(*));
            #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#1);
            #3=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('',''));";
        let mut report = Report::default();
        note(text, &mut report);
        let [loss] = report.losses() else {
            panic!("{:?}", report.losses());
        };
        assert!(loss.detail.contains("not supported yet"), "{loss:?}");
        assert!(loss.detail.contains("loop unit"), "{loss:?}");
    }
}
