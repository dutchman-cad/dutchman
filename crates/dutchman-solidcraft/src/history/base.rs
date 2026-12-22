//! Base features and stored geometry: bodies a timeline holds without the steps that made
//! them (modeled directly, or imported), as SolidCraft Import features at their place in the
//! timeline, so the features after them keep their history.
//!
//! When the source keeps a base feature's own body (a history body, which cadmpeg gives when a
//! later feature changes it), that body is imported and the later features rebuild on it.
//! Otherwise the bodies are the design's as it ends, so a base body a later feature changes is
//! imported changed already. A later join, cut or intersection re-applies to it without changing
//! the shape: those features are kept but marked as re-applied, not rebuilt, and the base feature as
//! holding the final body. Any other later change (a move, a blend, a deleted face) would apply
//! twice, so such a base feature is refused, naming the feature that changes its body.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Value};

use dutchman_core::{Model, Report, Severity};

use super::{describe, name, Context, History};
use crate::container::Container;
use crate::step;

/// A body only a stored state of the source's history holds.
type StoredBody = dutchman_core::design_history::states::StateBody;

/// Stored solids have no construction recipe to lose.
pub(crate) const STORED_SOLID: &str =
    "This part holds an imported solid; there is no feature history to bring over";

/// Where a mapped base feature keeps the source bodies it imports, until they are restated.
const BODIES: &str = "_bodies";
/// Where it keeps their STEP text, until the text is stored in the container.
const STEP: &str = "_step";

/// Whether a base feature's operation `definition` resolves to no bodies at all: the source
/// proves it holds none, so it builds nothing.
pub(super) fn holds_none(definition: &Value) -> bool {
    let bodies = definition.get("bodies").unwrap_or(&Value::Null);
    bodies.get("kind").and_then(Value::as_str) == Some("resolved")
        && bodies
            .pointer("/value/bodies")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// Maps a base feature whose operation is `definition`.
pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let bodies = definition.get("bodies").unwrap_or(&Value::Null);
    let found = bodies.get("kind").and_then(Value::as_str);
    if found != Some("resolved") {
        // A body stored only earlier in the timeline has no body in the final model for the
        // selection to resolve to; the source still keeps it as this feature's history body.
        if let Some(nest) = produced(feature, ctx) {
            return import_produced(feature, &nest, ctx);
        }
        return Err(super::unsupported_selection("body", found));
    }
    let ids: Vec<&str> = bodies
        .pointer("/value/bodies")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if ids.len() > 1 {
        let found = stored_bodies(feature, &ids, ctx);
        // No state of any of them is missing evidence: the final bodies are imported, with
        // the same checks as one body. States of only some are never mixed with the others.
        if found.iter().all(|body| matches!(body, Stored::Missing)) {
            return place(feature, &ids, ctx);
        }
        let nests = found
            .into_iter()
            .map(|body| match body {
                Stored::Proven(nest) => Some(nest),
                Stored::Missing | Stored::Conflicting => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("its {} bodies do not all have a unique stored state; importing part of a base feature is not supported yet", ids.len()))?;
        return import_history_bodies(feature, &nests, ctx);
    }
    if let (Some(nest), [body]) = (history_body(feature, &ids, ctx), ids.as_slice()) {
        return import_history_body(feature, body, &nest, ctx);
    }
    place(feature, &ids, ctx)
}

/// Maps a paste that inserts copies of bodies (`definition` is its operation): its outputs,
/// the copies, are stored bodies like a base feature's.
pub(super) fn insert(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let found = definition.pointer("/bodies/kind").and_then(Value::as_str);
    if found != Some("resolved") {
        return Err(super::unsupported_selection("body", found));
    }
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    place(feature, &ids, ctx)
}

/// Imports the stored bodies `ids` at `feature`'s place in the timeline, unless a later
/// feature changes them in a way that would apply twice.
fn place(feature: &Value, ids: &[&str], ctx: &mut Context) -> Result<Value, String> {
    let later = later_changes(feature, ids, ctx);
    if let Some(twice) = later.iter().find(|row| !reapplies(row)) {
        return Err(format!(
            "its body is stored only as the design ends, and the later feature \"{}\" \
             changes it; we need a unique stored body from the end of this base feature \
             to replay it, which is not supported yet for this file",
            name(twice).unwrap_or("?")
        ));
    }
    let mapped = import(feature, ids, ctx)?;
    if !later.is_empty() {
        ctx.final_body = true;
        ctx.reapplied.extend(
            later
                .iter()
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .map(str::to_owned),
        );
    }
    Ok(mapped)
}

/// The reason an extrude cannot be written when the source keeps its wall thickness outside
/// CADIR: the decoder's loss names this exact feature. Written as a solid it would fill the wall.
pub(super) fn undecoded_wall(feature: &Value, losses: &[dutchman_core::Loss]) -> Option<String> {
    if super::operation_kind(feature) != Some("extrude") {
        return None;
    }
    named_loss(feature, losses, "/feature.extrude-wall-thickness-native").then(|| {
        "its wall thickness is not decoded yet, so this thin extrude is not supported yet"
            .to_owned()
    })
}

/// The reason a fillet cannot be written when the decoder bound one of its edges by ranking
/// several possible edges of the body before it: its loss names this exact feature. The edge it
/// ranked first can be a mirror image of the rounded one, which rounds to the same volume, area
/// and bounds, so the final comparison cannot always tell them apart.
pub(super) fn ambiguous_fillet_edge(
    feature: &Value,
    losses: &[dutchman_core::Loss],
) -> Option<String> {
    if super::operation_kind(feature) != Some("fillet") {
        return None;
    }
    named_loss(feature, losses, "/history.fillet-edge-ambiguous")
        .then(|| FILLET_EDGE_AMBIGUOUS.to_owned())
}

/// The refusal [`ambiguous_fillet_edge`] gives.
pub(super) const FILLET_EDGE_AMBIGUOUS: &str = "its edges include one the decoder picked as the likeliest of several possible edges, so it may not be the rounded one; choosing among them is not supported yet";

/// Whether a decoder loss whose code ends with `suffix` names this exact feature, as its
/// subject or as a word of its detail.
fn named_loss(feature: &Value, losses: &[dutchman_core::Loss], suffix: &str) -> bool {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return false;
    };
    losses.iter().any(|loss| {
        loss.code
            .as_deref()
            .is_some_and(|code| code.ends_with(suffix))
            && (loss.subject == id
                || loss
                    .detail
                    .split_whitespace()
                    .any(|word| word.trim_end_matches(|c: char| c.is_ascii_punctuation()) == id))
    })
}

