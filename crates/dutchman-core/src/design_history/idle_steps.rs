//! The steps of a part that change nothing, as the whole design shows them.
//!
//! The assembly cuts a design into parts. The states of a part leave out the steps of other parts
//! and give a state under the name of the nearest step that stays, without who owns what, and what
//! the reader only assumed is known by the step it was read at. So two equal states of a part
//! prove nothing: what the whole design shows travels with the part.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::CadIr;
use serde_json::Value;

/// Where the part keeps them.
const ATTRIBUTE: &str = "dutchman.idle-steps";

/// The source property of a row that is the Remove of a component and changes no body.
pub(super) const OCCURRENCE_ONLY: &str = "occurrence_only";

/// Whether the projected `row` is marked as a step that changes nothing.
pub(crate) fn is_marked(row: &Value) -> bool {
    [super::CHANGES_NO_BODY, OCCURRENCE_ONLY].iter().any(|key| {
        row.get("source_properties")
            .and_then(|properties| properties.get(*key))
            .and_then(Value::as_str)
            == Some("true")
    })
}

/// Keeps on the part that `steps` change nothing. It keeps none of the design it was cut from.
pub(crate) fn record(ir: &mut CadIr, steps: &BTreeSet<&str>) {
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut(),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(steps),
    ) else {
        return;
    };
    if steps.is_empty() {
        source.attributes.remove(&key);
    } else {
        source.attributes.insert(key, value);
    }
}

/// The steps of the part `ir` that change nothing.
pub(super) fn recorded(ir: &CadIr) -> BTreeSet<String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
}
