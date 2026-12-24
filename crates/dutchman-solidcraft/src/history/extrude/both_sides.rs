//! An intersection that takes more than one SolidCraft extrude: one that runs to both sides of its
//! sketch with ends that one extrude cannot hold, or one with several sketches as its profile.
//!
//! Two intersections in a row would keep only what both sweeps share, which for two sides is the
//! sketch plane. So the sweeps first make one body of their own: a new body, and joins to it. A
//! Combine then intersects each target with that body, and the last one uses it up. All of these
//! steps belong to the one source feature.

use serde_json::{json, Value};

use super::super::{blend, name, operation_kind, Context};
use super::{
    boolean_targets, cuts_a_region, named_step_targets, one_sided_halves, prove_next_extra,
    result_only, share_profile, stored_targets, BASE_FACE_LENGTH, CURVED_OFFSET_RESULT,
    RESULT_SAMPLES, SHAPE_RESULT, SPLIT_RESULT,
};

/// Names the body a half makes, or joins, in place of a body of the source. Never written.
pub(super) const TOOL_BODY: &str = "_tool_body";

const NEWER: &str = "an intersection to both sides, or of several sketches, whose sweeps one extrude cannot hold needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable";
const NOTHING_BEFORE: &str =
    "an intersection of several sweeps is not supported yet here: no step before it makes a body to intersect";
const UNPROVEN: &str = "an intersection of several sweeps is not supported yet here: the file does not prove which of the bodies before it are intersected";
const MALFORMED: &str = "its extrude definition is malformed";

pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let targets = admitted(feature, definition, ctx)?;
    let (first, second) = one_sided_halves(definition)?;
    let part = |definition: Value, title: &str| Part {
        source: feature.clone(),
        definition,
        title: title.to_owned(),
    };
    let parts = [part(first, "first side"), part(second, "second side")];
    build(feature, &parts, true, &targets, ctx, preceding)
}

/// Maps an intersection whose profile is several whole sketches: `recipes` holds the extrude
/// recipe of each. The bodies keep what lies in any of the sweeps, so one intersection after the
/// other would be wrong here too.
pub(in crate::history) fn several(
    feature: &Value,
    recipes: &[Value],
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let mut parts = Vec::with_capacity(recipes.len());
    for (index, recipe) in recipes.iter().enumerate() {
        let definition = recipe.get("value").ok_or(MALFORMED)?;
        refuse_unproven_forms(definition)?;
        if definition.get("op").and_then(Value::as_str) != Some("intersect") {
            return Err(MALFORMED.to_owned());
        }
        let mut source = feature.clone();
        *source.pointer_mut("/definition/value").ok_or(MALFORMED)? = recipe.clone();
        parts.push(Part {
            source,
            definition: definition.clone(),
            title: format!("sketch {}", index.saturating_add(1)),
        });
    }
    let first = parts.first().ok_or(MALFORMED)?;
    let targets = admitted(feature, &first.definition, ctx)?;
    build(feature, &parts, false, &targets, ctx, preceding)
}

/// The names of the target bodies, when the target release and the form are supported.
fn admitted(feature: &Value, definition: &Value, ctx: &Context) -> Result<Vec<String>, String> {
    if !crate::VersionGate::TwoSidedIntersection.supported(ctx.target_version) {
        return Err(NEWER.to_owned());
    }
    refuse_unproven_forms(definition)?;
    targets(feature, definition, ctx)
}

/// One of the sweeps that make the tool.
struct Part {
    /// The source feature, with the recipe of this sweep as its operation.
    source: Value,
    definition: Value,
    /// What tells its step from the others, in its name.
    title: String,
}

/// Writes the sweeps `parts` as one tool body, and an intersection of each target with it. The
/// last step is returned; the others go to `ctx.extra`. `one_sketch` says that all parts sweep
/// the same profile.
fn build(
    feature: &Value,
    parts: &[Part],
    one_sketch: bool,
    targets: &[String],
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let label = name(feature).unwrap_or("Extrude").to_owned();
    let tool = tool_name(&label, ctx);
    // The tool is no body of the source: no check of a body the source stores applies to it, and
    // a later step cannot name its end faces.
    let sole = std::mem::replace(&mut ctx.sole_builder, false);
    let exact = ctx.profile_exact;
    let swept = sweep_tool(parts, one_sketch, (&label, &tool), ctx, preceding);
    ctx.sole_builder = sole;
    ctx.profile_exact = exact;
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.swept.remove(id);
    }
    let marks = swept?;

    let (last, others) = targets.split_last().ok_or(UNPROVEN)?;
    for (index, target) in others.iter().enumerate() {
        let title = format!("{label} (body {})", index.saturating_add(1));
        let step = intersection(ctx, Some(title), &label, target, &tool, true);
        ctx.extra.push(step);
    }
    let title = name(feature).map(str::to_owned);
    let mut out = intersection(ctx, title, &label, last, &tool, false);
    marks.put(&mut out, ctx);
    Ok(out)
}

