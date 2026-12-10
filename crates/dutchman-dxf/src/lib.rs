//! DXF pages from the neutral drawing arena. Native formats are decoded by cadmpeg.

pub mod entities;

use std::collections::BTreeMap;

use dutchman_core::{Error, Model, Report};

/// One encoded drawing page and its own mapping report.
pub struct Page {
    pub name: String,
    pub bytes: Vec<u8>,
    pub report: Report,
    pub entities_per_layer: BTreeMap<String, usize>,
    pub dimension_representation: &'static str,
}

/// Filename-safe source object name; suffixes are assigned by the caller on collisions.
pub fn safe_name(name: &str) -> String {
    let result: String = name
        .chars()
        .take(100)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if result.is_empty() {
        "Page".into()
    } else {
        result
    }
}

/// Map selected pages. Drawings are not read through the design layer yet, so no page is
/// written; the refusal says so.
pub fn pages(
    _model: &Model,
    _selected: Option<&str>,
    _report: &mut Report,
) -> Result<Vec<Page>, Error> {
    Err(Error::Encode(
        "drawings are not read through the design layer yet, so no DXF page can be written".into(),
    ))
}
