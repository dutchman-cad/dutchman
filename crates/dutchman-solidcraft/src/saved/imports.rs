//! Imported bodies. A design keeps the STEP file of an import beside its document, and puts the
//! import into a component of its own. The rebuild writers need the file's text in the row, and
//! the import in the same history as the steps that change its bodies.

use std::collections::HashSet;
use std::io::{Cursor, Read};

use dutchman_core::placement::IDENTITY;
use serde_json::Value;

use super::components::{component_of, named, placement, same};
use super::{list, text};

/// The most text of all the imported files of one design.
const MAX_TEXT: u64 = 64 << 20;

fn is_import(row: &Value) -> bool {
    text(row, "type") == Some("import")
}

/// Puts the text of each stored STEP file into the `step` of its row and takes `step_blob` away.
/// A row whose file cannot be used keeps `step_blob`, so a writer refuses that step.
pub(super) fn fill(bytes: &[u8], document: &mut Value, notes: &mut Vec<String>) {
    fill_within(bytes, document, notes, MAX_TEXT);
}

fn fill_within(bytes: &[u8], document: &mut Value, notes: &mut Vec<String>, most: u64) {
    if !bytes.starts_with(b"PK") {
        return;
    }
    let Some(rows) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    let stored = |row: &Value| {
        let wanted = is_import(row)
            && row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && text(row, "step").is_none_or(str::is_empty);
        wanted
            .then(|| text(row, "step_blob"))
            .flatten()
            .map(str::to_owned)
    };
    if !rows.iter().any(|row| stored(row).is_some()) {
        return;
    }
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return;
    };
    let mut left = most;
    for row in rows {
        let Some(blob) = stored(row) else {
            continue;
        };
        let name = text(row, "name").unwrap_or("import").to_owned();
        let mut step = Vec::new();
        let read = match archive.by_name(&blob) {
            Ok(member) => member
                .take(left.saturating_add(1))
                .read_to_end(&mut step)
                .is_ok(),
            Err(_) => false,
        };
        let size = step.len() as u64;
        if read && size > left {
            notes.push(format!(
                "the STEP file of the import {name:?} was left out: more than {} MiB of imported files are not supported yet",
                most >> 20
            ));
            continue;
        }
        let step = String::from_utf8(step)
            .ok()
            .filter(|step| read && step.trim_start().starts_with("ISO-10303-21"));
        let (Some(step), Some(fields)) = (step, row.as_object_mut()) else {
            notes.push(format!(
                "the STEP file of the import {name:?} could not be read"
            ));
            continue;
        };
        left = left.saturating_sub(size);
        fields.insert("step".to_owned(), Value::String(step));
        fields.remove("step_blob");
    }
}

/// Takes an import out of the component it made when that component holds nothing else, stands in
/// place, and gives its bodies to steps of the main component: these are one history. A design
/// with joints keeps its components, and so does one that colors the component as a whole.
pub(super) fn join_main(document: &mut Value) {
    let joined = joined(document);
    detach(document, &joined);
}

/// The rows of the imports that [`join_main`] takes out of their components.
fn joined(document: &Value) -> HashSet<usize> {
    let jointed = document.get("assembly").is_some_and(|assembly| {
        ["joints", "rigid_groups"]
            .iter()
            .any(|key| !list(assembly, key).is_empty())
    });
    if jointed {
        return HashSet::new();
    }
    list(document, "features")
        .iter()
        .enumerate()
        .filter(|(index, row)| is_import(row) && joins_main(document, *index, row))
        .map(|(index, _)| index)
        .collect()
}

fn detach(document: &mut Value, joined: &HashSet<usize>) {
    let Some(rows) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for (index, row) in rows.iter_mut().enumerate() {
        if let Some(fields) = row.as_object_mut().filter(|_| joined.contains(&index)) {
            for key in ["component", "made_component", "components"] {
                fields.remove(key);
            }
        }
    }
}

