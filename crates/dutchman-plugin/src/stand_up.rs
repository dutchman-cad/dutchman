//! A final container placement, after source-coordinate mapping and checks.
use dutchman_core::Error;
use serde_json::{json, Value};
use std::io::{Cursor, Read, Write};
fn error(e: impl std::fmt::Display) -> Error {
    Error::Encode(format!("Cannot stand up the converted design: {e}"))
}
pub(crate) fn apply(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(error)?;
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(error)?;
        let name = file.name().map_err(error)?.into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(error)?;
        if name == "document.json" {
            let mut doc: Value = serde_json::from_slice(&data).map_err(error)?;
            wrap(&mut doc)?;
            data = serde_json::to_vec(&doc).map_err(error)?;
        }
        output
            .start_file(
                &name,
                zip::write::SimpleFileOptions::default().compression_method(file.compression()),
            )
            .map_err(error)?;
        output.write_all(&data).map_err(error)?;
    }
    Ok(output.finish().map_err(error)?.into_inner())
}
fn wrap(doc: &mut Value) -> Result<(), Error> {
    let root = doc
        .as_object_mut()
        .ok_or_else(|| error("Missing document"))?;
    let component = root
        .get("next_id")
        .and_then(Value::as_u64)
        .ok_or_else(|| error("Missing next id"))?;
    let occurrence = component
        .checked_add(1)
        .ok_or_else(|| error("Too many ids"))?;
    let next = occurrence
        .checked_add(1)
        .ok_or_else(|| error("Too many ids"))?;
    for c in root
        .get_mut("components")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if c.get("parent").and_then(Value::as_u64) == Some(0) {
            if let Some(fields) = c.as_object_mut() {
                fields.insert("parent".into(), json!(component));
            }
        }
    }
    for o in root
        .get_mut("occurrences")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if o.get("parent").and_then(Value::as_u64) == Some(0) {
            if let Some(fields) = o.as_object_mut() {
                fields.insert("parent".into(), json!(component));
            }
        }
    }
    for f in root
        .get_mut("features")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if f.get("component").and_then(Value::as_u64).unwrap_or(0) == 0 {
            if let Some(fields) = f.as_object_mut() {
                fields.insert("component".into(), json!(component));
            }
        }
    }
    let mut placements = std::collections::BTreeMap::<u64, Vec<(String, u64)>>::new();
    for row in root
        .get("occurrences")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(parent), Some(name), Some(child)) = (
            row.get("parent").and_then(Value::as_u64),
            row.get("name").and_then(Value::as_str),
            row.get("component").and_then(Value::as_u64),
        ) {
            placements
                .entry(parent)
                .or_default()
                .push((name.to_owned(), child));
        }
    }
    // The first placement keeps its local body name. Later placements use a
    // qualified world name; the writer hides the base name as well as those names.
    if let Some(names) = root
        .get_mut("visibility")
        .and_then(|v| v.get_mut("hidden_bodies"))
        .and_then(Value::as_array_mut)
    {
        let originals: std::collections::BTreeSet<String> = names
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        for name in names {
            let replacement = name.as_str().and_then(|name| {
                let name = name.strip_suffix(')')?;
                name.rmatch_indices(" (").find_map(|(index, _)| {
                    let body = name.get(..index)?;
                    let path = name.get(index + 2..)?;
                    (originals.contains(body) && occurrence_path(path, component, &placements))
                        .then(|| format!("{body} (Stand up:1/{path})"))
                })
            });
            if let Some(replacement) = replacement {
                *name = json!(replacement);
            }
        }
    }

    // Occurrence visibility is addressed by paths from the root occurrence.
    if let Some(paths) = root
        .get_mut("visibility")
        .and_then(|v| v.get_mut("hidden_occurrences"))
        .and_then(Value::as_array_mut)
    {
        for path in paths {
            if let Some(path) = path.as_array_mut() {
                path.insert(0, json!(occurrence));
            }
        }
    }
    // A joint names each side by occurrence id, which stays good however deep it is nested,
    // with the frame in that part's coordinates. Occurrence 0 is the design itself, with the
    // frame in world coordinates: its content is now the wrapper's, so the side is too.
    if let Some(joints) = root
        .get_mut("assembly")
        .and_then(|v| v.get_mut("joints"))
        .and_then(Value::as_array_mut)
    {
        for joint in joints {
            for end in ["a", "b"] {
                if let Some(side) = joint.get_mut(end).and_then(Value::as_object_mut) {
                    if side.get("occurrence").and_then(Value::as_u64) == Some(0) {
                        side.insert("occurrence".into(), json!(occurrence));
                    }
                }
            }
        }
    }
    root.entry("components")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| error("Missing components"))?
        .push(json!({"id":component,"name":"Stand up","parent":0}));
    // SolidCraft uses column-major matrices: rotate +90 degrees about X (+Y -> +Z).
    root.entry("occurrences").or_insert_with(|| json!([])).as_array_mut().ok_or_else(|| error("Missing occurrences"))?
        .push(json!({"id":occurrence,"name":"Stand up:1","component":component,"parent":0,"grounded":true,
            "transform":[[1,0,0,0],[0,0,1,0],[0,-1,0,0],[0,0,0,1]]}));
    root.insert("next_id".into(), json!(next));
    Ok(())
}

