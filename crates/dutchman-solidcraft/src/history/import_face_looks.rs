//! Omit only face looks proven redundant with an unchanged STEP import.
use super::Context;
use crate::step::{coordinate, FaceKey};
use serde_json::Value;
use std::collections::BTreeMap;

/// Record colors from the exact STEP payload for uniquely matched imported faces.
/// We match complete straight planar boundaries within each named region, not face order,
/// point proximity, or the names SolidCraft might assign. Unknown matches retain their looks.
pub(super) fn record(ctx: &mut Context<'_>, text: &str, names: &[String]) {
    let Some(styles) = crate::step::face_styles(text) else {
        return;
    };
    if styles.len() != names.len() {
        return;
    }
    let mut proven = BTreeMap::new();
    let mut budget = 1_000_000usize;
    for (name, styles) in names.iter().zip(styles) {
        // Aliases can carry another body's look under this same output name.
        let owners = ctx.named_bodies.iter().filter(|(_, n)| n == name).count();
        if owners != 1 {
            continue;
        }
        let Some(region) = ctx
            .imported_regions
            .get(name)
            .and_then(|id| ctx.row("regions", id))
        else {
            continue;
        };
        let body = region
            .get("body")
            .and_then(Value::as_str)
            .and_then(|id| ctx.row("bodies", id));
        if body.is_none_or(|body| {
            body.get("transform").is_some_and(|v| {
                !v.is_null()
                    && v != &serde_json::json!([
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0]
                    ])
            })
        }) {
            continue;
        }
        let Some(shells) = region.get("shells").and_then(Value::as_array) else {
            continue;
        };
        let mut matches = BTreeMap::new();
        for shell in shells.iter().filter_map(Value::as_str) {
            for face in ctx.children("faces", "shell", shell) {
                let Some(key) = source_key(ctx, face, &mut budget) else {
                    continue;
                };
                let id = face.get("id").and_then(Value::as_str);
                matches
                    .entry(key)
                    .and_modify(|value| *value = None)
                    .or_insert(id);
            }
        }
        for (key, id) in matches {
            if let (Some(id), Some(color)) = (id, styles.get(&key)) {
                if let Some(look) = super::extrude::look(color) {
                    proven.insert((name.clone(), id.to_owned()), look);
                }
            }
        }
    }
    ctx.imported_face_looks.extend(proven);
}

/// History imports qualify only when no subsequent feature can alter their topology or looks.
/// An unknown or rebuilt step keeps all entries; final-shape imports are recorded separately.
pub(super) fn record_history(ctx: &mut Context<'_>, features: &[Value]) {
    if features
        .iter()
        .any(|f| f.get("type").and_then(Value::as_str) != Some("import"))
    {
        return;
    }
    for feature in features {
        if let (Some(step), Some(names)) = (
            feature.get("_step").and_then(Value::as_str),
            feature.get("body_names").and_then(Value::as_array),
        ) {
            let Some(names) = names
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            record(ctx, step, &names);
        }
    }
}

/// Whether an entry would repeat the same rounded RGB and opacity already on this STEP face.
/// Body overrides, PBR responses, changed colors, and unproven imports always retain entries.
pub(super) fn already_styled(
    ctx: &Context<'_>,
    body: &str,
    face: &Value,
    look: &Value,
    body_look: Option<&Value>,
) -> bool {
    if body_look.is_some() || ctx.looks.contains_key(body) || look.get("pbr").is_some() {
        return false;
    }
    let Some(id) = face.get("id").and_then(Value::as_str) else {
        return false;
    };
    ctx.imported_face_looks
        .get(&(body.to_owned(), id.to_owned()))
        .is_some_and(|style| {
            style.get("color") == look.get("color") && style.get("opacity") == look.get("opacity")
        })
}

fn source_key(ctx: &Context<'_>, face: &Value, budget: &mut usize) -> Option<FaceKey> {
    let geometry = ctx
        .row("surfaces", face.get("surface")?.as_str()?)?
        .pointer("/geometry/value")?;
    if geometry.get("kind")?.as_str()? != "plane" {
        return None;
    }
    let plane = (
        triple(geometry.get("origin")?)?,
        triple(geometry.get("normal")?)?,
    );
    let loops = face.get("loops")?;
    let ids = match loops
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unclassified")
    {
        "unclassified" => loops.get("loops")?.as_array()?.iter().collect::<Vec<_>>(),
        "classified" => std::iter::once(loops.get("outer")?)
            .chain(loops.get("inner")?.as_array()?.iter())
            .collect(),
        _ => return None,
    };
    if ids.is_empty() || ids.len() > 256 {
        return None;
    }
    let mut loops = Vec::new();
    for id in ids {
        let boundary = ctx
            .row("loops", id.as_str()?)?
            .pointer("/boundary/coedges")?
            .as_array()?;
        if !(3..=4096).contains(&boundary.len()) {
            return None;
        }
        *budget = budget.checked_sub(boundary.len())?;
        let mut segments = Vec::new();
        for coedge in boundary {
            let edge = ctx
                .row("coedges", coedge.as_str()?)?
                .get("edge")?
                .as_str()?;
            let edge = ctx.row("edges", edge)?;
            let curve = ctx.row("curves", edge.pointer("/carrier/curve")?.as_str()?)?;
            if curve.pointer("/geometry/value/kind")?.as_str()? != "line" {
                return None;
            }
            let line = curve.pointer("/geometry/value")?;
            let origin = triple(line.get("origin")?)?;
            let direction = triple(line.get("direction")?)?;
            let point = |key| {
                let vertex = ctx.row("vertices", edge.get("ends")?.get(key)?.as_str()?)?;
                let point = ctx
                    .row("points", vertex.get("point")?.as_str()?)?
                    .get("position")?;
                Some([
                    coordinate(point.get("x")?.as_f64()?)?,
                    coordinate(point.get("y")?.as_f64()?)?,
                    coordinate(point.get("z")?.as_f64()?)?,
                ])
            };
            let a = point("start")?;
            let b = point("end")?;
            segments.push(if a <= b {
                (a, b, origin, direction)
            } else {
                (b, a, origin, direction)
            });
        }
        segments.sort_unstable();
        loops.push(segments);
    }
    loops.sort_unstable();
    Some(FaceKey { plane, loops })
}

fn triple(value: &Value) -> Option<[u64; 3]> {
    Some([
        coordinate(value.get("x")?.as_f64()?)?,
        coordinate(value.get("y")?.as_f64()?)?,
        coordinate(value.get("z")?.as_f64()?)?,
    ])
}

#[cfg(test)]
mod tests;
