//! What it says about the steps before when SolidCraft finds no face where a step picks one.
//!
//! A step that moves or deletes faces is written with a point on each face, taken from the
//! shape the source stores right before the step. SolidCraft looks for the face on the body it
//! rebuilt. When there is none, the rebuilt body is not the source's, though SolidCraft accepted
//! every step before and no measure told the two apart.
use dutchman_core::FeatureOutcome;
use serde_json::Value;

use crate::history::{stored_states, Confirmed, History};

/// How far, in millimeters, the point SolidCraft names may be from the one that was written.
const SAME_POINT: f64 = 1e-3;

/// A step SolidCraft refused because the rebuilt body has no face at a point the source gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MissingFace {
    /// The name of the refused step.
    step: String,
}

/// What a missing face says about the steps kept before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Finding {
    /// The body before the step differs from the source's. The history has to stop before this
    /// source row, for this reason.
    Differs(usize, String),
    /// The body may differ, but the face may also have been looked for on another body or in
    /// another place.
    Doubtful(String),
}

/// The missing face `why` is about, when SolidCraft refused a step of `history` for one. `rows`
/// are the outcomes of the source's steps.
pub(crate) fn read(history: &History, rows: &[FeatureOutcome], why: &str) -> Option<MissingFace> {
    history.features.iter().find_map(|feature| {
        let step = feature.get("name").and_then(Value::as_str)?;
        let said = why.strip_prefix(&format!("feature \"{step}\" failed: "))?;
        let kind = feature.get("type").and_then(Value::as_str)?;
        // Other steps offset faces too, at points that are not the source's.
        let row = history.sources.get(&feature.get("id")?.as_u64()?)?;
        let source = rows.get(*row)?.kind.as_str();
        if !matches!(
            (kind, source),
            ("offset_face", "move_face") | ("delete_face", "delete_face")
        ) {
            return None;
        }
        let at = point(said)?;
        feature
            .get("faces")?
            .as_array()?
            .iter()
            .filter_map(numbers)
            .any(|face| near(face, at))
            .then(|| MissingFace {
                step: step.to_owned(),
            })
    })
}

/// The point in SolidCraft's `no face at [x, y, z]`.
fn point(said: &str) -> Option<[f64; 3]> {
    let (_, rest) = said.split_once("no face at ")?;
    let end = rest.find(']')?;
    numbers(&serde_json::from_str(rest.get(..=end)?).ok()?)
}

fn numbers(value: &Value) -> Option<[f64; 3]> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= SAME_POINT)
}

impl MissingFace {
    /// What the missing face says about `history`, which stops before the refused step.
    /// `confirmed`: the rows whose bodies match the source's in shape. `agreed`: the rows whose
    /// bodies were compared without a conflict. `bodies`: how many the replay has at the end.
    /// `None` when the body before the step is known to be the source's.
    pub(crate) fn judge(
        &self,
        history: &History,
        confirmed: &Confirmed,
        agreed: &Confirmed,
        bodies: usize,
    ) -> Option<Finding> {
        let steps = stored_states::steps(history);
        let (last, last_row) = *steps.last()?;
        if confirmed.contains(&last_row) {
            return None;
        }
        // The step that went wrong is after the last one that has the source's shape. An import
        // is the source's own body.
        let from = steps
            .iter()
            .rposition(|(_, row)| confirmed.contains(row))
            .map_or(0, |at| at.saturating_add(1));
        let (first, first_row) = steps
            .iter()
            .skip(from)
            .find(|(id, _)| !is_import(history, *id))
            .copied()?;
        let since = if first == last {
            String::new()
        } else {
            format!(
                "; the steps from {} on could not be confirmed",
                crate::step_name(history, first)
            )
        };
        let last = crate::step_name(history, last);
        // With several bodies the face may have been looked for on the wrong one, and without
        // any agreement in place the whole design may sit elsewhere.
        Some(if bodies == 1 && agreed.contains(&last_row) {
            Finding::Differs(
                first_row,
                format!(
                    "{last}: body differs from the source after this feature: it has no face \
                     where the source has the one that {} uses{since}",
                    self.step
                ),
            )
        } else {
            Finding::Doubtful(format!(
                "{last}: the body after this feature may differ from the source: SolidCraft finds \
                 no face where the source has the one that {} uses{since}",
                self.step
            ))
        })
    }
}

