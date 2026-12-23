//! What a cut history keeps of the features that go.
//!
//! A kept dimension can read a value that a removed feature lists: a spreadsheet cell, a named
//! constraint of a later sketch. FreeCAD lists its sheets after the bodies, so nearly every cut
//! removes one. [`settle`] moves such a value, with every value it reads in turn, to the
//! design's own parameters, where it keeps its number and its expression. A kept feature that
//! uses a record only its feature can hold (a sketch listed after the body that extrudes it)
//! keeps that feature. The colors of the removed features' solids go with them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use serde_json::Value;

/// The arenas whose records a feature holds, or that can read what one holds.
const ARENAS: [&str; 10] = [
    "features",
    "programs",
    "sheet_metal_rules",
    "sketches",
    "sketch_constraints",
    "sketch_entities",
    "spatial_sketch_constraints",
    "spatial_sketch_entities",
    "spatial_sketches",
    "spreadsheets",
];

/// What is left to do once the kept features have what they read.
pub(super) struct Settled {
    /// The features to remove, each after every other one that reads it.
    pub removals: Vec<FeatureId>,
    /// The parameters whose expression could not be kept, by name, and why.
    pub plain: Vec<(String, String)>,
}

/// Readies `ir` for removing the features `doomed`, given in history order.
pub(super) fn settle(
    ir: &mut cadmpeg_ir::CadIr,
    doomed: Vec<FeatureId>,
) -> Result<Settled, String> {
    let design = serde_json::to_value(&ir.design).map_err(|why| why.to_string())?;
    let records = Records::new(&design);
    let mut going: BTreeSet<&str> = doomed.iter().map(FeatureId::as_str).collect();
    records.keep_what_is_used(&mut going);
    let (read, unkept) = records.values_read(&going);
    let removals = records.removal_order(&doomed, &going);
    drop_colors(ir, &design, &going)?;

    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for parameter in &ir.design.parameters {
        if let Some(name) = &parameter.name {
            let count = names.entry(name.as_str().to_owned()).or_default();
            *count = count.saturating_add(1);
        }
    }
    let mut plain = Vec::new();
    for parameter in &mut ir.design.parameters {
        let id = parameter.id.as_str().to_owned();
        let goes = records
            .holder
            .get(id.as_str())
            .is_some_and(|holder| going.contains(holder));
        if read.contains(id.as_str()) {
            let own = parameter.name.as_ref().map(|name| name.as_str().to_owned());
            if own
                .as_ref()
                .is_none_or(|name| names.get(name).is_some_and(|count| *count > 1))
            {
                let name = free_name(&records.long_name(&id), &names);
                names.insert(name.clone(), 1);
                parameter.name = NonBlankString::new(name);
            }
            parameter.owner = None;
            parameter.position = None;
        } else if goes {
            // It goes with its feature. What it reads must not hold that feature back.
            parameter.definition = ParameterDefinition::Unset;
            parameter.value = None;
        }
        if unkept.contains(id.as_str()) {
            let name = parameter
                .name
                .as_ref()
                .map_or_else(|| id.clone(), |name| name.as_str().to_owned());
            let stated = plain_value(parameter);
            let why = if stated.is_some() {
                "its expression reads a feature after the cut; kept as its value"
            } else {
                "its expression reads a feature after the cut, and the file states no value for it"
            };
            if stated.is_none() {
                parameter.value = None;
            }
            parameter.definition = stated.map_or(ParameterDefinition::Unset, |node| {
                ParameterDefinition::Expression(Expression::Neutral(Neutral(node)))
            });
            plain.push((name, why.to_owned()));
        }
    }
    Ok(Settled { removals, plain })
}

/// The design's records, by the feature that holds each.
struct Records<'a> {
    /// The feature that holds each record; the design's own records have none.
    holder: BTreeMap<&'a str, &'a str>,
    /// The records each feature holds, parameters aside, and under `None` the design's own.
    held: BTreeMap<Option<&'a str>, Vec<&'a Value>>,
    parameters: BTreeMap<&'a str, &'a Value>,
    /// The address of each spreadsheet cell, by the parameter that holds it.
    cells: BTreeMap<&'a str, &'a str>,
    /// Each feature's name.
    names: BTreeMap<&'a str, &'a str>,
}

