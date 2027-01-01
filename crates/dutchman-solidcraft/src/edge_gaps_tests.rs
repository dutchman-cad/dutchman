#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use dutchman_core::{Check, MissingGeometry, Mode, Outcome};
use serde_json::json;

fn line(name: &str, edges: u64, gap: &str) -> String {
    format!(
        "solid '{name}': {edges} edges lie off their faces' surfaces (up to {gap} mm, the edge \
         from (1.000, 2.000, 0.000) to (4.000, 2.000, 0.000)): their tolerances cover the gaps"
    )
}

/// The note of SolidCraft up to 0.70, which states the edge's `tolerance`.
fn older_line(name: &str, edges: u64, tolerance: &str) -> String {
    format!(
        "solid '{name}': {edges} edges lie off their faces' surfaces by more than 0.00001 mm: \
         their tolerances are the gaps they have (up to {tolerance} mm)"
    )
}

fn unnamed_line(id: u64, edges: u64, gap: &str) -> String {
    line("", edges, gap).replacen("solid ''", &format!("solid #{id}"), 1)
}

// Synthetic STEP records for label binding only; measurements come from the mock host.
const UNNAMED: &str = "ISO-10303-21;DATA;#10=CLOSED_SHELL('',());\
    #123=MANIFOLD_SOLID_BREP('',#10);ENDSEC;END-ISO-10303-21;";
const TWO_UNNAMED: &str = "ISO-10303-21;\nDATA;\n#10=CLOSED_SHELL('',());\n\
    #11=CLOSED_SHELL('',());\n#123=MANIFOLD_SOLID_BREP('',#10);\n\
    #456=MANIFOLD_SOLID_BREP('',#11);\n\
    #500=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#456,#123),#501);\n\
    ENDSEC;END-ISO-10303-21;";

fn import_design(imports: &[(&str, &[&str])]) -> Vec<u8> {
    let mut container = crate::container::Container::empty();
    let features: Vec<Value> = imports
        .iter()
        .enumerate()
        .map(|(index, (step, names))| {
            let blob = container.add_step(step.as_bytes()).unwrap();
            json!({"id": index + 1, "type": "import", "step_blob": blob, "body_names": names})
        })
        .collect();
    container.finish(&json!({"features": features})).unwrap()
}

fn found(name: &str, edges: u64, largest_mm: f64) -> Found {
    Found {
        solid: Solid::Named(name.to_owned()),
        edges,
        largest_mm,
    }
}

/// What a body `diagonal` mm across its box gets for a gap of `gap` mm: its notes, and
/// whether the result is partial.
fn verdict(diagonal: f64, gap: &str) -> (Vec<String>, bool) {
    let mut result = evaluation(&["Cover"], &line("Cover", 4, gap));
    result["bodies"][0]["bbox"]["max"] = json!([diagonal * 0.6, diagonal * 0.8, 0]);
    let report = recorded(&result);
    let notes = report.losses().iter().map(|l| l.detail.clone()).collect();
    (notes, report.incomplete_message().is_some())
}

/// An evaluation of bodies 100 mm across their box diagonal, with one import's `warning`.
fn evaluation(names: &[&str], warning: &str) -> Value {
    let bodies: Vec<Value> = names
        .iter()
        .map(|name| json!({"name": name, "bbox": {"min": [0, 0, 0], "max": [60, 80, 0]}}))
        .collect();
    json!({"bodies": bodies, "timeline": [{"id": 1, "warning": warning}]})
}

#[derive(Debug)]
struct Host(Option<Vec<String>>);

impl SolidCraftEvaluator for Host {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Err("not used".to_owned())
    }
    fn import_warnings(&self, _: &[u8], _: Duration, _: &str) -> Option<Vec<String>> {
        self.0.clone()
    }
    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("not used".to_owned())
    }
}

fn recorded(result: &Value) -> Report {
    recorded_design(result, b"")
}

fn recorded_design(result: &Value, design: &[u8]) -> Report {
    let mut report = Report::default();
    report.set_outcome(Outcome {
        mode: Mode::Import,
        check: Check::Verified,
        features: Vec::new(),
    });
    record(
        result,
        design,
        &Host(None),
        Duration::from_secs(1),
        &mut report,
    );
    report
}

