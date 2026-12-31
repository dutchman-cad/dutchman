//! Report the designs whose Fusion timeline removes components: the parts are still written.
use crate::report::MissingGeometry;
use crate::{Report, Severity};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::document::CadIr;
use std::collections::BTreeMap;

/// The timeline item that removes one occurrence of a component, by type and by name.
const REMOVE_ITEMS: [&str; 3] = [
    "f3d:D3DC9613-9714-4DBE-99C4-0A76DB3327F1",
    "f3d:RemoveInstance",
    "f3d:DeleteInstance",
];

/// The reader's codes for the removals it read. Each ends the code after the format's name.
const READ: &str = "assembly.removed-occurrence-";
/// Of those: parts that a removal takes out and that are still shown. The message starts with
/// their number.
const KEPT: &str = "assembly.removed-occurrence-kept";
/// Of those: one removal that takes nothing out, because its record or its part is not read. A
/// message for several starts with their number.
const UNREAD: &str = "assembly.removed-occurrence-native";
/// Parts that are shown although the step that inserts them can be one that is rolled back. The
/// message starts with their number.
const UNDONE: &str = "assembly.occurrence-rollback-unproven";

/// The archive member a decoded id belongs to: `f3d:<member>@...`. The main design's ids have
/// no member.
fn member(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("f3d:")?;
    let end = rest.find(['@', ':', '/'])?;
    let (file, tail) = rest.split_at(end);
    tail.starts_with('@').then_some(file)
}

/// Notes the removals that the reader says nothing of, and records every design that can show a
/// part it no longer has as incomplete: a removed one, or one whose insertion is rolled back.
pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    let mut left = left_by_the_reader(report);
    note_unread_steps(ir, report, &mut left);
    for (name, count) in left {
        report.record_missing_geometry(MissingGeometry {
            name: name.unwrap_or_default(),
            removed_parts: count,
            ..MissingGeometry::default()
        });
    }
}

/// How many parts that a design no longer has can still be there, by what the reader says. The main
/// design has no name.
fn left_by_the_reader(report: &Report) -> BTreeMap<Option<String>, u64> {
    let mut left = BTreeMap::<Option<String>, u64>::new();
    for loss in report.losses() {
        let Some(code) = loss.code.as_deref() else {
            continue;
        };
        if ![KEPT, UNREAD, UNDONE]
            .iter()
            .any(|known| code.ends_with(known))
        {
            continue;
        }
        let inserted = loss
            .detail
            .strip_prefix("xref ")
            .and_then(|rest| rest.split_once(": "));
        let (name, text) = match inserted {
            Some((name, text)) => (Some(name.to_owned()), text),
            None => (None, loss.detail.as_str()),
        };
        let digits = text.split(|c: char| !c.is_ascii_digit()).next();
        let count = digits.and_then(|digits| digits.parse().ok()).unwrap_or(1);
        let sum = left.entry(name).or_default();
        *sum = sum.saturating_add(count);
    }
    left
}

fn note_unread_steps(ir: &CadIr, report: &mut Report, left: &mut BTreeMap<Option<String>, u64>) {
    let inactive = crate::design_history::inactive(&ir.design);
    let mut steps = BTreeMap::<Option<&str>, usize>::new();
    for feature in &ir.design.features {
        let removes = matches!(
            &feature.definition.operation,
            FeatureOperation::Native { kind, .. }
                if REMOVE_ITEMS.iter().any(|item| item.eq_ignore_ascii_case(kind.as_str()))
        );
        if removes && !inactive.contains(feature.id.as_str()) {
            *steps.entry(member(feature.id.as_str())).or_default() += 1;
        }
    }
    if steps.is_empty() {
        return;
    }
    let names = design_names(ir);
    for (file, count) in steps {
        let name = file.map(|file| names.get(file).map_or(file, String::as_str));
        if parts_named(report, name) {
            continue;
        }
        let sum = left.entry(name.map(str::to_owned)).or_default();
        *sum = sum.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        let subject = name.unwrap_or("This design");
        report.push_coded(
            Severity::Degraded,
            subject,
            "f3d/removed-components-kept",
            format!(
                "the timeline removes components (steps: {count}), and they are still written, \
                 so parts can be shown that the original no longer has"
            ),
        );
    }
}

/// Whether the reader itself says what the removals did in the design `name`, an inserted one, or
/// of the main design. It starts the messages of an inserted design with `xref <name>:`.
fn parts_named(report: &Report, name: Option<&str>) -> bool {
    report.losses().iter().any(|loss| {
        loss.code.as_deref().is_some_and(|code| code.contains(READ))
            && match name {
                None => !loss.detail.starts_with("xref "),
                Some(name) => loss
                    .detail
                    .strip_prefix("xref ")
                    .and_then(|rest| rest.strip_prefix(name))
                    .is_some_and(|rest| rest.starts_with(": ")),
            }
    })
}

