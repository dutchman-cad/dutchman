//! An extrude end at a face that the source extends past its edges.
//!
//! SolidCraft's To Object ends at the face as it is: where the profile reaches past the face, it
//! stops where it meets the body, and a cut that widens a pocket then removes nothing. With its
//! `extend_to_face` it ends at the whole surface. Both are the same where the face covers the
//! profile, so the plain end is written first and stays wherever the bodies stored right after
//! the step confirm it. The extended end is taken only when it matches them and the plain one
//! does not. Without such bodies the plain end stays, and a note says so.
//!
//! A match settles the end as soon as the step is mapped, before anything is named or measured on
//! its shape. So does the lack of one, unless a proof is still to come: it may change an earlier
//! step or the side of the step's own face, and with it both results. Then the end is settled
//! among the proofs, before its own result is compared for anything else. What was measured for
//! later steps in the meantime, such as their profiles, was measured on the plain end.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::{infer::Fit, History};

/// Marks an extent, and then its extrude, whose end face the source extends. The history mapper
/// takes it off. Never written.
pub(super) const EXTENDED_END: &str = "_extended_end";

/// The code of the note on an extrude that ends at a face as it is.
pub const CODE: &str = "history/extended-end-not-kept";
const KEPT: &str = "In the source this extrude ends at its end face extended past the edges. The converted one ends at the face as it is, which can differ where the profile reaches past the face";
const NOT_COMPARED: &str = "the bodies stored after this step could not be compared";
const TAPER: &str = "extending the face of a tapered extrude is not supported yet";
const NEWER: &str = "extending the face needs SolidCraft 0.68 or newer; choose a newer target";
/// Why an end stays after its step's bodies were told apart on it.
pub(super) const NAMED: &str =
    "a later step picks a body that this one makes, and which one it is was found with this end";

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

/// The extrudes of one source step whose end face the source extends, by feature id.
#[derive(Debug)]
pub(super) struct Extended {
    pub(super) ids: Vec<u64>,
    /// Why SolidCraft can't extend them.
    why: Option<String>,
}

/// Takes the marks off `rows`, the features written for one source step. `None` when none has one.
pub(super) fn take(rows: &mut [Value]) -> Option<Extended> {
    let (mut ids, mut why) = (Vec::new(), None);
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(mark) = row.remove(EXTENDED_END) {
            ids.extend(row.get("id").and_then(Value::as_u64));
            why = why.or_else(|| mark.as_str().map(str::to_owned));
        }
    }
    (!ids.is_empty()).then_some(Extended { ids, why })
}

impl Extended {
    /// Whether SolidCraft could extend them.
    pub(super) fn possible(&self) -> bool {
        self.why.is_none()
    }

    /// The ends that [`History::extended_ends`] holds for a later proof.
    fn waiting(ids: Vec<u64>) -> Self {
        Self { ids, why: None }
    }
}

/// The ends of one step that wait for a proof.
#[derive(Clone, Debug)]
pub(crate) struct Waiting {
    pub(super) ids: Vec<u64>,
    /// Whether the proof was added for them alone. Nothing else may take it for one that the
    /// step has for itself.
    pub(super) added: bool,
}

