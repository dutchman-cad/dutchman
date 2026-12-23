//! Limiting and starting planes that the source states only by what they lie on.
//!
//! A plane end can state a pick and no stored position. Where that pick fixes one plane, this
//! writes the plane's position into the construction, and the ordinary projection reads it as
//! any other stored plane. A construction it does not know stays as it is, so the ordinary
//! refusal names it.

use serde_json::{json, Value};

use super::{face_surface_input, lies_on_named_face, Binder};
use crate::design_history::json::{kind, payload, text, vector, xyz};
use crate::design_history::ops::stated;
use crate::design_history::split::{held, input_state, named_datum};
use crate::design_history::{datum, Plan};

type V = [f64; 3];

/// Smallest length of a stored vector that has a direction.
const NO_DIRECTION: f64 = 1e-12;

/// The profile plane of an extrusion.
pub(in crate::design_history) struct Profile<'a> {
    pub sketch: &'a str,
    pub origin: V,
    pub normal: V,
    /// Whether the extrusion runs against `normal`, where the source states it.
    pub reversed: Option<bool>,
}

/// Which plane of the extrusion a construction states.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Origin,
    Start,
    End,
    BothSides,
}

const PLACES: [(&str, &str, Place); 4] = [
    ("/origin", "plane", Place::Origin),
    ("/span/start", "to_plane", Place::Start),
    ("/span/end", "to_plane", Place::End),
    ("/span/limit", "to_plane", Place::BothSides),
];

/// What the planes of one extrusion are placed from.
struct Placer<'a> {
    profile: Option<Profile<'a>>,
    binder: &'a Binder<'a>,
    feature: &'a str,
    plan: &'a Plan<'a>,
}

/// The extrusion with the position of each plane that its picks fix, or `None` when it states
/// no such plane.
pub(in crate::design_history) fn place_planes(
    operation: &Value,
    profile: Option<Profile<'_>>,
    binder: &Binder<'_>,
    feature: &str,
    plan: &Plan,
) -> Result<Option<Value>, String> {
    let placer = Placer {
        profile,
        binder,
        feature,
        plan,
    };
    let mut placed: Option<Value> = None;
    for (path, expected, place) in PLACES {
        let Some(limit) = operation
            .pointer(path)
            .filter(|limit| kind(limit) == Some(expected))
        else {
            continue;
        };
        let Some(construction) = placer.construction(payload(limit), place)? else {
            continue;
        };
        if let Some(slot) = placed
            .get_or_insert_with(|| operation.clone())
            .pointer_mut(path)
        {
            *slot = json!({"kind": expected, "value": construction});
        }
    }
    Ok(placed)
}

/// Whether an extrusion starts at a plane whose stored position replaces its inputs or steps.
pub(in crate::design_history) fn starts_at_a_constructed_plane(origin: &Value) -> bool {
    kind(origin) == Some("plane") && has_construction(payload(origin))
}

fn has_construction(construction: &Value) -> bool {
    ["inputs", "after"]
        .iter()
        .any(|key| construction.get(*key).is_some_and(stated))
}

