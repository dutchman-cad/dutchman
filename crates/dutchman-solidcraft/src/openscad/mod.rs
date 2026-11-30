//! OpenSCAD scripts as SolidCraft designs: the script's top-level variables become design
//! parameters and its solids become editable features (boxes, cylinders, cones, spheres,
//! extrusions, revolves, patterns and combines). Circles stay true circles; the reader records
//! `$fn` but Dutchman does not turn it into facets.
//!
//! The reader's tree holds numbers, not the expressions that made them, so a feature dimension
//! is tied to a parameter when exactly one parameter holds that value (or half of it). Editing
//! such a parameter in SolidCraft rebuilds the feature; positions stay as the numbers they
//! evaluated to.

mod emit;
mod flatten;
mod geometry;

use std::collections::{BTreeMap, BTreeSet};

use dutchman_core::{Check, Error, Mode, Model, Outcome, Report, Severity};
use serde_json::{json, Value};
use solidcraft_scad::ir::{Customizer, Document, Value as ScadValue};

use crate::{container, SolidCraftWriter, FORMAT};

/// Notes about what the mapping changed, one per distinct code and sentence.
#[derive(Default)]
pub(crate) struct Notes {
    seen: BTreeSet<(&'static str, String)>,
    items: Vec<(Severity, &'static str, String)>,
}

impl Notes {
    pub(crate) fn push(&mut self, severity: Severity, code: &'static str, detail: String) {
        if self.items.len() < 200 && self.seen.insert((code, detail.clone())) {
            self.items.push((severity, code, detail));
        }
    }

    /// The first few distinct sentences, for an error that says why nothing was written.
    fn reasons(&self) -> String {
        let mut shown: Vec<&str> = Vec::new();
        for (_, _, detail) in &self.items {
            if shown.len() < 3 && !shown.contains(&detail.as_str()) {
                shown.push(detail);
            }
        }
        if shown.is_empty() {
            return "the script builds no solid".to_owned();
        }
        shown.join("; ")
    }

    fn flush(self, report: &mut Report) {
        for (severity, code, detail) in self.items {
            report.push_coded(severity, "openscad", code, detail);
        }
    }
}

/// The written parameters' values, to tie a dimension to the parameter that holds it.
#[derive(Default)]
pub(crate) struct Links {
    values: Vec<(f64, String)>,
}

impl Links {
    fn names(&self, wanted: impl Fn(f64) -> bool) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(v, _)| wanted(*v))
            .map(|(_, name)| name.as_str())
            .collect()
    }

    /// A length as an expression: a parameter holding it, half or twice one, else the number.
    pub(crate) fn length(&self, v: f64) -> String {
        if v.is_finite() && v > 0.0 {
            match self.names(|p| geometry::same(p, v)).as_slice() {
                [name] => return (*name).to_owned(),
                [] => {}
                _ => return literal(v),
            }
            if let [name] = self.names(|p| geometry::same(p / 2.0, v)).as_slice() {
                return format!("{name} / 2");
            }
            if let [name] = self.names(|p| geometry::same(p * 2.0, v)).as_slice() {
                return format!("{name} * 2");
            }
        }
        literal(v)
    }

    /// A count as an expression: the one parameter holding it, else the number.
    pub(crate) fn count(&self, n: usize) -> String {
        match self.names(|p| geometry::same(p, n as f64)).as_slice() {
            [name] => (*name).to_owned(),
            _ => n.to_string(),
        }
    }
}

fn literal(v: f64) -> String {
    format!("{} mm", geometry::text(v))
}

const RESERVED: [&str; 40] = [
    "mm", "cm", "m", "um", "in", "inch", "ft", "yd", "km", "mil", "nm", "deg", "rad", "sin", "cos",
    "tan", "asin", "acos", "atan", "atan2", "sqrt", "abs", "min", "max", "floor", "ceil", "round",
    "exp", "ln", "log", "log10", "sign", "hypot", "pow", "trunc", "mod", "pi", "PI", "true",
    "false",
];

/// Functions that read the same in SolidCraft's expressions and in OpenSCAD's (the trigonometric
/// ones do not: OpenSCAD's work in degrees).
const SHARED_FUNCTIONS: [&str; 8] = ["sqrt", "abs", "min", "max", "floor", "ceil", "round", "exp"];

fn usable_name(name: &str, taken: &BTreeSet<String>) -> String {
    let mut base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty()
        || base.starts_with(|c: char| c.is_ascii_digit())
        || RESERVED.contains(&base.as_str())
    {
        base = format!("p_{base}");
    }
    let mut candidate = base.clone();
    let mut n = 2u32;
    while taken.contains(&candidate) {
        candidate = format!("{base}_{n}");
        n += 1;
    }
    candidate
}

