//! Counts only, before Dutchman's projection or validation can reject a design.
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, ResourceLimits, View,
};
use cadmpeg_ir::codec::{ContentDigest, DecodeOptions};
use cadmpeg_registry::{forced_input, InputCatalog, ResolvedSource, DETECTION_PREFIX_LEN};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

fn main() {
    // Never print a decoder error or panic payload: it can include source data.
    std::panic::set_hook(Box::new(|_| {}));
    let result = std::panic::catch_unwind(run);
    match result {
        Ok(Ok(value)) => println!("{value}"),
        Ok(Err(_)) => std::process::exit(2),
        Err(_) => std::process::exit(3),
    }
}

fn run() -> Result<Value, Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("provide an input")?;
    let limit = dutchman_core::MAX_INPUT_BYTES;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("input exceeds the byte cap".into());
    }
    let options = DecodeOptions {
        demand: DecodeDemand::at(DecodeDepth::Design),
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: limit,
                ..ResourceLimits::desktop()
            },
        },
        strictness: Default::default(),
    };
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes_at(&bytes, &arena, &options.policy, options.demand)?;
    let catalog = InputCatalog::with_builtins();
    let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(&bytes);
    let forced = forced_input("sldprt")?;
    let ResolvedSource::Native { codec, .. } =
        catalog.resolve_source(&ctx, View::over_retained(prefix), forced)?
    else {
        return Err("no native codec".into());
    };
    let decoded =
        codec.decode_with_context(&ctx, root, &options.strictness, ContentDigest::Record)?;
    ctx.finish_session()?;
    let (ir, _, _) = decoded.into_parts();
    // Arena membership states dimension without relying on a name or native id.
    let mut sketch_kinds: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (rows, kind) in [
        (serde_json::to_value(&ir.design.sketches)?, "2d"),
        (serde_json::to_value(&ir.design.spatial_sketches)?, "3d"),
    ] {
        for sketch in rows.as_array().ok_or("sketch arena is not an array")? {
            if let Some(id) = sketch.get("id").and_then(Value::as_str) {
                sketch_kinds.entry(id.to_owned()).or_default().insert(kind);
            }
        }
    }
    let mut counts = BTreeMap::new();
    let mut total = 0u64;
    for entity in &ir.design.spatial_sketch_entities {
        total += 1;
        let row = serde_json::to_value(entity)?;
        if row.get("construction").and_then(Value::as_bool).is_some() {
            continue;
        }
        let fields: Vec<_> = row
            .as_object()
            .ok_or("entity is not an object")?
            .keys()
            .cloned()
            .collect();
        let mut roles: Vec<_> = row
            .get("roles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|role| {
                role.pointer("/role/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            })
            .collect();
        roles.sort_unstable();
        let owner_kinds = row
            .get("sketch")
            .and_then(Value::as_str)
            .and_then(|id| sketch_kinds.get(id));
        let key = json!({
            "definition_kind": row.pointer("/definition/kind"),
            "form_kind": row.pointer("/definition/value/form/kind"),
            "native_payload": if row.pointer("/definition/value/form/kind").and_then(Value::as_str) == Some("native") {
                row.pointer("/definition/value/form/value").and_then(Value::as_str)
            } else { None },
            "fields": fields,
            "native_options": row.get("native_options").map(|v| value_shape(v, 0)),
            "source_settings": row.get("source_settings").map(|v| value_shape(v, 0)),
            "roles": roles,
            "owning_sketch_kind": owner_kinds,
            "native_ref_type": row.get("native_ref").map(|v| value_shape(v, 0)),
            "construction": if row.get("construction").is_none() { "absent" } else if row.get("construction").is_some_and(Value::is_null) { "null" } else { "non_boolean" },
        }).to_string();
        *counts.entry(key).or_insert(0u64) += 1;
    }
    Ok(json!({"entities":total,"histogram":counts}))
}

/// Retain keys, JSON types and boolean values, never strings, numbers or identities.
/// Recursive shapes expose booleans nested inside typed native operands too.
fn value_shape(value: &Value, depth: usize) -> Value {
    if depth > 16 {
        return json!({"type":"depth_cap"});
    }
    match value {
        Value::Null => json!({"type":"null"}),
        Value::Bool(value) => json!({"type":"boolean","value":value}),
        Value::Number(_) => json!({"type":"number"}),
        Value::String(_) => json!({"type":"string"}),
        Value::Array(values) => {
            let shapes: BTreeSet<_> = values
                .iter()
                .map(|v| value_shape(v, depth + 1).to_string())
                .collect();
            json!({"type":"array","element_shapes":shapes})
        }
        Value::Object(values) => {
            let fields: BTreeMap<_, _> = values
                .iter()
                .map(|(key, value)| (key, value_shape(value, depth + 1)))
                .collect();
            json!({"type":"object","fields":fields})
        }
    }
}
