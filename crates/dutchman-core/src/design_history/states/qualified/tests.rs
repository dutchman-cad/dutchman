//! The loss texts are the ones cadmpeg 0.7.11 writes, with made-up ids. A new pin whose texts
//! differ makes the states unusable: `the_losses_of_real_designs_are_understood` in
//! `measures/tests.rs` notices that.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::design_history::tests::{block, feature_id};
use crate::{Report, Severity};

const SCOPE: &str = "test:design:product-definition#1";
const STREAM: &str = "Asset[Active]/Breps.BlobParts/BREP.1.smbh";

fn read(rows: &[(&str, &str)], top: bool) -> Qualifiers {
    let mut report = Report::default();
    for (code, detail) in rows {
        report.push_coded(Severity::Info, *code, code, *detail);
    }
    Qualifiers::read(report.losses(), &block(None), "Synthetic", top)
}

fn of(code: &str, text: &str) -> Option<Assumed> {
    read(&[(code, &format!("scope {SCOPE}: {text}"))], true).of(SCOPE, |_| true)
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn nothing_reported_means_nothing_is_assumed() {
    let none = read(
        &[
            ("f3d/history.sketch-owner-assumed", "scope x: unrelated"),
            ("f3d/history.timeline-group-unread", "timeline x: unrelated"),
            ("history/body-mismatch", "scope y: unrelated"),
        ],
        true,
    );
    assert_eq!(none.of(SCOPE, |_| true), Some(Assumed::default()));
}

#[test]
fn inferred_and_held_states_name_their_features() {
    let one = feature_id(1);
    for (code, text) in [
        (
            "f3d/history.state-inferred",
            format!("the state after feature {one} is taken to be state 7 of {STREAM}: its parameter scope binds none of them."),
        ),
        (
            "f3d/history.state-inferred",
            format!("the states after features {one}, {one} are inferred: its stored states do not meet."),
        ),
        (
            "f3d/history.state-held",
            format!("features {one} store no history state: the state after each is taken to be the state that each history holds at it, as such an item changes no history."),
        ),
    ] {
        let found = of(code, &text).unwrap();
        assert!(found.inferred.iter().map(|(id, _)| id).eq([&one]), "{text}");
        assert!(found.bodies.is_empty() && !found.too_few);
    }
}

#[test]
fn inherited_and_given_away_bodies_are_named() {
    let both = set(&["test:model:body#1", "test:model:body#2"]);
    let ids = "test:model:body#1, test:model:body#2";
    for (code, text) in [
        (
            "f3d/history.state-body-inherited",
            format!("the states after its timeline items hold the current bodies {ids} as the current geometry does, also before the item that makes them: they lie in no model blob with a history, and no timeline item is joined to them."),
        ),
        (
            "f3d/history.state-member-body-inherited",
            format!("the states after its timeline items hold the current bodies {ids} as the current geometry does, also before the item that places them: they lie in other documents of the archive."),
        ),
        (
            "f3d/history.state-body-consumer-unresolved",
            format!("the states after its timeline items keep the bodies {ids} whose removal has no one known timeline item: the head of {STREAM} holds them, and the consuming scopes record 7 of Design/BulkStream.dat, record 9 of Design/BulkStream.dat select them."),
        ),
        (
            "f3d/history.state-owner-assumed",
            format!("the states after its timeline items give the bodies {ids} of {STREAM} the owner {SCOPE} of the current bodies of that history; the file states no owner for them."),
        ),
        (
            "f3d/assembly.component-body-owner-fallback",
            format!("the states after its timeline items give the consumed bodies {ids} of {STREAM} the owner {SCOPE} that their entity cluster places them in, because their body-map pairs state no Body-container component owner."),
        ),
    ] {
        assert_eq!(of(code, &text).unwrap().bodies, both, "{text}");
    }
}

#[test]
fn the_bodies_of_several_losses_of_one_scope_are_collected() {
    let code = "f3d/history.state-body-consumer-unresolved";
    let loss = |body: &str| {
        format!("scope {SCOPE}: the states after its timeline items keep the bodies {body} whose removal has no one known timeline item: the head of {STREAM} holds them, and the consuming scopes record 7 of Design/BulkStream.dat select them.")
    };
    let (one, two) = (loss("test:model:body#1"), loss("test:model:body#2"));
    let found = read(&[(code, &one), (code, &two)], true).of(SCOPE, |_| true);
    assert_eq!(
        found.unwrap().bodies,
        set(&["test:model:body#1", "test:model:body#2"])
    );
}

#[test]
fn omitted_bodies_leave_only_the_count_unusable() {
    for text in [
        format!("the states after its timeline items omit the bodies test:model:body#9 of the head of {STREAM}: the owner of their body-map pairs is not known."),
        format!("the states after its timeline items join no body to the body-map pairs 4:2 of {STREAM}: their keys select no body of its head."),
        format!("the states after its timeline items omit the states of {STREAM}, whose head names no body: its stored states contradict each other."),
    ] {
        let found = of("f3d/history.state-body-omitted", &text).unwrap();
        // The omitted body is in no state, so it need not be one the document holds.
        assert_eq!(found, Assumed { too_few: true, ..Assumed::default() });
    }
}

#[test]
fn omitted_bodies_are_known_by_the_scope_and_the_names_of_their_losses() {
    let code = "f3d/history.state-body-omitted";
    let doubts = |details: &[String]| {
        let mut report = Report::default();
        for detail in details {
            report.push_coded(Severity::Info, code, code, detail.as_str());
        }
        Doubts::read(report.losses(), &block(None))
    };
    let omit = |scope: &str, rest: &str| {
        format!("scope {scope}: the states after its timeline items {rest}")
    };
    let named = |scope: &str, bodies: &str| {
        let rest = format!("omit the bodies {bodies} of the head of {STREAM}: the owner of their body-map pairs is not known.");
        omit(scope, &rest)
    };
    let (one, two) = ("test:model:body#1", "test:model:body#2");
    assert_eq!(doubts(&[]).left_out(SCOPE), LeftOut::Nothing);
    // Two losses of one scope, and one that names several bodies.
    for losses in [
        vec![named(SCOPE, one), named(SCOPE, two)],
        vec![named(SCOPE, &format!("{one}, {two}"))],
    ] {
        let found = doubts(&losses);
        let expected = LeftOut::Bodies(BTreeSet::from([one, two]));
        assert_eq!(found.left_out(SCOPE), expected);
        assert_eq!(found.left_out("test:other"), LeftOut::Nothing);
    }
    // These name no body, which a second loss that does can't mend.
    for rest in [
        format!("omit the states of {STREAM}, whose head names no body: its stored states contradict each other."),
        format!("join no body to the body-map pairs 4:2 of {STREAM}: their keys select no body of its head."),
    ] {
        for losses in [
            vec![omit(SCOPE, &rest)],
            vec![named(SCOPE, one), omit(SCOPE, &rest)],
            vec![omit(SCOPE, &rest), named(SCOPE, one)],
        ] {
            let found = doubts(&losses);
            assert_eq!(found.left_out(SCOPE), LeftOut::Unknown, "{losses:?}");
            assert_eq!(found.left_out("test:other"), LeftOut::Nothing);
        }
    }
    // cadmpeg gives a merged design's scope the id it has here. One that isn't here can be any.
    let merged = doubts(&[format!("xref Bracket: {}", named(SCOPE, one))]);
    assert_eq!(
        merged.left_out(SCOPE),
        LeftOut::Bodies(BTreeSet::from([one]))
    );
    assert_eq!(merged.left_out("test:other"), LeftOut::Nothing);
    let elsewhere = doubts(&[named("test:elsewhere", one)]);
    assert!(elsewhere.left_out(SCOPE).may_be(one));
    assert!(!elsewhere.left_out(SCOPE).may_be(two));
}

#[test]
fn the_bodies_of_a_step_count_only_beside_an_omission_and_in_the_known_words() {
    let count = |omitted: bool, texts: &[&str]| {
        let mut report = Report::default();
        if omitted {
            let code = "f3d/history.state-body-omitted";
            let detail = format!("scope {SCOPE}: the states after its timeline items omit the bodies test:model:body#9 of the head of {STREAM}: the owner of their body-map pairs is not known.");
            report.push_coded(Severity::Info, code, code, detail);
        }
        for text in texts {
            let code = "f3d/feature.output-body-unbound";
            report.push_coded(Severity::Info, code, code, *text);
        }
        Doubts::read(report.losses(), &block(None)).unbound_outputs("s")
    };
    let known = "s has 2 affected body slots without a unique active body in its BREP namespace.";
    assert_eq!(count(true, &[known]), Some(2));
    assert_eq!(count(true, &[&known.replace("slots", "slot(s)")]), Some(2));
    assert_eq!(count(false, &[known]), None);
    // Counted twice, for another design, and in other words.
    assert_eq!(count(true, &[known, known]), None);
    for text in [
        format!("xref Bracket: {known}"),
        known.replace(
            "namespace.",
            "namespace and without a body in the stored state after the feature.",
        ),
        "s has a Base Feature body binding without a unique active body in its BREP namespace."
            .to_owned(),
    ] {
        assert_eq!(count(true, &[&text]), None, "{text}");
    }
}

#[test]
fn a_loss_that_no_longer_reads_makes_its_scope_unusable() {
    for (code, text) in [
        // Another wording, a feature the design doesn't have, and an empty list.
        ("f3d/history.state-inferred", "feature 1 has an inferred state."),
        (
            "f3d/history.state-inferred",
            "the state after feature test:design:feature#77 is taken to be state 1 of x: y.",
        ),
        (
            "f3d/history.state-body-inherited",
            "the states after its timeline items hold the current bodies  as the current geometry does",
        ),
        ("f3d/history.state-body-omitted", "some bodies are missing."),
    ] {
        assert_eq!(of(code, text), None, "{code}: {text}");
    }
    let unknown_body = read(
        &[(
            "f3d/history.state-body-inherited",
            &format!("scope {SCOPE}: the states after its timeline items hold the current bodies test:model:body#5 as the current geometry does, also"),
        )],
        true,
    );
    assert_eq!(
        unknown_body.of(SCOPE, |body| body == "test:model:body#1"),
        None
    );
    assert!(unknown_body.of(SCOPE, |_| true).is_some());
}

#[test]
fn codes_that_take_nothing_away_are_read_whatever_their_text() {
    for code in [
        "f3d/history.state-poses-assumed",
        "f3d/history.state-name-inherited",
        "f3d/assembly.component-body-owner-placement-agreed",
    ] {
        let found = read(&[(code, "worded in any way")], true);
        assert_eq!(
            found.of(SCOPE, |_| true),
            Some(Assumed::default()),
            "{code}"
        );
        assert!(!found.owners_unsure && found.unreadable().is_empty());
    }
}

#[test]
fn an_uncertain_owner_leaves_the_states_but_not_their_owners() {
    for (code, text) in [
        (
            "f3d/assembly.component-body-owner-unresolved",
            "2 solved body bindings have no unique admitted Body-container component owner.",
        ),
        (
            "f3d/assembly.component-body-owner-roster-assumed",
            "2 solved body binding(s) are in a Body container whose owner is not a component definition; the component definition of the roster that lists that owner is assumed to own them, and each occurrence of it places them (DR-114)",
        ),
        // The other text of the code that also names bodies of states, and any new one.
        (
            "f3d/assembly.component-body-owner-fallback",
            "2 solved body bindings keep their stored frames because their Body-container component ownership is unadmitted.",
        ),
    ] {
        let found = read(&[(code, text)], true);
        assert!(found.owners_unsure, "{code}");
        assert_eq!(found.of(SCOPE, |_| true), Some(Assumed::default()));
        assert!(found.unreadable().is_empty());
        // A referenced design's owners say nothing about this one's.
        let other = format!("xref Bracket: {text}");
        assert!(!read(&[(code, &other)], true).owners_unsure);
        let quoted = format!("xref \"Bracket\": {text}");
        assert!(!read(&[(code, &quoted)], true).owners_unsure);
        for own in ["Synthetic", "\"Synthetic\""] {
            let own = format!("xref {own}: {text}");
            assert!(read(&[(code, &own)], false).owners_unsure, "{own}");
        }
    }
    let moved = format!("scope {SCOPE}: the states after its items hand over the bodies x.");
    let found = read(
        &[("f3d/assembly.component-body-owner-fallback", &moved)],
        true,
    );
    assert!(found.owners_unsure);
}

#[test]
fn a_damaged_history_or_an_open_marker_leaves_no_state() {
    let damaged = "An ASM history span remains opaque because record framing failed: x.";
    let code = "f3d/history.record-framing-failed";
    assert_eq!(read(&[(code, damaged)], true).of(SCOPE, |_| true), None);
    let other = format!("xref Bracket: {damaged}");
    assert!(read(&[(code, &other)], true).of(SCOPE, |_| true).is_some());

    let design = block(None);
    let timeline = design.design.scopes[0].roots[0].as_str();
    for (code, text) in [
        (
            "f3d/history.rollback-unread",
            "rollback marker not read; stated built through its last item",
        ),
        (
            "f3d/history.rollback-bound-unread",
            "the item before the first rolled-back item is unread; the rollback marker can stand before it",
        ),
    ] {
        let known = format!("timeline {timeline}: {text}");
        let found = read(&[(code, &known)], true);
        assert_eq!(found.of(SCOPE, |_| true), None);
        assert!(found.unreadable().is_empty());
        // Any scope may be the one of a timeline that isn't known.
        let unknown = format!("timeline test:other: {text}");
        assert_eq!(read(&[(code, &unknown)], true).of(SCOPE, |_| true), None);
    }
}

#[test]
fn unread_states_say_what_is_missing() {
    let one = feature_id(1);
    let code = "f3d/history.state-unread";
    for text in [
        format!("the states after features {one} are not stated: they store no history state, and the members and poses after them are not read."),
        format!("the state after feature {one} is not stated: its scope tail is not read. The item is taken to commit no history state, and the states of the other items are their own stored states."),
        format!("the states after features {one}, {one} are not stated: they lie in a timeline after the first of the scope."),
    ] {
        let found = of(code, &text).unwrap();
        assert_eq!(found, Assumed { missing: true, unread: set(&[&one]), ..Assumed::default() }, "{text}");
    }
    let before = format!("the state before feature {one} is not stated: state 3 of {STREAM} holds a body, and no earlier timeline item has a state of that history.");
    let at = |history: Option<&str>| BTreeSet::from([(one.clone(), history.map(str::to_owned))]);
    // A stream whose name can't be tied to the ids of its bodies names no history.
    let other = before.replace(STREAM, "x.smbh");
    assert_eq!(of(code, &other).unwrap().unborn, at(None));
    assert_eq!(of(code, &before).unwrap().unborn, at(Some("1.smbh")));
    let tail = format!("no timeline position joins the states 8, 9 of {STREAM}, which it stores after state 7 of feature {one}. They are the states of scopes that the timeline does not list, or of items whose scope tail is not read; the current state is taken to hold their change.");
    let code = "f3d/history.state-tail-assumed";
    assert_eq!(
        of(code, &tail).unwrap(),
        Assumed {
            short: at(Some("1.smbh")),
            ..Assumed::default()
        }
    );
    let other = tail.replace(STREAM, "x.smbh");
    assert_eq!(of(code, &other).unwrap().short, at(None));
    assert_eq!(
        history_of("f3d:brep/0-1.smbh/brep:entity#2"),
        Some("0-1.smbh")
    );
    assert_eq!(history_of("f3d:brep:entity#2"), None);
    let unknown = tail.replace(&one, "test:design:feature#77");
    assert_eq!(of(code, &unknown), None);
}

#[test]
fn a_scope_without_states_has_none_whatever_the_reason() {
    let code = "f3d/history.states-unread";
    for (text, understood) in [
        (
            "the states after its timeline items are not stated: it has no current body.",
            true,
        ),
        ("its document has no history sources.", true),
        ("its stored states are not read: x", true),
        ("worded in another way.", false),
    ] {
        let detail = format!("scope {SCOPE}: {text}");
        let found = read(&[(code, &detail)], true);
        assert_eq!(found.of(SCOPE, |_| true), None, "{text}");
        assert_eq!(found.unreadable().is_empty(), understood, "{text}");
    }
    // This one is about bodies the design ends with that no state holds.
    let few = "the stored states do not establish production of bodies test:model:body#1.";
    assert_eq!(
        of(code, few),
        Some(Assumed {
            too_few: true,
            ..Assumed::default()
        })
    );
}

#[test]
fn a_new_code_of_a_known_family_is_never_ignored() {
    for code in [
        "f3d/history.state-guessed",
        "f3d/history.states-merged",
        "f3d/history.rollback-moved",
        "f3d/history.record-skipped",
        "f3d/assembly.component-body-owner-swapped",
    ] {
        let scoped = format!("scope {SCOPE}: something new.");
        for detail in [scoped.as_str(), "something new."] {
            let found = read(&[(code, detail)], true);
            assert_eq!(found.of(SCOPE, |_| true), None, "{code}");
            assert_eq!(found.unreadable().len(), 1, "{code}");
        }
        assert!(read(&[(code, "xref Bracket: something new.")], true)
            .of(SCOPE, |_| true)
            .is_some());
    }
}

#[test]
fn a_loss_about_another_design_is_left_to_that_design() {
    let code = "f3d/history.state-inferred";
    let text = |scope: &str| {
        format!(
            "scope {scope}: the state after feature {} is taken to be state 1 of x: y.",
            feature_id(1)
        )
    };
    let other = format!("xref Bracket: {}", text("other:definition#1"));
    // The converted design, with a loss of a design it references.
    assert!(read(&[(code, &other)], true).of(SCOPE, |_| true).is_some());
    // Its own scope is recognized behind any prefix.
    let own = format!("xref Synthetic: {}", text(SCOPE));
    let found = read(&[(code, &own)], false).of(SCOPE, |_| true).unwrap();
    assert!(found.inferred.iter().map(|(id, _)| id).eq([&feature_id(1)]));
    // A loss that can only be about this design, and names no scope it has.
    let lost = format!("xref Synthetic: {}", text("other:definition#1"));
    assert_eq!(read(&[(code, &lost)], false).of(SCOPE, |_| true), None);
    let bare = text("other:definition#1");
    assert_eq!(read(&[(code, &bare)], true).of(SCOPE, |_| true), None);
    assert!(read(&[(code, &bare)], false).of(SCOPE, |_| true).is_some());
}

#[test]
fn a_derived_base_whose_history_was_assumed_gives_no_evidence_at_its_step() {
    let code = "f3d/history.derived-base-history-assumed";
    let record = "f3d:Design/BulkStream.dat:design-parameter-scope#7";
    let mut design = block(None);
    let step = design
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id.as_str() == feature_id(1))
        .unwrap();
    step.native_ref = Some(cadmpeg_ir::ids::Identity::new(record).unwrap());
    let read = |detail: &str| {
        let mut report = Report::default();
        report.push_coded(Severity::Info, code, code, detail);
        Qualifiers::read(report.losses(), &design, "Synthetic", true)
    };
    let text = |record: &str| {
        format!("scope {record}: it is taken to commit its states to f3d:asm-history#1, and the Design body map does not name the BREP blob of that history for each of its saved result bodies.")
    };
    let found = read(&text(record));
    assert_eq!(
        found.of(SCOPE, |_| true),
        Some(Assumed {
            inferred: BTreeSet::from([(feature_id(1), None)]),
            ..Assumed::default()
        })
    );
    assert!(found.unreadable().is_empty());
    // Another design's says nothing here. One that names no step here could mean any.
    let other = format!("xref Bracket: {}", text(record));
    assert_eq!(read(&other).of(SCOPE, |_| true), Some(Assumed::default()));
    // This design's own name counts with and without quotes.
    for name in ["Synthetic", "\"Synthetic\""] {
        let named = read(&format!("xref {name}: {}", text(record)));
        assert_eq!(named.of(SCOPE, |_| true), found.of(SCOPE, |_| true));
    }
    for unknown in [text("f3d:other#1"), "worded in another way.".to_owned()] {
        let found = read(&unknown);
        assert_eq!(found.of(SCOPE, |_| true), None);
        assert_eq!(found.unreadable().len(), 1);
    }
    // A use that needs the state proven finds that step in doubt, and no other.
    let doubts = |detail: &str| {
        let mut report = Report::default();
        report.push_coded(Severity::Info, code, code, detail);
        Doubts::read(report.losses(), &design)
    };
    let inserted = "f3d:Bracket/1@design:feature#1";
    let own = doubts(&text(record));
    let unproven = own.unproven(&feature_id(1));
    assert_eq!(unproven.inferred, BTreeSet::from([feature_id(1)]));
    assert!(!unproven.all && *own.unproven(inserted) == Default::default());
    // No step of a merged design has that record here, so it can be any of them.
    let merged = doubts(&other);
    assert!(merged.unproven(inserted).all);
    assert_eq!(*merged.unproven(&feature_id(1)), Default::default());
    assert!(doubts(&text("f3d:other#1")).unproven(&feature_id(1)).all);
}

