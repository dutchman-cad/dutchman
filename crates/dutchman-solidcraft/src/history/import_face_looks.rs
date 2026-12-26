//! Omit a body's face looks only when its unchanged restatement carries them all.
use super::Context;
use crate::step::FaceStyles;
use serde_json::Value;
use std::collections::BTreeSet;

/// Only callers that wrote STEP from this model may record this evidence. Source STEP
/// goes through `history::imported`, which bypasses it. Face order is never assumed.
pub(super) fn record(ctx: &mut Context<'_>, text: &str, names: &[String]) {
    let Some(styles) = crate::step::face_styles(text).filter(|s| s.len() == names.len()) else {
        return;
    };
    for (name, styles) in names.iter().zip(styles) {
        // Aliases can carry another body's look under this same output name.
        if ctx.named_bodies.iter().filter(|(_, n)| n == name).count() == 1 {
            if let Some(styles) = styles {
                ctx.imported_face_looks.insert(name.clone(), styles);
            }
        }
    }
}

/// A move names every body it can touch. Other operations may use implicit targets
/// or consume neighbors, so they block all preceding imports until audited separately.
pub(super) fn record_history(ctx: &mut Context<'_>, features: &[Value]) {
    let mut touched = BTreeSet::new();
    for feature in features.iter().rev() {
        match feature.get("type").and_then(Value::as_str) {
            Some("import") => {
                let (Some(step), Some(names)) = (
                    feature.get("_step").and_then(Value::as_str),
                    feature.get("body_names").and_then(Value::as_array),
                ) else {
                    continue;
                };
                let Some(names) = names
                    .iter()
                    .map(|v| v.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                record(ctx, step, &names);
                ctx.imported_face_looks
                    .retain(|name, _| !touched.contains(name));
            }
            Some("move") => {
                let Some(bodies) = feature
                    .get("bodies")
                    .and_then(Value::as_array)
                    .filter(|b| !b.is_empty())
                    .and_then(|b| {
                        b.iter()
                            .map(|v| v.as_str().map(str::to_owned))
                            .collect::<Option<Vec<_>>>()
                    })
                else {
                    break;
                };
                touched.extend(bodies);
            }
            _ => break,
        }
    }
}

/// Compare complete per-body counts after resolving the same appearances as `faces::looks`.
/// Matching histograms are sufficient only because our writer styles those same model faces.
/// Any different color, opacity, body look, or extra response keeps the entire body's entries.
pub(super) fn already_styled(
    ctx: &Context<'_>,
    body: &str,
    painted: &[Option<Value>],
    body_look: Option<&Value>,
) -> bool {
    if body_look.is_some() || ctx.looks.contains_key(body) {
        return false;
    }
    let Some(FaceStyles { faces, colors }) = ctx.imported_face_looks.get(body) else {
        return false;
    };
    if *faces != painted.len() {
        return false;
    }
    let keys = |looks: Vec<&Value>| -> Option<Vec<String>> {
        let mut keys = looks
            .iter()
            .map(|look| {
                if look
                    .as_object()?
                    .keys()
                    .any(|key| !["name", "color", "opacity"].contains(&key.as_str()))
                {
                    return None;
                }
                Some(serde_json::json!([look.get("color")?, look.get("opacity")?]).to_string())
            })
            .collect::<Option<Vec<_>>>()?;
        keys.sort_unstable();
        Some(keys)
    };
    let written = colors
        .iter()
        .map(super::extrude::look)
        .collect::<Option<Vec<_>>>();
    written
        .and_then(|written| keys(written.iter().collect()))
        .is_some_and(|written| {
            keys(painted.iter().filter_map(Option::as_ref).collect()).as_ref() == Some(&written)
        })
}

#[cfg(test)]
mod tests;