#[test]
fn an_unnamed_solid_bound_by_the_written_import_gets_the_named_verdict() {
    let design = import_design(&[(UNNAMED, &["Body"])]);
    for gap in ["0.02", "0.36"] {
        let named = recorded(&evaluation(&["Body"], &line("Body", 4, gap)));
        let result = evaluation(&["Body"], &unnamed_line(123, 4, gap));
        let unnamed = recorded_design(&result, &design);
        assert_eq!(unnamed.edge_gaps(), named.edge_gaps());
        assert_eq!(unnamed.incomplete_message(), named.incomplete_message());
        let notes = |report: &Report| {
            report
                .losses()
                .iter()
                .map(|loss| loss.detail.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(notes(&unnamed), notes(&named));
        assert_eq!(
            unnamed.outcome().unwrap().check,
            named.outcome().unwrap().check
        );
    }
}

#[test]
fn two_unnamed_solids_use_their_own_written_bindings_and_sizes() {
    // The representation lists #456 first; neither numeric order nor evaluation order binds it.
    let design = import_design(&[(TWO_UNNAMED, &["Large", "Small"])]);
    let warning = format!(
        "{}; {}",
        unnamed_line(123, 2, "0.15"),
        unnamed_line(456, 3, "0.14")
    );
    let mut result = evaluation(&["Small", "Large"], &warning);
    result["bodies"][0]["bbox"]["max"] = json!([20, 0, 0]);
    result["bodies"][1]["bbox"]["max"] = json!([1000, 0, 0]);
    let report = recorded_design(&result, &design);
    let gaps = report.edge_gaps();
    assert_eq!(gaps.len(), 2);
    assert_eq!((gaps[0].name.as_str(), gaps[0].edges), ("Small", 2));
    assert_eq!((gaps[1].name.as_str(), gaps[1].edges), ("Large", 3));
    assert!(gaps[0].needs_a_look);
    assert!(!gaps[1].needs_a_look);
    assert!(report.incomplete_message().is_some());
}

#[test]
fn unknown_numbers_are_kept_and_judged_like_unmatched_names() {
    let design = import_design(&[(UNNAMED, &["Body"])]);
    for gap in ["0.02", "0.15", "0.36"] {
        let mut result = evaluation(&["Body"], &unnamed_line(999, 2, gap));
        // A kernel id is not evidence of the STEP entity number.
        result["bodies"][0]["id"] = json!(999);
        let unknown = recorded_design(&result, &design);
        let unmatched = recorded(&evaluation(&["Body"], &line("Gone", 2, gap)));
        assert_eq!(unknown.edge_gaps().len(), 1);
        let (got, want) = (&unknown.edge_gaps()[0], &unmatched.edge_gaps()[0]);
        assert_eq!(got.name, "");
        assert_eq!(got.edges, want.edges);
        assert_eq!(got.largest_mm, want.largest_mm);
        assert_eq!(got.needs_a_look, want.needs_a_look);
        assert_eq!(unknown.incomplete_message().is_some(), want.needs_a_look);
        assert!(got.message().contains("of the part"));
    }
}

#[test]
fn ambiguous_numbers_and_names_do_not_choose_a_body() {
    let duplicate_imports = import_design(&[(UNNAMED, &["Small"]), (UNNAMED, &["Large"])]);
    let duplicate_names = import_design(&[(TWO_UNNAMED, &["Small", "Small"])]);
    let missing_name = import_design(&[(UNNAMED, &[])]);
    let repeated_entity = UNNAMED.replace("ENDSEC;", "#123=MANIFOLD_SOLID_BREP('',#10);ENDSEC;");
    let repeated_entity = import_design(&[(&repeated_entity, &["Small"])]);
    let unreadable_import = import_design(&[(UNNAMED, &["Small"]), ("not STEP", &["Large"])]);
    for design in [
        duplicate_imports,
        duplicate_names,
        missing_name,
        repeated_entity,
        unreadable_import,
    ] {
        let mut result = evaluation(&["Small", "Large"], &unnamed_line(123, 1, "5"));
        result["timeline"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": 2}));
        let report = recorded_design(&result, &design);
        assert_eq!(report.edge_gaps().len(), 1);
        assert_eq!(report.edge_gaps()[0].name, "");
        assert!(report.edge_gaps()[0].needs_a_look);
    }

    // One explicit name shared by two measured bodies is ambiguous too.
    let design = import_design(&[(UNNAMED, &["Same"])]);
    let result = evaluation(&["Same", "Same"], &unnamed_line(123, 1, "5"));
    assert_eq!(recorded_design(&result, &design).edge_gaps()[0].name, "");
}

#[test]
fn separate_numeric_labels_are_not_merged_under_an_empty_name() {
    let design = import_design(&[(TWO_UNNAMED, &["", ""])]);
    let warning = format!(
        "{}; {}",
        unnamed_line(123, 2, "0.36"),
        unnamed_line(456, 3, "0.02")
    );
    let result = evaluation(&["", ""], &warning);
    let report = recorded_design(&result, &design);
    assert_eq!(report.edge_gaps().len(), 2);
    assert!(report.edge_gaps().iter().all(|gap| gap.name.is_empty()));
    assert_eq!(report.edge_gaps()[0].edges, 2);
    assert_eq!(report.edge_gaps()[1].edges, 3);
    assert!(report.incomplete_message().is_some());
}

#[test]
fn hashes_apostrophes_and_mixed_labels_keep_their_meaning() {
    let name = "Bob's #123; solid #456: lid";
    let warning = format!(
        "{}; solid #123: 1 face was split; {}; {}",
        line(name, 1, "0.02"),
        unnamed_line(123, 2, "0.36"),
        line("#123", 3, "0.15")
    );
    assert_eq!(
        parse(&warning),
        [
            found(name, 1, 0.02),
            Found {
                solid: Solid::Entity(123),
                edges: 2,
                largest_mm: 0.36
            },
            found("#123", 3, 0.15),
        ]
    );
    let design = import_design(&[(UNNAMED, &["Body"])]);
    let report = recorded_design(&evaluation(&[name, "Body", "#123"], &warning), &design);
    let names: Vec<_> = report
        .edge_gaps()
        .iter()
        .map(|gap| gap.name.as_str())
        .collect();
    assert_eq!(names, ["Body", "#123", name]);
}

#[test]
fn malformed_numeric_notes_are_ignored_without_a_panic() {
    let good = unnamed_line(123, 2, "0.02");
    for label in [
        "solid #",
        "solid #-123",
        "solid #+123",
        "solid #12x",
        "solid #0",
        "solid #18446744073709551616",
        "solid #１２３",
        "solid #123 ",
        "solid #123x",
        "solid '#123",
        "solid 123",
        "the solid #123",
    ] {
        let bad = good.replacen("solid #123", label, 1);
        assert_eq!(parse(&bad), [], "{bad}");
        assert_eq!(parse(&format!("{bad}; {good}")), parse(&good), "{bad}");
        let named = line("Body", 2, "0.02");
        assert_eq!(parse(&format!("{bad}; {named}")), parse(&named), "{bad}");
    }
    for bad in [
        String::new(),
        good.replace("2 edges", "0 edges"),
        good.replace("2 edges", "18446744073709551616 edges"),
        good.replace(": 2", ": x2"),
        good.replace("0.02 mm", "nan mm"),
        good.replace("#123: ", "#123:"),
    ] {
        assert_eq!(parse(&bad), [], "{bad}");
    }
    let result = evaluation(&["Body"], &good);
    let report = recorded_design(&result, b"not a design archive");
    assert_eq!(report.edge_gaps().len(), 1);
    assert_eq!(report.edge_gaps()[0].name, "");
}

#[test]
fn an_older_numeric_note_uses_the_same_tolerance_rule() {
    let warning = older_line("", 2, "0.06").replacen("solid ''", "solid #123", 1);
    let gaps = parse(&warning);
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].solid, Solid::Entity(123));
    assert_eq!(gaps[0].edges, 2);
    assert!((gaps[0].largest_mm - 0.02).abs() < 1e-12);
}

#[test]
fn numeric_notes_left_out_are_read_from_the_defects_or_the_step_import() {
    let design = import_design(&[(TWO_UNNAMED, &["Cover", "Body"])]);
    let shown = unnamed_line(456, 2, "0.02");
    let hidden = unnamed_line(123, 3, "0.36");
    for in_defects in [true, false] {
        let mut result = evaluation(&["Cover", "Body"], &format!("{shown} (+1 more)"));
        let host = if in_defects {
            result["defects"] = json!([
                {"kind": "repaired", "detail": shown},
                {"kind": "repaired", "detail": hidden}
            ]);
            Host(None)
        } else {
            Host(Some(vec![shown.clone(), hidden.clone()]))
        };
        let mut report = Report::default();
        record(&result, &design, &host, Duration::from_secs(1), &mut report);
        assert_eq!(report.edge_gaps().len(), 2);
        assert_eq!(report.edge_gaps()[0].name, "Body");
        assert!(report.edge_gaps()[0].needs_a_look);
        assert_eq!(report.edge_gaps()[1].name, "Cover");
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("geometry/edge-gaps-not-listed")));
    }
}

