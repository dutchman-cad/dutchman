#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::infer::Measure;
use super::*;
use crate::verify::StoredBody;
use dutchman_core::{FeatureOutcome, InferredAgainst};

fn next() -> Value {
    json!({"termination": {"kind": "through_next"}, "draft": 0.0})
}

fn one_sided(op: &str) -> Value {
    json!({"op": op, "extent": {"kind": "one_sided", "side": next()}})
}

fn through_all(model: &Value, definition: &Value) -> Result<Option<Value>, String> {
    as_through_all(&json!({"id": "cut"}), definition, &Context::testing(model))
}

#[test]
fn only_a_cut_with_no_stored_input_runs_through_all() {
    let bare = json!({});
    let all = through_all(&bare, &one_sided("cut")).unwrap().unwrap();
    assert_eq!(
        all["extent"]["side"],
        json!({"termination": {"kind": "through_all"}, "draft": 0.0})
    );

    let mut blind = one_sided("cut");
    blind["extent"]["side"]["termination"] = json!({"kind": "blind", "length": 3.0});
    assert_eq!(through_all(&bare, &blind), Ok(None));
    let mut sheet = one_sided("cut");
    sheet["solid"] = json!(false);
    assert_eq!(through_all(&bare, &sheet), Ok(None));
    for op in ["new_body", "intersect"] {
        assert_eq!(through_all(&bare, &one_sided(op)), Ok(None), "{op}");
    }

    // A stored input proves the first face of a closed profile, not that of an open one.
    let stated = json!({"feature_input_topologies": [{"id": "input", "input_of": "cut"}]});
    assert_eq!(through_all(&stated, &one_sided("cut")), Ok(None));
    let mut open = one_sided("cut");
    open["open_side"] = json!("left");
    assert!(through_all(&stated, &open).unwrap().is_some());
}

#[test]
fn each_side_that_ends_at_the_next_face_runs_through_all() {
    let blind = json!({"termination": {"kind": "blind", "length": 3.0}});
    let all = json!({"termination": {"kind": "through_all"}, "draft": 0.0});
    for (first, second, want) in [
        (next(), next(), [all.clone(), all.clone()]),
        (next(), blind.clone(), [all.clone(), blind.clone()]),
        (blind.clone(), next(), [blind.clone(), all.clone()]),
    ] {
        let definition = json!({"op": "cut",
            "extent": {"kind": "two_sided", "first": first, "second": second}});
        let got = through_all(&json!({}), &definition).unwrap().unwrap();
        assert_eq!(got["extent"]["first"], want[0]);
        assert_eq!(got["extent"]["second"], want[1]);
    }
}

#[test]
fn a_join_to_the_next_face_names_why_it_never_runs_through_all() {
    let why = through_all(&json!({}), &one_sided("join")).unwrap_err();
    assert!(why.contains("a join to the next face"), "{why}");
    assert!(why.contains("add material past that face"), "{why}");
}

#[test]
fn an_older_target_names_the_release_it_needs() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.target_version = "0.68.0".parse().unwrap();
    let feature = json!({"id": "cut"});
    let why = as_through_all(&feature, &one_sided("cut"), &ctx).unwrap_err();
    assert!(why.contains("requires SolidCraft 0.69"), "{why}");
}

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

