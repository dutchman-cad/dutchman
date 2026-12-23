//! FreeCAD variable sets and added properties, from `freecad-variable-sets.py`'s documents.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use dutchman_core::contents::ParameterAmount;
use dutchman_core::design_history::Parameter;
use dutchman_core::{read, Format, Model, Report, Severity};
use std::path::Path;

fn plate() -> (Model, Report) {
    let mut report = Report::default();
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/freecad-variable-sets.FCStd");
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    (model, report)
}

fn named<'a>(parameters: &'a [Parameter], name: &str) -> &'a Parameter {
    let mut found = parameters.iter().filter(|p| p.entry.name == name);
    let parameter = found.next();
    assert!(parameter.is_some(), "{name}: {parameters:#?}");
    assert!(found.next().is_none(), "{name} is stated twice");
    parameter.unwrap()
}

#[test]
fn a_variable_set_states_its_names_comments_units_and_kinds() {
    let (model, _) = plate();
    let parameters = dutchman_core::design_history::parameters(&model.ir);
    // Two sets have a Width, so each has its set's name; the second set is in an App::Part.
    for (name, value, unit, expression, comment) in [
        (
            "Plate_Width",
            ParameterAmount::Number(40.0),
            Some("mm"),
            "40 mm",
            "Overall width of the plate",
        ),
        (
            "Trim_Width",
            ParameterAmount::Number(4.0),
            Some("mm"),
            "4 mm",
            "Width of the trim",
        ),
        (
            "Depth",
            ParameterAmount::Number(20.0),
            Some("mm"),
            "Plate_Width / 2",
            "Half the width",
        ),
        (
            "Ratio",
            ParameterAmount::Number(1.5),
            None,
            "1.5",
            "Multiplies the trim",
        ),
        (
            "Count",
            ParameterAmount::Integer(2),
            None,
            "2",
            "Tens of millimeters along the plate",
        ),
        (
            "Rounded",
            ParameterAmount::Boolean(true),
            None,
            "true",
            "Whether the corners are rounded",
        ),
        // Added to the sketch, and stated because the pad uses it.
        (
            "Extra",
            ParameterAmount::Number(1.0),
            Some("mm"),
            "1 mm",
            "Taken off the thickness",
        ),
    ] {
        let parameter = named(&parameters, name);
        assert_eq!(parameter.entry.value, Some(value), "{name}");
        assert_eq!(parameter.entry.unit, unit, "{name}");
        assert_eq!(parameter.entry.expression, expression, "{name}");
        assert_eq!(parameter.comment.as_deref(), Some(comment), "{name}");
        assert_eq!(parameter.owner, None, "{name}");
    }
    let slope = named(&parameters, "Slope");
    assert_eq!(slope.entry.unit, Some("deg"));
    assert_eq!(slope.entry.expression, "30 deg");
    assert!(
        matches!(slope.entry.value, Some(ParameterAmount::Number(n)) if (n - 30.0).abs() < 1e-9)
    );
}

#[test]
fn sketch_and_pad_expressions_reference_the_variable_sets() {
    let (model, report) = plate();
    let parameters = dutchman_core::design_history::parameters(&model.ir);
    for (name, expression, uses) in [
        // `<<Plate sizes>>.Width`: the set by its label.
        ("across", "Plate_Width", vec!["Plate_Width"]),
        ("along", "Count * 10", vec!["Count"]),
        (
            "Length",
            "Depth / 4 + Trim_Width * Ratio - Extra",
            vec!["Depth", "Trim_Width", "Ratio", "Extra"],
        ),
    ] {
        let parameter = named(&parameters, name);
        assert_eq!(parameter.entry.expression, expression);
        let uses: Vec<&str> = uses
            .iter()
            .map(|name| named(&parameters, name).id.as_str())
            .collect();
        assert_eq!(parameter.dependencies, uses, "{name}");
    }
    let losses = report.losses();
    let left_out: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("freecad/variable-set-property"))
        .collect();
    assert_eq!(left_out.len(), 1, "{left_out:?}");
    assert_eq!(left_out[0].severity, Severity::Dropped);
    assert_eq!(left_out[0].subject, "Plate");
    assert!(left_out[0].detail.contains("Footprint"));
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code.as_deref() == Some("fcstd/parameter.dependency-dropped")),
        "{losses:?}"
    );
}