/// Whether CADIR or a loss attributed to this feature proves a required input absent.
/// Native selections and unresolved carriers alone do not prove an external design.
pub(super) fn missing_input(
    feature: &Value,
    ctx: &Context,
    losses: &[dutchman_core::Loss],
) -> bool {
    let definition = super::operation(feature);
    let references: Vec<&Value> = match super::operation_kind(feature) {
        Some("extrude" | "revolve") => definition.get("profile").into_iter().collect(),
        Some("sweep") => [definition.get("profile"), definition.get("path")]
            .into_iter()
            .flatten()
            .collect(),
        Some("loft") => definition
            .get("sections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|section| section.get("kind").and_then(Value::as_str) == Some("profile"))
            .filter_map(|section| section.get("value"))
            .collect(),
        _ => return false,
    };
    references
        .into_iter()
        .any(|reference| absent_reference(reference, ctx))
        || (super::operation_kind(feature) == Some("extrude")
            && losses.iter().any(|loss| {
                loss.code
                    .as_deref()
                    .is_some_and(|code| code.ends_with("/feature.extrude-profile-sketch-absent"))
                    && (loss.subject == describe(feature)
                        || loss.detail.contains(&format!("{}:", describe(feature)))
                        // Some decode losses identify no feature by name. With only
                        // one extrude in this model there is no other possible owner.
                        // Count suppressed rows too: their losses remain in the report.
                        // cadmpeg names an extrude whose sketch is in another design only
                        // by its scope record; that must resolve to exactly this feature.
                        || scope_record(&loss.detail).is_some_and(|record| {
                            owns_scope_record(feature, record, ctx)
                        })
                        || (!loss.detail.contains("feature \"")
                            && !loss.subject.starts_with("feature \"")
                            && ctx.arena("features").iter().filter(|row| {
                                super::operation_kind(row) == Some("extrude")
                            }).count() == 1))
            }))
}

/// The scope record number an "Extrude scope record N" loss detail names.
fn scope_record(detail: &str) -> Option<u64> {
    let rest = detail.split("Extrude scope record ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The Extrude scope record number a feature is built from. cadmpeg ends a feature's id with
/// `:<scope kind><ordinal>:<scope record>`, e.g. `...BulkStream.dat7:Extrude2:950`.
fn feature_scope_record(row: &Value) -> Option<u64> {
    let mut parts = row.get("id")?.as_str()?.rsplit(':');
    let record = parts.next()?.parse().ok()?;
    parts.next()?.starts_with("Extrude").then_some(record)
}

/// Whether `feature` is the one and only feature of the model built from scope record
/// `record`. A record several features share (two designs) belongs to none of them.
fn owns_scope_record(feature: &Value, record: u64, ctx: &Context) -> bool {
    if feature_scope_record(feature) != Some(record) {
        return false;
    }
    ctx.arena("features")
        .iter()
        .filter(|row| feature_scope_record(row) == Some(record))
        .count()
        == 1
}

fn absent_reference(reference: &Value, ctx: &Context) -> bool {
    let reference = super::profile::planar(reference);
    let kind = reference.get("kind").and_then(Value::as_str);
    let value = reference.get("value").unwrap_or(&Value::Null);
    if kind == Some("unresolved") {
        return value.as_str().is_some_and(|value| {
            value
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| matches!(word, "absent" | "external"))
        });
    }
    let spatial = kind.is_some_and(|kind| kind.starts_with("spatial_sketch_"));
    let sketch = if kind == Some("sketch") {
        value.as_str()
    } else if kind.is_some_and(|kind| kind.starts_with("sketch_") || spatial) {
        value.get("sketch").and_then(Value::as_str)
    } else {
        None
    };
    if let Some(id) = sketch {
        if ctx
            .row(
                if spatial {
                    "spatial_sketches"
                } else {
                    "sketches"
                },
                id,
            )
            .is_none()
        {
            return true;
        }
        let arena = if spatial {
            "spatial_sketch_entities"
        } else {
            "sketch_entities"
        };
        return ["entities", "curves"].into_iter().any(|field| {
            value
                .get(field)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|id| ctx.row(arena, id).is_none())
        });
    }
    false
}

/// Keeps a failed recipe only when the source supplies its exact result.
/// Never replace a join/cut, or a final body that later active features change.
pub(super) fn fallback(feature: &Value, ctx: &mut Context) -> Result<Value, String> {
    if !matches!(
        super::operation_kind(feature),
        Some("extrude" | "revolve" | "sweep" | "loft")
    ) || super::operation(feature).get("op").and_then(Value::as_str) != Some("new_body")
    {
        return Err("it does not create a new body".to_owned());
    }
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let [body] = ids.as_slice() else {
        return Err("its single output body is not resolved".to_owned());
    };
    // Replacing a previously named body would discard the history that made it.
    if ctx.named_bodies.iter().any(|(id, _)| id.as_str() == *body) {
        return Err("its output already has body history".to_owned());
    }
    let later = later_changes(feature, &ids, ctx);
    let later_reason = later.iter().find(|row| !reapplies(row)).or(later.first()).map(|change| {
        format!(
            "the body it makes is changed by the later feature \"{}\", and the source stores that body only as the design ends, so neither a stored result nor a profile read from its faces can be proven",
            name(change).unwrap_or("?")
        )
    });
    if let Some(nest) = history_body(feature, &ids, ctx) {
        return import_history_body(feature, body, &nest, ctx).map_err(|reason| {
            later_reason
                .as_ref()
                .map_or_else(|| reason.clone(), |later| format!("{reason}; {later}"))
        });
    }
    // Ambiguous history bodies cannot establish which result belongs here.
    if feature.get("id").and_then(Value::as_str).is_some_and(|id| {
        ctx.states()
            .is_some_and(|states| !states.made_by(id).is_empty())
    }) || feature.get("ordinal").and_then(Value::as_u64).is_none()
    {
        return Err("its unchanged result body is not available".to_owned());
    }
    // The source stores the body only as the design ends, so a later feature that changes it
    // leaves no state of its own to import, and no face of it to read a profile from.
    if let Some(reason) = later_reason {
        return Err(reason);
    }
    import(feature, &ids, ctx)
}

/// What the source's stored states say about one body of a base feature.
enum Stored {
    Proven(StoredBody),
    /// No state shows this body as the base feature made it.
    Missing,
    /// Several states could be it.
    Conflicting,
}

/// The body a base feature of one body made, as it stood when the base feature ended. None for
/// several bodies, or when the source keeps none or more than one.
fn history_body(feature: &Value, ids: &[&str], ctx: &Context) -> Option<StoredBody> {
    let [_] = ids else {
        return None;
    };
    match stored_bodies(feature, ids, ctx).pop() {
        Some(Stored::Proven(nest)) => Some(nest),
        _ => None,
    }
}

/// Each body of `ids` as it stood when the base feature ended: the stored state after the
/// feature, or the input of the first later feature that changes the body.
fn stored_bodies(feature: &Value, ids: &[&str], ctx: &Context) -> Vec<Stored> {
    let id = feature.get("id").and_then(Value::as_str);
    let Some((id, states)) = id.zip(ctx.states()) else {
        return ids.iter().map(|_| Stored::Missing).collect();
    };
    // Producer evidence, including ambiguity, takes precedence over any fallback.
    let made = states.made_by(id);
    if made.is_empty() {
        return ids
            .iter()
            .map(|body| {
                captured_input(feature, id, body, ctx).map_or(Stored::Missing, Stored::Proven)
            })
            .collect();
    }
    let tool = states.made_by_tool(id);
    let alone = ids.len() == 1;
    ids.iter()
        .map(|body| {
            // A state that belongs to another final body is no evidence for this one. Among
            // several bodies, neither is a state of no final body under another id: it could
            // be any of theirs.
            let own = |nests: &[StoredBody]| {
                let mut own = nests.iter().filter(|nest| {
                    if alone {
                        nest.state_of.as_deref().is_none_or(|of| of == *body)
                    } else {
                        nest.id == *body
                    }
                });
                match (own.next(), own.next()) {
                    (Some(nest), None) => Stored::Proven(nest.clone()),
                    (None, _) => Stored::Missing,
                    _ => Stored::Conflicting,
                }
            };
            match own(&tool) {
                Stored::Proven(nest) => Stored::Proven(nest),
                Stored::Missing | Stored::Conflicting => own(&made),
            }
        })
        .collect()
}

/// `body` as the first later feature that changes it took it, when every feature between the
/// base feature `id` and that one only reads it.
fn captured_input(feature: &Value, id: &str, body: &str, ctx: &Context) -> Option<StoredBody> {
    let states = ctx.states()?;
    let ids = [body];
    let base_at = feature.get("ordinal")?.as_u64()?;
    let changes = later_changes(feature, &ids, ctx);
    let first = changes.first()?;
    let consumer = first.get("id")?.as_str()?;
    let consumer_at = first.get("ordinal")?.as_u64()?;
    if ctx.arena("features").iter().any(|row| {
        row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && row.get("id").and_then(Value::as_str) != Some(id)
            && row
                .get("ordinal")
                .and_then(Value::as_u64)
                .is_none_or(|at| at > base_at && at < consumer_at)
            && !reads_only(row, &ids)
            && !matches!(
                super::operation_kind(row),
                Some("sketch" | "datum_plane" | "datum_axis" | "datum_point")
            )
    }) {
        return None;
    }
    states.captured_input_body(consumer, body)
}

/// The one body of `nests`; none when there are several.
fn unique(nests: impl IntoIterator<Item = StoredBody>) -> Option<StoredBody> {
    let mut nests = nests.into_iter();
    match (nests.next(), nests.next()) {
        (Some(nest), None) => Some(nest),
        _ => None,
    }
}

fn produced(feature: &Value, ctx: &Context) -> Option<StoredBody> {
    let id = feature.get("id").and_then(Value::as_str)?;
    let states = ctx.states()?;
    // A later feature's sampled input can state the body as it stood too. The producer's own
    // captured result is the one complete body the source keeps for it.
    unique(states.made_by_tool(id)).or_else(|| unique(states.made_by(id)))
}

/// Imports a base feature's own body, `nest`, in place of the design's final body `body`.
/// Later features then rebuild on it as they did in the source, so none is re-applied, and
/// the replay right after it is compared with the bodies the source stores at that point.
/// The body keeps the name later features select it by.
fn import_history_body(
    feature: &Value,
    body: &str,
    nest: &StoredBody,
    ctx: &mut Context,
) -> Result<Value, String> {
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = nested_model(model, nest, &name, ctx)?;
    let part = dutchman_core::with_bodies(&part, &[nest.id.as_str()], name.clone())
        .map_err(|why| format!("base feature \"{name}\": its own body {why}"))?;
    let text = step::restate(&part, &mut Report::default())
        .map_err(|err| format!("base feature \"{name}\": {err}"))?;
    let names = super::faces::import_names(ctx, &[body], Some(&text));
    if let [name] = names.as_slice() {
        // The nest's id is a second id for the body `import_names` just named, unless the
        // stored state names the body by the id the final model does.
        if nest.id != body {
            let alias = nest.id.clone();
            ctx.body_aliases.insert(alias.clone());
            ctx.named_bodies.push((alias, name.clone()));
        }
    }
    let mut mapped = json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        STEP: text,
    });
    if let (false, Some(fields)) = (names.is_empty(), mapped.as_object_mut()) {
        fields.insert("body_names".to_owned(), json!(names));
    }
    Ok(mapped)
}

