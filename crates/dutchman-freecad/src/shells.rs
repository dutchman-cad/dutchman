//! Saved steps on picked faces (shell, draft, and offset face), and saved threads. The macro
//! finds each face by its saved point on the shape as it is at that step.

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::primitives::{dot, point};
use crate::saved::Frame;

/// The Python these steps need, after the functions every macro has.
pub(crate) const PRELUDE: &str = concat!(include_str!("shells.py"), include_str!("hollow.py"));

/// Marks a row prepared here. Rows from other sources never have it, so their macros keep
/// refusing these steps.
pub(crate) const PREPARED: &str = "saved_faces";

/// Marks a hole whose start the macro has to check, because faces moved before it.
pub(crate) const OPEN_START: &str = "open_start";

/// What the report says about a thread that is only drawn.
pub(crate) const THREAD_NOTE: &str =
    "cosmetic thread, which changes no solid; kept as this note only";

/// How far from parallel two unit directions may be.
const PARALLEL: f64 = 1e-9;

pub(crate) fn is_face_step(kind: &str) -> bool {
    matches!(kind, "shell" | "draft" | "offset_face")
}

/// Whether the macro for `rows` needs [`PRELUDE`].
pub(crate) fn needed(rows: &[Value]) -> bool {
    rows.iter()
        .any(|row| row.get(PREPARED).is_some() || row.get(OPEN_START).is_some())
}

/// Whether `row` is a thread that is only drawn, which leaves the solid as it is.
pub(crate) fn cosmetic_thread(row: &Value) -> bool {
    row.get("type").and_then(Value::as_str) == Some("thread")
        && matches!(row.get("modeled"), None | Some(Value::Bool(false)))
}

/// The keys of each step that the macro applies.
pub(crate) fn used(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "shell" => &["faces", "thickness", "direction", "tangent_chain", "body"],
        "draft" => &["faces", "angle", "neutral", "pull", "body"],
        "offset_face" => &["faces", "distance", "body"],
        _ => return None,
    })
}

/// Why a step of this kind has no editable form at all.
pub(crate) fn refusal(kind: &str) -> Option<&'static str> {
    match kind {
        "delete_face" => Some(
            "deleting faces is not supported yet, because FreeCAD has no editable step that \
             removes faces and closes the gap",
        ),
        "thread" => Some("a modeled thread is not supported yet"),
        _ => None,
    }
}

/// Whether the pattern `row` repeats one of the face steps, named by id or by name.
pub(crate) fn repeats(row: &Value, face_steps: &HashSet<String>) -> bool {
    row.get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|seed| match seed {
            Value::String(name) => face_steps.contains(name),
            other => face_steps.contains(&other.to_string()),
        })
}

fn number(row: &Value, key: &str, unit: &str) -> Result<f64, String> {
    row.get(key)
        .and_then(Value::as_str)
        .and_then(|text| text.strip_suffix(unit)?.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("its {key} is missing"))
}

