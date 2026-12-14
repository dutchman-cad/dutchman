//! Count decoded operation fields; native bytes are read only by cadmpeg.
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
use cadmpeg_ir::codec::ContentDigest;
use cadmpeg_registry::{InputCatalog, ResolvedSource};
use serde_json::Value;
use std::collections::BTreeMap;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut counts = BTreeMap::<String, usize>::new();
    for path in std::env::args().skip(1) {
        if std::fs::metadata(&path)?.len() > 512 * 1024 * 1024 {
            return Err("input too large".into());
        }
        let bytes = std::fs::read(&path)?;
        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: ResourceLimits::desktop(),
        };
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)?;
        let catalog = InputCatalog::with_builtins();
        let ResolvedSource::Native { codec, .. } = catalog.resolve_source(&ctx, root, None)? else {
            return Err("native codec missing".into());
        };
        let decoded =
            codec.decode_with_context(&ctx, root, &Default::default(), ContentDigest::Record)?;
        let (ir, _, _) = decoded.into_parts();
        let wire = serde_json::to_value(&ir)?;
        for feature in wire
            .pointer("/design/features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let op = feature
                .pointer("/definition/operation")
                .unwrap_or(&Value::Null);
            if let Some(mode) = op.pointer("/value/mode") {
                *counts.entry(format!("extrusion mode {mode}")).or_default() += 1;
            }
            if op.get("kind").and_then(Value::as_str) == Some("sheet_metal") {
                if let Some(options) = op
                    .pointer("/value/native_options")
                    .and_then(Value::as_object)
                {
                    for (key, value) in options {
                        *counts
                            .entry(format!("sheet native_options {key} {value}"))
                            .or_default() += 1;
                    }
                }
            }
        }
    }
    for (key, count) in counts {
        println!("{count}\t{key}");
    }
    Ok(())
}
