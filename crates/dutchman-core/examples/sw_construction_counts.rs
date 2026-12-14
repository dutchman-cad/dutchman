//! Counts only, before Dutchman's projection or validation can reject a design.
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, ResourceLimits, View,
};
use cadmpeg_ir::codec::{ContentDigest, DecodeOptions};
use cadmpeg_registry::{forced_input, InputCatalog, ResolvedSource, DETECTION_PREFIX_LEN};
use serde_json::{json, Value};
use std::collections::BTreeMap;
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
        let key = json!({
            "definition_kind": row.pointer("/definition/kind"),
            "form_kind": row.pointer("/definition/value/form/kind"),
            "native_payload": if row.pointer("/definition/value/form/kind").and_then(Value::as_str) == Some("native") {
                row.pointer("/definition/value/form/value").and_then(Value::as_str)
            } else { None },
            "fields": fields,
            "construction": if row.get("construction").is_none() { "absent" } else if row.get("construction").is_some_and(Value::is_null) { "null" } else { "non_boolean" },
        }).to_string();
        *counts.entry(key).or_insert(0u64) += 1;
    }
    Ok(json!({"entities":total,"histogram":counts}))
}
