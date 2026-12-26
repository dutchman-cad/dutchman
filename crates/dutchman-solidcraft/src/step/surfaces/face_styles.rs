//! Count face colors in STEP written from this model, independent of surface geometry.
use super::{parse, Step};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct FaceStyles {
    pub faces: usize,
    pub colors: Vec<Value>,
}

/// Items follow the same order as the import names. Unknown styles refuse that item.
/// This is evidence only for our own restatement, never arbitrary source STEP text.
pub(crate) fn face_styles(text: &str) -> Option<Vec<Option<FaceStyles>>> {
    let step = parse(text)?;
    if step
        .records
        .values()
        .any(|r| r.kind().ends_with("STYLED_ITEM") && r.kind() != "STYLED_ITEM")
    {
        return None;
    }
    let mut styles: BTreeMap<u64, Option<Value>> = BTreeMap::new();
    for record in step.records.values().filter(|r| r.kind() == "STYLED_ITEM") {
        let refs = record.refs();
        let target = refs.last()?;
        let color = match refs.as_slice() {
            [style, _] => fill_color(&step, *style),
            _ => None,
        };
        styles
            .entry(*target)
            .and_modify(|value| {
                if value.as_ref() != color.as_ref() {
                    *value = None;
                }
            })
            .or_insert(color);
    }
    Some(
        step.records
            .iter()
            .filter(|(_, r)| r.is_item())
            .map(|(id, _)| {
                let faces = step.faces(*id);
                let mut colors = Vec::new();
                for face in &faces {
                    if let Some(color) = styles.get(face) {
                        colors.push(color.clone()?);
                    }
                }
                Some(FaceStyles {
                    faces: faces.len(),
                    colors,
                })
            })
            .collect(),
    )
}

fn fill_color(step: &Step<'_>, mut id: u64) -> Option<Value> {
    for kind in ["PRESENTATION_STYLE_ASSIGNMENT", "SURFACE_STYLE_USAGE"] {
        let record = step.records.get(&id)?;
        if record.kind() != kind
            || (kind == "SURFACE_STYLE_USAGE"
                && !record.text.starts_with("SURFACE_STYLE_USAGE(.BOTH.,"))
        {
            return None;
        }
        let refs = record.refs();
        let [next] = refs.as_slice() else { return None };
        id = *next;
    }
    let side = step.records.get(&id)?;
    if side.kind() != "SURFACE_SIDE_STYLE" {
        return None;
    }
    let refs = side.refs();
    if refs.is_empty() || refs.len() > 2 {
        return None;
    }
    let mut fill = None;
    let mut rendering = None;
    for id in refs {
        let record = step.records.get(&id)?;
        if record.kind() == "SURFACE_STYLE_FILL_AREA" && fill.is_none() {
            let mut id = id;
            for kind in [
                "SURFACE_STYLE_FILL_AREA",
                "FILL_AREA_STYLE",
                "FILL_AREA_STYLE_COLOUR",
            ] {
                let record = step.records.get(&id)?;
                if record.kind() != kind {
                    return None;
                }
                let refs = record.refs();
                let [next] = refs.as_slice() else { return None };
                id = *next;
            }
            fill = Some(rgb(step, id)?);
        } else if rendering.is_none() {
            let kind = record.kind();
            if ![
                "SURFACE_STYLE_RENDERING",
                "SURFACE_STYLE_RENDERING_WITH_PROPERTIES",
            ]
            .contains(&kind)
                || !record
                    .text
                    .split_once('(')?
                    .1
                    .starts_with(".CONSTANT_SHADING.,")
            {
                return None;
            }
            let refs = record.refs();
            let (color, opacity) = match (kind, refs.as_slice()) {
                ("SURFACE_STYLE_RENDERING", [color]) => (*color, 1.0),
                ("SURFACE_STYLE_RENDERING_WITH_PROPERTIES", [color, transparency]) => {
                    let transparency = step
                        .records
                        .get(transparency)?
                        .text
                        .strip_prefix("SURFACE_STYLE_TRANSPARENT(")?
                        .strip_suffix(')')?;
                    (*color, 1.0 - channel(transparency)?)
                }
                _ => return None,
            };
            let mut color = rgb(step, color)?;
            *color.get_mut("a")? = serde_json::json!(opacity);
            rendering = Some(color);
        } else {
            return None;
        }
    }
    match (fill, rendering) {
        (Some(fill), Some(rendering))
            if ["r", "g", "b"]
                .iter()
                .all(|key| fill.get(key) == rendering.get(key)) =>
        {
            Some(rendering)
        }
        (Some(fill), None) => Some(fill),
        (None, Some(rendering)) => Some(rendering),
        _ => None,
    }
}

fn channel(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn rgb(step: &Step<'_>, id: u64) -> Option<Value> {
    let record = step.records.get(&id)?;
    let args = record.text.strip_prefix("COLOUR_RGB(")?.strip_suffix(')')?;
    let fields = args.rsplitn(4, ',').map(str::trim).collect::<Vec<_>>();
    let [b, g, r, name] = fields.as_slice() else {
        return None;
    };
    if !name.starts_with('\'') || !name.ends_with('\'') {
        return None;
    }
    // Fill alone is opaque; rendering may supply explicit STEP transparency.
    Some(json!({"r":channel(r)?, "g":channel(g)?, "b":channel(b)?, "a":1.0}))
}
