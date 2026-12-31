//! The profile faces of other components, in the coordinates of the part whose steps sweep them.
//!
//! The assembly cuts a design into parts before their histories are read, and a part doesn't hold
//! the bodies of the others. So the outlines travel with it, each as an input of its step beside
//! the step's own.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::kind;
use crate::placement::{compose, Placement3x4, IDENTITY};

/// Where the part keeps them.
const ATTRIBUTE: &str = "dutchman.foreign-profiles";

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
    fields.insert("input_of".to_owned(), json!(feature));
    // So that nothing takes it for the state of the part before the step.
    fields.insert(
        "selection_at".to_owned(),
        json!({"kind": "foreign_profile"}),
    );
    let [x, y, z] = outward;
    fields.insert("outward".to_owned(), json!({"x": x, "y": y, "z": z}));
    Some(row)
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