#[test]
fn both_number_forms_and_several_solids_are_read() {
    let warning = format!(
        "solid 'Cover': 5 seam edges added to faces that wind around their surface; {}; {} (+1 more)",
        line("Cover", 51, "3.608e-1"),
        line("Bob's lid; left", 2, "0.36"),
    );
    assert_eq!(
        parse(&warning),
        [
            found("Cover", 51, 0.3608),
            found("Bob's lid; left", 2, 0.36)
        ]
    );
    assert!(left_out(&warning).is_some());
    assert_eq!(left_out(&line("Cover", 1, "0.36")), None);
}

#[test]
fn another_form_is_ignored() {
    let (good, older) = (line("Cover", 51, "0.36"), older_line("Cover", 51, "0.36"));
    for bad in [
        good.replace("0.36 mm", "0.36 in"),
        good.replace(", the edge from", " or so, from"),
        good.replace("cover the gaps", "are fine"),
        good.replace("0.36", "nan"),
        good.replace("0.36", "-0.36"),
        good.replace("51 edges", "some edges"),
        good.replace("solid 'Cover'", "sheet 'Cover'"),
        older.replace("(up to 0.36 mm)", "(up to 0.36 in)"),
        older.replace("up to 0.36", "up to nan"),
        older.replace("0.00001 mm", "a lot"),
    ] {
        assert_eq!(parse(&bad), [], "{bad}");
    }
}

