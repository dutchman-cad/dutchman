//! Assembly steps that make placed components: components repeated along a layout, and
//! components mirrored across a plane.
//!
//! Each copy such a step makes is an occurrence of its own, which the assembly places like any
//! other. The step itself builds no geometry, so it stands as a component marker once every copy
//! it states is placed. [`repeats`] hands the steps a writer can keep editable to the assembly.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, literal, payload};
use super::ops::{refuse_stated, stated};
use super::parameters::Binder;

/// The report code of a step whose copies are placed and whose own operands are not kept.
pub const CODE_COPIES: &str = "design-history/component-copies-placed";

/// The most copies of one component a layout may count.
const MAX_COPIES: f64 = 1_000_000.0;
/// How far a stated count may be from a whole number.
const WHOLE: f64 = 1e-9;

const PATTERN: &str = "component_pattern";
const MIRROR: &str = "mirror_components";

/// Whether an operation of this kind makes placed components.
pub(super) fn makes_components(kind: Option<&str>) -> bool {
    matches!(kind, Some(PATTERN | MIRROR))
}

/// The marker row of a step whose operands are complete, or what it leaves out. Whether its
/// copies are placed is the document's to say: see [`unplaced`].
pub(super) fn project(
    operation: &Value,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let value = payload(operation);
    copies(operation)?;
    if kind(operation) == Some(PATTERN) {
        let layout = value.get("layout").unwrap_or(&Value::Null);
        let made = value
            .get("instances")
            .and_then(Value::as_array)
            .map_or(0, Vec::len) as u64;
        if let Some(counted) = counted(layout, binder) {
            if made < counted {
                return Err(format!(
                    "the source leaves out {} of the {counted} copies its layout counts, which is not supported yet",
                    counted - made
                ));
            }
            if made > counted {
                return Err(format!(
                    "it states {made} copies and its layout counts {counted}, so which are right is not known"
                ));
            }
        }
    }
    Ok((json!({"kind": "insert_component", "value": {}}), Vec::new()))
}

/// The occurrences a step makes, each once, in the order it states them.
fn copies(operation: &Value) -> Result<Vec<&str>, String> {
    let value = payload(operation);
    let seeds = value
        .pointer("/seeds/picks")
        .filter(|picks| kind(picks) == Some("named"))
        .and_then(|picks| payload(picks).as_array())
        .map(Vec::len);
    let unresolved = |at: usize| format!("copy {} it makes is not resolved", at + 1);
    let mut made = Vec::new();
    if kind(operation) == Some(PATTERN) {
        refuse_stated(
            value,
            &[
                "seeds",
                "layout",
                "instances",
                "native_options",
                "source_settings",
            ],
            &[],
        )?;
        let instances = value
            .get("instances")
            .and_then(Value::as_array)
            .filter(|instances| !instances.is_empty())
            .ok_or("the copies it makes are not resolved")?;
        for (at, instance) in instances.iter().enumerate() {
            let occurrences = instance
                .get("occurrences")
                .and_then(Value::as_array)
                .filter(|occurrences| !occurrences.is_empty())
                .ok_or_else(|| unresolved(at))?;
            if seeds.is_some_and(|seeds| seeds != occurrences.len()) {
                return Err(format!(
                    "copy {} does not have one component for each original",
                    at + 1
                ));
            }
            for occurrence in occurrences {
                made.push(occurrence.as_str().ok_or_else(|| unresolved(at))?);
            }
        }
    } else {
        refuse_stated(
            value,
            &[
                "seeds",
                "plane",
                "results",
                "native_options",
                "source_settings",
            ],
            &[],
        )?;
        let results = value
            .get("results")
            .and_then(Value::as_array)
            .filter(|results| !results.is_empty())
            .ok_or("the copies it makes are not resolved")?;
        if seeds.is_some_and(|seeds| seeds != results.len()) {
            return Err("it does not have one mirrored component for each original".to_owned());
        }
        for (at, result) in results.iter().enumerate() {
            made.push(
                result
                    .get("occurrence")
                    .and_then(Value::as_str)
                    .ok_or_else(|| unresolved(at))?,
            );
        }
    }
    let distinct: BTreeSet<&str> = made.iter().copied().collect();
    if distinct.len() != made.len() {
        return Err("it states the same copy twice".to_owned());
    }
    Ok(made)
}