/// Merge each arena by record identity. Anonymous rows have no identity to share:
/// retain each occurrence rather than treating absent ids as equal.
fn merge_records(
    target: &mut serde_json::Map<String, Value>,
    indexes: &mut HashMap<String, HashMap<String, usize>>,
    records: Value,
) -> Result<(), String> {
    let arenas = records
        .as_object()
        .ok_or("its stored topology is not available")?;
    for (arena, rows) in arenas {
        let rows = rows
            .as_array()
            .ok_or("its stored topology cannot be combined")?;
        let output = target
            .entry(arena.clone())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("its stored topology cannot be combined")?;
        let index = indexes.entry(arena.clone()).or_default();
        for row in rows {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                if let Some(position) = index.get(id) {
                    if output.get(*position) != Some(row) {
                        return Err(format!("its stored bodies have different {arena} rows with one id; combining them is not supported yet"));
                    }
                    continue;
                }
                index.insert(id.to_owned(), output.len());
            }
            output.push(row.clone());
        }
    }
    Ok(())
}

/// Import all proven outputs together, naming them in the actual STEP region order. Each
/// nest's id is the id of the body it is a state of.
fn import_history_bodies(
    feature: &Value,
    nests: &[StoredBody],
    ctx: &mut Context,
) -> Result<Value, String> {
    let positions: HashMap<_, _> = nests
        .iter()
        .enumerate()
        .map(|(i, nest)| (nest.id.as_str(), i))
        .collect();
    if positions.len() != nests.len() {
        return Err(format!("its {} bodies do not have distinct stored states; a partial import is not supported yet", nests.len()));
    }
    let source = ctx.source.ok_or("its source geometry is not available")?;
    // The bodies of one stored state are cut from it together, so it is read once.
    let mut checkpoints: Vec<Vec<&StoredBody>> = Vec::new();
    let mut checkpoint_of = HashMap::new();
    for nest in nests {
        let at = *checkpoint_of
            .entry(nest.evaluation.as_str())
            .or_insert_with(|| {
                checkpoints.push(Vec::new());
                checkpoints.len() - 1
            });
        if let Some(held) = checkpoints.get_mut(at) {
            held.push(nest);
        }
    }
    let mut records = serde_json::Map::new();
    let mut indexes = HashMap::new();
    for held in &checkpoints {
        let Some(first) = held.first() else {
            continue;
        };
        let part = nested_model(source, first, "Base Feature", ctx)?;
        let held: Vec<&str> = held.iter().map(|nest| nest.id.as_str()).collect();
        let part = dutchman_core::with_bodies(&part, &held, "Base Feature".to_owned())
            .map_err(|why| why.to_string())?;
        merge_records(
            &mut records,
            &mut indexes,
            serde_json::to_value(&part.ir.geometry).map_err(|why| why.to_string())?,
        )
        .map_err(|why| format!("its {} bodies cannot be combined: {why}", nests.len()))?;
    }
    let mut part = source.clone();
    part.ir.geometry =
        serde_json::from_value(Value::Object(records)).map_err(|why| why.to_string())?;
    // The order the base feature selects them in, whichever state held each.
    part.ir
        .geometry
        .bodies
        .sort_by_key(|body| positions.get(body.id.as_str()).copied());
    part.ir
        .geometry
        .regions
        .sort_by_key(|region| positions.get(region.body.as_str()).copied());
    let mut losses = Report::default();
    let text = step::restate(&part, &mut losses).map_err(|why| why.to_string())?;
    if step::opened_or_left_out(&text, &losses) {
        return Err(format!("its {} stored bodies do not all write as STEP whole: a solid would open as a surface or faces would be left out; importing them is not supported yet", nests.len()));
    }
    // STEP emits solid/sheet regions in arena order. Require one emitted region per
    // stored body so names never silently select a fragment or a different output.
    let mut order = Vec::new();
    for region in &part.ir.geometry.regions {
        let row = serde_json::to_value(region).map_err(|why| why.to_string())?;
        if row
            .get("shells")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            continue;
        }
        let body = row
            .get("body")
            .and_then(Value::as_str)
            .ok_or("its stored region has no body identity")?;
        let position = positions
            .get(body)
            .copied()
            .ok_or("its stored region belongs to an unselected body")?;
        order.push(position);
    }
    if order.len() != nests.len()
        || order.iter().copied().collect::<BTreeSet<_>>().len() != nests.len()
        || super::faces::shape_count(&text) != nests.len()
    {
        return Err(format!("its {} stored bodies cannot each be matched to one imported shape; naming them is not supported yet", nests.len()));
    }
    let mut taken = Names::of(ctx);
    let mut names = Vec::new();
    for position in order {
        let nest = nests
            .get(position)
            .ok_or("its stored body order is unavailable")?;
        let name = taken.claim(base_name(nest));
        ctx.named_bodies.push((nest.id.clone(), name.clone()));
        names.push(name);
    }
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    Ok(
        json!({"id": id, "name": name, "type": "import", "suppressed": false,
        "file": format!("{name}.step"), "step": "", STEP: text, "body_names": names}),
    )
}