#[test]
fn a_large_older_tolerance_is_read_as_the_largest_gap_it_can_cover() {
    // On a part 250 mm across the limit is 0.5 mm. A gap of 0.6 mm can come with a tolerance
    // of only 0.9 mm, and must not pass as 0.3 mm.
    let mut result = evaluation(&["Cover"], &older_line("Cover", 4, "9e-1"));
    result["bodies"][0]["bbox"]["max"] = json!([150, 200, 0]);
    let report = recorded(&result);
    assert!((report.edge_gaps()[0].largest_mm - 0.6).abs() < 1e-12);
    assert!(report
        .incomplete_message()
        .unwrap()
        .contains("up to 0.60 mm"));
    for (tolerance, gap) in [("4.9e-1", 0.49 / 3.0), ("5e-1", 0.5 / 1.5), ("3e0", 2.0)] {
        let read = parse(&older_line("Cover", 4, tolerance))[0].largest_mm;
        assert!((read - gap).abs() < 1e-12, "{tolerance}: {read}");
    }
}

#[test]
fn an_older_note_states_three_times_the_gap() {
    let gap = |warning: &str| match parse(warning).as_slice() {
        [one] => one.largest_mm,
        other => panic!("{warning}: {other:?}"),
    };
    assert!((gap(&older_line("Cover", 4, "3e-1")) - 0.1).abs() < 1e-12);
    // The same edge in either wording gets the same verdict: a gap of 0.09 mm is a note.
    let diagonal = 20.0;
    for warning in [line("Cover", 4, "9e-2"), older_line("Cover", 4, "2.7e-1")] {
        let mut result = evaluation(&["Cover"], &warning);
        result["bodies"][0]["bbox"]["max"] = json!([diagonal, 0, 0]);
        let report = recorded(&result);
        assert_eq!(report.incomplete_message(), None, "{warning}");
        assert_eq!(report.edge_gaps().len(), 1, "{warning}");
    }
    let mut result = evaluation(&["Cover"], &older_line("Cover", 4, "3.3e-1"));
    result["bodies"][0]["bbox"]["max"] = json!([diagonal, 0, 0]);
    assert!(recorded(&result).incomplete_message().is_some());
}

