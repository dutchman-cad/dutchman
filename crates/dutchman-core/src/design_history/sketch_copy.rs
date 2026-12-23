//! The dimensions a FreeCAD sketch shares with the sketch it was copied from.
//!
//! A carbon copy is stored as ordinary lines and constraints. Its only link to the source sketch
//! is an expression on each copied dimension: `Source.Constraints.Width` for a named one, and
//! `Source.Constraints[10]`, a position from 0 in the constraint list, for an unnamed one. The
//! design layer states the first as a reference to a parameter and the second as text. It also
//! states the property each parameter comes from and its position in that property, and the
//! native records state which object owns the property, so the second is resolved here from
//! those facts, never from the wording of a parameter's identity or an object's label.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::CadIr;

use super::Parameter;

/// The property that holds a sketch's constraints, and its type.
const LIST: &str = "Constraints";
const LIST_TYPE: &str = "Sketcher::PropertyConstraintList";

/// A path to a constraint in an expression, at `start..stop` of its text.
#[derive(Debug, PartialEq)]
struct Reference<'a> {
    start: usize,
    stop: usize,
    /// The object the path names; `None` for the expression's own sketch.
    object: Option<&'a str>,
    /// The position from 0; `None` where the path names the constraint.
    index: Option<u32>,
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The paths to constraints in `text`, in order. A text that quotes a label or a string is not
/// read, and neither is a path into another document or into a list element's own fields.
fn references(text: &str) -> Vec<Reference<'_>> {
    if text.contains("<<") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (at, _) in text.match_indices(LIST) {
        let (Some(before), Some(after)) = (text.get(..at), text.get(at + LIST.len()..)) else {
            continue;
        };
        let (start, object) = match before.strip_suffix('.') {
            None => (at, None),
            Some(head) => {
                let from = head
                    .char_indices()
                    .rev()
                    .take_while(|(_, c)| word(*c))
                    .last()
                    .map_or(head.len(), |(i, _)| i);
                (from, head.get(from..).filter(|name| !name.is_empty()))
            }
        };
        let joined = text
            .get(..start)
            .and_then(|before| before.chars().next_back())
            .is_some_and(|c| word(c) || matches!(c, '.' | '#' | ']' | ')'));
        if joined {
            continue;
        }
        let (length, index) = if let Some(rest) = after.strip_prefix('[') {
            let Some((digits, tail)) = rest.split_once(']') else {
                continue;
            };
            if tail.starts_with(['.', '[']) || !digits.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(index) = digits.parse::<u32>() else {
                continue;
            };
            (digits.len() + 2, Some(index))
        } else if let Some(rest) = after.strip_prefix('.') {
            let length = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            if length == 0 {
                continue;
            }
            (length + 1, None)
        } else {
            continue;
        };
        out.push(Reference {
            start,
            stop: at + LIST.len() + length,
            object,
            index,
        });
    }
    out
}

/// Whether an expression of `ir` names a constraint by its position, which takes the native
/// records to resolve.
pub(super) fn names_positions(ir: &CadIr) -> bool {
    ir.design.parameters.iter().any(|parameter| {
        let ParameterDefinition::Expression(Expression::Source { tokens, .. }) =
            &parameter.definition
        else {
            return false;
        };
        tokens.iter().any(|token| {
            matches!(token, ExpressionToken::Text(text)
                if references(text).iter().any(|reference| reference.index.is_some()))
        })
    })
}

/// The dimensions of a FreeCAD document's sketches, by where FreeCAD's paths find them.
struct Constraints<'a> {
    /// The object whose constraint list holds each parameter, by the parameter's identity.
    objects: BTreeMap<&'a str, String>,
    /// Each parameter by its scope, its object, and its position in the constraint list. Two
    /// parameters at one place name neither.
    places: BTreeMap<(&'a str, String, u32), Option<&'a DesignParameter>>,
}