/// A model holding only the records of the stored state that holds `nest`, with `model`'s source
/// and tolerances. The state's references resolve among its own records.
fn nested_model(
    model: &Model,
    nest: &StoredBody,
    name: &str,
    ctx: &Context,
) -> Result<Model, String> {
    let records = ctx
        .states()
        .and_then(|states| states.topology(nest))
        .ok_or("its stored state does not resolve")?;
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.source.clone_from(&model.ir.source);
    ir.tolerances.clone_from(&model.ir.tolerances);
    ir.geometry = records;
    Ok(Model {
        ir,
        fidelity: None,
        name: name.to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    })
}

/// The body names taken, and the next suffix to try for each name claimed.
#[derive(Default)]
struct Names {
    taken: HashSet<String>,
    next: HashMap<String, usize>,
}

impl Names {
    fn of(ctx: &Context) -> Self {
        Self {
            taken: ctx
                .named_bodies
                .iter()
                .map(|(_, name)| name.clone())
                .collect(),
            next: HashMap::new(),
        }
    }

    /// `base`, or the first free `base (n)`; it is taken from now on.
    fn claim(&mut self, base: &str) -> String {
        let n = self.next.entry(base.to_owned()).or_insert(1);
        loop {
            let name = if *n == 1 {
                base.to_owned()
            } else {
                format!("{base} ({n})")
            };
            *n += 1;
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }
}

/// A history body's own name, or `Body`.
fn base_name(nest: &StoredBody) -> &str {
    nest.name
        .as_deref()
        .filter(|body| !body.trim().is_empty())
        .unwrap_or("Body")
}

/// The name a history body is imported under, made unique among the bodies already named.
fn unique_name(nest: &StoredBody, ctx: &Context) -> String {
    Names::of(ctx).claim(base_name(nest))
}

fn import_produced(feature: &Value, nest: &StoredBody, ctx: &mut Context) -> Result<Value, String> {
    let id = ctx.id();
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    let text = nest_step("base feature", &name, nest, ctx)?;
    let body = unique_name(nest, ctx);
    ctx.named_bodies.push((nest.id.clone(), body.clone()));
    ctx.builds = true;
    Ok(json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        STEP: text,
        "body_names": [body],
    }))
}