/// The copies a layout counts, the original left out; `None` where the source does not state a
/// count this reads.
fn counted(layout: &Value, binder: &Binder<'_>) -> Option<u64> {
    let body = payload(layout);
    match kind(layout)? {
        "linear" => {
            let first = run_count(body.pointer("/first/run")?, binder)?;
            let second = match body.get("second").filter(|second| stated(second)) {
                Some(second) => run_count(second.get("run")?, binder)?,
                None => 1,
            };
            let seed_only = match body.get("seed_only").filter(|flag| !flag.is_null()) {
                Some(flag) => literal(flag)?.as_bool()?,
                None => false,
            };
            if seed_only {
                first.checked_add(second)?.checked_sub(2)
            } else {
                first.checked_mul(second)?.checked_sub(1)
            }
        }
        "circular" => {
            let angular = run_count(body.get("angular")?, binder)?;
            let radial = match body.get("radial").filter(|radial| stated(radial)) {
                Some(radial) => run_count(radial, binder)?,
                None => 1,
            };
            angular.checked_mul(radial)?.checked_sub(1)
        }
        "path" => run_count(body.get("run")?, binder)?.checked_sub(1),
        "mirror" => Some(1),
        _ => None,
    }
}

/// The instances of one run, the original included.
fn run_count(run: &Value, binder: &Binder<'_>) -> Option<u64> {
    let count = spacing_count(run.get("spacing")?, binder)?;
    let Some(sides) = run.get("sides").filter(|sides| stated(sides)) else {
        return Some(count);
    };
    match kind(sides)? {
        "one" | "against" => Some(count),
        "symmetric" => {
            (payload(sides).get("count").and_then(Value::as_str) == Some("total")).then_some(count)
        }
        "reverse" => count
            .checked_add(spacing_count(payload(sides), binder)?)?
            .checked_sub(1),
        _ => None,
    }
}

fn spacing_count(spacing: &Value, binder: &Binder<'_>) -> Option<u64> {
    let body = payload(spacing);
    match kind(spacing)? {
        "pitch" | "span" | "fit" => {
            let count = binder.number(body.get("count")?).ok()?;
            ((1.0..=MAX_COPIES).contains(&count) && (count - count.round()).abs() <= WHOLE)
                .then(|| count.round() as u64)
        }
        "list" => u64::try_from(body.as_array()?.len()).ok()?.checked_add(1),
        _ => None,
    }
}

/// Where a document places each of its occurrences.
struct Placed<'a> {
    rows: BTreeMap<&'a str, &'a Occurrence>,
    /// The occurrences some component holds.
    held: BTreeSet<&'a str>,
}

impl<'a> Placed<'a> {
    fn new(ir: &'a CadIr) -> Self {
        Self {
            rows: ir
                .model
                .occurrences
                .iter()
                .map(|occurrence| (occurrence.id.as_str(), occurrence))
                .collect(),
            held: ir
                .model
                .product_definitions
                .iter()
                .flat_map(|definition| definition.occurrences.iter())
                .map(|id| id.as_str())
                .collect(),
        }
    }

    /// Why a step's copies are not all placed, naming the first that is not.
    fn refusal(&self, operation: &Value) -> Option<String> {
        let copies = copies(operation).ok()?;
        let total = copies.len();
        copies.iter().enumerate().find_map(|(at, id)| {
            let copy = format!("copy {} of {total}", at + 1);
            let Some(row) = self.rows.get(id).filter(|_| self.held.contains(id)) else {
                return Some(format!(
                    "{copy} is not among the components the design places"
                ));
            };
            if row.suppressed == Some(true) {
                return Some(format!(
                    "{copy} is suppressed in the source, which is not supported yet"
                ));
            }
            let Some(transform) = &row.transform else {
                return Some(format!("the source states no placement for {copy}"));
            };
            crate::placement::rigid(&transform.affine_rows())
                .err()
                .map(|why| format!("the placement of {copy} is not usable: {why}"))
        })
    }
}