#[test]
fn other_notes_may_stand_before_and_after_the_gap() {
    let gap = "1 edges lie off their faces' surfaces (up to 1.234e0 mm): their tolerances cover \
               the gaps";
    for warning in [
        format!("solid 'Cover': 2 faces were turned round; {gap}, 3 vertices moved"),
        format!("solid 'Lid': 1 face was split; solid 'Cover': {gap}; solid 'Lid': closed"),
    ] {
        assert_eq!(parse(&warning), [found("Cover", 1, 1.234)], "{warning}");
    }
}

#[test]
fn the_note_starts_at_its_limit() {
    assert_eq!(verdict(20.0, "9.999e-3"), (Vec::new(), false));
    let (notes, partial) = verdict(20.0, "1.000e-2");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("\"Cover\" lie up to 0.010 mm"),
        "{notes:?}"
    );
    assert!(!partial);
}

#[test]
fn a_small_body_is_partial_just_above_the_distance_limit() {
    // 0.2 % of 20 mm is 0.04 mm, so only the 0.1 mm limit decides.
    let (notes, partial) = verdict(20.0, "9.990e-2");
    assert_eq!((notes.len(), partial), (1, false));
    assert_eq!(verdict(20.0, "1.001e-1"), (Vec::new(), true));
}

#[test]
fn a_large_body_is_partial_just_above_its_share() {
    // 0.2 % of 1 m is 2 mm.
    let (notes, partial) = verdict(1000.0, "1.999e0");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("\"Cover\" lie up to 2.00 mm"),
        "{notes:?}"
    );
    assert!(!partial);
    assert_eq!(verdict(1000.0, "2.001e0"), (Vec::new(), true));
}

#[test]
fn a_gap_below_both_limits_changes_nothing() {
    let report = recorded(&evaluation(&["Cover"], &line("Cover", 4, "9e-3")));
    assert_eq!(report.edge_gaps(), []);
    assert_eq!(report.incomplete_message(), None);
    assert!(report.losses().is_empty());
}

#[test]
fn a_gap_between_the_limits_is_a_note() {
    // Above 0.1 mm, but not above 0.2 % of the 100 mm diagonal.
    let report = recorded(&evaluation(&["Cover"], &line("Cover", 4, "0.15")));
    assert_eq!(report.incomplete_message(), None);
    assert_eq!(report.outcome().unwrap().check, Check::Verified);
    assert_eq!(report.edge_gaps().len(), 1);
    assert_eq!(
        report.losses()[0].detail,
        "Some edges of \"Cover\" lie up to 0.15 mm off their faces, so its surfaces may be \
         slightly wrong there."
    );
}

#[test]
fn a_gap_above_both_limits_makes_the_result_partial() {
    let report = recorded(&evaluation(&["Cover"], &line("Cover", 51, "3.608e-1")));
    let said = "Some edges of \"Cover\" lie up to 0.36 mm off their faces, so its surfaces may \
                be slightly wrong there.";
    assert_eq!(report.incomplete_message().as_deref(), Some(said));
    assert_eq!(
        report.outcome().unwrap().check,
        Check::Partial(said.to_owned())
    );
    assert!(report.losses().is_empty());
}

#[test]
fn missing_geometry_and_edge_gaps_are_one_verdict_with_both_sentences() {
    let mut report = recorded(&evaluation(&["Cover"], &line("Cover", 51, "0.36")));
    report.record_missing_geometry(MissingGeometry {
        name: "Cover".to_owned(),
        faces: 27,
        faces_missing: 2,
        ..MissingGeometry::default()
    });
    let said = report.incomplete_message().unwrap();
    assert!(
        said.starts_with("2 of 27 faces are missing from \"Cover\"."),
        "{said}"
    );
    assert!(said.contains("lie up to 0.36 mm off their faces"), "{said}");
    assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
}