fn require_history_version(ctx: &Context) -> Result<(), String> {
    if !crate::VersionGate::HistoryBody.supported(ctx.target_version) {
        return Err(format!(
            "history bodies need SolidCraft 0.40 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    Ok(())
}

/// The STEP text of the body of a history body `nest`, as `label` feature `name` imports it.
fn nest_step(label: &str, name: &str, nest: &StoredBody, ctx: &Context) -> Result<String, String> {
    require_history_version(ctx)?;
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = nested_model(model, nest, name, ctx)?;
    let part = dutchman_core::with_bodies(&part, &[nest.id.as_str()], name.to_owned())
        .map_err(|why| format!("{label} \"{name}\": {why}"))?;
    let text = step::restate(&part, &mut Report::default())
        .map_err(|err| format!("{label} \"{name}\": {err}"))?;
    if super::faces::shape_count(&text) != 1 {
        return Err(format!(
            "{label} \"{name}\": its history body does not restate as exactly one solid or sheet"
        ));
    }
    Ok(text)
}

/// Imports the body a split feature works on, when it exists only earlier in the timeline:
/// the body the source's stored state before `feature` holds and the one after it does not, as
/// it stood before the split. The import goes in just before the split, and `target`, the body
/// the split selects, is named by it. None when the source keeps no such body; several are
/// refused.
pub(super) fn import_consumed(
    feature: &Value,
    target: &str,
    ctx: &mut Context,
) -> Result<Option<String>, String> {
    let id = feature.get("id").and_then(Value::as_str);
    let mut nests = id
        .and_then(|id| ctx.states().map(|states| states.consumed_by(id)))
        .unwrap_or_default()
        .into_iter();
    let nest = match (nests.next(), nests.next()) {
        (Some(nest), None) => nest,
        (None, _) => return Ok(None),
        _ => {
            return Err(
                "splitting several consumed history bodies at once is not supported yet".to_owned(),
            )
        }
    };
    require_history_version(ctx)?;
    // A body an earlier feature (a Base Feature) made and this split consumes was imported when
    // that feature mapped: the split works on that body, which is not imported a second time.
    let made = ctx
        .named_bodies
        .iter()
        .find(|(known, _)| *known == nest.id)
        .map(|(_, body)| body.clone());
    if let Some(body) = made {
        if !target.is_empty() {
            ctx.named_bodies.push((target.to_owned(), body.clone()));
        }
        return Ok(Some(body));
    }
    let feature_id = ctx.id();
    let label = format!("{} import", name(feature).unwrap_or("Split"));
    let text = nest_step("split", &label, &nest, ctx)?;
    let body = unique_name(&nest, ctx);
    ctx.builds = true;
    ctx.extra.push(json!({
        "id": feature_id,
        "name": label,
        "type": "import",
        "suppressed": false,
        "file": format!("{label}.step"),
        "step": "",
        STEP: text,
        "body_names": [body],
    }));
    // An empty `target` is a native selection: nothing later names the body by that id.
    if !target.is_empty() {
        ctx.named_bodies.push((target.to_owned(), body.clone()));
    }
    Ok(Some(body))
}

/// Whether a later feature re-applies to a body that already holds its result without
/// changing it: a join, cut or intersection by an extrude, revolve, sweep, loft or hole.
fn reapplies(row: &Value) -> bool {
    let kind = super::kind(row);
    let op = super::operation(row)
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("");
    kind == "hole"
        || (matches!(kind.as_str(), "extrude" | "revolve" | "sweep" | "loft")
            && matches!(op, "join" | "cut" | "intersect"))
}

/// Output lists can retain an input body even when the operation only reads it.
/// Only explicit operation semantics establish that it is unchanged; dependencies and
/// face membership alone do not prove that a modifying operation leaves a body intact.
fn reads_only(row: &Value, ids: &[&str]) -> bool {
    let definition = super::operation(row);
    match super::operation_kind(row) {
        Some("extrude" | "revolve" | "sweep" | "loft") => {
            definition.get("op").and_then(Value::as_str) == Some("new_body")
        }
        Some("move_body") => {
            let resolved =
                definition.pointer("/bodies/kind").and_then(Value::as_str) == Some("resolved");
            let bodies = definition
                .pointer("/bodies/value/bodies")
                .and_then(Value::as_array);
            resolved
                && bodies.is_some_and(|bodies| {
                    !bodies.is_empty()
                        && bodies.iter().all(|body| body.as_str().is_some())
                        && (definition.get("copies").and_then(Value::as_u64) == Some(1)
                            || bodies
                                .iter()
                                .all(|body| body.as_str().is_some_and(|body| !ids.contains(&body))))
                })
        }
        _ => false,
    }
}

/// The active features after `feature` on the timeline that output one of the bodies `ids`,
/// which they then change, in timeline order.
fn later_changes<'a>(feature: &Value, ids: &[&str], ctx: &Context<'a>) -> Vec<&'a Value> {
    let Some(ordinal) = feature.get("ordinal").and_then(Value::as_u64) else {
        return Vec::new();
    };
    let mut rows: Vec<&'a Value> = ctx
        .arena("features")
        .iter()
        .filter(|row| !matches!(super::growth_of(row), super::Growth::Inert))
        .filter(|row| row.get("suppressed").and_then(Value::as_bool) != Some(true))
        // An explicitly empty base may share a retained state's body identities,
        // but it cannot change any of those bodies.
        .filter(|row| {
            super::operation_kind(row) != Some("base_feature") || !holds_none(super::operation(row))
        })
        .filter(|row| {
            row.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|at| at > ordinal)
        })
        .filter(|row| !reads_only(row, ids))
        .filter(|row| {
            row.get("outputs")
                .and_then(Value::as_array)
                .is_some_and(|outputs| {
                    outputs
                        .iter()
                        .any(|out| out.as_str().is_some_and(|out| ids.contains(&out)))
                })
        })
        .collect();
    rows.sort_by_key(|row| row.get("ordinal").and_then(Value::as_u64));
    rows
}

/// Stored geometry names its retained bodies in the feature's outputs, not its operation.
pub(super) fn stored(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let ids: Vec<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mapped = import(feature, &ids, ctx)?;
    report.push(Severity::Info, describe(feature), STORED_SOLID);
    Ok(mapped)
}

