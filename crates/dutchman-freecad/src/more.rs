//! Saved steps the macro builds through [`PRELUDE`]: domes, cones, wedges, pipes, imported STEP
//! bodies, embosses and debosses, ribs and webs, scales, extrudes to the next face, extrudes of
//! several bodies, and cuts with a clearance.
//!
//! Each was checked in FreeCAD against the volume, area, and box SolidCraft measured. A row
//! marked here is the only kind the generator writes through these functions, so decoded models
//! convert as they did.

use std::collections::HashMap;

use dutchman_core::Error;
use serde_json::{json, Value};

use crate::{generate, primitives, saved, wholes};

/// Marks a row that needs [`PRELUDE`].
pub(crate) const PREPARED: &str = "more";

pub(crate) const PRELUDE: &str = include_str!("more.py");
/// Follows [`PRELUDE`] in a history of several bodies, after the steps on whole bodies.
pub(crate) const BODIES: &str = include_str!("more_bodies.py");

const EMBOSS_FLAT: &str = "it has no face to emboss";
const UNREAD: &str = "the file it imports could not be read from the design";

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

/// The settings of the step kinds built here.
pub(crate) fn used(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "dome" => &["face", "height", "shape", "body"],
        "cone" => &[
            "base",
            "axis",
            "radius",
            "top_radius",
            "height",
            "operation",
            "references",
        ],
        "wedge" => &[
            "corner",
            "length",
            "width",
            "height",
            "top_x_min",
            "top_x_max",
            "top_z_min",
            "top_z_max",
            "turn",
            "operation",
        ],
        "pipe" => &["path_sketch", "path", "diameter", "wall", "operation"],
        "import" => &["file", "components", "made_component", "step", "operation"],
        "emboss" => &["sketch", "profiles", "depth", "deboss", "face", "targets"],
        "rib" => &[
            "sketch",
            "curves",
            "thickness",
            "web",
            "normal",
            "whole_curves",
        ],
        "scale" => &["bodies", "factor", "factors", "origin"],
        _ => return None,
    })
}

/// The most STEP text the macro embeds for all of a design's imports together.
pub(crate) const MAX_IMPORTS: usize = 16 << 20;

/// The macro's one constant holding the text of every imported STEP file, by step id.
const IMPORTS: &str = "imported_steps";

/// Refuses, by name, the import that takes the STEP text to embed past [`MAX_IMPORTS`].
pub(crate) fn capped(rows: &[Value], limit: usize) -> Result<(), String> {
    let mut total = 0_usize;
    for row in rows.iter().filter(|row| kind_of(row) == "import") {
        total = total.saturating_add(text_of(row).len());
        if total > limit {
            let name = row.get("name").and_then(Value::as_str).unwrap_or("import");
            return Err(format!(
                "feature {name:?}: imported files of more than {} MiB together are not \
                 supported yet; export the finished part from SolidCraft as STEP instead",
                limit >> 20
            ));
        }
    }
    Ok(())
}

pub(crate) fn text_of(row: &Value) -> &str {
    row.get("step").and_then(Value::as_str).unwrap_or_default()
}

/// The constant the imports read their STEP from, a line of the file to a line of the macro.
/// Empty when `rows` imports nothing.
pub(crate) fn embedded(rows: &[Value]) -> Result<String, Error> {
    let mut script = String::new();
    for row in rows.iter().filter(|row| kind_of(row) == "import") {
        let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
        script.push_str(&format!("    {id}: '\\n'.join([\n"));
        for line in text_of(row).split('\n') {
            script.push_str("        ");
            script.push_str(&generate::quoted(line)?);
            script.push_str(",\n");
        }
        script.push_str("    ]),\n");
    }
    if script.is_empty() {
        return Ok(script);
    }
    Ok(format!(
        "# The STEP files the design imports, as SolidCraft keeps them.\n{IMPORTS} = {{\n{script}}}\n"
    ))
}

/// `row` as the macro's data takes it: without the text that [`embedded`] holds.
pub(crate) fn without_text(row: &Value) -> Value {
    let mut row = row.clone();
    if let Some(fields) = row.as_object_mut() {
        if fields.get("type").and_then(Value::as_str) == Some("import") {
            fields.remove("step");
        }
    }
    row
}

/// Takes a profile picked as the outline of a linked face for the curves linked from it.
fn linked(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    if row.pointer("/profiles/type").and_then(Value::as_str) != Some("linked_faces") {
        return Ok(());
    }
    let missing = || "its linked face has no outline in the sketch".to_owned();
    let links = row
        .pointer("/profiles/links")
        .and_then(Value::as_array)
        .ok_or_else(missing)?;
    let curves: Vec<Value> = row
        .get("sketch")
        .and_then(Value::as_u64)
        .and_then(|id| sketches.get(&id)?.pointer("/sketch/curves")?.as_array())
        .ok_or_else(missing)?
        .iter()
        .filter(|curve| curve.get("link").is_some_and(|link| links.contains(link)))
        .filter_map(|curve| curve.get("id").cloned())
        .collect();
    if curves.is_empty() {
        return Err(missing());
    }
    if let Some(fields) = row.as_object_mut() {
        fields.insert(
            "profiles".to_owned(),
            json!({"type": "curves", "loops": [curves]}),
        );
    }
    Ok(())
}

