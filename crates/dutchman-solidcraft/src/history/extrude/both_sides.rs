//! An intersection that runs to both sides of its sketch where one SolidCraft extrude cannot
//! hold both ends.
//!
//! Two intersections in a row would keep only what both sweeps share, which is the sketch plane.
//! So the two sweeps first make one body of their own: a new body, and a join to it. A Combine
//! then intersects each target with that body, and the last one uses it up. All of these steps
//! belong to the one source feature.

use serde_json::{json, Value};

use super::super::{blend, name, operation_kind, Context};
use super::{
    boolean_targets, cuts_a_region, named_step_targets, one_sided_halves, prove_next_extra,
    result_only, share_profile, stored_targets, BASE_FACE_LENGTH, CURVED_OFFSET_RESULT,
    RESULT_SAMPLES, SHAPE_RESULT, SPLIT_RESULT,
};

/// Names the body a half makes, or joins, in place of a body of the source. Never written.
pub(super) const TOOL_BODY: &str = "_tool_body";

const NEWER: &str = "a two-sided intersection whose ends one extrude cannot hold needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable";
const NOTHING_BEFORE: &str =
    "a two-sided intersection is not supported yet here: no step before it makes a body to intersect";
const UNPROVEN: &str = "a two-sided intersection is not supported yet here: the file does not prove which of the bodies before it are intersected";
const MALFORMED: &str = "its extrude definition is malformed";

pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    if !crate::VersionGate::TwoSidedIntersection.supported(ctx.target_version) {
        return Err(NEWER.to_owned());
    }
    refuse_unproven_forms(definition)?;
    let targets = targets(feature, definition, ctx)?;
    let (mut first, mut second) = one_sided_halves(definition)?;
    let label = name(feature).unwrap_or("Extrude").to_owned();
    let tool = tool_name(&label, ctx);
    for (half, op) in [(&mut first, "new_body"), (&mut second, "join")] {
        let fields = half.as_object_mut().ok_or(MALFORMED)?;
        fields.insert("op".to_owned(), json!(op));
        // The source's targets are those of the intersection, not of the sweeps.
        fields.remove("targets");
        fields.remove("scoped_targets");
        fields.insert("every_input_body".to_owned(), json!(true));
    }
    first
        .as_object_mut()
        .ok_or(MALFORMED)?
        .insert(TOOL_BODY.to_owned(), json!(tool));

    // The tool is no body of the source: no check of a body the source stores applies to it, and
    // a later step cannot name its end faces.
    let sole = std::mem::replace(&mut ctx.sole_builder, false);
    let exact = ctx.profile_exact;
    let swept = sweeps(feature, &first, &second, ctx, preceding);
    ctx.sole_builder = sole;
    ctx.profile_exact = exact;
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.swept.remove(id);
    }
    let Sweeps {
        first: mut a,
        second: mut b,
        middle,
        proofs,
    } = swept?;
    share_profile(&a, &mut b, ctx);
    let marks = Marks::take([&mut a, &mut b]);
    for (half, side) in [(&mut a, "first side"), (&mut b, "second side")] {
        let fields = half.as_object_mut().ok_or(MALFORMED)?;
        fields.insert("name".to_owned(), json!(format!("{label} ({side})")));
    }
    b.as_object_mut()
        .ok_or(MALFORMED)?
        .insert("targets".to_owned(), json!([tool]));
    // Each end is found on the bodies before its own sweep. Before the last step the tool's own
    // end faces lie on the faces they were found by.
    prove_next_extra(ctx, proofs.start..middle);
    ctx.extra.push(a);
    prove_next_extra(ctx, middle..proofs.end);
    ctx.extra.push(b);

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
            "a two-sided intersection with an open profile or with everything outside its profile is not supported yet"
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
            "a two-sided intersection of a body face, with an end that is not a set distance, is not supported yet"
                .to_owned(),
        );
    }
    let to_next = ["first", "second"].iter().any(|side| {
        definition
            .pointer(&format!("/extent/{side}/termination/kind"))
            .and_then(Value::as_str)
            == Some("through_next")
    });
    if to_next {
        return Err(
            "a two-sided intersection that ends at the next face is not supported yet".to_owned(),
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

/// The two sweeps, and where their proofs lie in `Context::blends`.
struct Sweeps {
    first: Value,
    second: Value,
    /// Where the proofs of the second sweep begin.
    middle: usize,
    proofs: std::ops::Range<usize>,
}

fn sweeps(
    feature: &Value,
    first: &Value,
    second: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Sweeps, String> {
    let start = ctx.blends.len();
    let walls = ctx.terminal_faces.len();
    let first = super::map(feature, first, ctx, preceding)?;
    queue_walls(ctx, walls);
    let middle = ctx.blends.len();
    let second = super::map(feature, second, ctx, preceding)?;
    queue_walls(ctx, walls);
    Ok(Sweeps {
        first,
        second,
        middle,
        proofs: start..ctx.blends.len(),
    })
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
struct Marks {
    shape: bool,
    curved_offset: Option<Value>,
    samples: Option<Value>,
}

impl Marks {
    fn take(halves: [&mut Value; 2]) -> Self {
        let mut marks = Marks {
            shape: false,
            curved_offset: None,
            samples: None,
        };
        for fields in halves.into_iter().filter_map(Value::as_object_mut) {
            fields.remove(BASE_FACE_LENGTH);
            marks.shape |= fields.remove(SHAPE_RESULT).is_some();
            marks.curved_offset = fields.remove(CURVED_OFFSET_RESULT).or(marks.curved_offset);
            marks.samples = fields.remove(RESULT_SAMPLES).or(marks.samples);
        }
        marks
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