/// Checks one evaluated face step, and writes it as the macro takes it.
pub(crate) fn prepare(row: &mut Value) -> Result<(), String> {
    let kind = row.get("type").and_then(Value::as_str).unwrap_or_default();
    let faces = row.get("faces").and_then(Value::as_array);
    let picked = faces.map_or(0, Vec::len);
    if faces
        .into_iter()
        .flatten()
        .any(|face| point(Some(face)).is_none())
    {
        return Err("one of its faces is not a point".to_owned());
    }
    let kind_is_shell = kind == "shell";
    let mut neutral = None;
    match kind {
        "shell" => {
            if row.get("tangent_chain").and_then(Value::as_bool) == Some(true) {
                return Err(
                    "opening the faces smoothly joined to the picked ones is not supported yet"
                        .to_owned(),
                );
            }
            match row.get("direction").map(Value::as_str) {
                None | Some(Some("" | "inside" | "outside")) => {}
                Some(Some("both")) => {
                    return Err("a wall on both sides of the faces is not supported yet".to_owned())
                }
                Some(_) => return Err("its direction is not supported yet".to_owned()),
            }
            if number(row, "thickness", " mm")? <= 0.0 {
                return Err("its thickness is not positive".to_owned());
            }
        }
        "draft" => {
            if picked == 0 {
                return Err("it picks no face".to_owned());
            }
            if number(row, "angle", " deg")?.abs() >= 89.99 {
                return Err("a draft of 90 degrees or more is not supported yet".to_owned());
            }
            let frame = Frame::of(row.get("neutral").ok_or("it has no neutral plane")?)
                .map_err(|_| "a neutral plane of this kind is not supported yet".to_owned())?;
            let pull = point(row.get("pull")).ok_or("it has no pull direction")?;
            let normal = frame.normal();
            let along = dot(normal, pull);
            let sizes = dot(normal, normal) * dot(pull, pull);
            if sizes <= 0.0 || along * along < sizes * (1.0 - PARALLEL) {
                return Err(
                    "a pull direction off the neutral plane normal is not supported yet".to_owned(),
                );
            }
            neutral = Some(json!({"type": "custom", "plane":
                {"origin": frame.origin, "x_dir": frame.x, "y_dir": frame.y}}));
        }
        "offset_face" => {
            if picked != 1 {
                return Err("offsetting several faces at once is not supported yet".to_owned());
            }
            number(row, "distance", " mm")?;
        }
        _ => return Err("this step is not supported yet".to_owned()),
    }
    let fields = row.as_object_mut().ok_or("it is not a feature")?;
    // A closed shell opens no face, and may be saved without the list.
    if kind_is_shell && !fields.contains_key("faces") {
        fields.insert("faces".to_owned(), json!([]));
    }
    if let Some(neutral) = neutral {
        fields.insert("neutral".to_owned(), neutral);
    }
    fields.insert(PREPARED.to_owned(), Value::Bool(true));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_core::{FeatureStatus, Report};
    use dutchman_solidcraft::saved;

    use super::*;
    use crate::FreeCadWriter;

    fn shell(extra: &Value) -> Value {
        let mut row = json!({"id": 2, "name": "Hollow", "type": "shell",
            "faces": [[0.0, 0.0, 10.0]], "thickness": "2 mm"});
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    }

    fn draft(extra: &Value) -> Value {
        let mut row = json!({"id": 2, "name": "Lean", "type": "draft",
            "faces": [[20.0, 0.0, 5.0]], "angle": "5 deg", "pull": [0.0, 0.0, -1.0],
            "neutral": {"type": "origin", "name": "XY"}});
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    }

    fn why(mut row: Value) -> String {
        prepare(&mut row).unwrap_err()
    }

    #[test]
    fn face_steps_are_marked_and_a_neutral_plane_gets_its_frame() {
        let mut row = shell(&json!({"direction": "outside"}));
        prepare(&mut row).unwrap();
        assert_eq!(row[PREPARED], true);
        let mut row = draft(&json!({}));
        prepare(&mut row).unwrap();
        assert_eq!(row["neutral"]["type"], "custom");
        assert_eq!(row["neutral"]["plane"]["x_dir"], json!([1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_closed_shell_keeps_an_empty_face_list() {
        let mut row = shell(&json!({"faces": []}));
        prepare(&mut row).unwrap();
        assert_eq!(row["faces"], json!([]));
        assert!(PRELUDE.contains("def closed_shell("));
    }

    #[test]
    fn settings_without_a_form_are_refused() {
        assert!(why(shell(&json!({"direction": "both"}))).contains("both sides"));
        assert!(why(shell(&json!({"tangent_chain": true}))).contains("smoothly joined"));
        assert!(why(shell(&json!({"thickness": "0 mm"}))).contains("thickness"));
        assert!(why(shell(&json!({"faces": [[0, 0]]}))).contains("not a point"));
        assert!(why(draft(&json!({"pull": [1, 0, 0]}))).contains("pull direction"));
        assert!(why(draft(&json!({"angle": "90 deg"}))).contains("90 degrees"));
        assert!(why(draft(&json!({"neutral": {"type": "face"}}))).contains("neutral plane of this"));
        let two = json!({"type": "offset_face", "faces": [[0, 0, 0], [1, 0, 0]],
            "distance": "1 mm"});
        assert!(why(two).contains("several faces"));
    }

    #[test]
    fn a_cosmetic_thread_is_a_note_and_the_other_steps_reach_the_macro() {
        let rows = json!([
            {"id": 1, "name": "Rod", "type": "cylinder", "base": [0, 0, 0], "radius": "5",
                "height": "20", "operation": "new_body"},
            {"id": 2, "name": "Cut", "type": "thread", "face": [5, 0, 10],
                "designation": "M10x1.5"},
            {"id": 3, "name": "Raise", "type": "offset_face", "faces": [[0, 0, 20]],
                "distance": "3"}]);
        let design = json!({"format": "solidcraft/98", "name": "Rod", "units": "mm",
            "params": [], "features": rows});
        let design = saved::read(&serde_json::to_vec(&design).unwrap()).unwrap();
        let part = &design.parts[0];
        let mut out = Vec::new();
        let mut report = Report::default();
        FreeCadWriter::new()
            .write_history(
                "Rod",
                &part.mapping,
                &part.parameters,
                None,
                &mut out,
                &mut report,
            )
            .unwrap();
        let script = String::from_utf8(out).unwrap();
        assert!(script.contains("def offset_face_step("));
        let steps = &report.outcome().unwrap().features;
        assert_eq!(steps[1].status, FeatureStatus::NotNeeded);
        assert_eq!(steps[1].reason.as_deref(), Some(THREAD_NOTE));
    }

    #[test]
    fn deleted_faces_and_modeled_threads_keep_their_own_reasons() {
        assert!(!cosmetic_thread(
            &json!({"type": "thread", "modeled": true})
        ));
        assert!(refusal("delete_face")
            .unwrap()
            .contains("not supported yet"));
        assert!(refusal("thread").unwrap().contains("modeled"));
    }
}