fn import(feature: &Value, ids: &[&str], ctx: &mut Context) -> Result<Value, String> {
    if ids.is_empty() {
        return Err("it holds no bodies".to_owned());
    }
    let id = ctx.id();
    ctx.builds = true;
    let name = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Base Feature{id}"));
    // Validate the emitted sequence before committing body names to later selections
    // or colors. A color correspondence gap must not discard usable history.
    let model = ctx.source.ok_or("its source geometry is not available")?;
    let part = dutchman_core::with_bodies(model, ids, name.clone())
        .map_err(|why| format!("base feature \"{name}\": {why}"))?;
    let text = step::restate(&part, &mut Report::default())
        .map_err(|err| format!("base feature \"{name}\": {err}"))?;
    let names = super::faces::import_names(ctx, ids, Some(&text));
    let mut mapped = json!({
        "id": id,
        "name": name,
        "type": "import",
        "suppressed": false,
        "file": format!("{name}.step"),
        "step": "",
        BODIES: ids,
        STEP: text,
    });
    if let (false, Some(fields)) = (names.is_empty(), mapped.as_object_mut()) {
        fields.insert("body_names".to_owned(), json!(names));
    }
    Ok(mapped)
}

/// Restates the bodies of each base feature in `history` as STEP, from `model`, the design
/// the history was mapped from; why one cannot be, else.
pub(crate) fn restate(history: &mut History, model: &Model) -> Result<(), String> {
    for feature in &mut history.features {
        let Some(fields) = feature.as_object_mut() else {
            continue;
        };
        if fields.get(STEP).and_then(Value::as_str).is_some() {
            continue;
        }
        let Some(bodies) = fields.get(BODIES).cloned() else {
            continue;
        };
        let ids: Vec<&str> = bodies
            .as_array()
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let title = fields
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Base Feature")
            .to_owned();
        let part = dutchman_core::with_bodies(model, &ids, title.clone())
            .map_err(|why| format!("base feature \"{title}\": {why}"))?;
        let text = step::restate(&part, &mut Report::default())
            .map_err(|err| format!("base feature \"{title}\": {err}"))?;
        if fields
            .get("body_names")
            .and_then(Value::as_array)
            .is_some_and(|names| names.len() != super::faces::shape_count(&text))
        {
            return Err(format!("base feature \"{title}\": its written shapes cannot be matched to its appearance targets"));
        }
        fields.insert(STEP.to_owned(), Value::String(text));
    }
    Ok(())
}

/// Whether `history` holds nothing but Imports: nothing in it can be edited.
pub(crate) fn only_stored(history: &History) -> bool {
    history
        .features
        .iter()
        .all(|feature| feature.get("type").and_then(Value::as_str) == Some("import"))
}

/// Whether `history` already is `model`'s final geometry: only base features holding every
/// body of the model, and sketches. The original would repeat those Imports.
pub(crate) fn whole(history: &History, model: &Model) -> bool {
    let mut held = BTreeSet::new();
    for feature in &history.features {
        match feature.get("type").and_then(Value::as_str) {
            Some("sketch") => {}
            Some("import") => {
                let Some(bodies) = feature.get(BODIES).and_then(Value::as_array) else {
                    return false;
                };
                held.extend(bodies.iter().filter_map(Value::as_str));
            }
            _ => return false,
        }
    }
    !held.is_empty()
        && model
            .ir
            .geometry
            .bodies
            .iter()
            .all(|body| held.contains(body.id.as_str()))
}