impl<'a> Constraints<'a> {
    fn read(ir: &'a CadIr) -> Option<Self> {
        let native = super::slice_native::records(ir)?;
        let names: BTreeMap<&str, String> = native
            .arenas()
            .get("objects")
            .into_iter()
            .flatten()
            .filter_map(|object| {
                let name = object.field("name")?;
                Some((object.id(), name.as_str()?.to_owned()))
            })
            .collect();
        let lists: BTreeMap<&str, &String> = native
            .arenas()
            .get("properties")
            .into_iter()
            .flatten()
            .filter_map(|property| {
                if property.field("name")?.as_str() != Some(LIST)
                    || property.field("type_name")?.as_str() != Some(LIST_TYPE)
                {
                    return None;
                }
                let owner = property.field("owner")?;
                Some((property.id(), names.get(owner.as_str()?)?))
            })
            .collect();
        let mut objects: BTreeMap<&'a str, String> = BTreeMap::new();
        let mut places: BTreeMap<(&'a str, String, u32), Option<&'a DesignParameter>> =
            BTreeMap::new();
        for parameter in &ir.design.parameters {
            let Some(object) = parameter
                .native_ref
                .as_ref()
                .and_then(|property| lists.get(property.as_str()))
            else {
                continue;
            };
            let object: &String = object;
            objects.insert(parameter.id.as_str(), object.clone());
            if let Some(position) = parameter.position {
                places
                    .entry((parameter.scope.as_str(), object.clone(), position))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(parameter));
            }
        }
        Some(Self { objects, places })
    }

    /// The parameter `reference` names in `text`, the expression of `from`. A dimension that is
    /// one reference and nothing else has the value it refers to; where the file saved another
    /// value, following the reference would change the shape, so it names nothing.
    fn target(
        &self,
        from: &DesignParameter,
        text: &str,
        reference: &Reference<'_>,
    ) -> Option<&'a DesignParameter> {
        let object = match reference.object {
            Some(object) => object.to_owned(),
            None => self.objects.get(from.id.as_str())?.clone(),
        };
        let place = (from.scope.as_str(), object, reference.index?);
        let target = self.places.get(&place).copied().flatten()?;
        let whole = text.get(reference.start..reference.stop) == Some(text.trim());
        (!whole || same_value(from, target)).then_some(target)
    }
}

fn same_value(a: &DesignParameter, b: &DesignParameter) -> bool {
    match (&a.value, &b.value) {
        (Some(ParameterValue::Number(x)), Some(ParameterValue::Number(y))) => {
            a.kind == b.kind && (x.get() - y.get()).abs() <= 1e-9 * x.get().abs().max(1.0)
        }
        _ => false,
    }
}

/// Whether an object's name can qualify a parameter's in an expression.
fn plain(name: &str) -> bool {
    name.chars().all(word) && name.chars().next().is_some_and(|c| !c.is_ascii_digit())
}

/// Spell each reference to a constraint by its position as the reference to the parameter that
/// holds the constraint's value, the way a reference the design layer resolved is spelled.
pub(crate) fn link(ir: &CadIr, rows: &mut [Parameter]) {
    let indexed = |row: &Parameter| {
        references(&row.entry.expression)
            .iter()
            .any(|reference| reference.index.is_some())
    };
    if !rows.iter().any(indexed) {
        return;
    }
    let Some(constraints) = Constraints::read(ir) else {
        return;
    };
    let stated: BTreeMap<&str, &DesignParameter> = ir
        .design
        .parameters
        .iter()
        .map(|parameter| (parameter.id.as_str(), parameter))
        .collect();
    let spellings: BTreeMap<String, (Option<String>, Option<String>, String)> = rows
        .iter()
        .map(|row| {
            let entry = &row.entry;
            (
                row.id.clone(),
                (row.owner.clone(), entry.feature.clone(), entry.name.clone()),
            )
        })
        .collect();
    for row in rows {
        let Some(from) = stated.get(row.id.as_str()).copied() else {
            continue;
        };
        let text = row.entry.expression.clone();
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for reference in references(&text) {
            let Some(target) = constraints.target(from, &text, &reference) else {
                continue;
            };
            let id = target.id.as_str();
            let (Some((owner, feature, name)), Some(before)) =
                (spellings.get(id), text.get(at..reference.start))
            else {
                continue;
            };
            out.push_str(before);
            if let Some(feature) = feature
                .as_ref()
                .filter(|feature| *owner != row.owner && plain(feature))
            {
                out.push_str(feature);
                out.push('.');
            }
            out.push_str(name);
            at = reference.stop;
            if !row.dependencies.iter().any(|known| known == id) {
                row.dependencies.push(id.to_owned());
            }
        }
        if at > 0 {
            out.push_str(text.get(at..).unwrap_or_default());
            row.entry.expression = out;
        }
    }
}