#[test]
fn only_an_assumed_owner_puts_the_component_of_a_body_in_doubt() {
    let read = |code: &str, detail: &str| {
        let mut report = Report::default();
        report.push_coded(Severity::Info, code, code, detail);
        Doubts::read(report.losses(), &block(None))
    };
    let assumed = read(
        "f3d/history.state-owner-assumed",
        &format!("scope {SCOPE}: the states after its timeline items give the bodies test:model:body#1 of {STREAM} the owner {SCOPE} of the current bodies of that history; the file states no owner for them."),
    );
    // The shapes of the states are as sure as before.
    assert!(assumed.doubts_no_body());
    assert!(assumed.owner_assumed(&feature_id(1), "test:model:body#1"));
    assert!(!assumed.owner_assumed(&feature_id(1), "test:model:body#2"));
    // A loss that only counts bodies can mean any of them.
    let code = "f3d/assembly.component-body-owner-unresolved";
    let text = "2 solved body binding(s) have no unique admitted Body-container component owner.";
    let counted = read(code, text);
    let body = "test:model:body#2";
    let own = "f3d:design:feature#1";
    let inserted = "f3d:Bracket/1@design:feature#1";
    assert!(counted.doubts_no_body() && counted.owner_assumed(own, body));
    assert!(!counted.owner_assumed(inserted, body));
    // The same in a design merged into this one is about the steps of that one.
    let other = read(code, &format!("xref Bracket: {text}"));
    assert!(!other.owner_assumed(own, body));
    assert!(other.owner_assumed(inserted, body));
    let mut both = Doubts::default();
    both.add(counted);
    assert!(both.owner_assumed(own, body));
}