impl Waiting {
    pub(super) fn ends(self) -> Extended {
        Extended::waiting(self.ids)
    }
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

/// What the bodies stored after a step say of its extended ends.
#[derive(Debug, PartialEq)]
pub(super) enum Judged {
    /// The ends at the faces as they are match.
    Plain,
    /// Only the extended ends match, and the history has them now.
    Extended,
    /// Neither is shown, so the ends stay as they are.
    Neither(String),
    /// SolidCraft can't extend them, whatever the bodies show.
    Impossible(String),
}

impl Judged {
    /// Whether this stands. While a proof is `pending`, the shape before or of the step may still
    /// change, and another comparison may say otherwise.
    pub(super) fn is_final(&self, pending: bool) -> bool {
        !(pending && matches!(self, Self::Neither(_)))
    }
}

/// Settles `ends` in `history` by `compare`, which holds the history against the bodies stored
/// right after the step.
pub(super) fn judge(
    history: &mut History,
    ends: &Extended,
    mut compare: impl FnMut(&mut History) -> Result<Fit, String>,
) -> Judged {
    if let Some(why) = &ends.why {
        return Judged::Impossible(why.clone());
    }
    match compare(history) {
        Ok(Fit::Matches(_)) => return Judged::Plain,
        // Nothing to compare with, or no time: the extended end can't be proven either.
        Ok(Fit::Unknown) => return Judged::Neither(NOT_COMPARED.to_owned()),
        Ok(Fit::Exhausted(why)) => return Judged::Neither(format!("{NOT_COMPARED}: {why}")),
        // SolidCraft can also refuse the plain end.
        Ok(Fit::Differs(_)) | Err(_) => {}
    }
    extend(history, &ends.ids, true);
    let extended = compare(history);
    if matches!(extended, Ok(Fit::Matches(_))) {
        return Judged::Extended;
    }
    extend(history, &ends.ids, false);
    let why = match extended {
        Ok(Fit::Differs(why)) => format!(
            "the extended end does not match the bodies the source stores after this step either: {why}"
        ),
        Ok(Fit::Exhausted(why)) | Err(why) => format!("{NOT_COMPARED}: {why}"),
        _ => NOT_COMPARED.to_owned(),
    };
    Judged::Neither(why)
}

/// Says that the step in source row `row` keeps its end at the face, and why. The note goes when
/// the step is not written after all.
pub(super) fn note(
    (row, subject): (usize, &str),
    why: &str,
    notes: &mut Report,
    references: &mut History,
) {
    let detail = format!("{KEPT}: {why}");
    notes.push_coded(Severity::Info, subject, CODE, detail.clone());
    let kept = (row, subject.to_owned(), detail);
    references.paste_notes.push(kept);
}

/// The comparisons of extended ends with the stored bodies, with an allowance of time of their
/// own. A design is mapped and proven several times, mostly with the same steps, so each answer
/// is kept, also that the time ran out. It uses up the allowance each time as it did at first:
/// every pass over the same steps ends the same.
#[derive(Default)]
pub(crate) struct Comparisons {
    /// The comparison itself leaves half of it unused, as it does with the time for steps read on
    /// an assumption.
    limit: Duration,
    left: Cell<Duration>,
    known: RefCell<Vec<Compared>>,
}

struct Compared {
    features: Vec<Value>,
    params: Vec<Value>,
    sheet_rules: Vec<Value>,
    fit: Result<Fit, String>,
    took: Duration,
}

impl Comparisons {
    pub(crate) fn new(limit: Duration) -> Self {
        Self {
            limit,
            left: Cell::new(limit),
            known: RefCell::default(),
        }
    }

    /// Gives the next pass the whole allowance.
    pub(crate) fn start(&self) {
        self.left.set(self.limit);
    }

    /// The answer for `history` up to the feature `id`, from `run` unless it is known. `run` gets
    /// the time left, and takes off what it uses.
    pub(crate) fn of(
        &self,
        history: &History,
        id: u64,
        run: impl FnOnce(&Cell<Duration>) -> Result<Fit, String>,
    ) -> Result<Fit, String> {
        let is = |feature: &Value| feature.get("id").and_then(Value::as_u64) == Some(id);
        let end = history.features.iter().position(is);
        let features = end
            .and_then(|end| history.features.get(..=end))
            .unwrap_or(&history.features);
        let before = self.left.get();
        let known = self.known.borrow().iter().find_map(|known| {
            (known.features == features
                && known.params == history.params
                && known.sheet_rules == history.sheet_rules)
                .then(|| (known.fit.clone(), known.took))
        });
        if let Some((fit, took)) = known {
            self.left.set(before.saturating_sub(took));
            return fit;
        }
        let fit = run(&self.left);
        self.known.borrow_mut().push(Compared {
            features: features.to_vec(),
            params: history.params.clone(),
            sheet_rules: history.sheet_rules.clone(),
            fit: fit.clone(),
            took: before.saturating_sub(self.left.get()),
        });
        fit
    }
}

#[cfg(test)]
#[path = "extended_end/tests.rs"]
mod tests;