/// The name of each design in the archive, by its file.
fn design_names(ir: &CadIr) -> BTreeMap<String, String> {
    let Some(native) = ir.native.namespace("f3d") else {
        return BTreeMap::new();
    };
    native
        .arenas()
        .iter()
        .filter(|(key, _)| key.as_str() == "xref_designs")
        .flat_map(|(_, rows)| rows)
        .filter_map(|row| {
            let row = serde_json::to_value(row).ok()?;
            let text = |key: &str| row.get(key)?.as_str().map(str::to_owned);
            Some((text("target_file_name")?, text("display_name")?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_history::tests::{design_only, feature, native};

    const REMOVE: &str = "f3d:D3DC9613-9714-4DBE-99C4-0A76DB3327F1";

    fn notes(ir: &CadIr) -> Vec<(String, String)> {
        let mut report = Report::default();
        record(ir, &mut report);
        report
            .losses()
            .iter()
            .map(|loss| {
                assert_eq!(loss.code.as_deref(), Some("f3d/removed-components-kept"));
                (loss.subject.clone(), loss.detail.clone())
            })
            .collect()
    }

    #[test]
    fn a_design_that_removes_components_says_so_once() {
        let ir = design_only(
            vec![
                feature(1, "New", native("f3d:NewComponent")),
                feature(2, "Remove1", native(REMOVE)),
                feature(3, "Remove2", native("f3d:RemoveInstance")),
            ],
            Vec::new(),
            None,
        );
        let notes = notes(&ir);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0, "This design");
        assert!(notes[0].1.contains("steps: 2"), "{notes:?}");
    }

    #[test]
    fn a_design_without_a_component_remove_step_gets_no_note() {
        for kind in ["f3d:NewComponent", "f3d:CutPaste", "other:RemoveInstance"] {
            let ir = design_only(vec![feature(1, "Step", native(kind))], Vec::new(), None);
            assert!(notes(&ir).is_empty(), "{kind}");
        }
    }

    #[test]
    fn a_remove_step_that_is_off_or_after_the_marker_does_not_count() {
        // The second step is off, and the marker stands at the end or before the third or the
        // first step.
        for (marker, told) in [
            (None, Some("steps: 2")),
            (Some(3), Some("steps: 1")),
            (Some(1), None),
        ] {
            let mut steps: Vec<_> = (1..=3)
                .map(|n| feature(n, &format!("Remove{n}"), native(REMOVE)))
                .collect();
            steps[1]["suppressed"] = serde_json::json!({"kind": "literal", "value": true});
            let notes = notes(&design_only(steps, Vec::new(), marker));
            assert_eq!(notes.len(), usize::from(told.is_some()), "{marker:?}");
            if let Some(told) = told {
                assert!(notes[0].1.contains(told), "{notes:?}");
            }
        }
    }

    #[test]
    fn parts_the_reader_names_need_no_second_note() {
        let ir = design_only(
            vec![feature(1, "Remove1", native(REMOVE))],
            Vec::new(),
            None,
        );
        for (detail, told) in [
            ("1 occurrence(s) stay in the product: Lid", 1),
            ("xref Hinge: 1 occurrence(s) stay in the product: Lid", 2),
        ] {
            let mut report = Report::default();
            report.push_coded(
                Severity::Info,
                "f3d/assembly.removed-occurrence-kept",
                "f3d/assembly.removed-occurrence-kept",
                detail,
            );
            assert_eq!(parts_named(&report, Some("Hinge")), told == 2);
            assert!(!parts_named(&report, Some("Hin")));
            record(&ir, &mut report);
            assert_eq!(report.losses().len(), told, "{detail}");
        }
    }

    #[test]
    fn a_design_that_can_show_removed_parts_is_incomplete() {
        let ir = design_only(
            vec![feature(1, "Remove1", native(REMOVE))],
            Vec::new(),
            None,
        );
        let main = "1 part that the design no longer has can still be here";
        let inserted = "2 parts that \"Hinge\" no longer has can still be here";
        for (losses, told) in [
            // Nothing reads the step.
            (vec![], vec![main]),
            // The reader took the part out.
            (vec![("suppressed", "Remove 7: takes out Lid")], vec![]),
            (vec![("assumed", "Remove 7: takes out Lid")], vec![]),
            (
                vec![("native", "Remove 7: its part is not read")],
                vec![main],
            ),
            (
                vec![
                    ("native", "Remove 7: its part is not read"),
                    ("native", "4 more Remove records: the first is 9"),
                ],
                vec!["5 parts that the design no longer has can still be here"],
            ),
            (
                vec![
                    ("suppressed", "Remove 7: takes out Lid"),
                    ("kept", "xref Hinge: 2 occurrence(s) stay: Pin, Pin"),
                ],
                vec![inserted],
            ),
        ] {
            let mut report = Report::default();
            for (code, detail) in &losses {
                let code = format!("f3d/{READ}{code}");
                report.push_coded(Severity::Info, code.clone(), &code, *detail);
            }
            record(&ir, &mut report);
            let said = report.incomplete_message();
            assert_eq!(said.is_some(), !told.is_empty(), "{losses:?}: {said:?}");
            for sentence in told {
                assert!(said.as_deref().unwrap_or("").contains(sentence), "{said:?}");
            }
        }
    }

    #[test]
    fn parts_of_a_step_that_can_be_rolled_back_make_the_design_incomplete() {
        let ir = design_only(Vec::new(), Vec::new(), None);
        for (code, detail, told) in [
            (
                UNDONE,
                "4 component occurrence(s) are placed",
                Some("4 parts that the design no longer has can still be here"),
            ),
            (
                UNDONE,
                "xref Hinge: 1 component occurrence(s) are placed",
                Some("1 part that \"Hinge\" no longer has can still be here"),
            ),
            // No step creates them, which says nothing against them.
            (
                "assembly.occurrence-creation-unread",
                "4 component occurrence(s) are placed",
                None,
            ),
        ] {
            let mut report = Report::default();
            report.push_coded(Severity::Info, code, &format!("f3d/{code}"), detail);
            record(&ir, &mut report);
            let said = report.incomplete_message();
            match told {
                Some(sentence) => assert!(said.is_some_and(|said| said.contains(sentence))),
                None => assert_eq!(said, None),
            }
        }
    }

    #[test]
    fn a_member_is_the_file_before_the_at_sign() {
        assert_eq!(
            member("f3d:a-1.f3d@design:timeline-item#1"),
            Some("a-1.f3d")
        );
        assert_eq!(member("f3d:design:timeline-item#1:x@y"), None);
        assert_eq!(member("sldprt:a@b"), None);
    }
}
