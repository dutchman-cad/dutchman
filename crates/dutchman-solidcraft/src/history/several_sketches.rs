//! One source sweep over several whole sketches, written as one sweep for each sketch.
use serde_json::{json, Value};

use super::{extrude, name, next_end, operation, operation_enum, operation_kind, revolve, Context};

const MAX_SWEEPS: usize = 256;

/// Internal keys of a feature whose result needs a proof of its own. Those proofs run on the
/// last written feature of a source step only.
const PROOFS: [&str; 4] = [
    extrude::OUTSIDE_RESULT,
    extrude::SHAPE_RESULT,
    extrude::BASE_FACE_RESULT,
    next_end::NEXT_RESULT,
];

/// Maps the row and each of its `additional_sweeps`. The last sweep is returned and keeps the
/// source name; the others go to `ctx.extra`, which is written before it.
pub(super) fn map(
    feature: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    // The end-cap proof compares one profile with the whole final body, so it cannot judge
    // one sketch of several. Without it the replay must confirm the shape.
    let sole = std::mem::replace(&mut ctx.sole_builder, false);
    let built = sweeps(feature, ctx, preceding);
    ctx.sole_builder = sole;
    let mut built = built?;
    let last = built.pop().ok_or("its sweep recipes are missing")?;
    ctx.extra.extend(built);
    Ok(last)
}

fn sweeps(feature: &Value, ctx: &mut Context, preceding: &[Value]) -> Result<Vec<Value>, String> {
    let malformed = "its sweeps of several sketches are malformed";
    let family = operation_kind(feature).ok_or(malformed)?;
    if feature.pointer("/definition/kind").and_then(Value::as_str) != Some("operation") {
        return Err("sweeps of several sketches with a later correction of the result are not supported yet".into());
    }
    let mut first = operation_enum(feature).clone();
    let more = first
        .get_mut("value")
        .and_then(Value::as_object_mut)
        .and_then(|fields| fields.remove("additional_sweeps"))
        .ok_or(malformed)?;
    let more = more.as_array().ok_or(malformed)?;
    if more.is_empty() || more.len() >= MAX_SWEEPS {
        return Err("its number of whole-sketch profiles is not supported yet".into());
    }
    let label = name(feature).unwrap_or("Sweep");
    let earlier_bodies = ctx.builds;
    let mut prefix = preceding.to_vec();
    let mut built: Vec<Value> = Vec::new();
    for (index, recipe) in std::iter::once(&first).chain(more).enumerate() {
        if recipe.get("kind").and_then(Value::as_str) != Some(family) {
            return Err(malformed.into());
        }
        let definition = recipe.get("value").ok_or(malformed)?;
        let mut source = feature.clone();
        *source.pointer_mut("/definition/value").ok_or(malformed)? = recipe.clone();
        let mut sweep = match family {
            "extrude" => extrude::map(&source, definition, ctx, &prefix)?,
            "revolve" => revolve::map(&source, definition, ctx)?,
            _ => return Err(malformed.into()),
        };
        // The first sweep makes the body and the others join it. A join with no target can
        // also take a body that an earlier step made, so then the new body must have a name.
        let made = built
            .first()
            .filter(|row| row.get("operation").and_then(Value::as_str) == Some("new_body"));
        if let Some(made) = made.filter(|_| earlier_bodies) {
            let names = made
                .get("body_names")
                .filter(|_| family == "extrude")
                .ok_or("a new body from several sketches beside earlier bodies is not supported yet: its later sweeps cannot name the body they join")?
                .clone();
            if let Some(fields) = sweep.as_object_mut() {
                fields.insert("targets".to_owned(), names);
            }
        }
        if index < more.len() {
            if PROOFS.iter().any(|key| sweep.get(*key).is_some()) {
                return Err(
                    "an outside or open-profile cut with several sketches is not supported yet"
                        .into(),
                );
            }
            if let Some(fields) = sweep.as_object_mut() {
                fields.insert(
                    "name".to_owned(),
                    json!(format!("{label} (sketch {})", index + 1)),
                );
            }
        }
        prefix.push(sweep.clone());
        built.push(sweep);
    }
    Ok(built)
}

/// Records the names of every sweep in `written`, the features written for `feature`, so that
/// a pattern of the source feature repeats all of them.
pub(super) fn note(feature: &Value, written: &[Value], ctx: &mut Context) {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return;
    };
    let names = written
        .iter()
        .filter(|row| row.get("type").and_then(Value::as_str) != Some("sketch"))
        .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    ctx.pattern_features.insert(id.to_owned(), names);
    ctx.composite_sweeps.insert(id.to_owned());
}

/// Refuses a feature that names a source feature of several sweeps and is not a pattern. It
/// would reach only the last of the sweeps.
pub(super) fn refuse_dependent(feature: &Value, ctx: &Context) -> Result<(), String> {
    if ctx.composite_sweeps.is_empty() || operation_kind(feature) == Some("pattern") {
        return Ok(());
    }
    if names_one(operation(feature), ctx) {
        return Err("a step that uses a feature made from several sketches is not supported yet; only patterns and mirrors of the whole feature are".into());
    }
    Ok(())
}

