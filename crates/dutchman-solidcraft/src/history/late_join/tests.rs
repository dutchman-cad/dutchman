#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::infer::Measure;
use super::*;
use crate::verify::StoredBody;
use dutchman_core::{FeatureOutcome, InferredAgainst};
use serde_json::json;

fn row(kind: &str) -> FeatureOutcome {
    FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: Default::default(),
        name: None,
        kind: kind.to_owned(),
        status: FeatureStatus::Mapped,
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

/// A base, the join "Rib", a cut "Slot", the join "Lip", and a fillet "Round", with stored
/// bodies after the steps in `stored`.
fn mapping(stored: &[u64]) -> Mapping {
    let features: Vec<Value> = [
        (1, "new_body", "Base"),
        (2, "join", "Rib"),
        (3, "cut", "Slot"),
        (4, "join", "Lip"),
        (5, "", "Round"),
    ]
    .into_iter()
    .map(|(id, operation, name)| {
        json!({"id":id, "type":"extrude", "operation":operation, "name":name})
    })
    .collect();
    let mut history = History::default();
    for (row, id) in (1..=5).enumerate() {
        history.sources.insert(id, row);
    }
    for id in [2, 4] {
        history
            .late_joins
            .insert(id, Late::new(&format!("feature {id}"), None));
    }
    for id in stored {
        history.stored_bodies.insert(
            *id,
            vec![StoredBody {
                lengths: None,
                center: [0.0; 3],
                exact: true,
                volume: Some(1.0),
                faces: None,
            }],
        );
    }
    let rows = features.iter().map(|_| row("extrude")).collect();
    history.features = features;
    Mapping {
        notes: Default::default(),
        result: Ok(history),
        features: rows,
        references: Default::default(),
        keep_sketches: true,
        withdrawn: Vec::new(),
    }
}

fn matches() -> Result<Fit, String> {
    Ok(Fit::Matches(Measure {
        against: InferredAgainst::OriginalShape,
        deviation: None,
    }))
}

fn differs() -> Result<Fit, String> {
    Ok(Fit::Differs("a body's area".to_owned()))
}

/// Proves `mapping`, with a difference at the step `wrong`, and gives the comparisons asked.
fn proven(mapping: &mut Mapping, wrong: Option<u64>) -> Vec<(u64, bool, ResultCheck)> {
    let mut asked = Vec::new();
    prove(mapping, &mut |_, id, finished, check| {
        asked.push((id, finished, check));
        if wrong == Some(id) {
            differs()
        } else {
            matches()
        }
    });
    asked
}

fn names(mapping: &Mapping) -> Vec<&str> {
    let features = &mapping.result.as_ref().unwrap().features;
    features.iter().filter_map(|f| f["name"].as_str()).collect()
}

#[test]
fn each_join_is_compared_after_the_first_later_stored_step() {
    let mut kept = mapping(&[3]);
    assert_eq!(
        proven(&mut kept, None),
        [
            (3, false, ResultCheck::Shape),
            (5, true, ResultCheck::NextCut)
        ]
    );
    assert_eq!(names(&kept), ["Base", "Rib", "Slot", "Lip", "Round"]);
}

#[test]
fn joins_that_share_a_comparison_are_refused_together() {
    let mut mapping = mapping(&[]);
    assert_eq!(
        proven(&mut mapping, Some(5)),
        [(5, true, ResultCheck::NextCut)]
    );
    assert_eq!(names(&mapping), ["Base"]);
    assert_eq!(mapping.features[1].status, FeatureStatus::Blocked);
    let why = mapping.features[1].reason.as_deref().unwrap();
    assert!(
        why.contains("with the finished body: a body's area"),
        "{why}"
    );
}

#[test]
fn a_later_group_that_differs_keeps_the_earlier_one() {
    let mut mapping = mapping(&[3]);
    proven(&mut mapping, Some(5));
    assert_eq!(names(&mapping), ["Base", "Rib", "Slot"]);
    assert_eq!(mapping.features[3].status, FeatureStatus::Blocked);
}

#[test]
fn a_stopped_history_needs_a_later_stored_body() {
    let mut mapping = mapping(&[]);
    mapping.result.as_mut().unwrap().stop = Some("a later step".to_owned());
    assert!(proven(&mut mapping, None).is_empty());
    assert_eq!(names(&mapping), ["Base"]);
    let why = mapping.features[1].reason.as_deref().unwrap();
    assert!(why.contains("stops at a later step"), "{why}");
}

#[test]
fn an_unproven_place_is_compared_by_volume_after_a_later_step() {
    const PLACE: &str = "its place is not proven";
    let with_place = |stored: &[u64]| {
        let mut mapping = mapping(stored);
        let history = mapping.result.as_mut().unwrap();
        history.late_joins = [(3, Late::new("feature 3", Some((PLACE, 5.0))))].into();
        mapping
    };
    for (stored, asked) in [
        (&[4][..], (4, false, ResultCheck::Place(5.0))),
        (&[], (5, true, ResultCheck::Place(5.0))),
    ] {
        let mut kept = with_place(stored);
        assert_eq!(proven(&mut kept, None), [asked]);
        assert_eq!(names(&kept), ["Base", "Rib", "Slot", "Lip", "Round"]);
        let mut refused = with_place(stored);
        proven(&mut refused, Some(asked.0));
        assert_eq!(names(&refused), ["Base", "Rib"]);
        let why = refused.features[2].reason.as_deref().unwrap();
        assert!(why.starts_with(PLACE), "{why}");
    }
    // Centers and boxes alone prove no place.
    let mut unmeasured = with_place(&[4]);
    let history = unmeasured.result.as_mut().unwrap();
    history.stored_bodies.get_mut(&4).unwrap()[0].volume = None;
    let asked = proven(&mut unmeasured, None);
    assert_eq!(asked, [(5, true, ResultCheck::Place(5.0))]);
}

#[test]
fn only_a_join_with_no_proof_of_its_own_waits() {
    let mapping = mapping(&[4]);
    let history = mapping.result.as_ref().unwrap();
    let waiting: Vec<bool> = (0..5).map(|at| waits(history, at)).collect();
    assert_eq!(waiting, [false, true, false, false, false]);
}