#[test]
fn an_unmatched_name_is_judged_against_the_largest_body() {
    let gaps = judge(
        vec![found("Gone", 1, 0.15)],
        &BTreeMap::from([("A".to_owned(), 20.0), ("B".to_owned(), 100.0)]),
        &BTreeMap::new(),
    );
    assert!(!gaps[0].needs_a_look);
    let gaps = judge(
        vec![found("Gone", 1, 5.0)],
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    assert!(!gaps[0].needs_a_look);
}

#[test]
fn a_cut_list_is_read_again_from_the_step_import() {
    let design = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = design.step_blob().to_owned();
    let design = design
        .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
        .unwrap();
    let result = evaluation(&["A", "B"], &format!("{} (+1 more)", line("A", 2, "0.02")));
    let mut report = Report::default();
    let host = Host(Some(vec![line("A", 2, "0.02"), line("B", 3, "0.5")]));
    record(&result, &design, &host, Duration::from_secs(1), &mut report);
    let names: Vec<_> = report.edge_gaps().iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["B", "A"]);
    assert!(report.incomplete_message().unwrap().contains("\"B\""));
}

/// The gaps that are named when an import's warning shows the note of "A" and leaves out
/// `hidden` more, SolidCraft lists `defects`, and only a second read tells of "C".
fn named_with(hidden: usize, defects: &[String]) -> Vec<String> {
    let design = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = design.step_blob().to_owned();
    let design = design
        .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
        .unwrap();
    let shown = line("A", 2, "0.02");
    let mut result = evaluation(&["A", "B", "C"], &format!("{shown} (+{hidden} more)"));
    result["defects"] = defects
        .iter()
        .map(|note| json!({"body": "Body", "kind": "repaired", "detail": note}))
        .collect();
    let mut report = Report::default();
    let again = Host(Some(vec![line("C", 3, "0.5")]));
    record(
        &result,
        &design,
        &again,
        Duration::from_secs(1),
        &mut report,
    );
    let gaps = report.edge_gaps().iter();
    gaps.map(|gap| gap.name.clone()).collect()
}

#[test]
fn a_cut_list_that_the_design_holds_in_full_is_not_read_again() {
    let (a, b) = (line("A", 2, "0.02"), line("B", 3, "0.5"));
    let seam = "solid 'B': 1 seam edges added to faces that wind around their surface".to_owned();
    assert_eq!(
        named_with(1, &[a.clone(), b.clone(), b.clone()]),
        ["B", "A"]
    );
    assert_eq!(
        named_with(2, &[seam.clone(), a.clone(), b.clone()]),
        ["B", "A"]
    );
    // One note is in neither list: it can be the one that counts.
    assert_eq!(named_with(3, &[a.clone(), b, seam]), ["C", "A"]);
    assert_eq!(named_with(1, &[a]), ["C", "A"]);
    assert_eq!(named_with(1, &[]), ["C", "A"]);
}

/// The one note left out is of a body that a step used up, and the list holds one entry of another
/// kind instead.
#[test]
fn an_entry_of_another_kind_does_not_stand_for_a_note_left_out() {
    let a = line("A", 2, "0.02");
    let design = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = design.step_blob().to_owned();
    let design = design
        .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
        .unwrap();
    for kind in ["not_imported", "refused", "open_body", "needs_repair"] {
        let mut result = evaluation(&["A", "C"], &format!("{a} (+1 more)"));
        result["timeline"][0]["type"] = json!("BaseFeature");
        let step = json!({"id": 2, "type": "Extrude"});
        result["timeline"].as_array_mut().unwrap().push(step);
        result["defects"] = json!([
            {"body": "A", "kind": "repaired", "detail": a},
            {"component": 1, "kind": kind, "detail": "solid 'D': lost"}
        ]);
        let again = Host(Some(vec![a.clone(), line("C", 3, "0.5")]));
        let mut report = Report::default();
        record(
            &result,
            &design,
            &again,
            Duration::from_secs(1),
            &mut report,
        );
        let names: Vec<_> = report.edge_gaps().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["C", "A"], "{kind}");
        assert!(report.incomplete_message().unwrap().contains("\"C\""));
    }
}