#[test]
fn a_gap_of_one_history_says_nothing_of_the_bodies_of_another() {
    let one = feature_id(1);
    for text in [
        format!("the states after features {one} are inferred: no timeline item joins the states of {STREAM} after state 3 of feature {one} up to state 5."),
        format!("the state after feature {one} is taken to be state 7 of {STREAM}: its parameter scope binds none of them."),
    ] {
        let filled = of("f3d/history.state-inferred", &text).unwrap().filled;
        let at = |history: &str| BTreeSet::from([(one.clone(), Some(history.to_owned()))]);
        assert_eq!(filled, at("1.smbh"), "{text}");
        let states = Doubts {
            filled,
            ..Doubts::default()
        };
        assert!(states.filled(&one, "f3d:brep/1.smbh/body#1"));
        assert!(!states.filled(&one, "f3d:brep/2.smbh/body#1"));
        // A body whose history its id does not name can be of any.
        assert!(states.filled(&one, "f3d:model:body#1"));
        assert!(!states.filled(&feature_id(2), "f3d:brep/1.smbh/body#1"));
    }
    // A step that changes no body fills no gap.
    let held = format!("features {one} store no history state: the state after each is taken to be the state that each history holds at it, as such an item changes no history.");
    assert!(of("f3d/history.state-held", &held)
        .unwrap()
        .filled
        .is_empty());
}