impl<'a> Records<'a> {
    fn new(design: &'a Value) -> Self {
        let mut holder = BTreeMap::new();
        let mut names = BTreeMap::new();
        for feature in rows(design, "features") {
            let Some(id) = text(feature, "id") else {
                continue;
            };
            holder.insert(id, id);
            if let Some(name) = text(feature, "name") {
                names.insert(id, name);
            }
            if feature
                .pointer("/definition/operation/kind")
                .and_then(Value::as_str)
                == Some("spreadsheet")
            {
                if let Some(sheet) = feature
                    .pointer("/definition/operation/value")
                    .and_then(Value::as_str)
                {
                    holder.insert(sheet, id);
                }
            }
        }
        for arena in ["sketches", "spatial_sketches", "programs"] {
            for record in rows(design, arena) {
                if let (Some(id), Some(owner)) = (text(record, "id"), text(record, "owner")) {
                    holder.insert(id, owner);
                }
            }
        }
        for arena in [
            "sketch_constraints",
            "sketch_entities",
            "spatial_sketch_constraints",
            "spatial_sketch_entities",
        ] {
            for record in rows(design, arena) {
                let owner = text(record, "sketch").and_then(|sketch| holder.get(sketch).copied());
                if let (Some(id), Some(owner)) = (text(record, "id"), owner) {
                    holder.insert(id, owner);
                }
            }
        }
        let mut parameters = BTreeMap::new();
        for parameter in rows(design, "parameters") {
            let Some(id) = text(parameter, "id") else {
                continue;
            };
            parameters.insert(id, parameter);
            if parameter.pointer("/owner/kind").and_then(Value::as_str) == Some("feature") {
                if let Some(owner) = parameter.pointer("/owner/value").and_then(Value::as_str) {
                    holder.insert(id, owner);
                }
            }
        }
        let mut held: BTreeMap<Option<&str>, Vec<&Value>> = BTreeMap::new();
        for arena in ARENAS {
            for record in rows(design, arena) {
                let owner = text(record, "id").and_then(|id| holder.get(id).copied());
                held.entry(owner).or_default().push(record);
            }
        }
        let cells = rows(design, "spreadsheets")
            .iter()
            .flat_map(|sheet| rows(sheet, "cells"))
            .filter_map(|cell| Some((text(cell, "parameter")?, text(cell, "address")?)))
            .collect();
        Self {
            holder,
            held,
            parameters,
            cells,
            names,
        }
    }

    /// Takes out of `going` every feature that holds a record, other than a parameter, that a
    /// kept one uses.
    fn keep_what_is_used(&self, going: &mut BTreeSet<&'a str>) {
        let mut next: Vec<&Value> = self.kept_records(going).collect();
        while let Some(record) = next.pop() {
            for id in used(record) {
                if self.parameters.contains_key(id) {
                    continue;
                }
                let Some(holder) = self.holder.get(id).copied() else {
                    continue;
                };
                if going.remove(holder) {
                    next.extend(self.held.get(&Some(holder)).into_iter().flatten());
                }
            }
        }
    }

    fn kept_records<'s>(
        &'s self,
        going: &'s BTreeSet<&'a str>,
    ) -> impl Iterator<Item = &'a Value> + 's {
        self.held
            .iter()
            .filter(move |(holder, _)| holder.is_none_or(|holder| !going.contains(holder)))
            .flat_map(|(_, records)| records.iter().copied())
    }

    /// The parameters of the features `going` that something kept reads, directly or through
    /// others; and the parameters, of those and the kept ones, whose definition reads a record
    /// that goes and has no value to give.
    fn values_read(&self, going: &BTreeSet<&'a str>) -> (BTreeSet<&'a str>, BTreeSet<&'a str>) {
        let goes = |id: &str| {
            self.holder
                .get(id)
                .is_some_and(|holder| going.contains(holder))
        };
        let mut read = BTreeSet::new();
        let mut unkept = BTreeSet::new();
        let mut next: Vec<&'a str> = self
            .parameters
            .keys()
            .copied()
            .filter(|id| !goes(id))
            .collect();
        for record in self.kept_records(going) {
            for id in used(record) {
                if goes(id) && self.parameters.contains_key(id) && read.insert(id) {
                    next.push(id);
                }
            }
        }
        while let Some(id) = next.pop() {
            let Some(definition) = self
                .parameters
                .get(id)
                .and_then(|parameter| parameter.get("definition"))
            else {
                continue;
            };
            let named = strings(definition);
            if named
                .iter()
                .any(|id| goes(id) && !self.parameters.contains_key(id))
            {
                unkept.insert(id);
                continue;
            }
            for id in named {
                if goes(id) && read.insert(id) {
                    next.push(id);
                }
            }
        }
        (read, unkept)
    }

    /// The features `going` from the last in the history to the first, except that one another
    /// still reads waits for it. Features that read each other keep that order.
    fn removal_order(&self, doomed: &[FeatureId], going: &BTreeSet<&'a str>) -> Vec<FeatureId> {
        let mut readers: BTreeMap<&str, usize> = BTreeMap::new();
        let mut reads: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for feature in going {
            let read: BTreeSet<&str> = self
                .held
                .get(&Some(*feature))
                .into_iter()
                .flatten()
                .flat_map(|record| used(record))
                .filter_map(|id| self.holder.get(id).copied())
                .filter(|holder| holder != feature && going.contains(holder))
                .collect();
            for holder in &read {
                let count = readers.entry(*holder).or_default();
                *count = count.saturating_add(1);
            }
            reads.insert(*feature, read);
        }
        let mut left: Vec<&FeatureId> = doomed
            .iter()
            .rev()
            .filter(|id| going.contains(id.as_str()))
            .collect();
        let mut order = Vec::with_capacity(left.len());
        while !left.is_empty() {
            let at = left
                .iter()
                .position(|id| readers.get(id.as_str()).is_none_or(|count| *count == 0))
                .unwrap_or(0);
            let id = left.remove(at);
            for holder in reads.get(id.as_str()).into_iter().flatten() {
                if let Some(count) = readers.get_mut(holder) {
                    *count = count.saturating_sub(1);
                }
            }
            order.push(id.clone());
        }
        order
    }

    /// A name for the parameter `id` that says where the file lists it, as `Sheet_B1` or
    /// `Sketch_width`.
    fn long_name(&self, id: &str) -> String {
        let parameter = self.parameters.get(id).copied().unwrap_or(&Value::Null);
        let own = text(parameter, "name")
            .or_else(|| self.cells.get(id).copied())
            .map(str::to_owned)
            .or_else(|| {
                let position = parameter.get("position").and_then(Value::as_u64)?;
                Some(format!("Constraint{}", position.checked_add(1)?))
            })
            .unwrap_or_else(|| "value".to_owned());
        let owner = self
            .holder
            .get(id)
            .and_then(|holder| self.names.get(holder).copied());
        owner
            .map_or_else(|| own.clone(), |owner| format!("{owner}_{own}"))
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect()
    }
}

