#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::super::infer::{self, Measure};
use super::super::{blend, extrude, prove_blends, Mapping, ResultCheck};
use super::*;
use dutchman_core::{FeatureOutcome, FeatureOutput, FeatureStatus, InferredAgainst};

fn matches() -> Result<Fit, String> {
    Ok(Fit::Matches(Measure {
        against: InferredAgainst::StoredBodies,
        deviation: None,
    }))
}

fn differs(why: &str) -> Result<Fit, String> {
    Ok(Fit::Differs(why.to_owned()))
}

fn neither(why: &str) -> Judged {
    Judged::Neither(why.to_owned())
}

/// A cut of two halves, each of which ends at a face that the source extends.
fn halves(why: Value) -> (History, Option<Extended>) {
    let end = json!({"direction": "negative", "distance": "0 mm", "to": [1.0, 2.0, 3.0]});
    let mut history = History {
        features: vec![
            json!({"id": 2, "type": "extrude", "extent": end, EXTENDED_END: why}),
            json!({"id": 3, "type": "extrude", "extent": end, EXTENDED_END: null}),
        ],
        ..Default::default()
    };
    let ends = take(&mut history.features);
    assert!(history
        .features
        .iter()
        .all(|row| row.get(EXTENDED_END).is_none()));
    (history, ends)
}

/// How many of the ends of `history` are extended.
fn extended(history: &History) -> usize {
    let is = |row: &&Value| row["extent"]["extend_to_face"] == true;
    history.features.iter().filter(is).count()
}

/// Judges both halves, with `answer` giving each comparison by whether they are extended. Gives
/// the judgment, how many ends are extended after it, and how often it was compared.
fn judged(why: Value, answer: impl Fn(bool) -> Result<Fit, String>) -> (Judged, usize, usize) {
    let (mut history, ends) = halves(why);
    let mut asked = 0;
    let judged = judge(&mut history, &ends.unwrap(), |history| {
        asked += 1;
        let on = extended(history);
        // The source extends both or none.
        assert!(on == 0 || on == 2);
        answer(on == 2)
    });
    (judged, extended(&history), asked)
}

#[test]
fn ends_that_only_match_extended_are_extended_together() {
    // The plain cut ends in the pocket it should widen, or SolidCraft refuses it.
    for plain in [differs("nothing removed"), Err("refused".to_owned())] {
        let answer = |on| if on { matches() } else { plain.clone() };
        assert_eq!(judged(Value::Null, answer), (Judged::Extended, 2, 2));
    }
}

#[test]
fn ends_that_match_at_the_faces_stay_as_they_are() {
    assert_eq!(judged(Value::Null, |_| matches()), (Judged::Plain, 0, 1));
}

#[test]
fn ends_that_nothing_proves_stay_and_say_why() {
    let either = "the extended end does not match the bodies the source stores after this step either: extended";
    let not_replayed = format!("{NOT_COMPARED}: no replay");
    let out_of_time = format!("{NOT_COMPARED}: no time");
    let refused = || Err("no replay".to_owned());
    let spent = || Ok(Fit::Exhausted("no time".to_owned()));
    for (plain, on, asks, wanted) in [
        (differs("plain"), differs("extended"), 2, neither(either)),
        (refused(), differs("extended"), 2, neither(either)),
        (refused(), refused(), 2, neither(&not_replayed)),
        (Ok(Fit::Unknown), matches(), 1, neither(NOT_COMPARED)),
        (spent(), matches(), 1, neither(&out_of_time)),
    ] {
        let answer = |extended| {
            if extended {
                on.clone()
            } else {
                plain.clone()
            }
        };
        assert_eq!(judged(Value::Null, answer), (wanted, 0, asks));
    }
    // SolidCraft can't extend these, so nothing is replayed for them.
    for why in [TAPER, NEWER] {
        let never = |_| -> Result<Fit, String> { panic!("compared") };
        assert_eq!(
            judged(json!(why), never),
            (Judged::Impossible(why.to_owned()), 0, 0)
        );
    }
}

#[test]
fn only_an_end_at_a_face_is_marked_and_says_what_it_cannot_do() {
    use crate::SolidCraftVersion as Version;
    let end = json!({"distance": "0 mm", "to": [0.0, 0.0, 1.0]});
    let of = |extent: &Value, target| mark(Some(extent), target);
    assert_eq!(of(&end, Version::V0_68_0), Some(Value::Null));
    assert_eq!(of(&end, Version::V0_52_0), Some(json!(NEWER)));
    let mut tapered = end.clone();
    tapered["taper"] = json!("3 deg");
    assert_eq!(of(&tapered, Version::V0_68_0), Some(json!(TAPER)));
    assert_eq!(of(&json!({"distance": "4 mm"}), Version::V0_68_0), None);
    assert!(take(&mut [json!({"id": 1, "type": "extrude"})]).is_none());
    assert_eq!(halves(Value::Null).1.unwrap().ids, [2, 3]);
}

