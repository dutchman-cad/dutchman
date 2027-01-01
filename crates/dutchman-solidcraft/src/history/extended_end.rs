//! An extrude end at a face that the source extends past its edges.
//!
//! SolidCraft's To Object ends at the face as it is: where the profile reaches past the face, it
//! stops where it meets the body, and a cut that widens a pocket then removes nothing. With its
//! `extend_to_face` it ends at the whole surface. Both are the same where the face covers the
//! profile, so the plain end is written first and stays wherever the bodies stored right after
//! the step confirm it. The extended end is taken only when it matches them and the plain one
//! does not. Without such bodies the plain end stays, and a note says so.

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::{infer::Fit, History, ResultCheck};

/// Marks an extent, and then its extrude, whose end face the source extends. The history mapper
/// takes it off. Never written.
pub(super) const EXTENDED_END: &str = "_extended_end";

const CODE: &str = "history/extended-end-not-kept";
const KEPT: &str = "In the source this extrude ends at its end face extended past the edges. The converted one ends at the face as it is, which can differ where the profile reaches past the face";
const NO_STATE: &str =
    "there were no measured bodies right after this step to compare the two ends with";
const TAPER: &str = "extending the face of a tapered extrude is not supported yet";
const NEWER: &str = "extending the face needs SolidCraft 0.68 or newer; choose a newer target";

/// The mark of an extrude with the extent `extent`: why SolidCraft can't extend its end face, or
/// null. `None` when it doesn't end at a picked face after all.
pub(super) fn mark(extent: Option<&Value>, target: crate::SolidCraftVersion) -> Option<Value> {
    let extent = extent?;
    extent.get("to")?;
    let why = if ["taper", "taper2"]
        .iter()
        .any(|key| extent.get(key).is_some())
    {
        Some(TAPER)
    } else if target < crate::SolidCraftVersion::V0_68_0 {
        Some(NEWER)
    } else {
        None
    };
    Some(json!(why))
}

/// Moves the marks of `rows`, the features written for one source step, to the last of them: the
/// source stores its bodies only after the whole step. False when none has one.
pub(super) fn collect(rows: &mut [Value]) -> bool {
    let mut ids = Vec::new();
    let mut why = Value::Null;
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(mark) = row.remove(EXTENDED_END) {
            ids.extend(row.get("id").and_then(Value::as_u64));
            if why.is_null() {
                why = mark;
            }
        }
    }
    let Some(last) = rows.last_mut().and_then(Value::as_object_mut) else {
        return false;
    };
    if ids.is_empty() {
        return false;
    }
    last.insert(EXTENDED_END.to_owned(), json!({"ends": ids, "why": why}));
    true
}

/// Writes the extrudes `ids` to end at the whole surface of their end face, or at the face.
fn extend(history: &mut History, ids: &[u64], on: bool) {
    for row in &mut history.features {
        let id = row.get("id").and_then(Value::as_u64);
        if !id.is_some_and(|id| ids.contains(&id)) {
            continue;
        }
        if let Some(extent) = row.get_mut("extent").and_then(Value::as_object_mut) {
            if on {
                extent.insert("extend_to_face".to_owned(), json!(true));
            } else {
                extent.remove("extend_to_face");
            }
        }
    }
}

/// Settles the marked extrude at `at` by the bodies stored right after its step. True when it
/// was changed to end at the extended face, so that later proofs need a new replay.
pub(super) fn settle(
    history: &mut History,
    at: usize,
    subject: &str,
    notes: &mut Report,
    result: &mut impl FnMut(&mut History, u64, bool, ResultCheck) -> Result<Fit, String>,
) -> bool {
    let Some(fields) = history.features.get_mut(at).and_then(Value::as_object_mut) else {
        return false;
    };
    let id = fields.get("id").and_then(Value::as_u64);
    let Some((mark, id)) = fields.remove(EXTENDED_END).zip(id) else {
        return false;
    };
    let ids: Vec<u64> = mark
        .get("ends")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    let refused = mark.get("why").and_then(Value::as_str);
    let plain = match result(history, id, false, ResultCheck::OwnState) {
        Ok(Fit::Matches(_)) => return false,
        // Nothing to compare with, or no time: the extended end can't be proven either.
        Ok(Fit::Unknown) => Err(NO_STATE.to_owned()),
        Ok(Fit::Exhausted(why)) => Err(why),
        // SolidCraft can also refuse the plain end.
        Ok(Fit::Differs(_)) | Err(_) => Ok(()),
    };
    let why = match (refused, plain) {
        (Some(why), _) => why.to_owned(),
        (None, Err(why)) => why,
        (None, Ok(())) => {
            extend(history, &ids, true);
            let extended = result(history, id, false, ResultCheck::OwnState);
            if matches!(extended, Ok(Fit::Matches(_))) {
                return true;
            }
            extend(history, &ids, false);
            match extended {
                Ok(Fit::Differs(why)) => format!(
                    "the extended end does not match the bodies the source stores after this step either: {why}"
                ),
                Ok(Fit::Exhausted(why)) | Err(why) => {
                    format!("the extended end could not be compared with the source: {why}")
                }
                _ => NO_STATE.to_owned(),
            }
        }
    };
    notes.push_coded(Severity::Info, subject, CODE, format!("{KEPT}: {why}"));
    false
}

#[cfg(test)]
#[path = "extended_end/tests.rs"]
mod tests;
