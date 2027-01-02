//! Where a sketch line of another component lay when it split a body.
//!
//! Such a sketch comes into the part by where the components are placed now, and they can have
//! moved since the split. The stored states hold the body in the part's own coordinates, and the
//! pieces right after the split meet on the plane that cut them. So they show whether the line
//! lay where the placements put it, or at its own coordinates. Nothing else is taken as
//! evidence: a state need not state how the components stood then, and the pieces are the result
//! itself.
//!
//! Other steps can use the same sketch where it is, so it only moves when no other step uses it.
//! Otherwise the split gets a sketch of its own that holds its line alone ([`give`]).

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::document::Design;
use serde_json::{json, Value};

use super::primitive_frame::{cross, dot, field, minus, unit, Vector, NEAR, PARALLEL};
use super::profile_frame::{line, moved, turned};
use crate::design_history::states::{StateIndex, StoredPiece};
use crate::placement::Placement3x4;

/// Where the picks of a split name the curves that cut.
const TOOL: &str = "/operation/value/mode/tools/tools/picks/value";

/// The one sketch line that splits one body, and the pieces stored right after the split.
pub(crate) struct CutLine {
    /// The sketch that holds the line.
    pub sketch: String,
    /// The line.
    pub entity: String,
    /// The start of the line and the normal of the plane it sweeps along its sketch's normal, in
    /// the coordinates the sketch states.
    at: Vector,
    normal: Vector,
    pieces: [StoredPiece; 2],
}

/// The sketch line that alone splits a body along its sketch's normal, extended past its ends.
pub(super) fn named(feature: &Feature) -> Option<String> {
    if !matches!(feature.definition.operation, FeatureOperation::Split(_)) {
        return None;
    }
    let definition = serde_json::to_value(&feature.definition).ok()?;
    let mode = definition.pointer("/operation/value/mode")?;
    let is = |path: &str, kind: &str| mode.pointer(path).and_then(Value::as_str) == Some(kind);
    let [pick] = definition.pointer(TOOL)?.as_array()?.as_slice() else {
        return None;
    };
    let whole = is("/kind", "by_tools")
        && is("/method/kind", "project")
        && is("/method/value/kind", "sketch_normal")
        && is("/tools/extend/kind", "extended")
        && pick.pointer("/target/kind").and_then(Value::as_str) == Some("sketch_entity");
    let entity = pick.pointer("/target/value").filter(|_| whole)?;
    entity.as_str().map(str::to_owned)
}

/// The one body a split states as its target.
fn target(feature: &Feature) -> Option<String> {
    let definition = serde_json::to_value(&feature.definition).ok()?;
    let picks = definition.pointer("/operation/value/mode/targets/picks/value")?;
    let [pick] = picks.as_array()?.as_slice() else {
        return None;
    };
    let body = match pick.get("resolved") {
        Some(resolved) => match resolved.as_array()?.as_slice() {
            [body] => body,
            _ => return None,
        },
        None => pick.get("target")?,
    };
    let body = Some(body).filter(|body| body.get("kind").and_then(Value::as_str) == Some("body"));
    body?.get("value")?.as_str().map(str::to_owned)
}

impl CutLine {
    /// What the states around the split `feature` say of its line `entity`. `None` unless they
    /// hold exactly two pieces of its one body.
    pub fn of(
        feature: &Feature,
        entity: &str,
        design: &Design,
        stored: &StateIndex<'_>,
    ) -> Option<Self> {
        let id = feature.id.as_str();
        let row = design
            .sketch_entities
            .iter()
            .find(|row| row.id.as_str() == entity)?;
        let sketch = design
            .sketches
            .iter()
            .find(|sketch| sketch.id == row.sketch)?;
        let plane = serde_json::to_value(&sketch.plane).ok()?;
        if plane
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_some_and(|configurations| !configurations.is_empty())
        {
            return None;
        }
        let frame = plane.get("resolved")?;
        let (x, y) = (field(frame, "x_axis")?, field(frame, "y_axis")?);
        let (x, y) = (unit(x)?, unit(y)?);
        let definition = serde_json::to_value(&row.definition).ok()?;
        let (start, end) = line(&definition, field(frame, "origin")?, x, y)?;
        let normal = unit(cross(minus(end, start), unit(cross(x, y))?))?;
        if stored.rests_on_assumed(id) {
            return None;
        }
        let pieces = stored.pieces_of(id, &target(feature)?).ok()?;
        Some(Self {
            sketch: sketch.id.as_str().to_owned(),
            entity: entity.to_owned(),
            at: start,
            normal,
            pieces: pieces.try_into().ok()?,
        })
    }

    /// Whether the line, moved by `by`, cut the body: one piece lies on each side of the plane
    /// through it, and each has a flat face there.
    pub fn cuts_at(&self, by: &Placement3x4) -> bool {
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        let at = moved(self.at, by);
        let height = |point: Vector| dot(minus(point, at), normal);
        let side = |piece: &StoredPiece| {
            let flat = piece.flat_faces.iter().any(|(on, facing)| {
                height(*on).abs() <= NEAR
                    && unit(*facing)
                        .is_some_and(|facing| dot(facing, normal).abs() >= 1.0 - PARALLEL)
            });
            let low = piece.vertices.iter().map(|at| height(*at));
            let (low, high) = low.fold((0.0_f64, 0.0_f64), |(low, high), at| {
                (low.min(at), high.max(at))
            });
            match (low < -NEAR, high > NEAR) {
                (false, true) if flat => Some(true),
                (true, false) if flat => Some(false),
                _ => None,
            }
        };
        let [first, second] = &self.pieces;
        side(first)
            .zip(side(second))
            .is_some_and(|(first, second)| first != second)
    }
}

