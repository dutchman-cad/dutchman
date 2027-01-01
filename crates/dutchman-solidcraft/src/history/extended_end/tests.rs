#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::infer::Measure;
use super::*;

fn matches() -> Result<Fit, String> {
    Ok(Fit::Matches(Measure {
        against: dutchman_core::InferredAgainst::StoredBodies,
        deviation: None,
    }))
}

fn differs(why: &str) -> Result<Fit, String> {
    Ok(Fit::Differs(why.to_owned()))
}

/// Settles a cut of two halves, whose first one ends at a face, with `answer` giving each
/// comparison by whether the face is extended. Gives whether it changed, the two extents, how
/// often it was compared, and the notes.
fn settled(
    why: Value,
    answer: impl Fn(bool) -> Result<Fit, String>,
) -> (bool, [Value; 2], usize, Report) {
    let plain = json!({"direction": "negative", "distance": "0 mm", "to": [1.0, 2.0, 3.0]});
    let blind = json!({"direction": "positive", "distance": "5 mm"});
    let mut rows = [
        json!({"id": 2, "type": "extrude", "extent": plain, EXTENDED_END: why}),
        json!({"id": 3, "type": "extrude", "extent": blind}),
    ];
    assert!(collect(&mut rows));
    assert!(rows[0].get(EXTENDED_END).is_none());
    let mut history = History {
        features: rows.to_vec(),
        ..Default::default()
    };
    let (mut notes, mut asked) = (Report::default(), 0);
    let changed = settle(
        &mut history,
        1,
        "cut",
        &mut notes,
        &mut |history: &mut History, id, last, check| {
            assert_eq!((id, last, check), (3, false, ResultCheck::OwnState));
            asked += 1;
            answer(history.features[0]["extent"]["extend_to_face"] == true)
        },
    );
    assert!(history.features[1].get(EXTENDED_END).is_none());
    let extents = [0, 1].map(|at| history.features[at]["extent"].clone());
    assert_eq!(extents[1], blind);
    (changed, extents, asked, notes)
}

fn note(notes: &Report) -> &str {
    let [loss] = notes.losses() else {
        panic!("one note: {:?}", notes.losses());
    };
    assert_eq!(loss.code.as_deref(), Some(CODE));
    &loss.detail
}

#[test]
fn a_cut_that_only_removes_material_with_its_face_extended_is_extended() {
    // The plain cut ends in the pocket it should widen, or SolidCraft refuses it.
    for plain in [differs("nothing removed"), Err("refused".to_owned())] {
        let (changed, extents, asked, notes) = settled(Value::Null, |extended| {
            if extended {
                matches()
            } else {
                plain.clone()
            }
        });
        assert!(changed);
        assert_eq!(extents[0]["extend_to_face"], true);
        assert_eq!(asked, 2);
        assert!(notes.losses().is_empty());
    }
}

#[test]
fn an_end_that_matches_at_the_face_stays_as_it_is() {
    let (changed, extents, asked, notes) = settled(Value::Null, |_| matches());
    assert!(!changed);
    assert!(extents[0].get("extend_to_face").is_none());
    assert_eq!(asked, 1);
    assert!(notes.losses().is_empty());
}

#[test]
fn an_end_that_nothing_proves_stays_at_the_face_and_says_so() {
    for (why, plain, extended, asks, said) in [
        (
            Value::Null,
            differs("plain"),
            differs("extended"),
            2,
            "either: extended",
        ),
        (
            Value::Null,
            differs("plain"),
            Err("no replay".to_owned()),
            2,
            "no replay",
        ),
        (Value::Null, Ok(Fit::Unknown), matches(), 1, NO_STATE),
        (json!(TAPER), differs("plain"), matches(), 1, TAPER),
        (json!(NEWER), Ok(Fit::Unknown), matches(), 1, NEWER),
    ] {
        let (changed, extents, asked, notes) =
            settled(why, |on| if on { extended.clone() } else { plain.clone() });
        assert!(!changed);
        assert!(extents[0].get("extend_to_face").is_none());
        assert_eq!(asked, asks);
        let note = note(&notes);
        assert!(note.starts_with(KEPT) && note.contains(said), "{note}");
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
    assert!(!collect(&mut [json!({"id": 1, "type": "extrude"})]));
}