/// Stores the STEP text of each base feature in `features` in `container`, pointing the
/// feature at it.
pub(crate) fn store(
    features: &mut [Value],
    container: &mut Container,
) -> Result<(), dutchman_core::Error> {
    for feature in features {
        let Some(fields) = feature.as_object_mut() else {
            continue;
        };
        fields.remove(BODIES);
        if let Some(Value::String(text)) = fields.remove(STEP) {
            let blob = container.add_step(text.as_bytes())?;
            fields.insert("step_blob".to_owned(), Value::String(blob));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claimed_names_take_the_first_free_suffix() {
        let mut names = Names::default();
        names.taken.insert("Body (2)".to_owned());
        let claimed: Vec<_> = ["Body", "Body", "Body (3)", "Body", "Lid"]
            .map(|base| names.claim(base))
            .into();
        assert_eq!(
            claimed,
            ["Body", "Body (3)", "Body (3) (2)", "Body (4)", "Lid"]
        );
    }

    #[test]
    fn stored_record_merge_is_indexed_and_keeps_anonymous_rows() {
        let mut records = serde_json::Map::new();
        let mut indexes = HashMap::new();
        let rows: Vec<_> = (0..8000)
            .map(|i| json!({"id": format!("synthetic:point#{i}"), "x": i}))
            .collect();
        let batch = json!({"points": rows});
        let started = std::time::Instant::now();
        merge_records(&mut records, &mut indexes, batch.clone()).unwrap();
        merge_records(&mut records, &mut indexes, batch).unwrap();
        assert_eq!(records["points"].as_array().unwrap().len(), 8000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        merge_records(
            &mut records,
            &mut indexes,
            json!({"points":[{"x":1}, {"x":2}]}),
        )
        .unwrap();
        assert_eq!(records["points"].as_array().unwrap().len(), 8002);
        let error = merge_records(
            &mut records,
            &mut indexes,
            json!({"points":[{"id":"synthetic:point#0", "x":99}]}),
        )
        .unwrap_err();
        assert!(error.contains("different points rows with one id"));
    }

    fn base(ordinal: u64) -> Value {
        json!({"id": "b", "name": "Base Feature 1", "ordinal": ordinal, "outputs": ["body#1"]})
    }

    #[test]
    fn an_extrude_whose_wall_stays_native_is_refused_only_by_its_own_loss() {
        let extrude = |id: &str| {
            json!({"id": id, "name": "Wall", "definition": {"kind": "operation", "value": {
                "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                    "kind": "native", "value": "synthetic:profile#1"}}}}}})
        };
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-wall-thickness-native",
            "Extrude synthetic:feature#5 retains its wall-thickness inputs in the native scope.",
        );
        assert!(
            undecoded_wall(&extrude("synthetic:feature#5"), report.losses())
                .is_some_and(|reason| reason.contains("thin extrude is not supported yet"))
        );
        // Another feature, even one whose id the named one starts with, keeps its mapping.
        assert!(undecoded_wall(&extrude("synthetic:feature#5x"), report.losses()).is_none());
        assert!(undecoded_wall(&extrude("synthetic:feature#6"), report.losses()).is_none());
        // The detail may close the sentence right after the id.
        let mut closed = Report::default();
        closed.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-wall-thickness-native",
            "The wall of Extrude synthetic:feature#7.",
        );
        assert!(undecoded_wall(&extrude("synthetic:feature#7"), closed.losses()).is_some());
        let mut revolve = extrude("synthetic:feature#5");
        revolve["definition"]["value"]["kind"] = json!("revolve");
        assert!(undecoded_wall(&revolve, report.losses()).is_none());
    }

    #[test]
    fn a_fillet_whose_edge_was_ranked_among_several_is_refused_only_by_its_own_loss() {
        let fillet = |id: &str, kind: &str| {
            json!({"id": id, "name": "Fillet 1", "definition": {"kind": "operation",
                "value": {"kind": kind, "value": {}}}})
        };
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/history.fillet-edge-ambiguous",
            "Fillet group 0 of feature synthetic:feature#5: the edge at slot 3 of history state 2 is the best-ranked deleted candidate of 2 candidates.",
        );
        let reason =
            ambiguous_fillet_edge(&fillet("synthetic:feature#5", "fillet"), report.losses());
        assert_eq!(reason.as_deref(), Some(FILLET_EDGE_AMBIGUOUS));
        // The refusal carries its own named loss when it stops the history.
        let mut notes = Report::default();
        super::super::refusal::report(
            &fillet("synthetic:feature#5", "fillet"),
            FILLET_EDGE_AMBIGUOUS,
            &mut notes,
        );
        assert_eq!(
            notes.losses().first().and_then(|loss| loss.code.as_deref()),
            Some("history/fillet-edge-ambiguous")
        );
        // Another feature, even one whose id the named one starts with, keeps its mapping.
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#5x", "fillet"), report.losses())
                .is_none()
        );
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#6", "fillet"), report.losses())
                .is_none()
        );
        assert!(
            ambiguous_fillet_edge(&fillet("synthetic:feature#5", "chamfer"), report.losses())
                .is_none()
        );
        // An edge inferred from the only candidate, or taken from the shared edges, still maps.
        for code in [
            "f3d/history.fillet-edge-inferred",
            "f3d/history.fillet-edge-covering",
        ] {
            let mut single = Report::default();
            single.push_coded(
                Severity::Degraded,
                "source",
                code,
                "Fillet group 0 of feature synthetic:feature#5: the edge at slot 3 of history state 2 is inferred.",
            );
            assert!(ambiguous_fillet_edge(
                &fillet("synthetic:feature#5", "fillet"),
                single.losses()
            )
            .is_none());
        }
    }

    #[test]
    fn an_unnamed_absence_loss_requires_a_single_possible_feature() {
        let feature = json!({"name": "Block", "definition": {"kind": "operation", "value": {
            "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                "kind": "native", "value": "synthetic:profile#1"}}}}}});
        let mut report = Report::default();
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-profile-sketch-absent",
            "Profile sketch absent",
        );
        let model = json!({"features": [feature]});
        assert!(missing_input(
            &feature,
            &Context::testing(&model),
            report.losses()
        ));
        for suppressed in [false, true] {
            let mut other = feature.clone();
            other["name"] = json!("Other");
            other["suppressed"] = json!(suppressed);
            let model = json!({"features": [feature, other]});
            assert!(!missing_input(
                &feature,
                &Context::testing(&model),
                report.losses()
            ));
        }
    }

    #[test]
    fn a_scope_record_loss_belongs_to_the_one_feature_built_from_it() {
        let extrude = |name: &str, record: u32| {
            json!({"name": name, "id": format!("f3d:model:feature#52:f3d%3ADesign/BulkStream.dat7:Extrude2:{record}"),
                "definition": {"kind": "operation", "value": {
                    "kind": "extrude", "value": {"profile": {"kind": "planar", "value": {
                        "kind": "native", "value": "synthetic:profile#1"}}}}}})
        };
        let (first, second) = (extrude("Extrude 1", 900), extrude("Extrude 2", 950));
        let model = json!({"features": [first, second]});
        let ctx = Context::testing(&model);
        let losses = |record: u32| {
            let mut report = Report::default();
            report.push_coded(
                Severity::Degraded,
                "source",
                "f3d/feature.extrude-profile-sketch-absent",
                format!(
                    "xref Panel: 1 Sketch-profile operand of Extrude scope record {record} \
                     name a Sketch that the Design stream does not register; the profile stays native."
                ),
            );
            report
        };
        let named = losses(950);
        assert!(missing_input(&second, &ctx, named.losses()));
        assert!(!missing_input(&first, &ctx, named.losses()));
        let none = losses(7);
        assert!(!missing_input(&first, &ctx, none.losses()));
        assert!(!missing_input(&second, &ctx, none.losses()));
        // A record two features share cannot name one of them.
        let model = json!({"features": [second, extrude("Copy", 950)]});
        let ctx = Context::testing(&model);
        assert!(!missing_input(&second, &ctx, named.losses()));
    }

    #[test]
    fn only_absent_inputs_qualify_for_a_stored_result() {
        let model = json!({"sketches": [{"id": "present"}],
            "sketch_entities": [{"id": "curve", "sketch": "present"}]});
        let ctx = Context::testing(&model);
        let report = Report::default();
        for (reference, absent) in [
            (json!({"kind": "sketch", "value": "missing"}), true),
            (json!({"kind": "sketch", "value": "present"}), false),
            (
                json!({"kind": "unresolved", "value": "synthetic:external:profile#1"}),
                true,
            ),
            (
                json!({"kind": "unresolved", "value": "synthetic:profile#1"}),
                false,
            ),
            (
                json!({"kind": "native", "value": "synthetic:profile#1"}),
                false,
            ),
            (
                json!({"kind": "sketch_selection", "value": {"sketch": "present", "selections": ["opaque"]}}),
                false,
            ),
            (
                json!({"kind": "sketch_curves", "value": {"sketch": "present", "curves": ["curve"]}}),
                false,
            ),
            (
                json!({"kind": "sketch_curves", "value": {"sketch": "present", "curves": ["missing"]}}),
                true,
            ),
        ] {
            for kind in ["extrude", "revolve", "sweep", "loft"] {
                let definition = if kind == "loft" {
                    json!({"sections": [{"kind": "profile", "value": reference}]})
                } else {
                    json!({"profile": reference})
                };
                let feature = json!({"definition": {"kind": "operation", "value": {
                    "kind": kind, "value": definition}}});
                assert_eq!(
                    missing_input(&feature, &ctx, report.losses()),
                    absent,
                    "{feature}"
                );
            }
            let feature = json!({"definition": {"kind": "operation", "value": {
                "kind": "sweep", "value": {"path": reference}}}});
            assert_eq!(
                missing_input(&feature, &ctx, report.losses()),
                absent,
                "{feature}"
            );
        }
    }

    #[test]
    fn a_base_feature_whose_body_a_later_move_changes_is_refused() {
        let definition = json!({"bodies": {"kind": "resolved", "value": {"bodies": ["body#1"]}}});
        let model = json!({"features": [
            base(1),
            {"id": "e", "name": "Extrude 1", "kind": "extrude", "ordinal": 2, "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {"op": "join"}}}, "outputs": ["body#1"], "dependencies": [], "source_properties": {}, "source_content": []},
            {"id": "m", "name": "Move 1", "kind": "move_body", "ordinal": 3, "definition": {"kind": "operation", "value": {"kind": "move_body", "value": {}}}, "outputs": ["body#1"], "dependencies": [], "source_properties": {}, "source_content": []},
        ]});
        let mut ctx = Context::testing(&model);
        let err = map(&base(1), &definition, &mut ctx).unwrap_err();
        assert_eq!(
            err,
            "its body is stored only as the design ends, and the later feature \"Move 1\" changes it; we need a unique stored body from the end of this base feature to replay it, which is not supported yet for this file"
        );
        assert!(ctx.reapplied.is_empty());
    }

    #[test]
    fn a_sketch_retaining_a_body_is_not_a_later_body_change() {
        let model = json!({"features":[base(1), {
            "id":"s", "ordinal":2, "kind":"sketch",
            "definition":{"kind":"operation","value":{"kind":"sketch","value":{}}},
            "outputs":["body#1"]
        }]});
        let ctx = Context::testing(&model);
        assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
    }

    #[test]
    fn an_empty_base_does_not_change_bodies_retained_in_its_state() {
        for empty in [true, false] {
            let bodies = if empty { json!([]) } else { json!(["body#1"]) };
            let model = json!({"features":[base(1),{
                "id":"empty","name":"Base Feature 2","ordinal":2,
                "definition":{"kind":"operation","value":{"kind":"base_feature",
                    "value":{"bodies":{"kind":"resolved","value":{"bodies":bodies}}}}},
                "outputs":["body#1"],"dependencies":[],"source_properties":{},"source_content":[]
            }]});
            let ctx = Context::testing(&model);
            assert_eq!(later_changes(&base(1), &["body#1"], &ctx).is_empty(), empty);
        }
    }

    #[test]
    fn readers_do_not_make_an_unchanged_base_look_modified() {
        let reader = |kind: &str, definition: Value| {
            json!({
                "id": "reader", "name": "Consumer", "ordinal": 2,
                "outputs": ["body#1"], "definition": {"kind": "operation",
                    "value": {"kind": kind, "value": definition}}
            })
        };
        for row in [
            reader("extrude", json!({"op": "new_body"})),
            reader("revolve", json!({"op": "new_body"})),
            reader("sweep", json!({"op": "new_body"})),
            reader("loft", json!({"op": "new_body"})),
            reader(
                "move_body",
                json!({"copies": 1, "bodies": {
                "kind": "resolved", "value": {"bodies": ["body#1"]}}}),
            ),
            reader(
                "move_body",
                json!({"bodies": {
                "kind": "resolved", "value": {"bodies": ["body#2"]}}}),
            ),
        ] {
            let model = json!({"features": [base(1), row]});
            let ctx = Context::testing(&model);
            assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
        }
        // A read before a real change does not hide that later change.
        let model = json!({"features": [base(1),
            reader("extrude", json!({"op": "new_body"})),
            {"id": "move", "name": "Later move", "ordinal": 3,
                "outputs": ["body#1"], "definition": {"kind": "operation",
                    "value": {"kind": "move_body", "value": {}}}}
        ]});
        let ctx = Context::testing(&model);
        let changes = later_changes(&base(1), &["body#1"], &ctx);
        assert_eq!(changes.len(), 1);
        assert_eq!(name(changes[0]), Some("Later move"));
        for definition in [json!({"op": "join"}), json!({"op": "cut"}), json!({})] {
            assert!(!reads_only(&reader("extrude", definition), &["body#1"]));
        }
        for bodies in [
            json!({"kind": "native"}),
            json!({"kind": "resolved", "value": {"bodies": [null]}}),
            json!({"kind": "resolved", "value": {"bodies": []}}),
        ] {
            assert!(!reads_only(
                &reader("move_body", json!({"bodies": bodies})),
                &["body#1"]
            ));
        }
    }

    #[test]
    fn later_joins_and_cuts_re_apply_and_others_do_not() {
        let row = |kind: &str, op: &str| json!({"kind": kind, "definition": {"kind":"operation", "value": {"kind": kind, "value": {"op": op}}}});
        assert!(reapplies(&row("extrude", "join")));
        assert!(reapplies(&row("revolve", "cut")));
        assert!(reapplies(&row("loft", "intersect")));
        assert!(reapplies(
            &json!({"kind": "hole", "definition": {"kind":"operation", "value": {"kind": "hole", "value": {}}}})
        ));
        assert!(!reapplies(&row("extrude", "new_body")));
        assert!(!reapplies(&row("fillet", "")));
        assert!(!reapplies(&row("move_body", "")));
        assert!(!reapplies(&row("delete_face", "")));
        // A suppressed later feature, or one making another body, is not a later change.
        let model = json!({"features": [
            base(1),
            {"id": "s", "name": "Move 2", "ordinal": 3, "outputs": ["body#1"], "suppressed": true},
            {"id": "o", "name": "Extrude 1", "ordinal": 4, "outputs": ["body#2"]},
        ]});
        let ctx = Context::testing(&model);
        assert!(later_changes(&base(1), &["body#1"], &ctx).is_empty());
    }
}