/// SolidCraft counts a note twice that two bodies share, so the number of notes left out doesn't
/// match. A design of imports and sketches alone still lists every one of them.
#[test]
fn a_shared_note_needs_no_second_read_unless_a_body_may_be_gone() {
    let (a, b) = (line("A", 2, "0.02"), line("B", 3, "0.5"));
    let design = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = design.step_blob().to_owned();
    let design = design
        .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
        .unwrap();
    let named = |step: &str, off: &str, notes: [&str; 3], lost: &str| {
        let mut result = evaluation(&["A", "B", "C"], &format!("{a} (+3 more)"));
        result["timeline"][0]["type"] = json!("BaseFeature");
        let row = json!({"id": 2, "type": step, off: true});
        result["timeline"].as_array_mut().unwrap().push(row);
        result["defects"] = notes
            .iter()
            .map(|note| json!({"body": "Body", "kind": "repaired", "detail": note}))
            .collect();
        if !lost.is_empty() {
            let part = json!({"component": 1, "kind": lost, "detail": "solid 'D': lost"});
            result["defects"].as_array_mut().unwrap().push(part);
        }
        let mut report = Report::default();
        let again = Host(Some(vec![line("C", 3, "0.5")]));
        record(
            &result,
            &design,
            &again,
            Duration::from_secs(1),
            &mut report,
        );
        let gaps = report.edge_gaps().iter();
        gaps.map(|gap| gap.name.clone()).collect::<Vec<_>>()
    };
    let all = [a.as_str(), &b, &b];
    assert_eq!(named("Sketch", "visible", all, ""), ["B", "A"]);
    assert_eq!(named("Extrude", "suppressed", all, ""), ["B", "A"]);
    assert_eq!(named("Extrude", "rolled_back", all, ""), ["B", "A"]);
    // A part that isn't in the design never had such a note.
    for lost in ["not_imported", "refused"] {
        assert_eq!(named("Sketch", "visible", all, lost), ["B", "A"]);
    }
    // Neither does it stand for the note of a body that a step used up, also where the numbers
    // are the same: three are left out, and B, its neighbor, and D make three.
    let seam = "solid 'B': 1 seam edges added to faces that wind around their surface";
    for lost in ["not_imported", "refused"] {
        assert_eq!(
            named("Extrude", "visible", [&a, &b, seam], lost),
            ["C", "A"]
        );
    }
    // A step may have used a body up, or a note that is shown is missing.
    assert_eq!(named("Extrude", "visible", all, ""), ["C", "A"]);
    assert_eq!(named("Sketch", "visible", [&b, &b, &b], ""), ["C", "A"]);
}

/// A host that rolls the design back: its answer after each import, and what a second read of
/// an import tells.
#[derive(Debug)]
struct Rolling(BTreeMap<u64, Value>, Vec<String>);

impl SolidCraftEvaluator for Rolling {
    fn supports_measured_rollbacks(&self) -> bool {
        true
    }
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Err("not used".to_owned())
    }
    fn import_warnings(&self, _: &[u8], _: Duration, _: &str) -> Option<Vec<String>> {
        Some(self.1.clone())
    }
    fn run(
        &self,
        _: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        let mut at = None;
        let answers = commands.iter().map(|command| {
            if command["command"] == "timeline.roll_to" {
                at = command["params"]["feature"].as_u64();
                return json!({});
            }
            assert_eq!(command["command"], "document.inspect");
            self.0[&at.unwrap()].clone()
        });
        Ok(answers.collect())
    }
}

/// After a step that may use bodies up, each import's notes come from the design rolled back to
/// it. Only an import whose list may lack a gap there is read again.
#[test]
fn a_design_with_other_steps_lists_the_notes_after_each_import() {
    let (a, b, c) = (
        line("A", 2, "0.02"),
        line("B", 3, "0.5"),
        line("C", 3, "0.6"),
    );
    let container = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = container.step_blob().to_owned();
    let design = container
        .finish(&json!({"features": [
            {"id": 1, "type": "import", "step_blob": blob},
            {"id": 2, "type": "extrude"},
            {"id": 3, "type": "import", "step_blob": blob}
        ]}))
        .unwrap();
    let rows = |rolled: bool| {
        json!([
            {"id": 1, "type": "BaseFeature", "warning": format!("{a} (+2 more)")},
            {"id": 2, "type": "Extrude", "rolled_back": rolled},
            {"id": 3, "type": "BaseFeature", "warning": format!("{a} (+2 more)"), "rolled_back": rolled}
        ])
    };
    let mut result = evaluation(&["A", "B", "C", "D"], "");
    result["timeline"] = rows(false);
    result["defects"] = json!([]);
    let answer = |rolled: bool, notes: &[&String]| {
        let defects: Vec<Value> = notes
            .iter()
            .map(|note| json!({"body": "Body", "kind": "repaired", "detail": note}))
            .collect();
        json!({"timeline": rows(rolled), "defects": defects})
    };
    let named = |first: Value, last: Value| {
        let host = Rolling([(1, first), (3, last)].into(), vec![line("D", 3, "0.7")]);
        let mut report = Report::default();
        record(&result, &design, &host, Duration::from_secs(1), &mut report);
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("geometry/edge-gaps-not-listed")));
        let mut names: Vec<_> = report.edge_gaps().iter().map(|g| g.name.clone()).collect();
        names.sort();
        names
    };
    let (first, last) = (answer(true, &[&a, &b]), answer(false, &[&a, &c]));
    assert_eq!(named(first, last.clone()), ["A", "B", "C"]);
    // The list lacks the gap that is shown, the design wasn't rolled back, or there is no list.
    let lacking = answer(true, &[&b]);
    for bad in [
        lacking,
        answer(false, &[&a, &b]),
        json!({"error": "refused"}),
    ] {
        assert_eq!(named(bad, last.clone()), ["A", "C", "D"]);
    }
}

