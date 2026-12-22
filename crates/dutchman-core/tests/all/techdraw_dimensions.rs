//! TechDraw dimensions are matched to the model on a committed CC0 fixture: a 30 x 20 x 10
//! box and a radius 7 cylinder of height 10, both at the origin.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use std::path::Path;

use dutchman_core::drawing::{code, plan_with, Along, DimensionPlan, Measure, Options, Plan};
use dutchman_core::{read_drawings, Report};

fn planned(dimensions: bool) -> (Plan, Report) {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cadmpeg-techdraw-dimensions.FCStd");
    let model = read_drawings(&input, &mut Report::default()).unwrap();
    let mut report = Report::default();
    let options = Options {
        dimensions,
        ..Options::default()
    };
    let plan = plan_with(&model, &mut report, options);
    (plan, report)
}

fn named<'a>(plan: &'a Plan, name: &str) -> &'a DimensionPlan {
    plan.sheets[0]
        .dimensions
        .iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("{name} is not planned"))
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn dimensions_are_off_by_default() {
    let (plan, _) = planned(false);
    assert_eq!(plan.dimensions_read, 6);
    assert!(plan.sheets[0].dimensions.is_empty());
}

#[test]
fn distances_are_found_on_the_box_edges_nearest_the_viewer() {
    let (plan, report) = planned(true);
    for (name, a, b, along, value) in [
        (
            "Length",
            [0.0, 0.0, 10.0],
            [30.0, 0.0, 10.0],
            Along::Horizontal,
            30.0,
        ),
        (
            "Euclidean",
            [0.0, 0.0, 10.0],
            [30.0, 0.0, 10.0],
            Along::Aligned,
            30.0,
        ),
        (
            "Vertical",
            [30.0, 0.0, 0.0],
            [30.0, 0.0, 10.0],
            Along::Vertical,
            10.0,
        ),
    ] {
        let dimension = named(&plan, name);
        assert!((dimension.value - value).abs() < 1e-9, "{name}");
        // FreeCAD's "%.2w" trims trailing zeros.
        assert_eq!(dimension.decimals, Some(0), "{name}");
        assert_eq!(dimension.override_text, None, "{name}");
        let Measure::Linear {
            a: first,
            b: second,
            along: direction,
        } = dimension.measure
        else {
            panic!("{name} is not linear: {:?} {report:?}", dimension.measure);
        };
        assert!(
            close(first, a) && close(second, b),
            "{name}: {first:?} {second:?}"
        );
        assert_eq!(direction, along, "{name}");
    }
}

#[test]
fn a_radius_and_a_diameter_are_picked_on_the_top_circle() {
    let (plan, _) = planned(true);
    for (name, diameter, value) in [("Radius", false, 7.0), ("Diameter", true, 14.0)] {
        let dimension = named(&plan, name);
        assert!((dimension.value - value).abs() < 1e-9, "{name}");
        // The source's own "R" or diameter sign is left to SolidCraft.
        assert_eq!(dimension.override_text, None, "{name}");
        let Measure::Radial {
            picks,
            diameter: shown,
        } = &dimension.measure
        else {
            panic!("{name} is not radial");
        };
        assert_eq!(*shown, diameter, "{name}");
        for [x, y, z] in picks {
            assert!(
                (x.hypot(*y) - 7.0).abs() < 1e-6 && (z - 10.0).abs() < 1e-6,
                "{name}"
            );
        }
    }
}

#[test]
fn an_angle_keeps_a_loss_of_its_own() {
    let (plan, report) = planned(true);
    assert_eq!(plan.sheets[0].dimensions.len(), 5);
    let angle: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.subject == "Angle")
        .collect();
    assert_eq!(angle.len(), 1);
    assert_eq!(angle[0].code.as_deref(), Some(code::DIMENSION_UNSUPPORTED));
    assert!(angle[0].detail.contains("angle"), "{}", angle[0].detail);
}
