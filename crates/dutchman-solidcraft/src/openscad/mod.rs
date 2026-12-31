//! OpenSCAD scripts as SolidCraft designs: the script's top-level variables become design
//! parameters and its solids become editable features (boxes, cylinders, cones, spheres,
//! extrusions, revolves, patterns and combines). Circles stay true circles; the reader records
//! `$fn` but Dutchman does not turn it into facets.
//!
//! The reader keeps, for every argument of a call, the expression it was written as, rewritten
//! over the script's top-level variables. A dimension, a translation, a polygon point or a loop
//! count that depends on a parameter is written to the design as that expression, so editing
//! the parameter in SolidCraft rebuilds the feature. What SolidCraft cannot take as an
//! expression is written as its value and named as a loss.

mod emit;
mod flatten;
mod geometry;
mod sym;

use std::collections::BTreeSet;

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

/// Losses that leave the shape the script builds: names, values, and colors of the design, a
/// solid that OpenSCAD does not build either, and a file whose modules, if the script uses them,
/// have a loss of their own.
const SAME_SHAPE: [&str; 7] = [
    "openscad/parameter-expression",
    "openscad/parameter-not-numeric",
    "openscad/color-mixed",
    "openscad/empty-solid",
    "openscad/flat-shape",
    "openscad/library-missing",
    "openscad/include-refused",
];

/// What the report says of the shape the design does not have: every step that was left out, and
/// every other OpenSCAD loss, so a new one counts until it is listed above.
fn differences(report: &Report) -> Vec<String> {
    let lost: Vec<&str> = report
        .losses()
        .iter()
        .filter(|loss| loss.severity != Severity::Info)
        .filter(|loss| {
            loss.code.as_deref().is_some_and(|code| {
                // A step that SolidCraft cannot build is left out, as where an
                // intersection leaves nothing.
                code == "history/rebuild-failed"
                    || (code.starts_with("openscad/") && !SAME_SHAPE.contains(&code))
            })
        })
        .map(|loss| loss.detail.as_str())
        .collect();
    // Where the writer says what became of a statement, it repeats the reader's reason.
    let repeated = |said: &str| {
        said.strip_prefix("line ")
            .and_then(|rest| rest.split_once(": "))
            .is_some_and(|(_, reason)| {
                // The reader's own reason is in the brackets of its sentence.
                let reason = reason
                    .split_once("` is not supported yet (")
                    .and_then(|(_, reason)| reason.strip_suffix(')'))
                    .unwrap_or(reason);
                lost.iter().any(|other| {
                    *other != said
                        && [format!("({reason})"), format!("({reason}.)")]
                            .iter()
                            .any(|stated| other.contains(stated))
                })
            })
    };
    lost.iter()
        .filter(|said| !repeated(said))
        .map(|said| (*said).to_owned())
        .collect()
}

const RESERVED: [&str; 40] = [
    "mm", "cm", "m", "um", "in", "inch", "ft", "yd", "km", "mil", "nm", "deg", "rad", "sin", "cos",
    "tan", "asin", "acos", "atan", "atan2", "sqrt", "abs", "min", "max", "floor", "ceil", "round",
    "exp", "ln", "log", "log10", "sign", "hypot", "pow", "trunc", "mod", "pi", "PI", "true",
    "false",
];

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

/// The design parameters, and the names and values expressions are written over.
fn parameters(document: &Document, notes: &mut Notes) -> (Vec<Value>, sym::Params) {
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    let mut params = sym::Params::default();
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
        } else if let Some(text) = params
            .translate(&parameter.expression)
            .filter(|text| params.agrees(text, value))
        {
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
        params.insert(&parameter.name, &name, value);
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
            "customizer ranges, choices, and groups are kept in each parameter's comment: SolidCraft parameters have no slider".to_owned(),
        );
    }
    (out, params)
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
        let (params, expressions) = parameters(document, &mut notes);
        let target = self.resolved_version();
        let root = {
            let mut flatten = flatten::Flatten {
                notes: &mut notes,
                params: &expressions,
                step_child: false,
                loop_refs: Vec::new(),
                budget: emit::MAX_FEATURES,
            };
            let nodes: Vec<flatten::Expr> = document
                .tree
                .iter()
                .filter_map(|node| flatten.node(node, &sym::Place::identity(), None))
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
        let mut emitter = emit::Emitter::new(target, &expressions, &mut notes);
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
            "circles, cylinders, cones, and spheres are exact; OpenSCAD's own output is a polygon at its $fn, inside the circle. A circle there is 8% smaller with 9 sides and 1% with 25, and a sphere 17% and 2%. Without a $fn, small ones have as few as 5 sides, and so do those with a large $fa or $fs: a circle is then 24% smaller, and a sphere 43%".to_owned(),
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
        report.record_script_differences(differences(report));
        let bytes = self.with_thumbnail(bytes, report);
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

    #[test]
    fn parameter_names_avoid_what_solidcraft_reads_as_something_else() {
        let taken = ["w".to_owned()].into_iter().collect();
        assert_eq!(usable_name("w", &taken), "w_2");
        assert_eq!(usable_name("mm", &BTreeSet::new()), "p_mm");
        assert_eq!(usable_name("2x", &BTreeSet::new()), "p_2x");
        assert_eq!(usable_name("a b", &BTreeSet::new()), "a_b");
    }
}