impl Placer<'_> {
    /// The construction with its plane stored, or `None` to leave it as it is.
    fn construction(&self, value: &Value, place: Place) -> Result<Option<Value>, String> {
        if !has_construction(value)
            || ["mode", "solution", "resolved_in", "native"]
                .iter()
                .any(|key| value.get(*key).is_some_and(stated))
        {
            return Ok(None);
        }
        let position = value.get("resolved").filter(|plane| !plane.is_null());
        let plane = match position {
            // The stored position is the one after every step. An end reads it itself.
            Some(plane) if place == Place::Origin => plane.clone(),
            Some(_) => return Ok(None),
            None if value.get("after").is_some_and(stated) => return Ok(None),
            None => match self.plane(value.get("inputs").unwrap_or(&Value::Null), place)? {
                Some(plane) => plane,
                None => return Ok(None),
            },
        };
        let _: cadmpeg_ir::design::construction::Construction<
            cadmpeg_ir::design::construction::kinds::Plane,
        > = serde_json::from_value(value.clone())
            .map_err(|why| format!("its limiting plane is not completely readable: {why}"))?;
        let mut out = value.clone();
        let fields = out
            .as_object_mut()
            .ok_or("its limiting plane is malformed")?;
        fields.insert("resolved".into(), plane);
        // A resolved pick of one face keeps its input: the end then stays tied to that face.
        let tied = matches!(
            face_surface_input(value, &|_: &Value| Ok(Value::Null)),
            Ok(true)
        );
        if place == Place::Origin || !tied {
            fields.insert("inputs".into(), json!([]));
            fields.insert("after".into(), json!([]));
        }
        Ok(Some(out))
    }

    fn plane(&self, inputs: &Value, place: Place) -> Result<Option<Value>, String> {
        let inputs = inputs.as_array().map_or(&[][..], Vec::as_slice);
        match inputs {
            [input] => self.one_input(input, place),
            // A point and the direction of the sketch, in either order.
            [first, second] => {
                let vertex = if self.along_the_sketch(second) {
                    first
                } else if self.along_the_sketch(first) {
                    second
                } else {
                    return Ok(None);
                };
                let Some(pick) = lone_pick(vertex, "coincident") else {
                    return Ok(None);
                };
                self.through_vertex(pick)
            }
            _ => Ok(None),
        }
    }

    fn one_input(&self, input: &Value, place: Place) -> Result<Option<Value>, String> {
        if let Some(pick) = lone_pick(input, "coincident") {
            if input.get("value").is_some_and(stated) {
                return Ok(None);
            }
            if let Some((origin, normal)) = self.picked_plane(pick)? {
                return frame(origin, normal).map(Some);
            }
            // Onshape's end at a vertex is the plane through it along the sketch.
            if self.feature.starts_with("onshape:") {
                return self.through_vertex(pick);
            }
            return Ok(None);
        }
        let Some(pick) = lone_pick(input, "offset") else {
            return Ok(None);
        };
        // Which way another program measures this offset is not established here.
        if !self.feature.starts_with("onshape:") {
            return Ok(None);
        }
        let Some((origin, normal)) = self.picked_plane(pick)? else {
            return Ok(None);
        };
        let value = input.get("value").unwrap_or(&Value::Null);
        if kind(value) != Some("length") {
            return Err("the offset of its limiting plane is not a length".into());
        }
        let offset = self.binder.number(payload(value))?;
        let travel = self.travel(place)?;
        // The offset runs along the travel, whichever way the plane or the face looks.
        let direction = unit(normal).ok_or("its limiting plane has no normal")?;
        let along: f64 = direction.iter().zip(travel).map(|(a, b)| a * b).sum();
        if along.abs() < 1.0 - 1e-9 {
            return Err(
                "an offset from a plane that is not parallel to its sketch is not supported yet"
                    .into(),
            );
        }
        let [x, y, z] = origin;
        let [a, b, c] = travel;
        frame([x + offset * a, y + offset * b, z + offset * c], normal).map(Some)
    }

    /// The unit direction in which this end moves away from the sketch.
    fn travel(&self, place: Place) -> Result<V, String> {
        const UNSTATED: &str =
            "its direction is not stated, so the offset of its limiting plane cannot be placed";
        let profile = self.profile.as_ref().ok_or(UNSTATED)?;
        let normal = unit(profile.normal).ok_or(UNSTATED)?;
        let against = match (place, profile.reversed) {
            (Place::End, Some(reversed)) => reversed,
            (Place::Start, Some(reversed)) => !reversed,
            (Place::End | Place::Start, None) => return Err(UNSTATED.into()),
            (Place::Origin, _) => {
                return Err("starting at an offset from a plane is not supported yet".into())
            }
            (Place::BothSides, _) => return Err(
                "an extrude to both sides that ends at an offset from a plane is not supported yet"
                    .into(),
            ),
        };
        Ok(if against { normal.map(|n| -n) } else { normal })
    }

    /// The plane of the datum, origin plane or flat face a pick names, `None` when it names
    /// something else.
    fn picked_plane(&self, pick: &Value) -> Result<Option<(V, V)>, String> {
        let target = pick.get("target").unwrap_or(&Value::Null);
        if kind(target) == Some("principal") {
            let part = payload(target);
            if part.get("container").is_some_and(stated) {
                return Err("a limiting plane of another component is not supported yet".to_owned());
            }
            return Ok(match text(part, "entity") {
                Some("xy_plane") => Some(([0.0; 3], [0.0, 0.0, 1.0])),
                Some("yz_plane") => Some(([0.0; 3], [1.0, 0.0, 0.0])),
                Some("xz_plane") => Some(([0.0; 3], [0.0, 1.0, 0.0])),
                _ => None,
            });
        }
        if let Some((id, row)) =
            named_datum(target).and_then(|id| Some((id, self.plan.features.get(id)?)))
        {
            if row
                .pointer("/definition/operation/kind")
                .and_then(Value::as_str)
                == Some("datum")
            {
                return self.datum_plane(target, id, row).map(Some);
            }
        }
        let state = input_state(self.feature, self.plan)?;
        let Some(state) = state.as_deref() else {
            return Ok(None);
        };
        let Some(face) = held(pick, state, "face") else {
            return Ok(None);
        };
        let surface = state
            .get("face_geometry")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|row| text(row, "face") == Some(face))
            .and_then(|row| row.get("surface"))
            .ok_or("the shape of its limiting face is not stored")?;
        if kind(surface) != Some("plane") {
            return Err("its limiting plane lies on a face that is not flat".into());
        }
        if let Some(witness) = pick.get("witness").filter(|witness| !witness.is_null()) {
            lies_on_named_face(state, face, witness)?;
        }
        match (
            surface.get("origin").and_then(vector),
            surface.get("normal").and_then(vector),
        ) {
            (Some(origin), Some(normal)) => Ok(Some((origin, normal))),
            _ => Err("the position of its limiting face is not stored".into()),
        }
    }

    fn datum_plane(&self, target: &Value, id: &str, row: &Value) -> Result<(V, V), String> {
        if payload(target).get("part").is_some_and(stated) {
            return Err("ending at one part of a datum is not supported yet".into());
        }
        let position = |id: &str| self.plan.positions.get(id);
        if !position(id)
            .zip(position(self.feature))
            .is_some_and(|(before, current)| before < current)
        {
            return Err("its limiting plane does not come before it".into());
        }
        let plane = datum::project_in(row, self.plan)
            .map_err(|why| format!("its limiting plane is not placed: {why}"))?;
        if kind(&plane) != Some("datum_plane") {
            return Err("its limiting datum is not a plane".into());
        }
        let read = |path: &str| plane.pointer(path).and_then(vector);
        read("/value/frame/origin")
            .zip(read("/value/frame/normal"))
            .ok_or_else(|| "its limiting plane has no stored position".to_owned())
    }

    /// The plane along the sketch through the vertex a pick names.
    fn through_vertex(&self, pick: &Value) -> Result<Option<Value>, String> {
        let resolved = pick
            .get("resolved")
            .and_then(Value::as_array)
            .map(Vec::as_slice);
        let vertex = match resolved {
            Some([one]) => kind(one) == Some("vertex"),
            Some([_, _, ..]) => false,
            _ => self.names_a_vertex(pick)?,
        };
        if !vertex {
            return Ok(None);
        }
        let point = pick
            .pointer("/witness/point")
            .and_then(vector)
            .ok_or("the position of its limiting vertex is not stored")?;
        let profile = self
            .profile
            .as_ref()
            .ok_or("its profile plane is not resolved")?;
        frame(point, profile.normal).map(Some)
    }

    fn names_a_vertex(&self, pick: &Value) -> Result<bool, String> {
        let Some(native) = pick.get("native").filter(|name| !name.is_null()) else {
            return Ok(false);
        };
        let state = input_state(self.feature, self.plan)?;
        let Some(state) = state.as_deref() else {
            return Ok(false);
        };
        let mut named = state
            .get("entity_names")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|row| row.get("native") == Some(native))
            .peekable();
        Ok(named.peek().is_some()
            && named
                .all(|row| row.pointer("/entity/kind").and_then(Value::as_str) == Some("vertex")))
    }

    /// Whether an input only says that the plane is parallel to the profile's sketch.
    fn along_the_sketch(&self, input: &Value) -> bool {
        let Some(target) = lone_pick(input, "parallel").and_then(|pick| pick.get("target")) else {
            return false;
        };
        let sketch = match kind(target) {
            Some("sketch") => payload(target).as_str(),
            Some("sketch_frame") if text(payload(target), "entity") == Some("xy_plane") => {
                text(payload(target), "sketch")
            }
            _ => None,
        };
        !input.get("value").is_some_and(stated)
            && sketch.is_some()
            && sketch == self.profile.as_ref().map(|profile| profile.sketch)
    }
}