/// Match actual occurrence paths, including labels containing slashes or parentheses.
fn occurrence_path(
    path: &str,
    root: u64,
    placements: &std::collections::BTreeMap<u64, Vec<(String, u64)>>,
) -> bool {
    let mut pending = vec![(root, path)];
    let mut seen = std::collections::BTreeSet::new();
    while let Some((parent, tail)) = pending.pop() {
        if !seen.insert((parent, tail)) {
            continue;
        }
        for (name, component) in placements.get(&parent).into_iter().flatten() {
            if tail == name {
                return true;
            }
            if !name.is_empty() {
                if let Some(rest) = tail
                    .strip_prefix(name.as_str())
                    .and_then(|rest| rest.strip_prefix('/'))
                {
                    pending.push((*component, rest));
                }
            }
        }
    }
    false
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    #[test]
    fn placement_preserves_local_fillet_and_hidden_history_paths() {
        let fillet = json!({"id":7,"kind":"fillet","component":2,"edges":[{"point":[1,2,3]}],"radius":"2 mm"});
        let mut doc = json!({"next_id":8,"components":[{"id":2,"parent":0}],
            "occurrences":[{"id":3,"parent":0,"component":2,"name":"Part:1"}, {"id":4,"parent":0,"component":2,"name":"Part:2"}, {"id":5,"parent":0,"component":2,"name":"Part (copy)/two"}],"features":[fillet.clone()],
            "visibility":{"hidden_occurrences":[[3]],"hidden_sketches":[1],"hidden_bodies":["Body", "Body (Part:2)", "Body (Part (copy)/two)", "Body (name)", "Local (name)"]},"params":{"r":"2 mm"}});
        wrap(&mut doc).unwrap();
        assert_eq!(doc["features"][0], fillet);
        assert_eq!(doc["visibility"]["hidden_occurrences"], json!([[9, 3]]));
        assert_eq!(doc["occurrences"][0]["parent"], 8);
        assert_eq!(doc["components"][0]["parent"], 8);
        assert_eq!(doc["params"]["r"], "2 mm");
        assert_eq!(
            doc["visibility"]["hidden_bodies"],
            json!([
                "Body",
                "Body (Stand up:1/Part:2)",
                "Body (Stand up:1/Part (copy)/two)",
                "Body (name)",
                "Local (name)"
            ])
        );
    }

    /// Where the point `local` of the occurrence `id` is in the design: each occurrence's
    /// column-major transform, from it outwards. 0 is the design itself.
    fn world(doc: &Value, id: &Value, local: &Value) -> [f64; 3] {
        let mut point: [f64; 3] = serde_json::from_value(local.clone()).unwrap();
        let occurrences = doc["occurrences"].as_array().unwrap();
        let mut at = occurrences.iter().find(|o| o["id"] == *id);
        while let Some(occurrence) = at {
            let m: [[f64; 4]; 4] = serde_json::from_value(occurrence["transform"].clone()).unwrap();
            point = std::array::from_fn(|row| {
                m[0][row] * point[0] + m[1][row] * point[1] + m[2][row] * point[2] + m[3][row]
            });
            at = occurrences
                .iter()
                .find(|o| o["component"] == occurrence["parent"]);
        }
        point
    }

    #[test]
    fn both_frames_of_every_joint_still_meet_after_standing_up() {
        let at = |x: i32| json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [x, 0, 0, 1]]);
        let side = |occurrence: u64, point: [i32; 3]| json!({"occurrence": occurrence, "snap": {"type": "point", "point": point}});
        // A joint to the design and one between two parts, as the writer numbers them.
        let mut doc = json!({"next_id": 10,
        "components": [{"id": 2, "parent": 0}, {"id": 5, "parent": 0}],
        "occurrences": [
            {"id": 3, "parent": 0, "component": 2, "name": "A:1", "transform": at(20)},
            {"id": 6, "parent": 0, "component": 5, "name": "B:1", "transform": at(40)},
        ],
        "features": [],
        "assembly": {"joints": [
            {"a": side(0, [30, 20, 5]), "b": side(3, [10, 20, 5])},
            {"a": side(3, [10, 7, 3]), "b": side(6, [-10, 7, 3])},
        ]}});
        let frames = |doc: &Value| -> Vec<[[f64; 3]; 2]> {
            doc["assembly"]["joints"]
                .as_array()
                .unwrap()
                .iter()
                .map(|joint| {
                    ["a", "b"].map(|end| {
                        let side = &joint[end];
                        world(doc, &side["occurrence"], &side["snap"]["point"])
                    })
                })
                .collect()
        };
        let before = frames(&doc);
        assert_eq!(before, [[[30.0, 20.0, 5.0]; 2], [[30.0, 7.0, 3.0]; 2]]);
        wrap(&mut doc).unwrap();
        // +90 degrees about X: (x, y, z) to (x, -z, y).
        assert_eq!(
            frames(&doc),
            [[[30.0, -5.0, 20.0]; 2], [[30.0, -3.0, 7.0]; 2]]
        );
    }
}