fn is_import(history: &History, id: u64) -> bool {
    history.features.iter().any(|feature| {
        feature.get("id").and_then(Value::as_u64) == Some(id)
            && feature.get("type").and_then(Value::as_str) == Some("import")
    })
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
    use super::*;
    use serde_json::json;

    /// Three edits and a step of type `kind` at a face, each from its own source row.
    fn history(kind: &str) -> History {
        let mut history = History::default();
        for id in 1..=3_u64 {
            history
                .features
                .push(json!({"id": id, "type": "extrude", "name": format!("Edit {id}")}));
            history.sources.insert(id, id as usize - 1);
        }
        history.features.push(
            json!({"id": 4, "type": kind, "name": "Shift", "faces": [[1.0, 2.0, 3.0], [4.5, -2.0, 3.0]]}),
        );
        history.sources.insert(4, 3);
        history
    }

    fn rows(kind: &str) -> Vec<FeatureOutcome> {
        ["extrude", "extrude", "extrude", kind].map(row).to_vec()
    }

    /// A mapped source step of this kind.
    pub(crate) fn row(kind: &str) -> FeatureOutcome {
        FeatureOutcome {
            source_id: None,
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: None,
            kind: kind.to_owned(),
            status: dutchman_core::FeatureStatus::Mapped,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            body_unchecked: false,
            reapplied: false,
            final_body: false,
            inferred: None,
            stated: None,
        }
    }

    #[test]
    fn only_a_face_the_source_gave_the_step_is_evidence() {
        let missing = |target: &str, source: &str, why: &str| {
            read(&history(target), &rows(source), why).is_some()
        };
        let why = "feature \"Shift\" failed: no face at [4.5, -2, 3] (solidcraft:12)";
        assert!(missing("offset_face", "move_face", why));
        assert!(missing("delete_face", "delete_face", why));
        // A thread offsets the wall of its hole at a point Dutchman computed.
        assert!(!missing("offset_face", "thread", why));
        for other in [
            "feature \"Shift\" failed: no face at [4.5, -2, 4]",
            "feature \"Shift\" failed: no face at [4.5, -2]",
            "feature \"Shift\" failed: no face at ",
            "feature \"Shift\" failed: the offset does not fit",
            "feature \"Edit 2\" failed: no face at [4.5, -2, 3]",
        ] {
            assert!(!missing("offset_face", "move_face", other), "{other}");
        }
    }

    #[test]
    fn a_missing_face_stops_after_the_last_step_with_the_right_shape() {
        let mut history = history("offset_face");
        let why = "feature \"Shift\" failed: no face at [1, 2, 3]";
        let missing = read(&history, &rows("move_face"), why).unwrap();
        history.features.pop();
        let judge = |confirmed: &[usize], agreed: &[usize], bodies| {
            missing.judge(
                &history,
                &confirmed.iter().copied().collect(),
                &agreed.iter().copied().collect(),
                bodies,
            )
        };
        // A body that matches in shape is the source's, whatever SolidCraft finds on it.
        assert_eq!(judge(&[2], &[2], 1), None);
        let Some(Finding::Differs(row, why)) = judge(&[1], &[1, 2], 1) else {
            panic!("not a difference");
        };
        assert_eq!(row, 2);
        assert_eq!(
            why,
            "Edit 3: body differs from the source after this feature: it has no face where the \
             source has the one that Shift uses"
        );
        let Some(Finding::Differs(row, why)) = judge(&[0], &[0, 1, 2], 1) else {
            panic!("not a difference");
        };
        assert_eq!(row, 1);
        assert!(why.ends_with("; the steps from Edit 2 on could not be confirmed"));
        // On another body, or in a place nothing agrees with, the face proves nothing.
        for (agreed, bodies) in [(&[0, 1, 2][..], 2), (&[0, 1][..], 1)] {
            assert!(matches!(
                judge(&[0], agreed, bodies),
                Some(Finding::Doubtful(why)) if why.contains("may differ from the source")
            ));
        }
    }

    #[test]
    fn an_import_is_never_the_step_that_went_wrong() {
        let mut history = history("offset_face");
        let missing = MissingFace {
            step: "Shift".to_owned(),
        };
        history.features.pop();
        history.features[0]["type"] = json!("import");
        let none = Confirmed::new();
        let agreed: Confirmed = [2].into();
        assert!(matches!(
            missing.judge(&history, &none, &agreed, 1),
            Some(Finding::Differs(1, _))
        ));
        history.features.truncate(1);
        assert_eq!(missing.judge(&history, &none, &[0].into(), 1), None);
    }
}