fn names_one(value: &Value, ctx: &Context) -> bool {
    match value {
        Value::String(text) => ctx.composite_sweeps.contains(text),
        Value::Array(values) => values.iter().any(|value| names_one(value, ctx)),
        Value::Object(fields) => fields.values().any(|value| names_one(value, ctx)),
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn rectangle(sketch: &str, left: f64) -> Vec<Value> {
        let corners = [
            [left, 0.0],
            [left + 2.0, 0.0],
            [left + 2.0, 2.0],
            [left, 2.0],
        ];
        (0..4)
            .map(|k| {
                let ([u, v], [x, y]) = (corners[k], corners[(k + 1) % 4]);
                json!({"id":format!("{sketch}-{k}"),"sketch":sketch,"construction":false,
                    "geometry":{"kind":"line","start":{"u":u,"v":v},"end":{"u":x,"v":y}}})
            })
            .collect()
    }

    fn model() -> Value {
        let row = |id: &str| {
            json!({"id":id,"profiles":[],"placement":{"kind":"resolved","frame":{
                "origin":{"x":0.0,"y":0.0,"z":0.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0},
                "normal":{"x":0.0,"y":0.0,"z":1.0}}}})
        };
        let mut entities = rectangle("a", 0.0);
        entities.extend(rectangle("b", 5.0));
        json!({"sketches":[row("a"),row("b")],"sketch_entities":entities,"features":[]})
    }

    fn context(model: &Value) -> Context<'_> {
        let mut ctx = Context::testing(model);
        let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        for (id, sketch, left) in [(1, "a", 0.0), (2, "b", 5.0)] {
            let (_, mapped) =
                super::super::sketch::synthesized(id, sketch, frame, &rectangle(sketch, left))
                    .unwrap();
            ctx.sketches.insert(sketch.into(), mapped);
        }
        ctx
    }

    fn sweep(ops: [&str; 2]) -> Value {
        let recipe = |sketch: &str, op: &str| {
            json!({"kind":"extrude","value":{
                "profile":{"kind":"planar","value":{"kind":"sketch","value":sketch}},
                "op":op,"solid":true,"start":{"kind":"profile_plane"},
                "direction":{"kind":"profile_normal"},
                "extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":4.0}}}}})
        };
        let mut row = recipe("a", ops[0]);
        row["value"]["additional_sweeps"] = json!([recipe("b", ops[1])]);
        json!({"id":"source","name":"Ribs","ordinal":1,
            "definition":{"kind":"operation","value":row}})
    }

    #[test]
    fn each_sketch_gets_its_own_sweep_and_the_last_keeps_the_name() {
        let model = model();
        let mut ctx = context(&model);
        ctx.sole_builder = true;
        let last = map(&sweep(["new_body", "join"]), &mut ctx, &[]).unwrap();
        assert!(ctx.sole_builder && ctx.profile_unverified);
        assert_eq!(ctx.extra.len(), 1);
        let first = &ctx.extra[0];
        assert_eq!(first["name"], "Ribs (sketch 1)");
        assert_eq!(first["operation"], "new_body");
        assert_eq!(last["name"], "Ribs");
        assert_eq!(last["operation"], "join");
        assert!(last.get("targets").is_none());
        assert_ne!(first["sketch"], last["sketch"]);
        assert_eq!(first["extent"], last["extent"]);
    }

    #[test]
    fn a_new_body_beside_earlier_bodies_needs_a_name() {
        let model = model();
        let mut ctx = context(&model);
        ctx.builds = true;
        let why = map(&sweep(["new_body", "join"]), &mut ctx, &[]).unwrap_err();
        assert!(why.contains("beside earlier bodies"), "{why}");
        // A cut makes no body, so it needs no name.
        let mut ctx = context(&model);
        ctx.builds = true;
        let last = map(&sweep(["cut", "cut"]), &mut ctx, &[]).unwrap();
        assert_eq!(last["operation"], "cut");
        assert_eq!(ctx.extra[0]["operation"], "cut");
    }

    #[test]
    fn only_a_pattern_can_use_the_whole_feature() {
        let model = model();
        let mut ctx = context(&model);
        let written = [
            json!({"type":"sketch","name":"Helper"}),
            json!({"type":"extrude","name":"Ribs (sketch 1)"}),
            json!({"type":"extrude","name":"Ribs"}),
        ];
        note(&json!({"id":"source"}), &written, &mut ctx);
        assert_eq!(ctx.pattern_features["source"], ["Ribs (sketch 1)", "Ribs"]);
        let step = |kind: &str| {
            json!({"definition":{"kind":"operation","value":{"kind":kind,
                "value":{"seeds":[{"kind":"feature","value":"source"}]}}}})
        };
        assert!(refuse_dependent(&step("pattern"), &ctx).is_ok());
        assert!(refuse_dependent(&step("shell"), &ctx)
            .unwrap_err()
            .contains("several sketches"));
    }
}