/// `name`, numbered when a parameter already has it.
fn free_name(name: &str, taken: &BTreeMap<String, usize>) -> String {
    if !taken.contains_key(name) {
        return name.to_owned();
    }
    (2u64..)
        .map(|n| format!("{name}_{n}"))
        .find(|numbered| !taken.contains_key(numbered))
        .unwrap_or_else(|| name.to_owned())
}

/// The value the file states for `parameter`, as a literal in the canonical unit of its kind.
fn plain_value(
    parameter: &DesignParameter,
) -> Option<Node<cadmpeg_ir::design::dimension::ParameterRef>> {
    let number = |value: f64, unit: Unit| {
        let size = NonNegativeReal::from_finite(FiniteReal::new(value.abs())?)?;
        let node = Node::Number { value: size, unit };
        Some(if value < 0.0 {
            Node::Unary {
                op: UnaryOp::Negate,
                operand: Box::new(node),
            }
        } else {
            node
        })
    };
    match parameter.value.as_ref()? {
        ParameterValue::Number(value) => number(value.get(), canonical_unit(&parameter.kind)),
        // Past 2^53 a whole number is not exact as a real.
        ParameterValue::Integer(value) => i32::try_from(*value)
            .ok()
            .and_then(|value| number(f64::from(value), Unit(Vec::new()))),
        ParameterValue::Boolean(value) => Some(Node::Boolean(*value)),
        ParameterValue::Text(value) => Some(Node::Text(value.clone())),
    }
}

/// The unit a parameter of `kind` stores its value in.
fn canonical_unit(kind: &Option<ValueKind>) -> Unit {
    let Some(ValueKind::Quantity(quantity)) = kind else {
        return Unit(Vec::new());
    };
    Unit(
        [
            (UnitSymbol::Mm, quantity.length),
            (UnitSymbol::Kg, quantity.mass),
            (UnitSymbol::Rad, quantity.angle),
            (UnitSymbol::S, quantity.time),
        ]
        .into_iter()
        .filter_map(|(symbol, power)| {
            Some(UnitFactor {
                symbol,
                power: std::num::NonZeroI8::new(power)?,
            })
        })
        .collect(),
    )
}