/// Writes the sweeps to `ctx.extra`: the first makes the body `tool`, the others join it.
fn sweep_tool(
    parts: &[Part],
    one_sketch: bool,
    (label, tool): (&str, &str),
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Marks, String> {
    let mut marks = Marks::default();
    let mut drawn: Option<Value> = None;
    for (index, part) in parts.iter().enumerate() {
        let title = &part.title;
        let mut definition = part.definition.clone();
        let fields = definition.as_object_mut().ok_or(MALFORMED)?;
        let op = if index == 0 { "new_body" } else { "join" };
        fields.insert("op".to_owned(), json!(op));
        fields.insert(TOOL_BODY.to_owned(), json!(tool));
        // The source's targets are those of the intersection, not of the sweeps.
        fields.remove("targets");
        fields.remove("scoped_targets");
        fields.insert("every_input_body".to_owned(), json!(true));

        let rows = ctx.extra.len();
        let proofs = ctx.blends.len();
        let walls = ctx.terminal_faces.len();
        let mut sweep = super::map(&part.source, &definition, ctx, preceding)?;
        // One sketch swept to both sides may itself take two extrudes.
        for half in ctx.extra.iter_mut().skip(rows) {
            if half.get("type").and_then(Value::as_str) == Some("extrude") {
                marks.take(half);
                into_tool(half, tool);
                if let Some(fields) = half.as_object_mut() {
                    let name = format!("{label} ({title}, first side)");
                    fields.insert("name".to_owned(), json!(name));
                }
            }
        }
        if let Some(first) = drawn.as_ref().filter(|_| one_sketch) {
            share_profile(first, &mut sweep, ctx);
        }
        marks.take(&mut sweep);
        into_tool(&mut sweep, tool);
        sweep
            .as_object_mut()
            .ok_or(MALFORMED)?
            .insert("name".to_owned(), json!(format!("{label} ({title})")));
        // Each end is found on the bodies before its own sweep. Before the last step the tool's
        // own end faces lie on the faces they were found by.
        queue_walls(ctx, walls);
        let proofs = proofs..ctx.blends.len();
        prove_next_extra(ctx, proofs);
        drawn.get_or_insert_with(|| sweep.clone());
        ctx.extra.push(sweep);
    }
    Ok(marks)
}

/// Makes a sweep that joins a body join the tool, and no other body it meets.
fn into_tool(sweep: &mut Value, tool: &str) {
    if sweep.get("operation").and_then(Value::as_str) != Some("join") {
        return;
    }
    if let Some(fields) = sweep.as_object_mut() {
        fields.insert("targets".to_owned(), json!([tool]));
    }
}

/// Whether the step written as `name` for the source feature `id` is the last step of such an
/// intersection. A copy of it would have no body of its own to use up.
pub(in crate::history) fn makes_own_tool(
    id: &str,
    name: &str,
    ctx: &Context,
    preceding: &[Value],
) -> bool {
    ctx.row("features", id)
        .is_some_and(|row| operation_kind(row) == Some("extrude"))
        && preceding.iter().any(|row| {
            row.get("name").and_then(Value::as_str) == Some(name)
                && row.get("type").and_then(Value::as_str) == Some("combine")
        })
}

/// The forms whose own proofs expect the extrude itself to be the last step.
fn refuse_unproven_forms(definition: &Value) -> Result<(), String> {
    if cuts_a_region(definition) {
        return Err(
            "an intersection of several sweeps with an open profile or with everything outside its profile is not supported yet"
                .to_owned(),
        );
    }
    let profile = definition
        .get("profile")
        .map(super::super::profile::planar)
        .and_then(|profile| profile.get("kind"))
        .and_then(Value::as_str);
    if matches!(profile, Some("historical_faces" | "carrier_face")) {
        return Err(
            "an intersection of several sweeps of a body face is not supported yet"
                .to_owned(),
        );
    }
    let to_next = ["side", "first", "second"].iter().any(|side| {
        definition
            .pointer(&format!("/extent/{side}/termination/kind"))
            .and_then(Value::as_str)
            == Some("through_next")
    });
    if to_next {
        return Err(
            "an intersection of several sweeps is not supported yet when it ends at the next face"
                .to_owned(),
        );
    }
    Ok(())
}

/// The names of exactly the bodies the source intersects. Bodies it leaves out must stay whole,
/// so a list that is not proven is an error.
fn targets(feature: &Value, definition: &Value, ctx: &Context) -> Result<Vec<String>, String> {
    if !ctx.builds {
        return Err(NOTHING_BEFORE.to_owned());
    }
    let named = match named_step_targets(feature, definition, ctx, "intersect")? {
        Some(names) => names,
        None => stated_or_only(feature, definition, ctx)?,
    };
    let distinct: std::collections::BTreeSet<_> = named.iter().collect();
    if named.is_empty() || distinct.len() != named.len() {
        return Err(UNPROVEN.to_owned());
    }
    Ok(named)
}

fn stated_or_only(
    feature: &Value,
    definition: &Value,
    ctx: &Context,
) -> Result<Vec<String>, String> {
    let stored = stored_targets(feature, ctx);
    if let Ok(Some(names)) = stored {
        return Ok(names);
    }
    let projected = boolean_targets(feature, definition, ctx);
    if let Ok(Some(names)) = projected {
        return Ok(names);
    }
    let live = live_bodies(ctx);
    // The source says that it takes every body, so the names it states need no reading.
    if definition.get("every_input_body").and_then(Value::as_bool) == Some(true) {
        return live.ok_or_else(|| UNPROVEN.to_owned());
    }
    // A stated list that does not resolve is never replaced by a guess.
    stored
        .and(projected)
        .map_err(|why| format!("{UNPROVEN}: {why}"))?;
    match live {
        Some(names) if names.len() == 1 || takes_every_body(feature, ctx) => Ok(names),
        _ => Err(UNPROVEN.to_owned()),
    }
}

/// Whether the design record of `feature` states that its Boolean takes all bodies.
fn takes_every_body(feature: &Value, ctx: &Context) -> bool {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return false;
    };
    let mut records = ctx
        .design
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|record| record.get("id").and_then(Value::as_str) == Some(id));
    let (Some(record), None) = (records.next(), records.next()) else {
        return false;
    };
    record
        .pointer("/definition/operation/value/output/boolean/targets/kind")
        .and_then(Value::as_str)
        == Some("all")
}

