//! The planes, sketches and bodies of other components that a part's steps use and that could not
//! be brought into the part, each with why.
//!
//! The assembly cuts a design into parts before their histories are read, so the reason has to
//! travel with the part for the step that stops to be able to name it.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::CadIr;

/// Where the part keeps them.
const ATTRIBUTE: &str = "dutchman.left-out-references";

/// Keeps on the part why each of `reasons`, by id, isn't in it.
pub(crate) fn record(ir: &mut CadIr, reasons: &BTreeMap<String, String>) {
    if reasons.is_empty() {
        return;
    }
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut(),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(reasons),
    ) else {
        return;
    };
    source.attributes.insert(key, value);
}

/// Why each plane, sketch or body left out of `ir` isn't in it, by id.
pub(super) fn reasons(ir: &CadIr) -> BTreeMap<String, String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
}