/// Gives each split in `lines` a sketch of its own in `slice`, which holds the line it names where
/// `source` states it, and has the split cut by that one. The split owns the sketch, so the
/// history puts it right before the split.
pub(super) fn give(
    slice: &mut Design,
    source: &Design,
    lines: &BTreeMap<String, (String, String)>,
) -> Result<(), String> {
    for (n, (step, (sketch, entity))) in lines.iter().enumerate() {
        let Some(feature) = slice
            .features
            .iter_mut()
            .find(|feature| feature.id.as_str() == step)
        else {
            continue;
        };
        let text = |err: serde_json::Error| err.to_string();
        let mut definition = serde_json::to_value(&feature.definition).map_err(text)?;
        // A step the part refuses names no line any more.
        let Some(named) = definition
            .pointer_mut(&format!("{TOOL}/0/target/value"))
            .filter(|named| named.as_str() == Some(entity.as_str()))
        else {
            continue;
        };
        let (Some(from), Some(line)) = (
            source.sketches.iter().find(|row| row.id.as_str() == sketch),
            source
                .sketch_entities
                .iter()
                .find(|row| row.id.as_str() == entity),
        ) else {
            continue;
        };
        let own = |id: &str| format!("{id}/split/{}", n.saturating_add(1));
        *named = json!(own(entity));
        let title = source.features.iter().find(|row| row.id == from.owner);
        let title = from
            .name
            .as_deref()
            .or_else(|| title.and_then(|row| row.name.as_deref()))
            .unwrap_or("Sketch");
        let title = format!("{title} ({})", feature.name.as_deref().unwrap_or("Split"));
        let mut plane = serde_json::to_value(from).map_err(text)?;
        let mut curve = serde_json::to_value(line).map_err(text)?;
        let solved = match curve.pointer("/definition/kind").and_then(Value::as_str) {
            Some("free") => curve.pointer("/definition/value"),
            _ => curve.pointer("/definition/value/solved"),
        }
        .cloned()
        .ok_or("the line of a split has no solved form")?;
        let (Some(plane_fields), Some(curve_fields)) =
            (plane.as_object_mut(), curve.as_object_mut())
        else {
            return Err("the sketch of a split is malformed".to_owned());
        };
        for fields in [&mut *plane_fields, &mut *curve_fields] {
            fields.remove("native_ref");
            fields.remove("native");
        }
        plane_fields.insert("id".to_owned(), json!(own(sketch)));
        plane_fields.insert("owner".to_owned(), json!(step));
        plane_fields.insert("name".to_owned(), json!(title));
        plane_fields.insert("loops".to_owned(), json!([]));
        curve_fields.insert("id".to_owned(), json!(own(entity)));
        curve_fields.insert("sketch".to_owned(), json!(own(sketch)));
        curve_fields.insert("roles".to_owned(), json!([]));
        curve_fields.insert(
            "definition".to_owned(),
            json!({"kind": "free", "value": solved}),
        );
        feature.definition = serde_json::from_value(definition).map_err(text)?;
        slice
            .sketches
            .push(serde_json::from_value(plane).map_err(text)?);
        slice
            .sketch_entities
            .push(serde_json::from_value(curve).map_err(text)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::IDENTITY;

    /// A box 10 mm a side from `x` on.
    fn piece(id: &str, x: f64) -> StoredPiece {
        let ends = [0.0, 10.0];
        StoredPiece {
            id: id.to_owned(),
            name: None,
            vertices: ends
                .iter()
                .flat_map(|dx| ends.iter().map(move |y| [x + dx, *y, 0.0]))
                .flat_map(|[x, y, _]| ends.iter().map(move |z| [x, y, *z]))
                .collect(),
            flat_faces: vec![
                ([x, 0.0, 0.0], [-1.0, 0.0, 0.0]),
                ([x + 10.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                ([x, 0.0, 0.0], [0.0, -1.0, 0.0]),
            ],
        }
    }

    fn cut(first: f64, second: f64) -> CutLine {
        CutLine {
            sketch: "sketch".to_owned(),
            entity: "line".to_owned(),
            at: [0.0, 2.0, 0.0],
            normal: [1.0, 0.0, 0.0],
            pieces: [piece("first", first), piece("second", second)],
        }
    }

    fn along_x(by: f64) -> Placement3x4 {
        let mut placement = IDENTITY;
        placement[0][3] = by;
        placement
    }

    #[test]
    fn the_pieces_show_where_the_line_lay() {
        let unmoved = cut(-10.0, 0.0);
        assert!(unmoved.cuts_at(&IDENTITY));
        assert!(!unmoved.cuts_at(&along_x(0.15)));
        let shifted = cut(0.15, -9.85);
        assert!(shifted.cuts_at(&along_x(0.15)));
        assert!(!shifted.cuts_at(&IDENTITY));
    }

    #[test]
    fn pieces_that_do_not_meet_at_the_line_show_nothing() {
        for (first, second) in [(-50.0, 50.0), (-10.0, 50.0), (0.0, 0.0), (-5.0, 5.0)] {
            assert!(!cut(first, second).cuts_at(&IDENTITY), "{first} {second}");
        }
    }
}
