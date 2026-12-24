//! Faces a design states only by the plane they lie on.
//!
//! A design that stores no evaluation has no input state to look a picked face up in. The pick
//! still carries its witness, the surface the face lies on, which is handed to the writer: it
//! finds the face on the body it rebuilds just before the step. Edges have the same path in
//! `ops::carrier_edges`.
use super::json::{at_input, kind, payload, vector, xyz};
use super::ops::{refuse_stated, stated};
use serde_json::{json, Value};

/// Most faces one selection may state this way.
const FACES: usize = 256;

/// The `carrier_face` selection of a pick set in which every pick states its surface, for a
/// step whose scope stores no evaluation. `None` when the picks are of another form, so the
/// caller keeps its own refusal; `Err` when a stated surface or boundary can't be used.
pub(super) fn faces(selection: &Value) -> Option<Result<Value, String>> {
    if !at_input(selection.get("at")?, None)
        || refuse_stated(selection, &["at", "picks"], &[]).is_err()
    {
        return None;
    }
    let picks = selection.get("picks")?;
    let picks = match kind(picks)? {
        "named" => payload(picks),
        "rule" => payload(picks).get("resolved")?,
        _ => return None,
    }
    .as_array()
    .filter(|picks| !picks.is_empty() && picks.len() <= FACES)?;
    let mut rows = Vec::new();
    for pick in picks {
        if ["context", "domain"]
            .iter()
            .any(|key| pick.get(*key).is_some_and(|v| !v.is_null()))
        {
            return None;
        }
        let target = pick.get("target")?;
        let producer = match kind(target)? {
            // A pick within a sketch is a region of the sketch, not a face.
            "native" if payload(target).get("within").is_none_or(|v| !stated(v)) => None,
            "entity" => {
                let name = payload(target);
                if kind(name) != Some("generated") || kind(payload(name)) != Some("face") {
                    return None;
                }
                Some(payload(name).get("feature")?.as_str()?)
            }
            _ => return None,
        };
        let witness = pick.get("witness")?;
        let surface = witness.get("surface").filter(|v| v.is_object())?;
        match row(witness, surface, producer) {
            Ok(row) => rows.push(row),
            Err(reason) => return Some(Err(reason)),
        }
    }
    Some(Ok(
        json!({"kind": "carrier_face", "value": {"faces": rows}}),
    ))
}

/// One face as the writer reads it: its plane, the curves around it and its outward side when
/// the witness states them, and the feature that made it when the pick names one.
///
/// The writer compares lines and circles. Another curve, such as a spline, is left out and the
/// row says that its boundary is partial, so the plane, the side and the rest still find the face.
fn row(witness: &Value, surface: &Value, producer: Option<&str>) -> Result<Value, String> {
    refuse_stated(witness, &["surface", "curves", "direction"], &[])?;
    if kind(surface) != Some("plane") {
        return Err(
            "its face pick states only a curved surface; finding such a face on the rebuilt body is not supported yet"
                .to_owned(),
        );
    }
    const PLANE: &str = "the plane its face pick states is incomplete";
    let mut row = json!({"plane": {
        "origin": xyz(surface.get("origin").and_then(vector).ok_or(PLANE)?),
        "normal": xyz(surface.get("normal").and_then(vector).ok_or(PLANE)?),
    }});
    let fields = row.as_object_mut().ok_or(PLANE)?;
    if let Some(curves) = witness.get("curves").filter(|curves| stated(curves)) {
        let curves = curves
            .as_array()
            .ok_or("the boundary its face pick states is incomplete")?;
        let compared: Vec<&Value> = curves
            .iter()
            .filter(|curve| matches!(kind(curve), Some("line" | "circle")))
            .collect();
        if compared.len() != curves.len() {
            fields.insert("partial_boundary".to_owned(), json!(true));
        }
        if !compared.is_empty() {
            fields.insert("curves".to_owned(), json!(compared));
        }
    }
    if let Some(side) = witness.get("direction").filter(|side| stated(side)) {
        let side = vector(side).ok_or("the side its face pick states is incomplete")?;
        fields.insert("side".to_owned(), xyz(side));
    }
    if let Some(producer) = producer {
        fields.insert("feature".to_owned(), json!(producer));
    }
    Ok(row)
}

#[cfg(test)]
mod tests;