/// The names of the bodies before the step, each once. `None` when a step made one that has no
/// known name, or a surface, which has no inside to intersect.
fn live_bodies(ctx: &Context) -> Option<Vec<String>> {
    if ctx.unnamed() || !ctx.surface_bodies.is_empty() {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for name in ctx
        .named_bodies
        .iter()
        .map(|(_, name)| name)
        .chain(ctx.generated_bodies.iter().map(|(_, name)| name))
    {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    (!names.is_empty()).then_some(names)
}

/// A name for the tool that no body of the history or of the finished model has.
fn tool_name(label: &str, ctx: &Context) -> String {
    let base = format!("{label} tool");
    let finished: std::collections::BTreeSet<&str> = ctx
        .arena("bodies")
        .iter()
        .filter_map(|body| body.get("name").and_then(Value::as_str))
        .collect();
    let taken = |name: &str| ctx.body_name_taken(name) || finished.contains(name);
    if !taken(&base) {
        return base;
    }
    (2_u64..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken(name))
        .unwrap_or(base)
}

/// Queues the end face proofs from `from` on now. Left alone, they would all go to the last step.
fn queue_walls(ctx: &mut Context, from: usize) {
    let walls = ctx.terminal_faces.split_off(from);
    ctx.blends
        .extend(walls.into_iter().map(|proof| blend::Pending {
            face: Some(proof),
            ..result_only()
        }));
}

/// What the sweeps leave to check on the result. The source stores one only after the whole
/// feature, so the last step carries it.
#[derive(Default)]
struct Marks {
    shape: bool,
    curved_offset: Option<Value>,
    samples: Option<Value>,
}

impl Marks {
    /// Moves the marks of `sweep` here.
    fn take(&mut self, sweep: &mut Value) {
        let Some(fields) = sweep.as_object_mut() else {
            return;
        };
        fields.remove(BASE_FACE_LENGTH);
        self.shape |= fields.remove(SHAPE_RESULT).is_some();
        self.curved_offset = fields
            .remove(CURVED_OFFSET_RESULT)
            .or(self.curved_offset.take());
        self.samples = fields.remove(RESULT_SAMPLES).or(self.samples.take());
    }

    fn put(self, step: &mut Value, ctx: &mut Context) {
        let Some(fields) = step.as_object_mut() else {
            return;
        };
        if let Some(samples) = self.samples {
            fields.insert(RESULT_SAMPLES.to_owned(), samples);
        }
        if let Some(kind) = self.curved_offset {
            fields.insert(SHAPE_RESULT.to_owned(), json!(true));
            fields.insert(CURVED_OFFSET_RESULT.to_owned(), kind);
        } else if self.shape {
            fields.insert(SHAPE_RESULT.to_owned(), json!(true));
            fields.insert(SPLIT_RESULT.to_owned(), json!(true));
        } else {
            return;
        }
        ctx.blends.push(result_only());
    }
}

/// The step that keeps what `target` shares with the tool.
fn intersection(
    ctx: &mut Context,
    title: Option<String>,
    label: &str,
    target: &str,
    tool: &str,
    keep_tool: bool,
) -> Value {
    let id = ctx.id();
    json!({
        "id": id,
        "name": title.unwrap_or_else(|| format!("{label}{id}")),
        "type": "combine",
        "suppressed": false,
        "target": target,
        "tools": [tool],
        "operation": "intersect",
        "keep_tools": keep_tool,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
