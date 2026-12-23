//! An extrusion that ends at a whole surface body.
//!
//! SolidCraft ends an extrusion on one face, not on a body. A flat offset copy is one plane, so an
//! extrusion can end at that plane, when the stored body is the offset of the faces that one
//! earlier step copies. Every other end at a body is refused.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, text, vector};
use super::parameters::Binder;
use super::Plan;

/// Distance in millimeters below which two heights are the same.
const SAME: f64 = 1e-6;

/// A point and a unit normal.
#[derive(Debug, Clone, Copy)]
struct Flat {
    origin: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
}

/// The faces one offset step copies, `None` for one that is not flat, and how far it moves them.
#[derive(Debug)]
struct OffsetCopy {
    faces: Vec<Option<Flat>>,
    distance: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn flat(surface: &Value) -> Option<Flat> {
    let surface = surface
        .get("value")
        .filter(|_| kind(surface) == Some("solved"))
        .unwrap_or(surface);
    if kind(surface) != Some("plane") {
        return None;
    }
    let read = |key: &str| surface.get(key).and_then(vector);
    let normal = read("normal")?;
    let length = dot(normal, normal).sqrt();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    Some(Flat {
        origin: read("origin")?,
        normal: normal.map(|v| v / length),
        x_axis: read("u_axis")?,
    })
}

/// Whether `copy` lies `distance` to either side of `source`. The stored surface normal does not
/// say which side the source program counts as positive.
fn offset_of(copy: &Flat, source: &Flat, distance: f64) -> bool {
    if dot(copy.normal, source.normal).abs() < 1.0 - 1e-9 {
        return false;
    }
    let between: [f64; 3] = std::array::from_fn(|i| copy.origin[i] - source.origin[i]);
    (dot(between, source.normal).abs() - distance.abs()).abs() <= SAME
}

/// The plane a body of `faces` lies on, when one of `copies` makes exactly that body.
fn plane_of(faces: &[Option<Flat>], copies: &[OffsetCopy]) -> Result<Flat, &'static str> {
    const CURVED: &str = "it ends at a surface body with curved faces, which is not supported yet: SolidCraft ends an extrude on one face and cannot trim it by a whole surface";
    let faces: Vec<Flat> = faces.iter().copied().collect::<Option<_>>().ok_or(CURVED)?;
    let first = *faces.first().ok_or("it ends at a body without faces")?;
    if !faces.iter().all(|face| offset_of(face, &first, 0.0)) {
        return Err("it ends at a surface body with faces on several planes, which is not supported yet: SolidCraft ends an extrude on one face");
    }
    let mut fits = copies.iter().filter(|copy| {
        let mut left = copy.faces.clone();
        copy.faces.len() == faces.len()
            && faces.iter().all(|face| {
                let found = left.iter().position(|source| {
                    source.is_some_and(|source| offset_of(face, &source, copy.distance))
                });
                found.map(|at| left.swap_remove(at)).is_some()
            })
    });
    if fits.next().is_none() {
        return Err("it ends at a surface body that no feature before it makes, so the end cannot be rebuilt");
    }
    if fits.next().is_some() {
        return Err("it ends at a surface body that more than one offset before it could make");
    }
    Ok(first)
}

/// The body that a limit picks as a whole.
fn picked_body(limit: &Value) -> Option<&str> {
    if kind(limit) != Some("to_geometry") || payload(limit).get("offset").is_some() {
        return None;
    }
    let picks = payload(limit).pointer("/target/picks/value")?.as_array()?;
    let [pick] = picks.as_slice() else {
        return None;
    };
    let [body] = pick.get("resolved")?.as_array()?.as_slice() else {
        return None;
    };
    (kind(body) == Some("body"))
        .then(|| payload(body).as_str())
        .flatten()
}