/// The document of `design` as [`super::read`] groups it, with the imported files in their rows,
/// so that a component taken out of it is complete without the container. The rows stay as they
/// were saved, because SolidCraft brings an older design up to date itself.
#[cfg(not(target_family = "wasm"))]
pub(super) fn complete(design: &[u8]) -> Result<Value, dutchman_core::Error> {
    let mut document = super::container::document(design)?;
    let mut current = document.clone();
    let format = super::format_of(&current)?;
    super::upgrade::apply(&mut current, format, &mut Vec::new());
    detach(&mut document, &joined(&current));
    fill(design, &mut document, &mut Vec::new());
    Ok(document)
}

fn joins_main(document: &Value, index: usize, row: &Value) -> bool {
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_u64);
    let component = component_of(row);
    if component == 0 || number(row, "made_component") != Some(component) {
        return false;
    }
    let colored = document
        .get("appearances")
        .and_then(|looks| looks.get("components"))
        .is_some_and(|looks| looks.get(component.to_string()).is_some());
    if colored {
        return false;
    }
    let in_place = |value: &Value| {
        value
            .get("transform")
            .is_none_or(|value| placement(value).is_some_and(|at| same(&at, &IDENTITY)))
    };
    let alone = list(document, "features")
        .iter()
        .enumerate()
        .all(|(other, row)| other == index || component_of(row) != component)
        && list(document, "components")
            .iter()
            .all(|c| match number(c, "id") {
                Some(id) if id == component => number(c, "parent").unwrap_or(0) == 0,
                _ => number(c, "parent") != Some(component),
            });
    let mut places = list(document, "occurrences")
        .iter()
        .filter(|place| number(place, "component") == Some(component));
    let placed = match (places.next(), places.next()) {
        (Some(only), None) => number(only, "parent").unwrap_or(0) == 0 && in_place(only),
        (None, _) => list(document, "occurrences").is_empty(),
        _ => false,
    };
    let own = list(row, "components");
    if !alone || !placed || own.len() > 1 || !own.iter().all(in_place) {
        return false;
    }
    let made: HashSet<&str> = list(row, "body_names")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let id = number(row, "id");
    list(document, "features")
        .iter()
        .skip(index.saturating_add(1))
        .filter(|later| component_of(later) == 0 && text(later, "type") != Some("sketch"))
        .any(|later| {
            let (mut bodies, mut features) = (Vec::new(), Vec::new());
            named(later, "", &mut bodies, &mut features);
            let every = text(later, "operation") != Some("new_body");
            bodies
                .iter()
                .any(|name| made.contains(name) || (*name == "*" && every))
                || id.is_some_and(|id| features.contains(&id))
        })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::json;

    use super::super::{read, SavedDesign};
    use super::*;

    const STEP: &str = "ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";

    fn design() -> Value {
        let identity = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
        json!({"format": "solidcraft/98", "name": "Plate", "units": "mm", "params": [],
            "components": [{"id": 1, "name": "Block", "parent": 0}],
            "occurrences": [{"id": 2, "component": 1, "parent": 0, "name": "Block:1",
                "transform": identity}],
            "features": [
                {"id": 3, "name": "Block", "type": "import", "component": 1, "made_component": 1,
                 "body_names": ["Block"], "file": "block.step", "step": "",
                 "step_blob": "blobs/a.step",
                 "components": [{"name": "Block", "bodies": [0], "transform": identity}]},
                {"id": 4, "name": "Bore", "type": "hole", "participants": ["Block"],
                 "position": [4.0, 2.0, 5.0], "direction": [0.0, 0.0, -1.0], "diameter": "4"}]})
    }

    fn zipped(document: &Value, blob: Option<&[u8]>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("document.json", options).unwrap();
        zip.write_all(&serde_json::to_vec(document).unwrap())
            .unwrap();
        if let Some(blob) = blob {
            zip.start_file("blobs/a.step", options).unwrap();
            zip.write_all(blob).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn opened(document: &Value) -> SavedDesign {
        read(&zipped(document, Some(STEP.as_bytes()))).unwrap()
    }

    #[test]
    fn an_import_and_the_steps_on_its_body_are_one_history() {
        let design = opened(&design());
        assert_eq!(design.parts.len(), 1);
        assert!(design.parts[0].stands_in_place());
        let (mapping, _) = design.history().unwrap();
        let rows = mapping.features.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["step"], STEP);
        for key in ["step_blob", "component", "made_component", "components"] {
            assert!(rows[0].get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_component_that_is_more_than_the_import_stays() {
        let parts = |change: &dyn Fn(&mut Value)| {
            let mut document = design();
            change(&mut document);
            opened(&document).parts.len()
        };
        assert_eq!(parts(&|_| ()), 1);
        // It stands elsewhere, or twice.
        assert_eq!(
            parts(&|d| d["occurrences"][0]["transform"][3][0] = json!(5)),
            2
        );
        assert_eq!(
            parts(&|d| {
                let mut again = d["occurrences"][0].clone();
                again["id"] = json!(9);
                d["occurrences"].as_array_mut().unwrap().push(again);
            }),
            2
        );
        // It holds another component, or another step.
        assert_eq!(
            parts(&|d| d["components"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": 7, "name": "Pin", "parent": 1}))),
            2
        );
        assert_eq!(
            parts(&|d| d["features"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": 8, "name": "Lug", "type": "box", "component": 1}))),
            2
        );
        // It has a joint, or a color of its own.
        assert_eq!(
            parts(&|d| d["assembly"] = json!({"joints": [{"id": 1}]})),
            2
        );
        assert_eq!(
            parts(&|d| d["appearances"] = json!({"components": {"1": {"color": "#ff0000"}}})),
            2
        );
        // No later step of the main component uses its body.
        assert_eq!(
            parts(&|d| d["features"][1]["participants"] = json!(["Other"])),
            2
        );
    }

    #[test]
    fn a_stored_file_that_cannot_be_used_is_named() {
        for blob in [None, Some(&b"not a STEP file"[..]), Some(&[0xff, 0xfe][..])] {
            let design = read(&zipped(&design(), blob)).unwrap();
            assert!(design
                .notes
                .iter()
                .any(|note| note.contains("\"Block\" could not be read")));
            let rows = design.parts[0].mapping.features.as_ref().unwrap();
            assert_eq!(rows[0]["step_blob"], "blobs/a.step");
        }
    }

    #[test]
    fn a_component_taken_out_holds_the_imported_file() {
        let document = complete(&zipped(&design(), Some(STEP.as_bytes()))).unwrap();
        let alone = super::super::finished::isolated(&document, 0).unwrap();
        assert_eq!(list(&alone, "features").len(), 2);
        assert_eq!(alone["features"][0]["step"], STEP);
    }

    #[test]
    fn an_older_design_is_grouped_the_same_way_for_its_finished_shape() {
        // Before format 5 a step without participants acted on every body.
        let mut old = design();
        old["format"] = json!("solidcraft/4");
        let hole = old["features"][1].as_object_mut().unwrap();
        hole.remove("participants");
        assert_eq!(opened(&old).parts.len(), 1);
        let document = complete(&zipped(&old, Some(STEP.as_bytes()))).unwrap();
        let alone = super::super::finished::isolated(&document, 0).unwrap();
        assert_eq!(list(&alone, "features").len(), 2);
        assert!(alone["features"][1].get("participants").is_none());
    }

    #[test]
    fn the_text_of_all_imports_has_a_limit() {
        let bytes = zipped(&design(), Some(STEP.as_bytes()));
        let size = STEP.len() as u64;
        for (most, notes_wanted) in [(size, 0), (size - 1, 1)] {
            let (mut document, mut notes) = (design(), Vec::new());
            fill_within(&bytes, &mut document, &mut notes, most);
            assert_eq!(notes.len(), notes_wanted);
            assert_eq!(
                document["features"][0].get("step_blob").is_some(),
                notes_wanted == 1
            );
        }
    }
}