#[test]
fn every_pass_has_the_same_time_and_gets_the_same_answers() {
    let second = Duration::from_secs(1);
    let ends = Comparisons::new(3 * second);
    let (history, _) = halves(Value::Null);
    let ask = |id: u64, answer: Option<Result<Fit, String>>| {
        ends.of(&history, id, |left| {
            left.set(left.get().saturating_sub(second));
            answer.expect("asked again")
        })
    };
    assert_eq!(ask(2, Some(differs("plain"))), differs("plain"));
    assert_eq!(ask(3, Some(matches())), matches());
    assert_eq!(ends.left.get(), second);
    for _ in 0..2 {
        ends.start();
        assert_eq!(ends.left.get(), 3 * second);
        // The same histories are not replayed again.
        assert_eq!(ask(2, None), differs("plain"));
        assert_eq!(ask(3, None), matches());
    }
    // So is that the time ran out, and a kept answer uses what the first one took off.
    let (mut other, _) = halves(Value::Null);
    extend(&mut other, &[2], true);
    let spent = || Ok(Fit::Exhausted("no time".to_owned()));
    for _ in 0..2 {
        ends.start();
        let answer = ends.of(&other, 2, |left| {
            left.set(second);
            spent()
        });
        assert_eq!((answer, ends.left.get()), (spent(), second));
    }
}

/// The plain and the extended end can both differ only because an earlier step, such as an
/// extrude of a face on its assumed side, is still wrong.
#[test]
fn only_a_match_is_final_while_a_proof_is_pending() {
    let (differs, _, _) = judged(Value::Null, |_| differs("an earlier step"));
    assert!(!differs.is_final(true) && differs.is_final(false));
    let (unplayed, _, _) = judged(Value::Null, |_| Err("no edges yet".to_owned()));
    assert!(!unplayed.is_final(true));
    for judged in [Judged::Plain, Judged::Extended] {
        assert!(judged.is_final(true));
    }
    let (never, _, _) = judged(json!(TAPER), |_| matches());
    assert!(never.is_final(true));
}

fn row(id: u64) -> FeatureOutcome {
    FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: FeatureOutput {
            ids: vec![id],
            ..Default::default()
        },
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

/// Proves a block, a cut at a place only its result shows, and a cut whose extended end waits for
/// its proof. `answer` gives each comparison by what it is for and how many ends are extended.
/// Gives the mapping, and for which step each comparison was.
fn proven(
    answer: impl Fn(ResultCheck, usize) -> Result<Fit, String>,
) -> (Mapping, Vec<(u64, ResultCheck)>) {
    let waits = |feature: usize| {
        let mut pending: blend::Pending = extrude::result_only();
        pending.feature = feature;
        pending.outcome = feature;
        pending.subject = format!("step {feature}");
        pending
    };
    let end = json!({"distance": "0 mm", "to": [1.0, 2.0, 3.0]});
    let mut placed = json!({"id": 2, "name": "Placed", "type": "extrude", "extent": end});
    placed[extrude::SHAPE_RESULT] = json!(false);
    placed[extrude::CURVED_OFFSET_RESULT] = json!("distance");
    let mut waiting = json!({"id": 3, "name": "Waiting", "type": "extrude", "extent": end});
    waiting[extrude::SHAPE_RESULT] = json!(false);
    let mut mapping = Mapping {
        notes: Report::default(),
        result: Ok(History {
            features: vec![
                json!({"id": 1, "name": "Block", "type": "extrude"}),
                placed,
                waiting,
            ],
            sources: [(1, 0), (2, 1), (3, 2)].into(),
            blends: vec![waits(1), waits(2)],
            extended_ends: [(
                3,
                Waiting {
                    ids: vec![3],
                    added: true,
                },
            )]
            .into(),
            mapped: 3,
            total: 3,
            next_id: 4,
            ..Default::default()
        }),
        features: vec![row(1), row(2), row(3)],
        references: History::default(),
        keep_sketches: false,
        withdrawn: Vec::new(),
    };
    let mut asked = Vec::new();
    prove_blends(
        &mut mapping,
        |_, _, _| Err("no replay".to_owned()),
        |_, _| infer::Fit::Unknown,
        |history, id, _, check| {
            asked.push((id, check));
            answer(check, extended(history))
        },
        |_, _, _| Ok(infer::Fit::Unknown),
        |_, _| Err(String::new()),
    );
    (mapping, asked)
}

#[test]
fn an_end_that_waited_is_settled_before_its_result_is_compared() {
    let (mapping, asked) = proven(|check, on| match check {
        ResultCheck::End if on == 0 => differs("plain"),
        _ => matches(),
    });
    assert_eq!(
        asked,
        [
            (2, ResultCheck::Shape),
            (3, ResultCheck::End),
            (3, ResultCheck::End),
            (3, ResultCheck::Shape),
        ]
    );
    let history = mapping.result.as_ref().unwrap();
    assert_eq!(history.features[2]["extent"]["extend_to_face"], true);
    assert!(history.extended_ends.is_empty());
    assert!(mapping.notes.losses().is_empty());
}

#[test]
fn nothing_is_settled_or_said_after_a_step_that_stops_the_history() {
    let (mapping, asked) = proven(|check, _| match check {
        ResultCheck::Shape => differs("another volume"),
        _ => matches(),
    });
    assert!(!asked.contains(&(3, ResultCheck::End)), "{asked:?}");
    assert_eq!(mapping.features[1].status, FeatureStatus::Blocked);
    assert!(mapping.notes.losses().is_empty());
}

#[test]
fn a_note_goes_with_the_step_it_is_about() {
    for dropped in [false, true] {
        let (mut mapping, _) = proven(|check, _| match check {
            ResultCheck::End => differs("other bodies"),
            _ => matches(),
        });
        let mut report = Report::default();
        report.append(std::mem::take(&mut mapping.notes));
        assert_eq!(report.losses()[0].code.as_deref(), Some(CODE));
        assert!(report.losses()[0].detail.starts_with(KEPT));
        if dropped {
            super::super::shorten(&mut mapping, 2, "a later check".to_owned());
        }
        mapping.withdraw_notes(&mut report);
        assert_eq!(report.losses().len(), usize::from(!dropped));
    }
}
