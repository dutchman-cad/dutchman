//! An extrude profile that the source picks by a rule.
//!
//! Fusion can state the profile of an extrude as a group of operands. The reader keeps that group
//! as a native rule and lists the body faces the rule picked. The profile is those faces, once
//! nothing is missing from the list and each face is proven in the state just before the extrude.
//! It is then restated as ordinary face picks, so every later proof of a face profile applies.
//!
//! The faces are looked up in the state before the extrude only: a face that a later step trims,
//! splits, or removes still has its earlier outline there.
use serde_json::{json, Value};

use super::json::{kind, payload, rows, text};
use super::native_picks::{face_agrees, member_row};
use super::ops::stated;

const MAX_PICKS: usize = 256;

/// The name the Fusion reader gives the rule of an operand group.
const OPERAND_GROUP: &str = "f3d:operand_group";

/// `operation` with its ruled profile restated as named face picks. `None` when it is not an
/// extrude whose profile is a rule, `Err` when the rule does not settle the profile.
pub(super) fn restate(
    operation: &Value,
    feature: &str,
    states: &[Value],
) -> Option<Result<Value, String>> {
    if kind(operation) != Some("extrude") {
        return None;
    }
    let selection = operation.pointer("/value/profile")?;
    if selection.get("picks").and_then(kind) != Some("rule") {
        return None;
    }
    Some(faces(selection, feature, states).and_then(|picks| {
        if operation
            .pointer("/value/output/body/kind")
            .and_then(Value::as_str)
            == Some("thin")
        {
            return Err("a thin extrude of a body face is not supported yet".to_owned());
        }
        let mut restated = operation.clone();
        *restated
            .pointer_mut("/value/profile")
            .ok_or("it states no profile")? =
            json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
        Ok(restated)
    }))
}

/// The picks of a complete rule, each resolved to one face of the input state.
fn faces(selection: &Value, feature: &str, states: &[Value]) -> Result<Vec<Value>, String> {
    if selection.get("at") != Some(&json!({"kind": "input"})) {
        return Err("its profile is read in a state other than its input".to_owned());
    }
    super::ops::refuse_stated(selection, &["at", "picks"], &[])?;
    let picks = complete(payload(selection.get("picks").unwrap_or(&Value::Null)))?;

    let mut inputs = states
        .iter()
        .filter(|state| super::implicit_input_of(state, feature));
    let state = inputs.next().ok_or(
        "its profile is a body face, and the body as it was before this step could not be read; \
         this is not supported yet",
    )?;
    if inputs.next().is_some() {
        return Err("its input topology is ambiguous".to_owned());
    }
    let mut taken: Vec<String> = Vec::new();
    let mut named = Vec::new();
    for pick in picks {
        let face = input_face(pick, state)?;
        if taken.contains(&face) {
            return Err(
                "its profile picks one body face twice, which is not supported yet".to_owned(),
            );
        }
        let mut pick = pick.clone();
        pick.as_object_mut()
            .ok_or("one of its profile picks is malformed")?
            .insert(
                "resolved".to_owned(),
                json!([{"kind": "face", "value": face}]),
            );
        named.push(pick);
        taken.push(face);
    }
    Ok(named)
}

/// The picks a rule resolved to, when they are all it takes.
fn complete(rule: &Value) -> Result<&Vec<Value>, String> {
    if rule.get("excluded").is_some_and(stated) {
        return Err(
            "its profile rule leaves out some of what it picks, which is not supported yet"
                .to_owned(),
        );
    }
    let picks = rule
        .get("resolved")
        .and_then(Value::as_array)
        .filter(|picks| !picks.is_empty())
        .ok_or(
            "its profile is picked by a rule, and the source does not state which faces the rule \
             picks; this is not supported yet",
        )?;
    let terms = rule
        .get("terms")
        .and_then(Value::as_array)
        .filter(|terms| !terms.is_empty())
        .ok_or("its profile rule states nothing to pick from, which is not supported yet")?;
    if picks.len() > MAX_PICKS || terms.len() > MAX_PICKS {
        return Err(format!(
            "its profile rule has more than {MAX_PICKS} picks, which is not supported yet"
        ));
    }
    let mut seeds = 0_usize;
    for term in terms {
        let listed = term.get("rule").is_some_and(|rule| match kind(rule) {
            Some("explicit") => true,
            Some("native") => payload(rule).as_str() == Some(OPERAND_GROUP),
            _ => false,
        });
        if !listed {
            return Err(
                "its profile is picked by a kind of rule that is not supported yet".to_owned(),
            );
        }
        if term
            .get("propagation")
            .is_some_and(|spread| stated(spread) && kind(spread) != Some("off"))
        {
            return Err(
                "its profile rule goes on past what it picks, which is not supported yet"
                    .to_owned(),
            );
        }
        let before = seeds;
        for seed in rows(term, "seeds") {
            if seed.get("resolution").is_some_and(stated) {
                return Err(UNRESOLVED.to_owned());
            }
            seeds = seeds.saturating_add(1);
        }
        if seeds == before {
            return Err(UNRESOLVED.to_owned());
        }
    }
    // Every seed stands for at least one face, so fewer faces than seeds are not all of them.
    if picks.len() < seeds {
        return Err(format!(
            "its profile rule picks from {seeds} places, and the source states a face for only {} \
             of them; this is not supported yet",
            picks.len()
        ));
    }
    Ok(picks)
}