/// The flat copies that the offset steps before `position` make.
fn copies(plan: &Plan, position: usize, binder: &Binder<'_>) -> Vec<OffsetCopy> {
    plan.features
        .iter()
        .filter(|(id, _)| plan.positions.get(*id).is_some_and(|at| *at < position))
        .filter_map(|(_, feature)| feature.pointer("/definition/operation"))
        .filter(|operation| {
            kind(operation) == Some("offset")
                && payload(operation).get("result").and_then(kind) == Some("copy")
        })
        .flat_map(|operation| {
            payload(operation)
                .get("sets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|set| {
            let faces = set
                .pointer("/faces/picks/value")?
                .as_array()?
                .iter()
                .map(|pick| pick.pointer("/witness/surface").and_then(flat))
                .collect();
            Some(OffsetCopy {
                faces,
                distance: binder.number(set.get("distance")?).ok()?,
            })
        })
        .collect()
}

/// The faces of the sheet body `id`, as the planes they lie on.
fn sheet_faces(ir: &CadIr, id: &str) -> Option<Result<Vec<Option<Flat>>, &'static str>> {
    let body = ir.geometry.bodies.iter().find(|b| b.id.as_str() == id)?;
    if body.kind != BodyKind::Sheet || body.transform.is_some() {
        return Some(Err("it ends at a whole body, which is not supported yet: SolidCraft ends an extrude on one face"));
    }
    let held = super::states::faces(&ir.geometry, id);
    Some(Ok(ir
        .geometry
        .faces
        .iter()
        .filter(|face| held.contains(face.id.as_str()))
        .map(|face| {
            ir.geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .and_then(|surface| serde_json::to_value(&surface.geometry).ok())
                .as_ref()
                .and_then(flat)
        })
        .collect()))
}

/// Replaces each extrusion end at a flat offset copy by the plane of the copy, and refuses the
/// extrusions that end at another body. Returns the names of the extrusions that were changed.
pub(super) fn resolve<'a>(
    ir: &CadIr,
    plan: &mut Plan<'a>,
    rewritten: &'a OnceCell<BTreeMap<String, Value>>,
) -> Vec<String> {
    let binder = Binder::new(&plan.design);
    let mut changes = Vec::new();
    let mut refusals = Vec::new();
    for (id, feature) in &plan.features {
        let Some(operation) = feature
            .pointer("/definition/operation")
            .filter(|operation| kind(operation) == Some("extrude"))
        else {
            continue;
        };
        let Some(position) = plan.positions.get(id) else {
            continue;
        };
        for side in ["start", "end"] {
            let Some(body) = payload(operation)
                .pointer(&format!("/span/{side}"))
                .and_then(picked_body)
            else {
                continue;
            };
            let Some(faces) = sheet_faces(ir, body) else {
                continue;
            };
            match faces.and_then(|faces| plane_of(&faces, &copies(plan, *position, &binder))) {
                Ok(plane) => changes.push((id.clone(), side, plane)),
                Err(reason) => refusals.push((id.clone(), reason)),
            }
        }
    }
    for (id, reason) in refusals {
        plan.order
            .refusals
            .entry(id)
            .or_insert_with(|| reason.to_owned());
    }
    let mut names = Vec::new();
    let mut records = BTreeMap::new();
    for (id, side, plane) in changes {
        let Some(original) = plan.features.get(&id) else {
            continue;
        };
        let feature = records
            .entry(id.clone())
            .or_insert_with(|| Value::clone(original));
        let name = text(feature, "name").unwrap_or(&id).to_owned();
        let pointer = format!("/definition/operation/value/span/{side}");
        if let Some(limit) = feature.pointer_mut(&pointer) {
            let xyz = |v: [f64; 3]| json!({"x": v[0], "y": v[1], "z": v[2]});
            *limit = json!({"kind": "to_plane", "value": {"inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz(plane.origin), "normal": xyz(plane.normal),
                    "x_axis": xyz(plane.x_axis)}}});
            names.push(name);
        }
    }
    for (id, record) in rewritten.get_or_init(|| records) {
        plan.features.insert(id.clone(), record);
    }
    names
}

#[cfg(test)]
mod tests;