/// Whether an extrude goes to the next face, which [`PRELUDE`] builds only on its own.
fn to_next(row: &Value) -> Result<bool, String> {
    let Some(extent) = row.get("extent") else {
        return Ok(false);
    };
    if extent.get("to_next").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    let with_more = [
        "to",
        "from",
        "taper",
        "taper2",
        "start_offset",
        "distance2",
        "through_all",
    ]
    .iter()
    .any(|key| extent.get(*key).is_some_and(|value| !value.is_null()))
        || row.get("thin").is_some_and(|thin| !thin.is_null())
        || extent.get("direction").and_then(Value::as_str) == Some("symmetric")
        || row.get("operation").and_then(Value::as_str) == Some("intersect");
    if with_more {
        return Err("an extrude to the next face with other ends is not supported yet".to_owned());
    }
    Ok(true)
}

/// Checks what [`used`] cannot, and marks the row when [`PRELUDE`] builds it. `row` has its
/// settings already checked against [`used`] or the generator's own.
pub(crate) fn prepare(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    let kind = kind_of(row).to_owned();
    let new_body = row.get("operation").and_then(Value::as_str) == Some("new_body");
    let mark = match kind.as_str() {
        "extrude" => {
            linked(row, sketches)?;
            let several = row
                .get("body_names")
                .and_then(Value::as_array)
                .is_some_and(|names| names.len() > 1);
            to_next(row)? || (several && new_body)
        }
        "dome" | "cone" | "pipe" => true,
        "wedge" => {
            primitives::axes(row.get("turn"))?;
            true
        }
        "emboss" => {
            if row.get("face").is_none_or(|face| face.get("at").is_none()) {
                return Err(EMBOSS_FLAT.to_owned());
            }
            linked(row, sketches)?;
            saved::profiles(row, sketches)?;
            true
        }
        "rib" => {
            if row.get("whole_curves").and_then(Value::as_bool) != Some(true) {
                return Err("a rib on parts of curves is not supported yet".to_owned());
            }
            true
        }
        "import" => {
            if row.get("step_blob").is_some() {
                return Err(UNREAD.to_owned());
            }
            let moved = row
                .get("components")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|component| component.get("transform"))
                .any(|frame| !wholes::identity(frame));
            if moved {
                return Err("an imported file placed elsewhere is not supported yet".to_owned());
            }
            if text_of(row).is_empty() {
                return Err(UNREAD.to_owned());
            }
            crate::readable(text_of(row)).map_err(|error| error.to_string())?;
            if let Some(fields) = row.as_object_mut() {
                fields.insert("operation".to_owned(), "new_body".into());
            }
            true
        }
        "scale" => {
            if row
                .get("bodies")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
            {
                return Err("scaling anything but bodies by name is not supported yet".to_owned());
            }
            true
        }
        "combine" => row.get("offset").is_some_and(|offset| !offset.is_null()),
        _ => false,
    };
    if let Some(fields) = row.as_object_mut().filter(|_| mark) {
        fields.insert(PREPARED.to_owned(), true.into());
    }
    Ok(())
}

pub(crate) fn marked(row: &Value) -> bool {
    row.get(PREPARED).is_some()
}

/// Whether the macro needs [`PRELUDE`] for `row`. An extrude of several bodies is marked for the
/// generator alone.
pub(crate) fn called(row: &Value) -> bool {
    let next = row.pointer("/extent/to_next").and_then(Value::as_bool) == Some(true);
    marked(row) && (kind_of(row) != "extrude" || next)
}

/// Whether the history of `row` has to be written as named bodies.
pub(crate) fn needs_bodies(row: &Value) -> bool {
    marked(row) && kind_of(row) == "scale"
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn prepared(mut row: Value) -> Result<Value, String> {
        prepare(&mut row, &HashMap::new()).map(|()| row)
    }

    #[test]
    fn a_linked_face_is_the_curves_linked_from_it() {
        let sketches = HashMap::from([(
            1,
            json!({"sketch": {"curves": [{"id": "l1", "link": "j1"}, {"id": "l2"}]}}),
        )]);
        let mut row = json!({"type": "extrude", "sketch": 1,
            "profiles": {"type": "linked_faces", "links": ["j1"]}});
        prepare(&mut row, &sketches).unwrap();
        assert_eq!(
            row["profiles"],
            json!({"type": "curves", "loops": [["l1"]]})
        );
        assert!(!marked(&row));
    }

    #[test]
    fn to_the_next_face_is_built_only_on_its_own() {
        let row = |extent: Value| json!({"type": "extrude", "operation": "join", "extent": extent});
        let plain = prepared(row(json!({"to_next": true, "distance": "0 mm"}))).unwrap();
        assert!(marked(&plain));
        let why = prepared(row(json!({"to_next": true, "taper": "2 deg"}))).unwrap_err();
        assert!(why.contains("next face"), "{why}");
    }

    #[test]
    fn imported_files_are_capped_and_embedded_once_as_lines() {
        let rows = [json!({"id": 3, "name": "In", "type": "import", "step": "a\n\"b\""})];
        assert!(capped(&rows, 16).is_ok());
        assert!(capped(&rows, 2).unwrap_err().starts_with("feature \"In\""));
        let script = embedded(&rows).unwrap();
        assert!(script.contains("imported_steps = {\n    3: '\\n'.join([\n        \"a\","));
        assert!(without_text(&rows[0]).get("step").is_none());
        let unread = prepared(json!({"type": "import", "step_blob": "blobs/a.step"}));
        assert!(unread.unwrap_err().contains("could not be read"));
    }

    #[test]
    fn a_rib_on_parts_of_curves_and_a_moved_import_are_refused() {
        let why = prepared(json!({"type": "rib"})).unwrap_err();
        assert!(why.contains("parts of curves"), "{why}");
        let moved = json!({"type": "import", "step": "x", "components": [{"transform":
            [[1, 0, 0, 5], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}]});
        assert!(prepared(moved).unwrap_err().contains("placed elsewhere"));
    }
}