/// The expression written for SolidCraft: numbers, arithmetic, other parameters and the
/// functions both languages share; `None` for anything else.
fn rewrite(expression: &str, names: &BTreeMap<String, String>) -> Option<String> {
    if expression.len() > 4096 || expression.contains("//") || expression.contains("/*") {
        return None;
    }
    let chars: Vec<char> = expression.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let mut out = String::new();
    let mut i = 0;
    while let Some(c) = at(i) {
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while at(i).is_some_and(|d| d.is_ascii_digit() || d == '.') {
                i += 1;
            }
            if at(i).is_some_and(|e| e == 'e' || e == 'E') {
                let mut j = i + 1;
                if at(j).is_some_and(|s| s == '+' || s == '-') {
                    j += 1;
                }
                if at(j).is_some_and(|d| d.is_ascii_digit()) {
                    while at(j).is_some_and(|d| d.is_ascii_digit()) {
                        j += 1;
                    }
                    i = j;
                }
            }
            out.extend(chars.get(start..i)?);
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while at(i).is_some_and(|d| d.is_ascii_alphanumeric() || d == '_') {
                i += 1;
            }
            let word: String = chars.get(start..i)?.iter().collect();
            if let Some(written) = names.get(&word) {
                out.push_str(written);
            } else if SHARED_FUNCTIONS.contains(&word.as_str()) {
                out.push_str(&word);
            } else if word == "PI" {
                out.push_str("pi");
            } else {
                return None;
            }
        } else if "+-*/(), ".contains(c) {
            out.push(c);
            i += 1;
        } else {
            return None;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// The design parameters and what ties a dimension to one.
fn parameters(document: &Document, notes: &mut Notes) -> (Vec<Value>, Links) {
    let mut taken = BTreeSet::new();
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::new();
    let mut links = Links::default();
    let mut note_ranges = false;
    for parameter in &document.params {
        if parameter.name.starts_with('$') {
            notes.push(
                Severity::Info,
                "openscad/special-variable",
                format!(
                    "`{}` is an OpenSCAD setting, not a design parameter; circles are exact, so facet settings have no effect",
                    parameter.name
                ),
            );
            continue;
        }
        let value = match &parameter.value {
            ScadValue::Number(v) if v.is_finite() => *v,
            ScadValue::Bool(b) => {
                notes.push(
                    Severity::Info,
                    "openscad/parameter-flag",
                    format!(
                        "variable `{}` is true or false; it is written as the number 1 or 0",
                        parameter.name
                    ),
                );
                f64::from(u8::from(*b))
            }
            other => {
                let kind = match other {
                    ScadValue::String(_) => "text",
                    ScadValue::List(_) => "a list",
                    ScadValue::Undef => "undefined",
                    ScadValue::Function(_) => "a function",
                    _ => "a number outside the range SolidCraft holds",
                };
                notes.push(
                    Severity::Degraded,
                    "openscad/parameter-not-numeric",
                    format!("variable `{}` holds {kind}; SolidCraft parameters hold numbers, so it is not carried over", parameter.name),
                );
                continue;
            }
        };
        let name = usable_name(&parameter.name, &taken);
        if name != parameter.name {
            notes.push(
                Severity::Info,
                "openscad/parameter-renamed",
                format!(
                    "variable `{}` is the parameter `{name}`: SolidCraft cannot use the first name",
                    parameter.name
                ),
            );
        }
        let plain = parameter
            .expression
            .trim()
            .parse::<f64>()
            .is_ok_and(|n| n.is_finite());
        let expr = if plain || matches!(parameter.value, ScadValue::Bool(_)) {
            geometry::text(value)
        } else if let Some(text) = rewrite(&parameter.expression, &renamed) {
            text
        } else {
            notes.push(
                Severity::Degraded,
                "openscad/parameter-expression",
                format!(
                    "`{}` is kept as its value {}: SolidCraft cannot read the expression, so editing what it depends on will not update it",
                    parameter.expression.trim(),
                    geometry::text(value)
                ),
            );
            geometry::text(value)
        };
        let mut comment = Vec::new();
        match &parameter.customizer {
            Some(Customizer::Range { min, step, max }) => {
                note_ranges = true;
                comment.push(match step {
                    Some(step) => format!(
                        "OpenSCAD range {} to {}, step {}",
                        geometry::text(*min),
                        geometry::text(*max),
                        geometry::text(*step)
                    ),
                    None => format!(
                        "OpenSCAD range {} to {}",
                        geometry::text(*min),
                        geometry::text(*max)
                    ),
                });
            }
            Some(Customizer::Choices(choices)) => {
                note_ranges = true;
                comment.push(format!("OpenSCAD choices: {}", choices.join(", ")));
            }
            None => {}
        }
        if let Some(group) = &parameter.group {
            comment.push(format!("OpenSCAD group: {group}"));
        }
        taken.insert(name.clone());
        renamed.insert(parameter.name.clone(), name.clone());
        links.values.push((value, name.clone()));
        let mut row = json!({"name": name, "expr": expr, "unit": "", "model": true});
        if let (false, Some(fields)) = (comment.is_empty(), row.as_object_mut()) {
            fields.insert("comment".to_owned(), json!(comment.join("; ")));
        }
        out.push(row);
    }
    if note_ranges {
        notes.push(
            Severity::Info,
            "openscad/customizer-comment",
            "customizer ranges, choices and groups are kept in each parameter's comment: SolidCraft parameters have no slider".to_owned(),
        );
    }
    (out, links)
}

fn color_row(rgba: [f64; 4]) -> Value {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = [byte(rgba[0]), byte(rgba[1]), byte(rgba[2])];
    json!({
        "color": [r, g, b],
        "name": format!("#{r:02x}{g:02x}{b:02x}"),
        "opacity": rgba[3].clamp(0.0, 1.0),
    })
}

impl SolidCraftWriter {
    /// Writes an OpenSCAD script's design: parameters, then one feature history.
    pub(crate) fn write_openscad(
        &self,
        model: &Model,
        document: &Document,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        let mut notes = Notes::default();
        let (params, links) = parameters(document, &mut notes);
        let target = self.resolved_version();
        if target.below_window() {
            // OpenSCAD mapping is new work: it targets only the current SolidCraft window. For
            // an older SolidCraft the design keeps its parameters and no features, so it opens.
            let [major, minor, _] = crate::WINDOW_OLDEST;
            notes.push(
                Severity::Dropped,
                "openscad/target-too-old",
                format!("the script's solids need SolidCraft {major}.{minor} or newer, so a design for an older SolidCraft keeps only the script's parameters"),
            );
            notes.flush(report);
            let bytes = container::Container::empty()
                .finish(&crate::document::parameters_design(model, &params))?;
            let evaluator = self.final_evaluator();
            let bytes = self.check_opening(bytes, report, evaluator.as_ref())?;
            report.set_outcome(Outcome {
                mode: Mode::Import,
                check: Check::NotApplicable(
                    "the script's solids are left out for this SolidCraft".to_owned(),
                ),
                features: Vec::new(),
            });
            return out
                .write_all(&bytes)
                .map_err(|err| Error::Encode(format!("cannot write the design: {err}")));
        }
        let root = {
            let mut flatten = flatten::Flatten {
                notes: &mut notes,
                budget: emit::MAX_FEATURES,
            };
            let nodes: Vec<flatten::Expr> = document
                .tree
                .iter()
                .filter_map(|node| flatten.node(node, &geometry::IDENTITY, None))
                .collect();
            (!nodes.is_empty()).then(|| flatten::union(nodes))
        };
        let Some(root) = root else {
            let why = notes.reasons();
            notes.flush(report);
            return Err(Error::EmptyExport(format!(
                "none of the script's solids could be converted: {why}"
            )));
        };
        let mut emitter = emit::Emitter::new(target, &links, &mut notes);
        let made = emitter.solid(&root, &model.name);
        if emitter.too_big() {
            return Err(Error::Encode(format!(
                "the script needs more than {} features; Dutchman writes at most that many",
                emit::MAX_FEATURES
            )));
        }
        if !made {
            let why = notes.reasons();
            notes.flush(report);
            return Err(Error::EmptyExport(format!(
                "none of the script's solids could be converted: {why}"
            )));
        }
        let next_id = emitter.next_id();
        let features = std::mem::take(&mut emitter.features);
        let looks = std::mem::take(&mut emitter.looks);
        notes.push(
            Severity::Info,
            "openscad/exact-curves",
            "circles, cylinders, cones and spheres are exact; OpenSCAD's own output is a polygon at its $fn, so volumes differ slightly from the facets OpenSCAD would export".to_owned(),
        );
        notes.flush(report);
        let mut design = json!({
            "format": FORMAT,
            "name": model.name,
            "units": "mm",
            "params": params,
            "next_id": next_id,
            "features": features,
        });
        if !looks.is_empty() {
            let bodies: serde_json::Map<String, Value> = looks
                .into_iter()
                .map(|(name, rgba)| (name, color_row(rgba)))
                .collect();
            if let Some(fields) = design.as_object_mut() {
                fields.insert("appearances".to_owned(), json!({"bodies": bodies}));
            }
        }
        let bytes = container::Container::empty().finish(&design)?;
        let evaluator = self.final_evaluator();
        let bytes = self.check_opening(bytes, report, evaluator.as_ref())?;
        let check = self.check_openscad(&bytes, evaluator.as_ref());
        report.push(
            Severity::Info,
            "geometry",
            format!(
                "{} written as editable history ({})",
                if params.is_empty() {
                    "the script's solids".to_owned()
                } else {
                    format!("{} parameters and the script's solids", params.len())
                },
                match &check {
                    Check::Verified => "SolidCraft replayed it".to_owned(),
                    Check::Differs(why) | Check::Unverified(why) => format!("not confirmed: {why}"),
                    _ => "not checked".to_owned(),
                }
            ),
        );
        report.set_outcome(Outcome {
            mode: Mode::History,
            check,
            features: Vec::new(),
        });
        out.write_all(&bytes)
            .map_err(|err| Error::Encode(format!("cannot write the design: {err}")))
    }

    /// Replays the written history in SolidCraft: every feature must build, and the design must
    /// hold a body.
    fn check_openscad(
        &self,
        design: &[u8],
        evaluator: Option<&std::sync::Arc<dyn crate::SolidCraftEvaluator>>,
    ) -> Check {
        let cli = match evaluator
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| self.selected_evaluator(&self.verification))
        {
            Ok(cli) => cli,
            Err(why) => return Check::Unverified(format!("not replayed: {why}")),
        };
        match crate::verify::replay(cli.as_ref(), self.timeout, design) {
            (crate::verify::Outcome::Matches, Some(bodies)) if !bodies.is_empty() => {
                Check::Verified
            }
            (crate::verify::Outcome::Matches, _) => {
                Check::Differs("SolidCraft built no body from the script".to_owned())
            }
            (crate::verify::Outcome::Differs(why), _) => Check::Differs(format!(
                "SolidCraft cannot replay the script's features: {why}"
            )),
            (crate::verify::Outcome::Unverified(why), _) => Check::Unverified(why),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BTreeMap<String, String> {
        list.iter()
            .map(|n| ((*n).to_owned(), (*n).to_owned()))
            .collect()
    }

    #[test]
    fn expressions_keep_only_what_both_languages_read_alike() {
        let known = names(&["width"]);
        assert_eq!(
            rewrite("width / 2 + 1e-3", &known).as_deref(),
            Some("width / 2 + 1e-3")
        );
        assert_eq!(
            rewrite("max(width, 3)", &known).as_deref(),
            Some("max(width, 3)")
        );
        assert_eq!(rewrite("PI * 2", &known).as_deref(), Some("pi * 2"));
        for refused in [
            "sin(30)",
            "width % 3",
            "[1, 2]",
            "a ? 1 : 2",
            "other * 2",
            "\"x\"",
            "1 // 2",
        ] {
            assert!(rewrite(refused, &known).is_none(), "{refused}");
        }
    }

    #[test]
    fn a_dimension_is_tied_only_to_a_parameter_that_holds_it_alone() {
        let links = Links {
            values: vec![
                (20.0, "width".into()),
                (3.0, "wall".into()),
                (3.0, "rim".into()),
                (8.0, "bore".into()),
            ],
        };
        assert_eq!(links.length(20.0), "width");
        assert_eq!(links.length(10.0), "width / 2");
        assert_eq!(links.length(16.0), "bore * 2");
        assert_eq!(links.length(3.0), "3 mm", "two parameters hold 3");
        assert_eq!(links.length(7.5), "7.5 mm");
        assert_eq!(links.count(20), "width");
    }

    #[test]
    fn parameter_names_avoid_what_solidcraft_reads_as_something_else() {
        let taken = ["w".to_owned()].into_iter().collect();
        assert_eq!(usable_name("w", &taken), "w_2");
        assert_eq!(usable_name("mm", &BTreeSet::new()), "p_mm");
        assert_eq!(usable_name("2x", &BTreeSet::new()), "p_2x");
        assert_eq!(usable_name("a b", &BTreeSet::new()), "a_b");
    }
}
