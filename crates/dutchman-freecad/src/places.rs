//! Saved sketches on faces and other planes worked out from the model, and axes on the model's
//! edges and round faces.
//!
//! Where such a plane or axis is comes from the geometry saved with the design
//! ([`Resolved`]). A sketch on a face, and an axis on an edge or a round face, are then tied to
//! it in the macro (`places.py`), so that they follow it when an earlier step changes.

use std::collections::{HashMap, HashSet};

use dutchman_solidcraft::saved::{evaluated_rows, Kept, Resolved, SavedParameter};
use serde_json::{json, Value};

/// What the macro needs before the rows that use it.
pub(crate) const PRELUDE: &str = include_str!("places.py");

/// Set on a sketch row on a face: the face it follows.
pub(crate) const FOLLOW: &str = "follow";
/// Set on a row whose axis follows an edge, a face, or a followed sketch.
const FOLLOW_AXIS: &str = "follow_axis";
/// Set on a sketch row whose plane stays where it was saved.
const FIXED: &str = "fixed_plane";

/// How deeply planes may be made from one another.
const MAX_PLANES: usize = 64;

const LOST: &str = "needs the geometry SolidCraft saves with a design, which this file lacks; \
                    saving it again with a current SolidCraft is needed, as other files are not \
                    supported yet";

const STALE: &str = "needs the geometry SolidCraft saves with a design, and what this file holds \
                     does not belong to its document, which another program may have changed; \
                     saving it again with SolidCraft is needed, as other files are not supported \
                     yet";

fn lost(resolved: &Resolved) -> &'static str {
    if resolved.kept == Kept::Stale {
        STALE
    } else {
        LOST
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn set(value: &mut Value, key: &str, new: Value) {
    if let Some(fields) = value.as_object_mut() {
        fields.insert(key.to_owned(), new);
    }
}

/// The constructions of the design, by id.
struct Made<'a> {
    planes: HashMap<u64, &'a Value>,
    axes: HashMap<u64, &'a Value>,
}

/// The number of an evaluated length.
fn amount(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| {
        value
            .as_str()?
            .split_whitespace()
            .next()?
            .parse::<f64>()
            .ok()
    })
}

/// Whether a plane's place follows from the design's numbers alone, as the writer reads it.
fn plain(plane: &Value, made: &Made<'_>, depth: usize) -> bool {
    if depth > MAX_PLANES {
        return false;
    }
    match text(plane, "type") {
        Some("origin" | "custom") => true,
        Some("offset") => plane
            .get("base")
            .is_some_and(|base| plain(base, made, depth + 1)),
        Some("construction") => plane
            .get("feature")
            .and_then(Value::as_u64)
            .and_then(|id| made.planes.get(&id))
            .is_some_and(|base| plain(base, made, depth + 1)),
        _ => false,
    }
}

/// The face a plane hangs on: the picked point, how far the plane stands off the face along the
/// face's normal, and whether the plane faces the other way.
fn on_face(plane: &Value, made: &Made<'_>, depth: usize) -> Option<(Value, f64, bool)> {
    if depth > MAX_PLANES {
        return None;
    }
    match text(plane, "type")? {
        "face" => Some((plane.get("at")?.clone(), 0.0, false)),
        "offset" => {
            let (at, off, flip) = on_face(plane.get("base")?, made, depth + 1)?;
            let more = amount(plane.get("distance")?)?;
            Some((at, if flip { off - more } else { off + more }, flip))
        }
        "flipped" => {
            let (at, off, flip) = on_face(plane.get("base")?, made, depth + 1)?;
            Some((at, off, !flip))
        }
        "construction" => {
            let id = plane.get("feature")?.as_u64()?;
            on_face(made.planes.get(&id)?, made, depth + 1)
        }
        _ => None,
    }
}

/// What a construction axis or a pick follows: an edge or a round face at a point.
fn picked(reference: &Value) -> Option<(&'static str, Value)> {
    let kind = match text(reference, "type")? {
        "edge" => "edge",
        "face" => "face",
        _ => return None,
    };
    Some((kind, reference.get("at")?.clone()))
}

/// A point on an axis, its direction, and what it follows.
type Line = ([f64; 3], [f64; 3], Option<Value>);