/// What a FreeCAD document's sketches keep of the dimensions they take from other sketches.
#[derive(Default)]
pub(crate) struct Copies {
    /// How many dimensions of a sketch cannot follow another object's, by both object names.
    pub(crate) unlinked: BTreeMap<(String, String), usize>,
    /// The dimensions, by identity, whose expression is read completely: each reference to a
    /// constraint converts, or is counted in `unlinked`.
    pub(crate) followed: BTreeSet<String>,
}

impl Copies {
    pub(crate) fn read(ir: &CadIr) -> Self {
        let mut copies = Self::default();
        let Some(constraints) = Constraints::read(ir) else {
            return copies;
        };
        for parameter in &ir.design.parameters {
            let Some(sketch) = constraints.objects.get(parameter.id.as_str()) else {
                continue;
            };
            let ParameterDefinition::Expression(Expression::Source {
                tokens, unplaced, ..
            }) = &parameter.definition
            else {
                continue;
            };
            let mut sources = BTreeSet::new();
            let (mut found, mut read) = (false, true);
            for token in tokens {
                let ExpressionToken::Text(text) = token else {
                    continue;
                };
                let mut rest = String::new();
                let mut at = 0;
                for reference in references(text) {
                    found = true;
                    // The design layer states a lone named reference beside its text.
                    let linked = if reference.index.is_some() {
                        constraints.target(parameter, text, &reference).is_some()
                    } else {
                        !unplaced.is_empty()
                    };
                    if linked {
                        rest.push_str(text.get(at..reference.start).unwrap_or_default());
                        at = reference.stop;
                    } else if let Some(object) =
                        reference.object.filter(|object| *object != sketch.as_str())
                    {
                        sources.insert(object.to_owned());
                        // The count stands for this reference.
                        rest.push_str(text.get(at..reference.start).unwrap_or_default());
                        at = reference.stop;
                    } else {
                        read = false;
                    }
                }
                rest.push_str(text.get(at..).unwrap_or_default());
                read &= arithmetic(&rest);
            }
            if found && read {
                copies.followed.insert(parameter.id.as_str().to_owned());
            }
            for source in sources {
                let count = copies
                    .unlinked
                    .entry((sketch.clone(), source))
                    .or_insert(0_usize);
                *count = count.saturating_add(1);
            }
        }
        copies
    }
}

/// Whether `text` holds only numbers, units, and operators.
fn arithmetic(text: &str) -> bool {
    text.split(|c: char| !word(c)).all(|part| {
        part.chars().all(|c| c.is_ascii_digit())
            || matches!(part, "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(&str, Option<&str>, Option<u32>)> {
        references(text)
            .into_iter()
            .map(|r| {
                (
                    text.get(r.start..r.stop).unwrap_or_default(),
                    r.object,
                    r.index,
                )
            })
            .collect()
    }

    #[test]
    fn constraint_paths_are_found_by_object_and_position() {
        assert_eq!(
            found("Boss.Constraints[10] / 2 + Slot_1.Constraints.Width"),
            [
                ("Boss.Constraints[10]", Some("Boss"), Some(10)),
                ("Slot_1.Constraints.Width", Some("Slot_1"), None),
            ]
        );
        assert_eq!(
            found("-Constraints[0] * .Constraints[3]"),
            [
                ("Constraints[0]", None, Some(0)),
                (".Constraints[3]", None, Some(3)),
            ]
        );
    }

    #[test]
    fn other_paths_are_left_as_text() {
        for text in [
            "MyConstraints[1]",
            "Boss.MyConstraints[1]",
            "Other#Boss.Constraints[1]",
            "Part.Boss.Constraints[1]",
            "Boss.Constraints[1].Value",
            "Boss.Constraints[-1]",
            "Boss.Constraints[99999999999]",
            "Boss.Constraints[1",
            "Boss.Constraints",
            "<<Boss>>.Constraints[1]",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn only_numbers_units_and_operators_are_arithmetic() {
        for text in ["", " / 2 + 1.5 mm", "(-) * 90 deg"] {
            assert!(arithmetic(text), "{text}");
        }
        for text in ["Sheet.A1", "sin()", "2 * other"] {
            assert!(!arithmetic(text), "{text}");
        }
    }
}
