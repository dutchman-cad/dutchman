//! Face picks that name no face, settled by the stored shapes before and after the step.
//!
//! A deleted face is gone after the step. So is a face an extrude starts from: a join covers it
//! and a cut takes the material behind it away, and either leaves a cap at the stated distance.
//! When exactly as many faces are gone as the step picks, those are the picked faces. A deletion
//! can take more faces away than it picks: healing closes over a neighbor. Which of them a pick
//! means is open then, but all of them are deleted, so the step is given all of them. Any other
//! count, and any change these steps do not explain, proves nothing.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::consumed_picks::RESULT;
use super::json::{kind, payload, text};
use super::parameters::Binder;
use super::stored_solid::{cross, dot, norm, sub, V};

/// How far apart, in millimeters, two stored positions of one plane may be.
const NEAR: f64 = 1e-6;
/// How far the normals of two parallel planes may differ.
const TILT: f64 = 1e-9;
const MAX_PICKS: usize = 256;
const MAX_FACES: usize = 10_000;

/// Where an operation states the faces it takes away.
fn faces_of(operation: &Value) -> Option<&'static str> {
    match kind(operation)? {
        "delete_faces" => Some("/value/faces"),
        "extrude" => Some("/value/profile"),
        _ => None,
    }
}

/// Whether `pick` is only a record of the source: it states no face, surface or place.
fn open(pick: &Value) -> bool {
    let empty = |value: &Value| value.is_null() || value.as_array().is_some_and(Vec::is_empty);
    pick.get("target").and_then(kind) == Some("native")
        && pick
            .pointer("/target/value")
            .and_then(Value::as_object)
            .is_none_or(serde_json::Map::is_empty)
        && pick.get("native").is_some_and(|native| !native.is_null())
        && pick.as_object().is_some_and(|fields| {
            fields
                .iter()
                .all(|(key, value)| matches!(key.as_str(), "target" | "native") || empty(value))
        })
}

/// The picks of an operation, when at least one of them is open and all are made at its input.
fn picks(operation: &Value) -> Option<&Vec<Value>> {
    let selection = operation.pointer(faces_of(operation)?)?;
    if selection.get("at") != Some(&json!({"kind": "input"}))
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return None;
    }
    let picks = selection
        .pointer("/picks/value")?
        .as_array()
        .filter(|picks| picks.len() <= MAX_PICKS)?;
    // An extrude can take sketch regions, which no input face stands for. One pick the source
    // resolves to a face says that its profile is made of faces.
    let of_faces = kind(operation) == Some("delete_faces")
        || picks
            .iter()
            .any(|pick| pick.pointer("/resolved/0").and_then(kind) == Some("face"));
    (of_faces && picks.iter().any(open)).then_some(picks)
}

/// Whether the shape after this step is needed to read its picks.
pub(super) fn needed(operation: &Value) -> bool {
    picks(operation).is_some()
}

/// The operation with every open pick resolved to a face the shapes prove. `None` when they do
/// not prove all of them.
pub(super) fn settle(
    operation: &Value,
    feature: &str,
    states: &[Value],
    binder: &Binder<'_>,
) -> Option<Value> {
    let picks = picks(operation)?;
    let mut inputs = states
        .iter()
        .filter(|state| super::implicit_input_of(state, feature));
    let before = inputs.next().filter(|_| inputs.next().is_none())?;
    let change = Change::between(before, before.get(RESULT)?)?;
    match kind(operation)? {
        "delete_faces" if change.new.is_empty() && change.gone.len() >= picks.len() => {}
        "extrude" if change.gone.len() == picks.len() => {
            capped(operation.get("value")?, &change, binder)?;
        }
        _ => return None,
    }

    // Every pick that names its face has to be among the faces that are gone, once.
    let mut left: BTreeSet<&str> = change.gone.keys().copied().collect();
    let mut records = Vec::new();
    for pick in picks {
        if open(pick) {
            // The same record twice is one face, and the count says nothing.
            let record = pick.get("native")?;
            if records.contains(&record) {
                return None;
            }
            records.push(record);
        } else {
            let face = super::native_picks::resolve(pick, before, Some("face"))?;
            if !left.remove(payload(&face).as_str()?) {
                return None;
            }
        }
    }
    // The picks of one step are taken together, so which of them is which face is all one.
    let mut left = left.into_iter();
    let named = |pick: &mut Value, face: &str| {
        let face = json!([{"kind": "face", "value": face}]);
        pick.as_object_mut()?.insert("resolved".into(), face);
        Some(())
    };
    let mut settled = operation.clone();
    let rows = settled
        .pointer_mut(faces_of(operation)?)?
        .pointer_mut("/picks/value")?
        .as_array_mut()?;
    let unread = rows.iter().find(|pick| open(pick))?.clone();
    for pick in rows.iter_mut().filter(|pick| open(pick)) {
        named(pick, left.next()?)?;
    }
    // Only a deletion has faces left here: the ones it took away beside its picks.
    for face in left {
        if rows.len() >= MAX_PICKS {
            return None;
        }
        let mut pick = unread.clone();
        named(&mut pick, face)?;
        rows.push(pick);
    }
    Some(settled)
}