/// The line of the construction axis `id`, and what it follows.
fn construction(id: Option<&Value>, made: &Made<'_>, resolved: &Resolved) -> Result<Line, String> {
    let id = id
        .and_then(Value::as_u64)
        .ok_or("its construction axis is missing")?;
    let (origin, dir) = *resolved
        .axes
        .get(&id)
        .ok_or_else(|| format!("its construction axis {}", lost(resolved)))?;
    let follows = made.axes.get(&id).and_then(|def| {
        let reference = match text(def, "type")? {
            "edge" => def.get("edge")?,
            "through_face" => def.get("face")?,
            _ => return None,
        };
        let (kind, at) = picked(reference)?;
        Some(json!({"kind": kind, "at": at, "line": true}))
    });
    Ok((origin, dir, follows))
}

/// Puts the solved positions saved with the design into the sketch row, and turns the outline
/// projected from the model into construction geometry, which SolidCraft leaves out of a
/// sketch's profiles too.
fn solved(row: &mut Value, saved: &Value) {
    let found = |key: &str| -> HashMap<String, Value> {
        saved
            .get("sketch")
            .and_then(|sketch| sketch.get(key))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| Some((text(item, "id")?.to_owned(), item.clone())))
            .collect()
    };
    let (points, curves) = (found("points"), found("curves"));
    let Some(sketch) = row.get_mut("sketch") else {
        return;
    };
    let update = |items: Option<&mut Value>, saved: &HashMap<String, Value>, key: &str| {
        for item in items.and_then(Value::as_array_mut).into_iter().flatten() {
            let value = text(item, "id")
                .and_then(|id| saved.get(id))
                .and_then(|saved| saved.get(key));
            if let Some(value) = value {
                set(item, key, value.clone());
            }
        }
    };
    update(sketch.get_mut("points"), &points, "pos");
    update(sketch.get_mut("curves"), &curves, "r");
    for curve in sketch
        .get_mut("curves")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if curve.get("link").is_some_and(|link| !link.is_null()) {
            set(curve, "construction", Value::Bool(true));
        }
    }
}

struct Pass<'a> {
    made: Made<'a>,
    resolved: &'a Resolved,
    /// The sketches that follow a face.
    followed: HashSet<u64>,
}