/// A step a source suppresses makes no copies, so none is missing.
fn active(feature: &Feature) -> bool {
    matches!(
        feature.definition.operation,
        FeatureOperation::ComponentPattern(_) | FeatureOperation::MirrorComponents(_)
    ) && !serde_json::to_value(&feature.suppressed)
        .is_ok_and(|state| literal(&state).and_then(Value::as_bool) == Some(true))
}

/// The steps with a copy the document does not place, by feature, with the reason. A component's
/// part of a document holds no occurrences and says nothing here: [`refuse_unplaced`] wrote the
/// refusals into its features.
pub(super) fn unplaced(ir: &CadIr) -> BTreeMap<String, String> {
    if ir.fragment || !ir.design.features.iter().any(active) {
        return BTreeMap::new();
    }
    let placed = Placed::new(ir);
    ir.design
        .features
        .iter()
        .filter(|feature| active(feature))
        .filter_map(|feature| {
            let operation = serde_json::to_value(&feature.definition.operation).ok()?;
            Some((feature.id.as_str().to_owned(), placed.refusal(&operation)?))
        })
        .collect()
}

/// Writes into the kept `features` of one component what `source`, the whole document, says of
/// copies that are not placed.
pub(crate) fn refuse_unplaced(features: &mut [Feature], source: &CadIr) -> Result<(), String> {
    if !features.iter().any(active) {
        return Ok(());
    }
    let unplaced = unplaced(source);
    for feature in features {
        if let Some(reason) = unplaced.get(feature.id.as_str()) {
            feature.definition.operation = serde_json::from_value(json!({
                "kind": "native", "value": {
                    "kind": "dutchman:validation-refused", "native_options": {},
                    "source_settings": {"dutchman:validation_reason": {
                        "kind": "text", "value": {"kind": "literal", "value": reason}}}}}))
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

/// What the report says of a step that stands as a marker: how many copies are placed, and every
/// operand the design does not keep.
pub(super) fn note(operation: &Value, binder: &Binder<'_>) -> Option<String> {
    let value = payload(operation);
    let total = copies(operation).ok()?.len();
    let mirrored = kind(operation) == Some(MIRROR);
    let mut left = vec!["which components it copies".to_owned()];
    if mirrored {
        left.push("the mirror plane".to_owned());
        if value
            .get("results")
            .and_then(Value::as_array)
            .is_some_and(|results| results.iter().any(|row| row.get("orientation").is_some()))
        {
            left.push("how each copy is turned".to_owned());
        }
    } else {
        let layout = value.get("layout").unwrap_or(&Value::Null);
        let label = match kind(layout) {
            Some("native") => payload(layout).as_str(),
            label => label,
        };
        left.push(super::json::kind_reason("the layout", label));
        if counted(layout, binder).is_none() {
            left.push("whether the layout skips a copy, which could not be read".to_owned());
        }
    }
    if let Some(options) = value
        .get("native_options")
        .and_then(Value::as_object)
        .filter(|options| !options.is_empty())
    {
        left.push(format!(
            "the source options {}",
            options.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let (count, it, one) = match (total, mirrored) {
        (1, true) => ("1 mirrored copy is".to_owned(), "it", true),
        (1, false) => ("1 copy is".to_owned(), "it", true),
        (_, true) => (format!("{total} mirrored copies are"), "them", false),
        (_, false) => (format!("{total} copies are"), "them", false),
    };
    Some(format!(
        "{count} placed where the source puts {it}, but the step is not editable: {} moving the original. Not kept: {}",
        if one { "it stays in place after" } else { "they stay in place after" },
        left.join("; ")
    ))
}

/// A step a writer may keep editable: one original, its copies in the order of the layout, and
/// the layout as a model-history pattern states it.
pub(crate) struct Repeat {
    pub name: String,
    pub source: String,
    pub copies: Vec<String>,
    pub layout: Value,
    /// How many originals the step copies; each has an entry of its own, one after another.
    pub of: usize,
}

/// The steps of `ir` whose original and layout are stated completely. A mirrored copy that is
/// turned rather than reflected is left out: SolidCraft sets such a copy by the part's own middle,
/// not by the axes the source states.
pub(crate) fn repeats(ir: &CadIr) -> Vec<Repeat> {
    if !ir.design.features.iter().any(active) {
        return Vec::new();
    }
    let Ok(design) = serde_json::to_value(&ir.design) else {
        return Vec::new();
    };
    let binder = Binder::new(&design);
    // A direction the source turns against its pick is proven from the plan, or the step is
    // left out.
    let Ok(plan) = super::Plan::new(&design) else {
        return Vec::new();
    };
    let placed = Placed::new(ir);
    let mut out = Vec::new();
    for feature in ir.design.features.iter().filter(|feature| active(feature)) {
        let Ok(operation) = serde_json::to_value(&feature.definition.operation) else {
            continue;
        };
        if feature.unstated.is_some()
            || feature.placement.is_some()
            || feature.driven_by.is_some()
            || project(&operation, &binder).is_err()
            || placed.refusal(&operation).is_some()
        {
            continue;
        }
        let value = payload(&operation);
        let Some(seeds) = seeds(value) else {
            continue;
        };
        let name = feature
            .name
            .clone()
            .unwrap_or_else(|| feature.id.as_str().to_owned());
        if kind(&operation) == Some(MIRROR) {
            let Ok(layout) = super::pattern::stated_mirror(&json!({"plane": value.get("plane")}))
            else {
                continue;
            };
            let results = value.get("results").and_then(Value::as_array);
            if results
                .into_iter()
                .flatten()
                .any(|result| result.get("orientation").is_some())
            {
                continue;
            }
            let Ok(copies) = copies(&operation) else {
                continue;
            };
            let of = seeds.len();
            out.extend(seeds.into_iter().zip(copies).map(|(source, copy)| Repeat {
                name: name.clone(),
                source,
                copies: vec![copy.to_owned()],
                layout: layout.clone(),
                of,
            }));
            continue;
        }
        let [source] = seeds.as_slice() else {
            continue;
        };
        let Ok(layout) = super::pattern::grid(
            value.get("layout").unwrap_or(&Value::Null),
            feature.id.as_str(),
            &plan,
            &binder,
        ) else {
            continue;
        };
        // SolidCraft numbers copies along the second direction before the first, which is the
        // order of the source's own indices.
        let mut copies = BTreeMap::new();
        for instance in value
            .get("instances")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let index: Option<Vec<i64>> = instance
                .get("index")
                .and_then(Value::as_array)
                .and_then(|index| index.iter().map(Value::as_i64).collect());
            if let (Some(index), Some(copy)) = (
                index,
                instance.pointer("/occurrences/0").and_then(Value::as_str),
            ) {
                copies.insert(index, copy.to_owned());
            }
        }
        out.push(Repeat {
            name,
            source: source.clone(),
            copies: copies.into_values().collect(),
            layout,
            of: 1,
        });
    }
    out
}

/// The occurrences the seeds pick, each directly in the component that holds the step.
fn seeds(value: &Value) -> Option<Vec<String>> {
    let picks = value.pointer("/seeds/picks")?;
    if kind(picks) != Some("named") {
        return None;
    }
    payload(picks)
        .as_array()?
        .iter()
        .map(|pick| {
            let context = pick.get("context")?;
            if pick.pointer("/target/kind").and_then(Value::as_str) != Some("component")
                || kind(context) != Some("occurrence")
            {
                return None;
            }
            let [step] = payload(context).as_array()?.as_slice() else {
                return None;
            };
            if step.get("configuration").is_some_and(|v| !v.is_null()) {
                return None;
            }
            let occurrence = step.get("occurrence")?;
            (kind(occurrence) == Some("occurrence"))
                .then(|| payload(occurrence).as_str().map(str::to_owned))
                .flatten()
        })
        .collect()
}