#[test]
fn a_suppressed_import_says_nothing() {
    let mut result = evaluation(&["Cover"], &line("Cover", 51, "0.36"));
    result["timeline"][0]["suppressed"] = json!(true);
    assert_eq!(recorded(&result).edge_gaps(), []);
}

#[test]
fn a_cut_list_with_no_time_left_to_read_it_again_says_so() {
    let design = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = design.step_blob().to_owned();
    let design = design
        .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
        .unwrap();
    let result = evaluation(&["A", "B"], &format!("{} (+1 more)", line("A", 2, "0.02")));
    let mut report = Report::default();
    record(&result, &design, &Host(None), Duration::ZERO, &mut report);
    assert!(report.losses().iter().any(|loss| {
        loss.code.as_deref() == Some("verification/out-of-time")
            && loss.detail.contains("SolidCraft ran out of time after ")
    }));
}

#[test]
fn a_cut_list_that_is_not_read_again_says_so() {
    let design = |blob: Option<&str>| {
        let container = crate::container::Container::new(b"ISO-10303-21;").unwrap();
        let blob = blob.unwrap_or(container.step_blob()).to_owned();
        container
            .finish(&json!({"features": [{"id": 1, "type": "import", "step_blob": blob}]}))
            .unwrap()
    };
    let result = evaluation(&["A", "B"], &format!("{} (+1 more)", line("A", 2, "0.02")));
    let noted = |design: &[u8], host: Host| {
        let mut report = Report::default();
        record(&result, design, &host, Duration::from_secs(60), &mut report);
        report.losses().iter().any(|loss| {
            loss.code.as_deref() == Some("geometry/edge-gaps-not-listed")
                && loss
                    .detail
                    .starts_with("not every edge off its faces is listed")
        })
    };
    // The second read fails, and the import's geometry can't be read.
    assert!(noted(&design(None), Host(None)));
    assert!(noted(
        &design(Some("blobs/none.step")),
        Host(Some(Vec::new()))
    ));
    assert!(!noted(&design(None), Host(Some(Vec::new()))));
}

#[test]
fn an_import_that_cannot_be_read_does_not_keep_the_others_from_being_read() {
    let container = crate::container::Container::new(b"ISO-10303-21;").unwrap();
    let blob = container.step_blob().to_owned();
    let design = container
        .finish(&json!({"features": [
            {"id": 1, "type": "import", "step_blob": blob},
            {"id": 2, "type": "import", "step_blob": "blobs/none.step"}
        ]}))
        .unwrap();
    let mut result = evaluation(&["A", "B"], &format!("{} (+1 more)", line("A", 2, "0.02")));
    let mut second = result["timeline"][0].clone();
    second["id"] = json!(2);
    result["timeline"].as_array_mut().unwrap().push(second);
    let mut report = Report::default();
    let host = Host(Some(vec![line("B", 3, "0.5")]));
    record(
        &result,
        &design,
        &host,
        Duration::from_secs(60),
        &mut report,
    );
    assert!(report.incomplete_message().unwrap().contains("\"B\""));
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some("geometry/edge-gaps-not-listed")));
}