impl Pass<'_> {
    fn sketch(&mut self, row: &mut Value, evaluated: &Value) -> Result<(), String> {
        let Some(plane) = evaluated.get("plane") else {
            return Ok(());
        };
        if plain(plane, &self.made, 0) {
            return Ok(());
        }
        // The plane is worked out in the component's frame, which is not read here.
        if row.get("component").and_then(Value::as_u64).unwrap_or(0) != 0 {
            return Err(
                "sketches on this kind of plane in a component are not supported yet".to_owned(),
            );
        }
        let id = row
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("it has no id")?;
        let saved = self
            .resolved
            .sketches
            .get(&id)
            .ok_or_else(|| format!("its plane {}", lost(self.resolved)))?;
        let frame = saved
            .get("plane")
            .ok_or_else(|| format!("its plane {}", lost(self.resolved)))?;
        match on_face(plane, &self.made, 0) {
            Some((at, offset, flip)) => {
                // `parameters::bind` reads the offsets of the plane as saved.
                let from = row.get("plane").cloned();
                set(
                    row,
                    FOLLOW,
                    json!({"at": at, "offset": offset, "flip": flip, "from": from}),
                );
                self.followed.insert(id);
            }
            None => set(row, FIXED, Value::Bool(true)),
        }
        set(row, "plane", json!({"type": "custom", "plane": frame}));
        solved(row, saved);
        Ok(())
    }

    fn revolve(&self, row: &mut Value) -> Result<(), String> {
        let Some(axis) = row.get("axis") else {
            return Ok(());
        };
        let sketch = row.get("sketch").and_then(Value::as_u64);
        match text(axis, "type") {
            Some("model") => {
                let (kind, at) = axis.get("geo").and_then(picked).ok_or(
                    "revolves about anything but an edge or a round face of the model are not \
                     supported yet",
                )?;
                // The macro finds the line, and points it as the turn needs.
                set(row, "axis", json!({"type": "model"}));
                set(
                    row,
                    FOLLOW_AXIS,
                    json!({"kind": kind, "at": at, "line": false}),
                );
            }
            Some("construction") => {
                let (origin, dir, follows) =
                    construction(axis.get("feature"), &self.made, self.resolved)?;
                set(
                    row,
                    "axis",
                    json!({"type": "line", "origin": origin, "dir": dir}),
                );
                if let Some(follows) = follows {
                    set(row, FOLLOW_AXIS, follows);
                }
            }
            Some("sketch_line" | "sketch_axis") => {
                let owner = axis.get("sketch").and_then(Value::as_u64).or(sketch);
                if let Some(owner) = owner.filter(|id| self.followed.contains(id)) {
                    set(row, FOLLOW_AXIS, json!({"sketch": owner}));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn pattern(&self, row: &mut Value) -> Result<(), String> {
        let Some(layout) = row.get_mut("pattern").and_then(Value::as_object_mut) else {
            return Ok(());
        };
        if layout.get("type").and_then(Value::as_str) != Some("circular") {
            return Ok(());
        }
        let reference = layout.remove("axis_ref").filter(|v| !v.is_null());
        let feature = layout.remove("axis_feature").filter(|v| !v.is_null());
        let follows = match (reference, feature) {
            (Some(reference), _) => {
                let (kind, at) = picked(&reference).ok_or(
                    "patterns about anything but an edge or a round face of the model are not \
                     supported yet",
                )?;
                Some(json!({"kind": kind, "at": at, "line": true}))
            }
            (None, Some(feature)) => {
                let (origin, dir, follows) =
                    construction(Some(&feature), &self.made, self.resolved)?;
                layout.insert("origin".to_owned(), json!(origin));
                layout.insert("axis".to_owned(), json!(dir));
                follows
            }
            (None, None) => None,
        };
        if let Some(follows) = follows {
            set(row, FOLLOW_AXIS, follows);
        }
        Ok(())
    }

    fn coil(&self, row: &mut Value) -> Result<(), String> {
        let Some(axis) = row.get("axis_ref").filter(|v| !v.is_null()) else {
            return Ok(());
        };
        if text(axis, "type") != Some("construction") {
            return Err(
                "coils about an edge or a face of the model are not supported yet".to_owned(),
            );
        }
        let (origin, dir, _) = construction(axis.get("feature"), &self.made, self.resolved)?;
        set(row, "base", json!(origin));
        set(row, "axis", json!(dir));
        if let Some(fields) = row.as_object_mut() {
            fields.remove("axis_ref");
        }
        Ok(())
    }
}

/// What each construction of `kind` is made from, by id.
fn definitions<'a>(rows: &'a [Value], kind: &str, key: &str) -> HashMap<u64, &'a Value> {
    rows.iter()
        .filter(|row| text(row, "type") == Some(kind))
        .filter_map(|row| Some((row.get("id")?.as_u64()?, row.get(key)?)))
        .collect()
}

/// `rows` with every plane and axis that needs the model written as the generator takes it, and
/// without the construction axes, which make nothing themselves.
pub(crate) fn resolve(
    rows: &[Value],
    parameters: &[SavedParameter],
    resolved: &Resolved,
) -> Result<Vec<Value>, String> {
    // Only for the numbers inside planes; the rows stay as saved.
    let evaluated = evaluated_rows(rows, parameters)?;
    let mut pass = Pass {
        made: Made {
            planes: definitions(&evaluated, "construction_plane", "plane"),
            axes: definitions(&evaluated, "construction_axis", "def"),
        },
        resolved,
        followed: HashSet::new(),
    };
    let mut ready = Vec::with_capacity(rows.len());
    for (row, evaluated) in rows.iter().zip(&evaluated) {
        let mut row = row.clone();
        let done = match text(&row, "type") {
            Some("construction_axis") => continue,
            Some("sketch") => pass.sketch(&mut row, evaluated),
            Some("revolve") => pass.revolve(&mut row),
            Some("pattern") => pass.pattern(&mut row),
            Some("coil") => pass.coil(&mut row),
            _ => Ok(()),
        };
        done.map_err(|why| {
            let name = text(&row, "name").unwrap_or("feature");
            format!("feature {name:?}: {why}")
        })?;
        ready.push(row);
    }
    Ok(ready)
}

/// Whether `rows` need [`PRELUDE`].
pub(crate) fn used_by(rows: &[Value]) -> bool {
    rows.iter()
        .any(|row| row.get(FOLLOW).is_some() || row.get(FOLLOW_AXIS).is_some())
}

/// What the report says about the sketches whose planes stay where they were saved.
pub(crate) fn notes(rows: &[Value]) -> Vec<(String, String)> {
    rows.iter()
        .filter(|row| row.get(FIXED).is_some())
        .map(|row| {
            let name = text(row, "name").unwrap_or("sketch");
            let note = "its plane stays where it was saved and does not follow later changes";
            (name.to_owned(), note.to_owned())
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn top() -> Value {
        json!({"origin": [0.0, 0.0, 25.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]})
    }

    fn face_sketch(id: u64) -> Value {
        json!({"id": id, "name": "Top", "type": "sketch",
            "plane": {"type": "face", "at": [5, 3, 10], "plane": {}},
            "sketch": {"points": [{"id": "p1", "pos": [0, 0]}],
                "curves": [{"id": "l1", "type": "line", "link": "j1", "construction": false}]}})
    }

    fn cache() -> Resolved {
        Resolved {
            kept: Kept::Current,
            sketches: HashMap::from([(
                2,
                json!({"plane": top(), "sketch": {"points": [{"id": "p1", "pos": [7, 0]}]}}),
            )]),
            axes: HashMap::from([(3, ([1.0, 2.0, 0.0], [0.0, 0.0, 1.0]))]),
        }
    }

    #[test]
    fn a_sketch_on_a_face_takes_the_saved_frame_and_follows_the_face() {
        let rows = resolve(&[face_sketch(2)], &[], &cache()).unwrap();
        assert_eq!(rows[0]["plane"], json!({"type": "custom", "plane": top()}));
        assert_eq!(rows[0]["sketch"]["points"][0]["pos"], json!([7, 0]));
        assert_eq!(rows[0]["sketch"]["curves"][0]["construction"], true);
        assert_eq!(rows[0][FOLLOW]["offset"], 0.0);
        assert!(used_by(&rows));
        let why = resolve(&[face_sketch(2)], &[], &Resolved::default()).unwrap_err();
        assert!(why.starts_with("feature \"Top\": its plane needs"), "{why}");
        let stale = Resolved {
            kept: Kept::Stale,
            ..Resolved::default()
        };
        let why = resolve(&[face_sketch(2)], &[], &stale).unwrap_err();
        assert!(why.contains("does not belong to its document"), "{why}");
    }

    #[test]
    fn a_plane_offset_from_a_face_and_flipped_keeps_its_distance() {
        let plane = json!({"type": "flipped", "base": {"type": "offset", "distance": "4 mm",
            "base": {"type": "face", "at": [0, 0, 1]}}});
        let made = Made {
            planes: HashMap::new(),
            axes: HashMap::new(),
        };
        assert_eq!(
            on_face(&plane, &made, 0),
            Some((json!([0, 0, 1]), 4.0, true))
        );
    }

    #[test]
    fn a_revolve_about_a_construction_axis_follows_the_edge_it_was_made_from() {
        let rows = [
            json!({"id": 3, "name": "Ax", "type": "construction_axis",
                "def": {"type": "edge", "edge": {"type": "edge", "at": [40, 0, 5]}}}),
            json!({"id": 4, "name": "R", "type": "revolve", "sketch": 1,
                "axis": {"type": "construction", "feature": 3}}),
        ];
        let ready = resolve(&rows, &[], &cache()).unwrap();
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0]["axis"]["origin"], json!([1.0, 2.0, 0.0]));
        assert_eq!(ready[0][FOLLOW_AXIS]["kind"], "edge");
    }

    #[test]
    fn a_pattern_about_a_round_face_keeps_its_numbers_and_follows_the_face() {
        let row = json!({"id": 4, "name": "P", "type": "pattern", "features": [1],
            "pattern": {"type": "circular", "origin": [2, 0, 0], "axis": [0, 0, 1],
                "axis_ref": {"type": "face", "at": [3, 0, 0]}, "count": "3"}});
        let ready = resolve(&[row], &[], &cache()).unwrap();
        assert!(ready[0]["pattern"].get("axis_ref").is_none());
        assert_eq!(ready[0]["pattern"]["origin"], json!([2, 0, 0]));
        assert_eq!(ready[0][FOLLOW_AXIS]["kind"], "face");
    }
}
