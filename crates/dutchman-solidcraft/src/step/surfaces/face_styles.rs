//! Read face colors from the actual embedded STEP, never from source color guesses.
use super::{parse, Step};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Exact straight boundary segments, grouped by loop. Ambiguous matches are refused.
#[derive(Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct FaceKey {
    pub plane: ([u64; 3], [u64; 3]),
    pub loops: Vec<Vec<Segment>>,
}

/// End vertices and the exact line carrier; endpoints alone do not prove a boundary.
pub(crate) type Segment = ([u64; 3], [u64; 3], [u64; 3], [u64; 3]);

pub(crate) fn coordinate(value: f64) -> Option<u64> {
    value
        .is_finite()
        .then_some(if value == 0.0 { 0 } else { value.to_bits() })
}

/// Face styles per imported shape, in the same item order as the STEP reader.
/// Only uniquely bounded planar faces with a known RGB and transparency style qualify.
/// Other surfaces, additional style components, and ambiguous topology keep their looks.
pub(crate) fn face_styles(text: &str) -> Option<Vec<BTreeMap<FaceKey, Value>>> {
    let step = parse(text)?;
    if step
        .records
        .values()
        .any(|record| record.kind().ends_with("STYLED_ITEM") && record.kind() != "STYLED_ITEM")
    {
        return None;
    }
    let mut budget = 1_000_000usize;
    let mut styles: BTreeMap<u64, Option<Value>> = BTreeMap::new();
    for record in step.records.values().filter(|r| r.kind() == "STYLED_ITEM") {
        let refs = record.refs();
        let Some(target) = refs.last() else { continue };
        let color = match refs.as_slice() {
            [style, _] => fill_color(&step, *style),
            _ => None,
        };
        // Multiple fills must agree; an unknown or conflicting style prevents omission.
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
                let mut found = BTreeMap::new();
                for face in step.faces(*id) {
                    let Some(key) = face_key(&step, face, &mut budget) else {
                        continue;
                    };
                    let color = styles.get(&face).cloned().flatten();
                    found
                        .entry(key)
                        .and_modify(|value| *value = None)
                        .or_insert(color);
                }
                found
                    .into_iter()
                    .filter_map(|(key, color)| Some((key, color?)))
                    .collect()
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
                    .starts_with(".NORMAL_SHADING.,")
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
    let fields = args.split(',').map(str::trim).collect::<Vec<_>>();
    let [name, r, g, b] = fields.as_slice() else {
        return None;
    };
    if *name != "''" {
        return None;
    }
    // Fill alone is opaque; rendering may supply explicit STEP transparency.
    Some(json!({"r":channel(r)?, "g":channel(g)?, "b":channel(b)?, "a":1.0}))
}

fn face_key(step: &Step<'_>, id: u64, budget: &mut usize) -> Option<FaceKey> {
    let face = step.records.get(&id)?;
    let mut refs = face.refs();
    let surface = refs.pop()?;
    if step.records.get(&surface)?.kind() != "PLANE" || refs.is_empty() || refs.len() > 256 {
        return None;
    }
    let plane = step.records.get(&surface)?.refs();
    let [frame] = plane.as_slice() else {
        return None;
    };
    let frame = step.records.get(frame)?;
    if frame.kind() != "AXIS2_PLACEMENT_3D" {
        return None;
    }
    let axes = frame.refs();
    let [origin, normal, _] = axes.as_slice() else {
        return None;
    };
    let plane = (
        triple(step, *origin, "CARTESIAN_POINT")?,
        triple(step, *normal, "DIRECTION")?,
    );
    let mut loops = Vec::new();
    for bound in refs {
        let bound = step.records.get(&bound)?;
        if !["FACE_BOUND", "FACE_OUTER_BOUND"].contains(&bound.kind()) {
            return None;
        }
        let refs = bound.refs();
        let [lp] = refs.as_slice() else { return None };
        let lp = step.records.get(lp)?;
        if lp.kind() != "EDGE_LOOP" {
            return None;
        }
        let edges = lp.refs();
        if !(3..=4096).contains(&edges.len()) {
            return None;
        }
        *budget = budget.checked_sub(edges.len())?;
        let mut segments = Vec::new();
        for edge in edges {
            let edge = step.records.get(&edge)?;
            if edge.kind() != "ORIENTED_EDGE" {
                return None;
            }
            let refs = edge.refs();
            let [edge] = refs.as_slice() else { return None };
            let edge = step.records.get(edge)?;
            if edge.kind() != "EDGE_CURVE" {
                return None;
            }
            let refs = edge.refs();
            let [a, b, curve] = refs.as_slice() else {
                return None;
            };
            let line = step.records.get(curve)?;
            if line.kind() != "LINE" {
                return None;
            }
            let refs = line.refs();
            let [origin, vector] = refs.as_slice() else {
                return None;
            };
            let origin = triple(step, *origin, "CARTESIAN_POINT")?;
            let vector = step.records.get(vector)?;
            // The writer's unit line vector carries its direction without rescaling.
            let args = vector.text.strip_prefix("VECTOR('',")?.strip_suffix(')')?;
            if args.rsplit_once(',')?.1.trim().parse::<f64>().ok()? != 1.0 {
                return None;
            }
            let refs = vector.refs();
            let [direction] = refs.as_slice() else {
                return None;
            };
            let direction = triple(step, *direction, "DIRECTION")?;
            let a = vertex(step, *a)?;
            let b = vertex(step, *b)?;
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

fn vertex(step: &Step<'_>, id: u64) -> Option<[u64; 3]> {
    let row = step.records.get(&id)?;
    if row.kind() != "VERTEX_POINT" {
        return None;
    }
    let refs = row.refs();
    let [point] = refs.as_slice() else {
        return None;
    };
    triple(step, *point, "CARTESIAN_POINT")
}

fn triple(step: &Step<'_>, id: u64, kind: &str) -> Option<[u64; 3]> {
    let row = step.records.get(&id)?;
    if row.kind() != kind {
        return None;
    }
    let args = row
        .text
        .split_once('(')?
        .1
        .strip_prefix("'',(")?
        .strip_suffix("))")?;
    let values = args
        .split(',')
        .map(|v| coordinate(v.trim().parse().ok()?))
        .collect::<Option<Vec<_>>>()?;
    values.try_into().ok()
}
