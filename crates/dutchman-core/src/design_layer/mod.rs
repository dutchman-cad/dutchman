//! Private, additive Fusion design reader. The legacy geometry reader remains authoritative.
#![allow(dead_code)]

mod design_history;
mod input_edges;
mod ir_read;
mod ir_wire;
mod joints;

use crate::{Error, Format, Report};
use std::sync::OnceLock;

pub(crate) fn enabled(format: Format) -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    matches!(format, Format::FusionArchive | Format::FusionMultiDocument)
        && *ENABLED.get_or_init(|| std::env::var("DUTCHMAN_DESIGN_LAYER").as_deref() == Ok("1"))
}

/// Decode with the upstream design reader, then transfer only projected history through
/// JSON. Types from the two cadmpeg sources never cross the boundary directly.
pub(crate) fn read(
    format: Format,
    bytes: &[u8],
    ir: &mut cadmpeg_ir::CadIr,
    report: &mut Report,
) -> Result<(), Error> {
    use cadmpeg_core_design::decode::{
        DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, View,
    };
    use cadmpeg_ir_design::codec::DecodeOptions;
    use cadmpeg_registry_design::{forced_input, InputCatalog, ResolvedSource};

    let codec_id = format.codec_id().ok_or(Error::NotSupportedYet { format })?;
    let catalog = InputCatalog::with_builtins();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_input_bytes = crate::MAX_INPUT_BYTES;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
        .map_err(|error| Error::Decode(error.to_string()))?;
    let forced = forced_input(codec_id).map_err(|error| Error::Decode(error.to_string()))?;
    let resolved = catalog
        .resolve_source(&ctx, View::over_retained(bytes), forced)
        .map_err(|error| Error::Decode(error.to_string()))?;
    ctx.finish_session()
        .map_err(|error| Error::Decode(error.to_string()))?;
    let ResolvedSource::Native { codec, .. } = resolved else {
        return Err(Error::Decode(
            "Fusion design-layer reader is not available".into(),
        ));
    };
    let options = DecodeOptions {
        depth: DecodeDepth::Design,
        policy,
        strictness: Default::default(),
    };
    let decoded = codec
        .decode(&mut std::io::Cursor::new(bytes), &options)
        .map_err(|error| Error::Decode(format!("cannot read Fusion design history: {error}")))?;
    let (design, _, _) = decoded.into_parts();
    let Some((rows, _)) = design_history::project(&design, report) else {
        return Err(Error::Decode(
            "Fusion design history is not supported yet by the design-layer reader".into(),
        ));
    };
    let mut document = crate::ir_wire::to_value(ir)
        .map_err(|error| Error::Decode(format!("cannot prepare Fusion history: {error}")))?;
    if let (Some(model), Some(rows)) = (
        document
            .get_mut("model")
            .and_then(serde_json::Value::as_object_mut),
        rows.as_object(),
    ) {
        model.extend(rows.clone());
    }
    *ir = crate::ir_wire::from_value(document).map_err(|error| {
        Error::Decode(format!(
            "Fusion design history is not supported yet: {error}"
        ))
    })?;
    Ok(())
}
