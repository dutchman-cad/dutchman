#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, TAU};

use dutchman_core::{FeatureOutcome, InferredAgainst};

use super::super::infer::Measure;
use super::open_region::Region;
use super::*;

const FRAME: [V; 4] = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn lines(points: &[P]) -> Vec<Value> {
    points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(a, b)| {
            json!({"geometry":{"kind":"line",
            "start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
        })
        .collect()
}

/// A bulge above the base `-5..5 × -3..1`, its free ends above it.
fn join(holds: Option<&dyn Fn(P) -> bool>) -> Result<Vec<Value>, String> {
    let base = Region::read(
        &lines(&[
            [-5.0, -3.0],
            [5.0, -3.0],
            [5.0, 1.0],
            [-5.0, 1.0],
            [-5.0, -3.0],
        ]),
        |p| p,
    )
    .unwrap();
    let bulge = lines(&[[-2.0, 2.0], [-2.0, 4.0], [2.0, 4.0], [2.0, 2.0]]);
    enclose_join(&bulge, Some("right"), &base, holds)
}

#[test]
fn a_stored_box_rules_out_a_closing_that_leaves_it() {
    let absent = join(None).unwrap();
    let whole: Corners = ([-5.0, -3.0, 0.0], [5.0, 4.0, 2.0]);
    let fits = |p| extruded(FRAME, (0.0, 2.0), whole, p);
    assert_eq!(join(Some(&fits)).unwrap(), absent);
    // The closing edge runs at y = 1, under the box.
    let above: Corners = ([-5.0, 1.8, 0.0], [5.0, 4.0, 2.0]);
    let under = |p| extruded(FRAME, (0.0, 2.0), above, p);
    assert_eq!(join(Some(&under)).unwrap_err(), OUTSIDE_BOX);
    // The sweep reaches z = 2, over the box.
    let thin: Corners = ([-5.0, -3.0, 0.0], [5.0, 4.0, 1.0]);
    let over = |p| extruded(FRAME, (0.0, 2.0), thin, p);
    assert_eq!(join(Some(&over)).unwrap_err(), OUTSIDE_BOX);
}

#[test]
fn a_turn_stays_in_the_box_only_toward_its_own_side() {
    let turn = |angle: f64, symmetric| Turn {
        origin: [0.0; 3],
        direction: [1.0, 0.0, 0.0],
        angle,
        symmetric,
    };
    // A quarter turn of the point (5, 8) from +y towards +z.
    let quarter: Corners = ([4.0, 0.0, 0.0], [6.0, 8.0, 8.0]);
    let holds = |turn| revolved(FRAME, turn, quarter, [5.0, 8.0]);
    assert!(holds(turn(FRAC_PI_2, false)));
    assert!(!holds(turn(-FRAC_PI_2, false)));
    assert!(!holds(turn(FRAC_PI_2, true)));
    assert!(!holds(turn(TAU, false)));
}

#[test]
fn equal_closings_are_one_and_the_marks_leave_the_rows() {
    let rows = join(None).unwrap();
    assert!(same_region(&rows, &rows));
    assert!(!same_region(&rows, rows.get(1..).unwrap()));

    let definition = json!({"body_box":[[0.0,0.0,0.0],[1.0,2.0,3.0]]});
    let evidence = Evidence::read(&definition);
    assert_eq!(Evidence::read(&json!({})), Evidence::default());
    let mut marked = mapping();
    let history = marked.result.as_mut().unwrap();
    evidence.mark(&mut history.features[1]);
    let boxed = ([0.0; 3], [1.0, 2.0, 3.0]);
    assert_eq!(take(&mut marked), [(2, boxed)]);
    assert!(take(&mut marked).is_empty());
}

fn outcome() -> FeatureOutcome {
    FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: Default::default(),
        name: None,
        kind: "extrude".to_owned(),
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

/// A base, a join that waits for a proof, and a last step, in a history that stops later.
fn mapping() -> Mapping {
    let mut history = History::default();
    for (row, id) in (1..=3).enumerate() {
        history.sources.insert(id, row);
        history
            .features
            .push(json!({"id":id,"type":"extrude","operation":"join"}));
    }
    history.late_joins.insert(2, "feature 2".to_owned());
    history.stop = Some("a later step".to_owned());
    Mapping {
        notes: Default::default(),
        result: Ok(history),
        features: (0..3).map(|_| outcome()).collect(),
        references: Default::default(),
        keep_sketches: true,
        withdrawn: Vec::new(),
    }
}

/// Runs the box check for the join, and says whether the join still waits for its proof.
fn checked(fit: Fit) -> (Mapping, bool) {
    let mut mapping = mapping();
    let mut fit = Some(fit);
    refuse(
        &mut mapping,
        &[(2, ([0.0; 3], [1.0; 3]))],
        &mut |_, id, _, _| {
            assert_eq!(id, 2);
            Ok(fit.take().unwrap())
        },
    );
    let waits = mapping
        .result
        .as_ref()
        .is_ok_and(|history| history.late_joins.contains_key(&2));
    (mapping, waits)
}

#[test]
fn a_box_can_refuse_a_join_and_never_proves_it() {
    let (kept, waits) = checked(Fit::Matches(Measure {
        against: InferredAgainst::OriginalShape,
        deviation: None,
    }));
    assert!(waits);
    assert_eq!(kept.features[1].status, FeatureStatus::Mapped);
    let (refused, _) = checked(Fit::Differs("its box".to_owned()));
    assert_eq!(refused.features[1].status, FeatureStatus::Blocked);
    assert_eq!(refused.features[1].reason.as_deref(), Some("its box"));
}