const UNRESOLVED: &str =
    "one of the picks of its profile rule did not resolve to a face, which is not supported yet";
const OUTLINE: &str =
    "the outline that the face its profile picks had before this step could not be read, which is \
     not supported yet";

/// The face of `state` that `pick` names: the stated one when the state holds it on the stated
/// plane, or, when its name belongs to another state, the only face of the state on that plane.
fn input_face(pick: &Value, state: &Value) -> Result<String, String> {
    if pick.get("resolution").is_some_and(stated) {
        return Err(UNRESOLVED.to_owned());
    }
    super::ops::refuse_stated(pick, super::pick::WITH_RESOLVED, &[])?;
    let target = pick.get("target").unwrap_or(&Value::Null);
    if kind(target) != Some("native") || payload(target).get("within").is_some_and(stated) {
        return Err(
            "its profile rule picks something other than a body face, which is not supported yet"
                .to_owned(),
        );
    }
    let id = match pick
        .get("resolved")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([face]) if kind(face) == Some("face") => payload(face).as_str(),
        None | Some([]) => return Err(UNRESOLVED.to_owned()),
        Some([_]) => {
            return Err(
                "its profile rule picks something other than a body face, which is not supported yet"
                    .to_owned(),
            )
        }
        Some(_) => {
            return Err(
                "one of the picks of its profile rule stands for several faces, which is not supported yet"
                    .to_owned(),
            )
        }
    }
    .ok_or(UNRESOLVED)?;
    let witness = pick.get("witness").unwrap_or(&Value::Null);
    match witness.get("surface").and_then(kind) {
        Some("plane") => {}
        Some(_) => return Err("a face profile that is not planar is not supported yet".to_owned()),
        None => {
            return Err(
                "the source does not state the plane of the face its profile picks, so the face \
                 cannot be checked; this is not supported yet"
                    .to_owned(),
            )
        }
    }

    if rows(state, "unsampled_faces").any(|row| text(row, "face") == Some(id)) {
        return Err(OUTLINE.to_owned());
    }
    let members = rows(state, "faces")
        .filter(|face| face.as_str() == Some(id))
        .count();
    if members == 1 {
        let row = member_row(state, "face_geometry", "face", &json!(id));
        return if row.is_some_and(|row| on_plane(witness, row)) {
            Ok(id.to_owned())
        } else {
            Err(
                "the face its profile picks lies on another plane in the body before this step, \
                 which is not supported yet"
                    .to_owned(),
            )
        };
    }
    if members > 1 {
        return Err("its input topology is ambiguous".to_owned());
    }
    // The name is of another state. Two faces on the plane, read or not, leave it open.
    if rows(state, "unsampled_faces").any(|row| on_plane(witness, row)) {
        return Err(OUTLINE.to_owned());
    }
    let mut found = rows(state, "face_geometry").filter(|row| on_plane(witness, row));
    let only = found.next().and_then(|row| text(row, "face")).ok_or(
        "the face its profile picks is not on the body before this step, which is not supported yet",
    )?;
    if found.next().is_some() {
        return Err(
            "the body before this step has several faces on the plane its profile picks, and the \
             source does not state which one; this is not supported yet"
                .to_owned(),
        );
    }
    Ok(only.to_owned())
}

/// Whether the face in `row` lies on the plane `witness` states.
fn on_plane(witness: &Value, row: &Value) -> bool {
    row.get("surface")
        .and_then(|surface| face_agrees(witness, surface))
        == Some(true)
}

#[cfg(test)]
mod tests;