/// Removes the colors, and every other annotation, of the stored states after the features
/// `going`, and the appearances only those used. What annotates the finished shape names no
/// state, and stays. cadmpeg's own removal would move them to the state before, which does not
/// hold the solids they name.
fn drop_colors(
    ir: &mut cadmpeg_ir::CadIr,
    design: &Value,
    going: &BTreeSet<&str>,
) -> Result<(), String> {
    let mut model = serde_json::to_value(&ir.model).map_err(|why| why.to_string())?;
    let Some(arenas) = model.as_object_mut() else {
        return Ok(());
    };
    let mut gone = BTreeSet::new();
    let mut appearances = BTreeSet::new();
    let mut changed = false;
    loop {
        let before = gone.len();
        for (arena, records) in arenas.iter_mut() {
            let Some(records) = records.as_array_mut() else {
                continue;
            };
            records.retain_mut(|record| {
                let mut found = Targets::default();
                found.prune(record, going, &gone);
                changed |= found.gone > 0;
                // A layer is the source's own, and may be empty.
                if found.gone == 0 || found.kept > 0 || arena == "presentation_layers" {
                    return true;
                }
                if let Some(id) = text(record, "id") {
                    gone.insert(id.to_owned());
                }
                if let Some(appearance) = text(record, "appearance") {
                    appearances.insert(appearance.to_owned());
                }
                false
            });
        }
        if gone.len() == before {
            break;
        }
    }
    if !changed {
        return Ok(());
    }
    if !appearances.is_empty() {
        let mut in_use: BTreeSet<String> = strings(design).into_iter().map(str::to_owned).collect();
        for (_, records) in arenas.iter().filter(|(arena, _)| *arena != "appearances") {
            in_use.extend(strings(records).into_iter().map(str::to_owned));
        }
        if let Some(records) = arenas.get_mut("appearances").and_then(Value::as_array_mut) {
            records.retain(|record| {
                text(record, "id").is_none_or(|id| !appearances.contains(id) || in_use.contains(id))
            });
        }
    }
    ir.model = serde_json::from_value(model).map_err(|why| why.to_string())?;
    Ok(())
}

/// The targets of one model record.
#[derive(Default)]
struct Targets {
    kept: usize,
    gone: usize,
}

impl Targets {
    /// Counts the targets under `value`, and takes those in a state after a feature of `going`,
    /// or on a record of `gone`, out of every list.
    fn prune(&mut self, value: &mut Value, going: &BTreeSet<&str>, gone: &BTreeSet<String>) {
        match value {
            Value::Array(items) => items.retain_mut(|item| {
                let before = self.gone;
                let direct = target_goes(item, going, gone);
                self.prune(item, going, gone);
                !(direct == Some(true) && self.gone > before)
            }),
            Value::Object(_) => match target_goes(value, going, gone) {
                Some(true) => self.gone = self.gone.saturating_add(1),
                Some(false) => self.kept = self.kept.saturating_add(1),
                None => {
                    if let Some(fields) = value.as_object_mut() {
                        for field in fields.values_mut() {
                            self.prune(field, going, gone);
                        }
                    }
                }
            },
            _ => {}
        }
    }
}

/// Whether the target `value` spells goes with the features `going`. `None` when it spells none.
fn target_goes(value: &Value, going: &BTreeSet<&str>, gone: &BTreeSet<String>) -> Option<bool> {
    let fields = value.as_object()?;
    let after = |state: &Value| {
        let of = state.get("of")?;
        let feature = match text(of, "kind")? {
            "tool" => of.get("value")?.as_str()?,
            "state" if of.pointer("/value/kind")?.as_str()? == "after" => {
                let member = of.pointer("/value/value")?;
                (text(member, "kind")? == "feature").then(|| text(member, "value"))??
            }
            _ => return None,
        };
        Some(going.contains(feature))
    };
    if let Some(entity) = fields.get("entity") {
        let of_gone = !gone.is_empty() && strings(entity).iter().any(|id| gone.contains(*id));
        let in_gone = fields.get("state").and_then(after) == Some(true);
        return Some(of_gone || in_gone);
    }
    // A mesh names its state beside its body, and a declared measure is of a state.
    if let Some(state) = fields.get("state").filter(|state| state.is_object()) {
        return after(state);
    }
    (text(value, "kind") == Some("state"))
        .then(|| after(value))
        .flatten()
}

fn rows<'a>(value: &'a Value, arena: &str) -> &'a [Value] {
    value
        .get(arena)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Every string `value` holds, keys included.
fn strings(value: &Value) -> Vec<&str> {
    collect(value, false)
}

/// The ids a record uses. Left out is what cadmpeg's removal settles itself: a position in the
/// history moves to the feature before, a pick's resolved entities are cleared, and a topological
/// name or a witness is no reference.
fn used(record: &Value) -> Vec<&str> {
    collect(record, true)
}

fn collect(value: &Value, references_only: bool) -> Vec<&str> {
    let mut found = Vec::new();
    let mut next = vec![value];
    while let Some(value) = next.pop() {
        match value {
            Value::String(text) => found.push(text.as_str()),
            Value::Array(items) => next.extend(items),
            Value::Object(fields) => {
                if references_only
                    && text(value, "kind") == Some("after")
                    && fields.get("value").is_some_and(Value::is_object)
                {
                    continue;
                }
                let pick = fields.contains_key("target");
                for (key, item) in fields {
                    let settled = key == "witness"
                        || (pick && (key == "resolved" || key == "resolution"))
                        || (key == "target" && text(item, "kind") == Some("entity"));
                    if references_only && settled {
                        continue;
                    }
                    found.push(key.as_str());
                    next.push(item);
                }
            }
            _ => {}
        }
    }
    found
}
