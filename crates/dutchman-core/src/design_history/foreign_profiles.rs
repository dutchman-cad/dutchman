//! The profile faces of other components, in the coordinates of the part whose steps sweep them.
//!
//! The assembly cuts a design into parts before their histories are read, and a part doesn't hold
//! the bodies of the others. So the outlines travel with it, each in a row of its own that names
//! its step.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::kind;
use crate::placement::{compose, Placement3x4, IDENTITY};

/// Where the part keeps them.
const ATTRIBUTE: &str = "dutchman.foreign-profiles";

/// The key by which a row names the step that sweeps its faces.
pub(super) const PROFILE_OF: &str = "profile_of";

/// How far an edge of an outline may be from the one the step left there, in mm.
const NEAR: f64 = 1e-3;

/// How far the outward sides of the faces of one profile may differ.
const ALONG: f64 = 1.0 - 1e-9;

/// The flat faces `held`, moved by `by`, as an input of `feature`. `None` when one of them isn't
/// flat, has an edge that can't be read, or faces another way than the first.
pub(crate) fn row(held: &Topology, by: &Placement3x4, feature: &str) -> Option<Value> {
    let mut held = held.clone();
    let mut outward: Option<[f64; 3]> = None;
    let bodies = super::states::faces_bodies(&held);
    for face in &held.faces {
        let body = *bodies.get(face.id.as_str())?;
        let body = held.bodies.iter().find(|row| row.id.as_str() == body)?;
        let placed = compose(by, &placement(body.transform.as_ref()));
        let surface = held
            .surfaces
            .iter()
            .find(|row| row.id.as_str() == face.surface.as_str())?;
        let surface = serde_json::to_value(surface).ok()?;
        let surface = surface.pointer("/geometry/value")?;
        if kind(surface) != Some("plane") {
            return None;
        }
        let axis = |key: &str| surface.pointer(&format!("/normal/{key}"))?.as_f64();
        let sense = serde_json::to_value(face.sense).ok()?;
        let side = match sense.as_str()? {
            "forward" => 1.0,
            "reversed" => -1.0,
            _ => return None,
        };
        let normal = [axis("x")? * side, axis("y")? * side, axis("z")? * side];
        let normal = placed.map(|[x, y, z, _]| x * normal[0] + y * normal[1] + z * normal[2]);
        let along =
            |other: &[f64; 3]| -> f64 { other.iter().zip(normal).map(|(a, b)| a * b).sum() };
        if outward.is_some_and(|first| along(&first) < ALONG) {
            return None;
        }
        outward.get_or_insert(normal);
    }
    let outward = outward?;
    for body in &mut held.bodies {
        body.transform = Transform::affine(compose(by, &placement(body.transform.as_ref())));
        if body.transform.is_none() {
            return None;
        }
    }
    let mut row = super::states::sampled(&held)?;
    let fields = row.as_object_mut()?;
    if fields.get("faces")?.as_array()?.len() != held.faces.len() {
        return None;
    }
    // The part has none of these bodies: only the faces are an input of the step.
    for key in ["bodies", "solid_bodies", "face_owners"] {
        fields.insert(key.to_owned(), json!([]));
    }
    fields.insert("id".to_owned(), json!(format!("{feature}:foreign-profile")));
    // Not `input_of`: nothing may take it for the state of the part before the step.
    fields.insert(PROFILE_OF.to_owned(), json!(feature));
    let [x, y, z] = outward;
    fields.insert("outward".to_owned(), json!({"x": x, "y": y, "z": z}));
    Some(row)
}

/// Whether the step left every edge of the outlines of `row` on a face it made. `after` samples the
/// bodies it changed or made, and `new` names the faces it made. An extrude keeps the outline of its
/// profile where it starts, so this shows both which face it swept and where that face was.
pub(crate) fn shown(row: &Value, after: &Value, new: &BTreeSet<String>) -> bool {
    let point = |edge: &Value, key: &str| {
        let axis = |axis: &str| edge.get(key)?.get(axis)?.as_f64();
        Some([axis("x")?, axis("y")?, axis("z")?])
    };
    let points = |edge: &Value| {
        Some([
            point(edge, "start")?,
            point(edge, "interior")?,
            point(edge, "end")?,
        ])
    };
    let near = |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= NEAR);
    let made: Vec<[[f64; 3]; 3]> = super::json::rows(after, "edge_geometry")
        .filter(|edge| {
            super::json::rows(edge, "faces")
                .filter_map(Value::as_str)
                .any(|face| new.contains(face))
        })
        .filter_map(points)
        .collect();
    let mut outline = super::json::rows(row, "edge_geometry").peekable();
    outline.peek().is_some()
        && outline.all(|edge| {
            points(edge).is_some_and(|[start, middle, end]| {
                made.iter().any(|[from, between, to]| {
                    near(&middle, between)
                        && (near(&start, from) && near(&end, to)
                            || near(&start, to) && near(&end, from))
                })
            })
        })
}

fn placement(transform: Option<&Transform>) -> Placement3x4 {
    transform.map_or(IDENTITY, |transform| transform.affine_rows())
}

/// Keeps on the part the profile `rows` of its steps, by step.
pub(crate) fn record(ir: &mut CadIr, rows: &BTreeMap<String, Value>) {
    if rows.is_empty() {
        return;
    }
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut(),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(rows),
    ) else {
        return;
    };
    source.attributes.insert(key, value);
}

/// The profile rows of the steps of `ir`, by step.
pub(super) fn rows(ir: &CadIr) -> BTreeMap<String, Value> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
}

/// The profile that `row` is.
pub(super) fn selection(row: &Value) -> Value {
    json!({"kind": "historical", "value": {
        "state": row.get("id"),
        "faces": row.get("faces"),
        "outward": row.get("outward"),
        "native": "faces of another component",
    }})
}