/// A base, one cut to the next face for each name in `cuts`, and a fillet when `later`.
fn mapping(cuts: &[&str], later: bool) -> Mapping {
    let mut features = vec![json!({"id": 1, "type": "extrude", "name": "Base"})];
    let mut history = History::default();
    history.sources.insert(1, 0);
    for (at, name) in cuts.iter().enumerate() {
        let id = at as u64 + 2;
        features.push(json!({"id": id, "type": "extrude", "operation": "cut", "name": name}));
        history.sources.insert(id, at + 1);
        history.next_ends.insert(id, format!("feature \"{name}\""));
    }
    if later {
        let id = features.len() as u64 + 1;
        history.sources.insert(id, features.len());
        features.push(json!({"id": id, "type": "fillet", "name": "Round"}));
    }
    let rows = features
        .iter()
        .map(|feature| row(feature["type"].as_str().unwrap()))
        .collect();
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

/// Proves `mapping` with `fit` as every comparison, and gives the comparisons asked for.
fn proven(mapping: &mut Mapping, fit: Result<Fit, String>) -> Vec<(u64, bool)> {
    let mut asked = Vec::new();
    prove(mapping, &mut |_, id, finished, check| {
        // The body before the step shows nothing here.
        if check == ResultCheck::NextWitness {
            return Ok(Fit::Unknown);
        }
        assert_eq!(check, ResultCheck::NextCut);
        asked.push((id, finished));
        fit.clone()
    });
    asked
}

fn names(mapping: &Mapping) -> Vec<&str> {
    let features = &mapping.result.as_ref().unwrap().features;
    features.iter().filter_map(|f| f["name"].as_str()).collect()
}

#[test]
fn a_cut_through_one_wall_stays_and_the_report_says_the_link_is_gone() {
    let mut mapping = mapping(&["Slot"], false);
    assert_eq!(proven(&mut mapping, matches()), [(2, true)]);
    assert_eq!(names(&mapping), ["Base", "Slot"]);
    assert!(mapping.result.as_ref().unwrap().stop.is_none());
    let note = &mapping.notes.losses()[0];
    assert_eq!(note.code.as_deref(), Some("history/next-end-as-all"));
    assert_eq!(note.severity, Severity::Info);
    assert!(note.detail.contains("runs through everything"));
    assert!(note.detail.contains("link to the next face is not kept"));
}

#[test]
fn a_cut_through_the_first_of_two_walls_stops_the_history() {
    let differs = Ok(Fit::Differs(
        "a body's volume is 80 mm³, not 90 mm³".to_owned(),
    ));
    let mut mapping = mapping(&["Slot"], false);
    assert_eq!(proven(&mut mapping, differs), [(2, true)]);
    assert_eq!(names(&mapping), ["Base"]);
    assert_eq!(mapping.features[1].status, FeatureStatus::Blocked);
    let why = mapping.features[1].reason.as_deref().unwrap();
    assert!(
        why.contains("other material lies behind the first face: a body's volume"),
        "{why}"
    );
    assert!(mapping.notes.losses().is_empty());
}

#[test]
fn all_cuts_share_one_comparison_of_the_finished_body() {
    let mut kept = mapping(&["Slot", "Notch"], true);
    // The comparison is of the last step, so it covers every later one.
    assert_eq!(proven(&mut kept, matches()), [(4, true)]);
    assert_eq!(names(&kept), ["Base", "Slot", "Notch", "Round"]);
    assert_eq!(kept.notes.losses().len(), 2);

    let mut stopped = mapping(&["Slot", "Notch"], true);
    proven(&mut stopped, Ok(Fit::Differs("a body's area".to_owned())));
    assert_eq!(names(&stopped), ["Base"]);
    let why = stopped.features[1].reason.as_deref().unwrap();
    assert!(why.contains("or another step differs"), "{why}");
}

#[test]
fn a_cut_that_cannot_be_compared_is_not_kept() {
    for fit in [Ok(Fit::Unknown), Err("no SolidCraft".to_owned())] {
        let mut mapping = mapping(&["Slot"], false);
        proven(&mut mapping, fit);
        assert_eq!(names(&mapping), ["Base"]);
        let why = mapping.features[1].reason.as_deref().unwrap();
        assert!(why.contains("could not be compared"), "{why}");
    }
    // A later step that SolidCraft cannot rebuild says nothing about material behind the cut.
    let failed = Ok(Fit::Differs("feature \"Round\" failed: no edge".to_owned()));
    let mut mapping = mapping(&["Slot"], true);
    proven(&mut mapping, failed);
    let why = mapping.features[1].reason.as_deref().unwrap();
    assert!(!why.contains("other material"), "{why}");
}

#[test]
fn a_stopped_history_needs_the_bodies_stored_after_the_cut() {
    let body = |volume| StoredBody {
        lengths: None,
        center: [0.0; 3],
        exact: true,
        volume,
        faces: None,
    };
    let stopped = |volume: Option<Option<f64>>| {
        let mut mapping = mapping(&["Slot"], false);
        let history = mapping.result.as_mut().unwrap();
        history.stop = Some("a later step".to_owned());
        if let Some(volume) = volume {
            history.stored_bodies.insert(2, vec![body(volume)]);
        }
        mapping
    };
    // No stored body, or one with only its place: nothing to compare the material with.
    for stored in [None, Some(None)] {
        let mut mapping = stopped(stored);
        assert!(proven(&mut mapping, matches()).is_empty());
        assert_eq!(names(&mapping), ["Base"]);
        let why = mapping.features[1].reason.as_deref().unwrap();
        assert!(why.contains("stops at a later step"), "{why}");
    }
    let mut mapping = stopped(Some(Some(90.0)));
    assert_eq!(proven(&mut mapping, matches()), [(2, false)]);
    assert_eq!(names(&mapping), ["Base", "Slot"]);
}

/// A base and one step of the cuts "One", "Two", and "Slot", with a fillet when `later`.
fn grouped(later: bool) -> Mapping {
    let mut mapping = mapping(&["One", "Two", "Slot"], later);
    let history = mapping.result.as_mut().unwrap();
    for id in [2, 3] {
        history.next_ends.remove(&id);
    }
    for id in [2, 3, 4] {
        history.sources.insert(id, 1);
    }
    mapping.features.drain(1..3);
    if later {
        history.sources.insert(5, 2);
    }
    note_group(history, 1);
    assert_eq!(history.next_groups[&4], [2, 3, 4]);
    mapping
}

#[test]
fn the_cuts_of_one_step_are_compared_once() {
    let mut kept = grouped(true);
    let mut asked = Vec::new();
    prove(&mut kept, &mut |_, id, finished, check| {
        asked.push((id, finished, check));
        matches()
    });
    assert_eq!(
        asked,
        [
            (4, false, ResultCheck::NextGroup),
            (5, true, ResultCheck::NextCut)
        ]
    );
    assert_eq!(names(&kept), ["Base", "One", "Two", "Slot", "Round"]);
    // One source step, one note.
    assert_eq!(kept.notes.losses().len(), 1);
}

#[test]
fn a_step_whose_cuts_share_a_wall_loses_all_its_cuts() {
    let mut stopped = grouped(true);
    prove(&mut stopped, &mut |_, _, _, check| {
        assert_ne!(check, ResultCheck::NextWitness);
        // The finished body would match, and still cannot keep the step.
        if check == ResultCheck::NextGroup {
            return Ok(Fit::Differs("two cuts share a wall".to_owned()));
        }
        matches()
    });
    assert_eq!(names(&stopped), ["Base"]);
    assert_eq!(stopped.features[1].status, FeatureStatus::Blocked);
    let why = stopped.features[1].reason.as_deref().unwrap();
    assert!(why.contains("over several sketches"), "{why}");
    assert!(why.contains("two cuts share a wall"), "{why}");
}

#[test]
fn cuts_with_other_ends_make_no_group() {
    let mut mapping = mapping(&["Slot"], false);
    let history = mapping.result.as_mut().unwrap();
    history.next_ends.clear();
    note_group(history, 1);
    assert!(history.next_groups.is_empty());
}

/// Gives every cut of `mapping` the extent of a one-sided cut through everything.
fn through_everything(mapping: &mut Mapping) {
    for row in &mut mapping.result.as_mut().unwrap().features {
        if row["operation"] == "cut" {
            row["extent"] = json!({"direction": "positive", "through_all": true});
        }
    }
}

#[test]
fn the_body_before_each_step_proves_its_cut_when_a_later_step_stops() {
    let mut mapping = mapping(&["Slot", "Notch"], true);
    through_everything(&mut mapping);
    mapping.result.as_mut().unwrap().stop = Some("a later step".to_owned());
    let mut asked = Vec::new();
    prove(&mut mapping, &mut |_, id, finished, check| {
        asked.push((id, finished, check));
        matches()
    });
    assert_eq!(
        asked,
        [
            (2, false, ResultCheck::NextWitness),
            (3, false, ResultCheck::NextWitness)
        ]
    );
    assert_eq!(names(&mapping), ["Base", "Slot", "Notch", "Round"]);
    let rows = &mapping.result.as_ref().unwrap().features;
    for row in &rows[1..3] {
        assert_eq!(
            row["extent"],
            json!({"direction": "positive", "to_next": true})
        );
    }
    // The link to the next face is kept, so nothing is reported.
    assert!(mapping.notes.losses().is_empty());
}

#[test]
fn material_behind_the_first_face_still_stops_the_history() {
    let mut mapping = mapping(&["Slot"], false);
    through_everything(&mut mapping);
    mapping.result.as_mut().unwrap().stop = Some("a later step".to_owned());
    proven(&mut mapping, matches());
    assert_eq!(names(&mapping), ["Base"]);

    let why = material_differs(&[72.0], &[88.0]).unwrap();
    assert!(why.contains("behind the first face"), "{why}");
    assert!(material_differs(&[72.0], &[36.0, 36.0]).is_some());
    assert!(material_differs(&[72.0], &[f64::NAN]).is_some());
    assert_eq!(material_differs(&[72.0, 8.0], &[72.0, 8.0]), None);
}

#[test]
fn only_a_whole_one_sided_step_is_ended_at_the_next_face() {
    let mut split = mapping(&["Slot (first side)", "Slot"], false);
    through_everything(&mut split);
    let history = split.result.as_mut().unwrap();
    history.sources.insert(2, 1);
    history.sources.insert(3, 1);
    let before = history.features.clone();
    assert!(!end_at_next(history, &[3]));
    assert_eq!(history.features, before);
    assert!(end_at_next(history, &[2, 3]));

    for extent in [
        json!({"through_all": true, "distance2": 3.0}),
        json!({"through_all": true, "through_all2": true}),
        json!({"through_all": true, "direction": "symmetric"}),
        json!({"distance": 3.0}),
    ] {
        let mut mapping = mapping(&["Slot"], false);
        let history = mapping.result.as_mut().unwrap();
        history.features[1]["extent"] = extent.clone();
        assert!(!end_at_next(history, &[2]), "{extent}");
        assert_eq!(history.features[1]["extent"], extent);
    }
}

#[test]
fn each_cut_of_a_step_needs_a_wall_of_its_own() {
    let cuts = |left: &[f64]| -> Vec<(String, f64)> {
        left.iter()
            .enumerate()
            .map(|(at, left)| (format!("Cut {}", at + 1), *left))
            .collect()
    };
    // Walls of different thickness: 16 and 32 mm3 of 1000 mm3, in any order.
    for left in [[984.0, 968.0], [968.0, 984.0]] {
        assert_eq!(group_differs(1000.0, &cuts(&left), 952.0), Ok(None));
    }
    // The second cut meets nothing.
    let why = group_differs(1000.0, &cuts(&[984.0, 1000.0]), 984.0)
        .unwrap()
        .unwrap();
    assert!(why.contains("\"Cut 2\" meets no material"), "{why}");
    // Both cuts go through 8 mm3 of the same wall.
    let why = group_differs(1000.0, &cuts(&[984.0, 968.0]), 960.0)
        .unwrap()
        .unwrap();
    assert!(why.contains("open the wall"), "{why}");
    // Together they cannot remove more than each does alone.
    assert!(group_differs(1000.0, &cuts(&[984.0, 968.0]), 900.0).is_err());
    assert!(group_differs(1000.0, &cuts(&[f64::NAN]), 900.0).is_err());
}

/// The volume of each body after a cut of area 1 through a block of 100 whose walls, ahead of
/// the sketch, fill `walls`.
fn cut_walls(walls: &[(f64, f64)], start: f64, to_next: bool) -> Result<Vec<f64>, String> {
    let mut removed = 0.0;
    for &(near, far) in walls.iter().filter(|wall| wall.1 > start) {
        if to_next && removed == 0.0 && near > start {
            return Err("the profile starts outside the bodies".to_owned());
        }
        removed += far - near.max(start);
        if to_next {
            break;
        }
    }
    Ok(vec![100.0 - removed])
}

fn stretch(walls: &[(f64, f64)]) -> Option<String> {
    let whole = cut_walls(walls, 0.0, false).unwrap();
    first_stretch_differs(&whole, 40.0, &mut |start, to_next| {
        Ok(cut_walls(walls, start, to_next))
    })
    .unwrap()
}

#[test]
fn a_sketch_outside_one_wall_cuts_the_same_through_everything() {
    assert_eq!(stretch(&[(15.0, 35.0)]), None);
}

#[test]
fn a_second_wall_behind_the_first_stretch_is_not_proven() {
    assert_eq!(
        stretch(&[(15.0, 20.0), (30.0, 35.0)]).as_deref(),
        Some("material lies behind the first face")
    );
    assert!(stretch(&[]).is_some());
}

#[test]
fn a_cut_starts_away_from_its_sketch_only_from_the_sketch_plane() {
    let cut = json!({"id": 2, "type": "extrude", "operation": "cut",
        "extent": {"direction": "negative", "through_all": true}});
    let mut history = History {
        features: vec![cut],
        sources: [(2, 0)].into(),
        ..History::default()
    };
    assert!(start_at(&mut history, 2, -15.0, true));
    assert_eq!(
        history.features[0]["extent"],
        json!({"direction": "negative", "to_next": true, "start_offset": "-15 mm"})
    );
    assert!(!start_at(&mut history, 2, -15.0, false));
}

/// A flat face of area `area` that looks along `z`, at height `height`.
fn flat(z: f64, height: f64, area: f64) -> ReplayedFace {
    ReplayedFace {
        name: format!("face {z} {height}"),
        area,
        normal: Some([0.0, 0.0, z]),
        cylinder: None,
        point: [1.0, 2.0, height],
    }
}

/// Two walls of 10 by 10 below the sketch, from z 20 down to 15 and from 10 down to 0.
fn two_walls() -> Vec<Vec<ReplayedFace>> {
    vec![vec![
        flat(1.0, 20.0, 100.0),
        flat(-1.0, 15.0, 100.0),
        flat(1.0, 10.0, 100.0),
        flat(-1.0, 0.0, 100.0),
    ]]
}

#[test]
fn the_face_a_cut_leaves_through_is_the_one_exit_plane_that_lost_area() {
    let down = [0.0, 0.0, -1.0];
    let mut after = two_walls();
    after[0][0].area = 96.0;
    after[0][1].area = 96.0;
    assert_eq!(
        exit_point(&two_walls(), &after, down),
        Some([1.0, 2.0, 15.0])
    );
    // A face that is used up altogether lost its area too.
    after[0].remove(1);
    assert_eq!(
        exit_point(&two_walls(), &after, down),
        Some([1.0, 2.0, 15.0])
    );
}

#[test]
fn a_cut_that_leaves_through_no_plane_or_two_names_no_face() {
    let down = [0.0, 0.0, -1.0];
    // Nothing lost area, as with a cut that ends inside the material.
    assert_eq!(exit_point(&two_walls(), &two_walls(), down), None);
    // A stepped wall: the profile leaves through two planes.
    let mut stepped = two_walls();
    stepped[0].push(flat(-1.0, 16.0, 50.0));
    let mut after = stepped.clone();
    after[0][1].area = 98.0;
    after[0][4].area = 48.0;
    assert_eq!(exit_point(&stepped, &after, down), None);
    // A round wall has no plane.
    let mut round = two_walls();
    round[0][1].normal = None;
    let mut after = round.clone();
    after[0][1].area = 96.0;
    assert_eq!(exit_point(&round, &after, down), None);
}

#[test]
fn a_cut_ends_at_a_point_of_its_face_only_from_a_cut_through_everything() {
    let mut mapping = mapping(&["Slot"], false);
    through_everything(&mut mapping);
    let history = mapping.result.as_mut().unwrap();
    assert!(end_to(history, 2, [1.0, 2.0, 15.0]));
    assert_eq!(
        history.features[1]["extent"],
        json!({"direction": "positive", "to": [1.0, 2.0, 15.0]})
    );
    assert!(!end_to(history, 2, [1.0, 2.0, 15.0]));
}

#[test]
fn bodies_are_the_same_only_when_every_measure_is() {
    let body = Placed {
        lengths: Some([10.0, 10.0, 20.0]),
        center: Some([0.0, 0.0, 9.0]),
        size: None,
        volume: Some(1480.0),
        faces: Some(14),
    };
    let same = |other: Placed| same_bodies(std::slice::from_ref(&body), &[other]);
    assert!(same(body));
    assert!(!same(Placed {
        volume: Some(1479.0),
        ..body
    }));
    assert!(!same(Placed {
        center: Some([0.0, 0.0, 9.5]),
        ..body
    }));
    assert!(!same(Placed {
        faces: Some(12),
        ..body
    }));
    assert!(!same(Placed {
        volume: None,
        ..body
    }));
    assert!(!same_bodies(std::slice::from_ref(&body), &[]));
}

/// Proves a cut whose sketch or result needs the body before the step, with `stretch` and
/// `exit` as those two comparisons, and gives the mapping.
fn behind(shown: &str, stretch: Fit, exit: Fit) -> (Mapping, Vec<ResultCheck>) {
    let mut mapping = mapping(&["Slot"], false);
    through_everything(&mut mapping);
    mapping.result.as_mut().unwrap().stop = Some("a later step".to_owned());
    let mut asked = Vec::new();
    prove(&mut mapping, &mut |history, id, _, check| {
        asked.push(check);
        match check {
            ResultCheck::NextWitness => Ok(Fit::Differs(shown.to_owned())),
            ResultCheck::NextStretch => Ok(stretch.clone()),
            ResultCheck::NextExit => {
                if matches!(exit, Fit::Matches(_)) {
                    assert!(end_to(history, id, [1.0, 2.0, 15.0]));
                }
                Ok(exit.clone())
            }
            other => panic!("{other:?}"),
        }
    });
    (mapping, asked)
}

#[test]
fn material_behind_the_first_face_ends_the_cut_at_the_face_it_leaves_through() {
    for shown in ["material lies behind the first face", STARTS_OUTSIDE] {
        let stretch = Fit::Differs("material lies behind the first face".to_owned());
        let (kept, asked) = behind(shown, stretch, matches().unwrap());
        assert_eq!(asked.last(), Some(&ResultCheck::NextExit));
        assert_eq!(names(&kept), ["Base", "Slot"]);
        let extent = &kept.result.as_ref().unwrap().features[1]["extent"];
        assert_eq!(extent["to"], json!([1.0, 2.0, 15.0]));
        let note = &kept.notes.losses()[0];
        assert_eq!(note.code.as_deref(), Some("history/next-end-as-object"));
    }
}

#[test]
fn a_cut_with_no_face_to_end_at_stays_refused_with_the_condition() {
    let shown = "material lies behind the first face";
    for left in [NO_EXIT, NO_ENTRY, EXIT_DIFFERS] {
        let exit = Fit::Differs(left.to_owned());
        let (stopped, _) = behind(shown, matches().unwrap(), exit);
        assert_eq!(names(&stopped), ["Base"]);
        let why = stopped.features[1].reason.as_deref().unwrap();
        assert!(why.contains(left), "{why}");
    }
}

#[test]
fn nothing_behind_the_first_stretch_keeps_the_cut_through_everything() {
    let (kept, asked) = behind(STARTS_OUTSIDE, matches().unwrap(), Fit::Unknown);
    assert_eq!(asked.last(), Some(&ResultCheck::NextStretch));
    let extent = &kept.result.as_ref().unwrap().features[1]["extent"];
    assert_eq!(extent["through_all"], true);
}
