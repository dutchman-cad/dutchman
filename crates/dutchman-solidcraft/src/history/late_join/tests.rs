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

/// Proves `mapping`, with a difference at the step `wrong`, and gives the comparisons asked. No
/// state is stored right after a step.
fn proven(mapping: &mut Mapping, wrong: Option<u64>) -> Vec<(u64, bool, ResultCheck)> {
    let mut asked = Vec::new();
    prove(mapping, &mut |_, id, finished, check| {
        if check == ResultCheck::OwnState {
            return Ok(Fit::Unknown);
        }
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

/// [`mapping`] with the steps in `assumed` read on an assumption, and no open join.
fn assumed(stored: &[u64], assumed: &[u64]) -> Mapping {
    let mut mapping = mapping(stored);
    let history = mapping.result.as_mut().unwrap();
    history.late_joins = assumed
        .iter()
        .map(|id| {
            let late = Late::assumed(&format!("feature {id}"), "in which direction it runs");
            (*id, late)
        })
        .collect();
    mapping
}

#[test]
fn an_assumed_reading_is_compared_after_its_own_step_first() {
    let mut own = assumed(&[2, 3], &[2]);
    assert_eq!(proven(&mut own, None), [(2, false, ResultCheck::Reading)]);
    let mut later = assumed(&[3], &[2]);
    assert_eq!(proven(&mut later, None), [(3, false, ResultCheck::Reading)]);
    let mut end = assumed(&[], &[2]);
    assert_eq!(proven(&mut end, None), [(5, true, ResultCheck::Reading)]);
    for mapping in [own, later, end] {
        assert_eq!(names(&mapping), ["Base", "Rib", "Slot", "Lip", "Round"]);
    }
}

#[test]
fn an_assumed_reading_that_nothing_confirms_stops_the_history() {
    for (stored, wrong) in [(&[2][..], 2), (&[], 5)] {
        let mut mapping = assumed(stored, &[2]);
        proven(&mut mapping, Some(wrong));
        assert_eq!(names(&mapping), ["Base"]);
        assert_eq!(mapping.features[1].status, FeatureStatus::Blocked);
        let why = mapping.features[1].reason.as_deref().unwrap();
        assert!(why.contains("in which direction it runs"), "{why}");
    }
    // Centers without volumes, and no replay to compare with, confirm nothing either.
    let mut unmeasured = assumed(&[2], &[2]);
    let history = unmeasured.result.as_mut().unwrap();
    history.stored_bodies.get_mut(&2).unwrap()[0].volume = None;
    assert_eq!(
        proven(&mut unmeasured, None),
        [(5, true, ResultCheck::Reading)]
    );
    let mut offline = assumed(&[2], &[2]);
    prove(&mut offline, &mut |_, _, _, _| Ok(Fit::Unknown));
    assert_eq!(names(&offline), ["Base"]);
}

/// A history of `count` steps with stored bodies, all read on an assumption. Every comparison
/// from the step `wrong` on fails, or all time is spent after `left` comparisons.
fn many(count: u64, wrong: u64, left: usize) -> (Mapping, Vec<u64>) {
    let mut mapping = assumed(&[], &[]);
    let history = mapping.result.as_mut().unwrap();
    let body = StoredBody {
        lengths: None,
        center: [0.0; 3],
        exact: true,
        volume: Some(1.0),
        faces: None,
    };
    history.features.clear();
    history.sources.clear();
    for id in 1..=count {
        let feature = json!({"id":id, "type":"extrude", "name":format!("Step {id}")});
        history.features.push(feature);
        history.sources.insert(id, usize::try_from(id).unwrap() - 1);
        history.stored_bodies.insert(id, vec![body]);
        let late = Late::assumed(&format!("step {id}"), "where it ends");
        history.late_joins.insert(id, late);
    }
    mapping.features = (0..count).map(|_| row("extrude")).collect();
    let mut asked = Vec::new();
    prove(&mut mapping, &mut |_, id, _, check| {
        if check == ResultCheck::OwnState {
            return Ok(Fit::Unknown);
        }
        asked.push(id);
        if asked.len() > left {
            Ok(Fit::Exhausted("no time is left".to_owned()))
        } else if id >= wrong {
            differs()
        } else {
            matches()
        }
    });
    (mapping, asked)
}

#[test]
fn many_assumed_readings_share_a_few_comparisons_until_one_fails() {
    let (whole, asked) = many(40, 41, usize::MAX);
    assert_eq!(names(&whole).len(), 40);
    assert_eq!(asked, [5, 10, 15, 20, 25, 30, 35, 40]);
    // Halving finds the one step that is wrong, wherever it stands in its group.
    for wrong in 2..=40 {
        let (mapping, asked) = many(40, wrong, usize::MAX);
        let kept = usize::try_from(wrong).unwrap() - 1;
        assert_eq!(names(&mapping).len(), kept, "{wrong}");
        assert!(asked.len() <= READINGS + 3, "{wrong}: {asked:?}");
    }
    // When the time runs out, the steps confirmed so far stay.
    let (mapping, _) = many(40, 14, 3);
    assert_eq!(names(&mapping).len(), 10);
}

/// Proves `mapping`, whose steps `wrong` differ from the state stored after them, and whose steps
/// `silent` have none. Gives the comparisons asked, all others of which match.
fn proven_by_states(
    mapping: &mut Mapping,
    wrong: &[u64],
    silent: &[u64],
) -> Vec<(u64, bool, ResultCheck)> {
    let mut asked = Vec::new();
    prove(mapping, &mut |_, id, finished, check| {
        asked.push((id, finished, check));
        match check {
            ResultCheck::OwnState if silent.contains(&id) => Ok(Fit::Unknown),
            ResultCheck::OwnState if wrong.contains(&id) => differs(),
            _ => matches(),
        }
    });
    asked
}

#[test]
fn each_assumed_step_is_compared_with_the_state_after_it_first() {
    let own = |id| (id, false, ResultCheck::OwnState);
    let end = (5, true, ResultCheck::Reading);
    let mut each = assumed(&[], &[2, 3, 4]);
    assert_eq!(
        proven_by_states(&mut each, &[], &[]),
        [own(2), own(3), own(4)]
    );
    assert_eq!(names(&each).len(), 5);
    // Only a step whose own state says nothing is left to the finished body.
    let mut mixed = assumed(&[], &[2, 3, 4]);
    let asked = proven_by_states(&mut mixed, &[], &[3]);
    assert_eq!(asked, [own(2), own(3), own(4), end]);
    assert_eq!(names(&mixed).len(), 5);
}

#[test]
fn only_the_state_right_after_it_proves_an_assumed_face_pick() {
    let own = (2, false, ResultCheck::OwnState);
    let picked = |comparable: &[u64]| {
        let mut mapping = assumed(&[3], &[]);
        let history = mapping.result.as_mut().unwrap();
        let late = Late::assumed("feature 2", super::assumed::PICKED);
        history.late_joins = [(2, late.noting(Some("two more faces".to_owned())))].into();
        history.comparable = comparable.iter().copied().collect();
        mapping
    };
    let mut kept = picked(&[2]);
    assert_eq!(proven_by_states(&mut kept, &[], &[]), [own]);
    assert_eq!(names(&kept).len(), 5);
    let note = &kept.notes.losses()[0];
    assert_eq!(note.detail, "two more faces");
    // The state after a later step and the finished body would agree, and aren't asked.
    for (comparable, why) in [
        (&[3][..], "stores nothing right after the step"),
        (&[2, 3], "could not be compared closely enough"),
    ] {
        let mut silent = picked(comparable);
        assert_eq!(proven_by_states(&mut silent, &[], &[2]), [own]);
        assert_eq!(names(&silent), ["Base"]);
        let reason = silent.features[1].reason.as_deref().unwrap();
        assert!(reason.contains("which face it picks"), "{reason}");
        assert!(reason.contains(why), "{reason}");
        assert!(silent.notes.losses().is_empty());
    }
}

#[test]
fn a_state_after_a_later_step_speaks_before_the_finished_body() {
    let own = |id| (id, false, ResultCheck::OwnState);
    let later = (4, false, ResultCheck::Reading);
    for stops in [false, true] {
        let mut mapping = assumed(&[], &[2, 3]);
        let history = mapping.result.as_mut().unwrap();
        history.comparable = [4].into();
        history.stop = stops.then(|| "a later step".to_owned());
        let asked = proven_by_states(&mut mapping, &[], &[2, 3]);
        assert_eq!(asked, [own(2), own(3), later]);
        assert_eq!(names(&mapping).len(), 5);
    }
    // One that can't be compared after all leaves it to the finished body.
    let mut mapping = assumed(&[], &[2]);
    mapping.result.as_mut().unwrap().comparable = [4].into();
    let mut asked = Vec::new();
    prove(&mut mapping, &mut |_, id, finished, _| {
        asked.push((id, finished));
        if finished {
            matches()
        } else {
            Ok(Fit::Unknown)
        }
    });
    assert_eq!(asked, [(2, false), (4, false), (5, true)]);
    assert_eq!(names(&mapping).len(), 5);
}

#[test]
fn a_step_without_a_state_of_its_own_uses_the_time_kept_for_the_finished_body() {
    for (comparable, kept) in [(&[][..], 5), (&[3], 2)] {
        let mut mapping = assumed(&[], &[2, 3]);
        mapping.result.as_mut().unwrap().comparable = comparable.iter().copied().collect();
        prove(&mut mapping, &mut |_, id, _, check| match check {
            ResultCheck::OwnState if id == 3 => Ok(Fit::Exhausted("the time ran out".to_owned())),
            _ => matches(),
        });
        assert_eq!(names(&mapping).len(), kept);
    }
}

#[test]
fn a_finished_body_that_agrees_does_not_excuse_a_wrong_step() {
    // The step after it is not even looked at.
    let mut wrong = assumed(&[], &[2, 3, 4]);
    let asked = proven_by_states(&mut wrong, &[3], &[]);
    assert_eq!(asked, [2, 3].map(|id| (id, false, ResultCheck::OwnState)));
    assert_eq!(names(&wrong), ["Base", "Rib"]);
    let why = wrong.features[2].reason.as_deref().unwrap();
    assert!(why.contains("compared after the step"), "{why}");
    // A finished body with a wrong step in it says nothing of the step before.
    let mut before = assumed(&[], &[2, 3]);
    let asked = proven_by_states(&mut before, &[3], &[2]);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(names(&before), ["Base"]);
    let why = before.features[1].reason.as_deref().unwrap();
    assert!(why.contains("missing or not known closely"), "{why}");
    // Nor does the proof that an open join or a stated place needs anyway.
    for late in [
        Late::new("feature 2", None),
        Late::new("feature 2", Some(("its place is not proven", 5.0))),
    ] {
        let reading = Late::assumed("feature 2", "in which direction it runs");
        let mut both = assumed(&[3], &[]);
        both.result.as_mut().unwrap().late_joins = [(2, late.after(Some(&reading)))].into();
        proven_by_states(&mut both, &[2], &[]);
        assert_eq!(names(&both), ["Base"]);
    }
}

#[test]
fn assumed_readings_of_a_stopped_history_use_the_state_after_their_own_step() {
    let stopped = |stored: &[u64]| {
        let mut mapping = assumed(stored, &[2, 3, 4]);
        mapping.result.as_mut().unwrap().stop = Some("a later step".to_owned());
        mapping
    };
    let mut each = stopped(&[]);
    assert_eq!(proven_by_states(&mut each, &[], &[]).len(), 3);
    assert_eq!(names(&each).len(), 5);
    let mut wrong = stopped(&[]);
    proven_by_states(&mut wrong, &[3], &[]);
    assert_eq!(names(&wrong), ["Base", "Rib"]);
    // Nothing stored that could be compared.
    let mut unknown = stopped(&[]);
    prove(&mut unknown, &mut |_, _, _, _| Ok(Fit::Unknown));
    assert_eq!(names(&unknown), ["Base"]);
    let why = unknown.features[1].reason.as_deref().unwrap();
    assert!(why.contains("known closely enough to compare"), "{why}");
}

#[test]
fn a_join_or_a_place_that_was_also_assumed_says_both() {
    let reading = Late::assumed("step 2", "in which direction it runs");
    let join = Late::new("step 2", None).after(Some(&reading));
    let place = Late::new("step 2", Some(("its place is not proven", 5.0))).after(Some(&reading));
    for (late, own, check) in [
        (join, UNPROVEN, ResultCheck::Reading),
        (place, "its place is not proven", ResultCheck::Place(5.0)),
    ] {
        let mut mapping = assumed(&[3], &[]);
        mapping.result.as_mut().unwrap().late_joins = BTreeMap::from([(2, late)]);
        assert_eq!(proven(&mut mapping, Some(3)), [(3, false, check)]);
        let why = mapping.features[1].reason.as_deref().unwrap();
        assert!(why.starts_with(own), "{why}");
        assert!(why.contains("in which direction it runs"), "{why}");
    }
    assert_eq!(
        Late::new("step 2", None).after(None),
        Late::new("step 2", None)
    );
}