/// Proves that `change` is what an extrude of the faces that are gone makes: they lie in one
/// plane, and each has a cap at the stated distance, outside the body for a join and inside it
/// for a cut. An extrude the other way leaves its picked faces, and its caps are elsewhere.
fn capped(extrude: &Value, change: &Change<'_>, binder: &Binder<'_>) -> Option<()> {
    let stated = |at: &str| extrude.pointer(at).and_then(Value::as_str);
    if stated("/origin/kind") != Some("profile_plane")
        || stated("/direction/kind") != Some("profile_normal")
        || stated("/output/body/kind") != Some("solid")
        || stated("/output/boolean/kind") != Some("apply")
        || stated("/span/kind") != Some("between")
        || stated("/span/start/kind") != Some("at_origin")
    {
        return None;
    }
    let end = extrude
        .pointer("/span/end")
        .filter(|end| kind(end) == Some("amount"))?;
    let length = binder.peek(payload(end)).ok()?.abs();
    if !length.is_finite() || length <= 10. * NEAR {
        return None;
    }
    let far = match stated("/output/boolean/op/kind")? {
        "join" => length,
        "cut" => -length,
        _ => return None,
    };
    let planes: Vec<(V, V)> = change
        .gone
        .values()
        .map(|face| face.outward_plane())
        .collect::<Option<_>>()?;
    let (origin, outward) = *planes.first()?;
    let height = |(at, normal): (V, V)| {
        (norm(cross(normal, outward)) <= TILT && dot(normal, outward) > 0.)
            .then(|| dot(sub(at, origin), outward))
    };
    if planes
        .iter()
        .any(|plane| height(*plane).is_none_or(|height| height.abs() > NEAR))
    {
        return None;
    }
    // A new face still in the plane may be what is left of a picked one.
    let mut caps = 0;
    for face in change.new.values() {
        let Some(height) = face.outward_plane().and_then(height) else {
            continue;
        };
        if height.abs() <= NEAR {
            return None;
        }
        caps += usize::from((height - far).abs() <= NEAR);
    }
    (caps == planes.len()).then_some(())
}

/// A face of a stored shape.
struct Stored<'a> {
    surface: &'a Value,
    reversed: Option<bool>,
}

impl Stored<'_> {
    /// A point of a flat face, and its normal out of the body.
    fn outward_plane(&self) -> Option<(V, V)> {
        if kind(self.surface) != Some("plane") {
            return None;
        }
        let (origin, normal) = super::native_picks::plane(self.surface)?;
        let out = if self.reversed? { -1. } else { 1. };
        Some((origin, normal.map(|part| part * out)))
    }
}

/// The faces a step takes away and the ones it makes. Both shapes state every other face with
/// one identity and one surface.
struct Change<'a> {
    gone: BTreeMap<&'a str, Stored<'a>>,
    new: BTreeMap<&'a str, Stored<'a>>,
}

impl<'a> Change<'a> {
    fn between(before: &'a Value, after: &'a Value) -> Option<Self> {
        let mut gone = stored(before)?;
        let mut new = BTreeMap::new();
        for (id, face) in stored(after)? {
            match gone.remove(id) {
                Some(held) if held.surface == face.surface => {}
                Some(_) => return None,
                None => {
                    new.insert(id, face);
                }
            }
        }
        // A face that came back on the same surface under another identity is not gone.
        let returned = |face: &Stored<'_>| new.values().any(|made| made.surface == face.surface);
        (!gone.values().any(returned)).then_some(Self { gone, new })
    }
}

/// Every face of a stored shape. `None` when the shape does not state one's surface.
fn stored(state: &Value) -> Option<BTreeMap<&str, Stored<'_>>> {
    let rows = |key: &str| {
        state
            .get(key)
            .and_then(Value::as_array)
            .filter(|rows| rows.len() <= MAX_FACES)
    };
    let mut faces = BTreeMap::new();
    let unsampled = rows("unsampled_faces").into_iter().flatten();
    for row in rows("face_geometry")?.iter().chain(unsampled) {
        let face = Stored {
            surface: row.get("surface").filter(|surface| surface.is_object())?,
            reversed: row.get("reversed").and_then(Value::as_bool),
        };
        if faces.insert(text(row, "face")?, face).is_some() {
            return None;
        }
    }
    // A face without a surface is in neither list. It could be the one that is gone.
    rows("face_owners")?
        .iter()
        .all(|row| text(row, "face").is_some_and(|face| faces.contains_key(face)))
        .then_some(faces)
}

#[cfg(test)]
mod tests;
