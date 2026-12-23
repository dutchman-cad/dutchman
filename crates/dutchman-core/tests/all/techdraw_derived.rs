//! TechDraw section and detail views on a synthetic block with a step and a through hole.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use std::path::Path;

use dutchman_core::drawing::{code, plan, CutLine, DerivedKind, Plan};
use dutchman_core::{read_drawings, Report};

fn planned(fixture: &str) -> (Plan, Report) {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(fixture);
    let model = read_drawings(&input, &mut Report::default()).unwrap();
    let mut report = Report::default();
    let plan = plan(&model, &mut report);
    (plan, report)
}

#[test]
fn hidden_boolean_inputs_do_not_count_as_parts_of_the_model() {
    let (plan, report) = planned("techdraw-derived-hidden.FCStd");
    let [section] = plan.sheets[0].derived.as_slice() else {
        panic!("{:?} {:?}", plan.sheets[0].derived, report.losses());
    };
    assert_eq!(
        section.kind,
        DerivedKind::Section {
            line: CutLine::Up(10.0),
            arrows_right: true,
            anchor: [-10.0, 5.0],
        }
    );
}

#[test]
fn a_link_copy_the_view_does_not_show_leaves_the_section_out() {
    let (plan, report) = planned("techdraw-derived-copy.FCStd");
    assert!(plan.sheets[0].derived.is_empty(), "{:?}", report.losses());
    assert!(
        report
            .losses()
            .iter()
            .any(|l| l.subject == "Section" && l.detail.contains("linked or repeated copy")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn a_section_and_a_detail_are_planned_from_their_front_view() {
    let (plan, report) = planned("techdraw-derived.FCStd");
    let sheet = &plan.sheets[0];
    assert_eq!(sheet.views.len(), 1, "{:?}", report.losses());
    assert_eq!(plan.views_read, 3);
    let [section, detail] = sheet.derived.as_slice() else {
        panic!("{:?} {:?}", sheet.derived, report.losses());
    };
    assert_eq!((section.name.as_str(), section.parent), ("Section", 0));
    assert_eq!(section.position_mm, [160.0, 150.0]);
    assert_eq!(section.mark.as_deref(), Some("A"));
    // Its scale is its parent's, which it then follows.
    assert_eq!(section.scale, None);
    assert_eq!(
        section.kind,
        DerivedKind::Section {
            line: CutLine::Up(35.0),
            arrows_right: true,
            anchor: [0.0, 0.0],
        }
    );
    assert_eq!((detail.name.as_str(), detail.parent), ("Detail", 0));
    assert_eq!(detail.position_mm, [230.0, 70.0]);
    assert_eq!(detail.scale.as_deref(), Some("4:1"));
    assert_eq!(
        detail.kind,
        DerivedKind::Detail {
            center: [10.0, 0.0],
            radius: 8.0,
        }
    );
    // The balloon and the leader line are still named as left out.
    for name in ["Balloon", "Leader"] {
        assert!(
            report
                .losses()
                .iter()
                .any(|l| l.subject == name
                    && l.code.as_deref() == Some(code::ANNOTATION_UNSUPPORTED)),
            "{name}: {:?}",
            report.losses()
        );
    }
}