/// The one pick of an input that constrains the whole plane by `relation`, when nothing else
/// that could move the plane is stated.
fn lone_pick<'a>(input: &'a Value, relation: &str) -> Option<&'a Value> {
    let only = |value: &Value, known: &[&str]| {
        value.as_object().is_some_and(|fields| {
            fields
                .iter()
                .all(|(key, value)| known.contains(&key.as_str()) || !stated(value))
        })
    };
    if !only(input, &["role", "reference", "value", "reversed"])
        || input.pointer("/role/subject").and_then(Value::as_str) != Some("whole")
        || input.pointer("/role/relation/kind").and_then(Value::as_str) != Some(relation)
        || input.get("reference").and_then(kind) != Some("picks")
    {
        return None;
    }
    let selection = input.get("reference").map(payload)?;
    if !only(selection, &["at", "picks"])
        || selection.get("at").and_then(kind) != Some("input")
        || selection.get("picks").and_then(kind) != Some("named")
    {
        return None;
    }
    match selection.pointer("/picks/value")?.as_array()?.as_slice() {
        [pick] if only(pick, &["target", "native", "witness", "resolved"]) => Some(pick),
        _ => None,
    }
}

fn unit(v: V) -> Option<V> {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    (length.is_finite() && length > NO_DIRECTION).then(|| v.map(|c| c / length))
}

/// A stored plane. Only its place matters here, so its x axis is any direction in it.
fn frame(origin: V, normal: V) -> Result<Value, String> {
    let normal = unit(normal).ok_or("its limiting plane has no normal")?;
    let [a, b, c] = normal;
    // Across the model axis that lies farthest from the normal.
    let across = if a.abs() <= b.abs() && a.abs() <= c.abs() {
        [0.0, c, -b]
    } else if b.abs() <= c.abs() {
        [-c, 0.0, a]
    } else {
        [b, -a, 0.0]
    };
    let x_axis = unit(across).ok_or("its limiting plane has no normal")?;
    if !origin.iter().all(|c| c.is_finite()) {
        return Err("the position of its limiting plane is not usable".into());
    }
    Ok(json!({"origin": xyz(origin), "normal": xyz(normal), "x_axis": xyz(x_axis)}))
}

#[cfg(test)]
mod tests;
