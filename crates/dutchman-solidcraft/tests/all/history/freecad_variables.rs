//! FreeCAD variable sets as SolidCraft parameters. FreeCAD gives the plate 8000 mm³ at the width
//! it was saved with and 11,250 mm³ at 50 mm (`freecad-variable-sets-width-50.FCStd`).
use super::*;

fn plate(name: &str) -> Model {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name);
    dutchman_core::read(
        dutchman_core::Format::FreeCadDocument,
        &input,
        &mut Report::default(),
    )
    .unwrap()
}

#[test]
fn variable_sets_are_named_parameters_that_drive_the_sketch_and_pad() {
    let _integration_test = crate::parallel_test();
    let (doc, report) = convert(
        &plate("freecad-variable-sets.FCStd"),
        &SolidCraftWriter::new().verification(Verification::Off),
    );
    assert!(history_line(&report).contains("2 of 2 features rebuilt"));
    let params = doc["params"].as_array().unwrap();
    let named = |name: &str| {
        let row = params.iter().find(|p| p["name"] == name);
        assert!(row.is_some(), "{name}: {params:?}");
        row.unwrap()
    };
    for (name, expr, unit, comment) in [
        ("Plate_Width", "40 mm", "mm", "Overall width of the plate"),
        ("Trim_Width", "4 mm", "mm", "Width of the trim"),
        ("Depth", "Plate_Width / 2", "mm", "Half the width"),
        ("Slope", "30 deg", "deg", "Not used by the shape"),
        ("Ratio", "1.5", "", "Multiplies the trim"),
        ("Count", "2", "", "Tens of millimeters along the plate"),
        ("Extra", "1 mm", "mm", "Taken off the thickness"),
    ] {
        let row = named(name);
        assert_eq!(row["expr"], expr, "{name}");
        assert_eq!(row["unit"], unit, "{name}");
        assert_eq!(row["comment"], comment, "{name}");
        assert_eq!(row["model"], false, "{name}");
    }
    assert_eq!(named("across")["expr"], "Plate_Width");
    assert_eq!(named("along")["expr"], "Count * 10");
    assert_eq!(
        named("Length")["expr"],
        "Depth / 4 + Trim_Width * Ratio - Extra"
    );
    let rounded: Vec<_> = report
        .losses()
        .iter()
        // The document is an assembly, so its file's name comes first.
        .filter(|loss| loss.subject.ends_with("parameter Rounded"))
        .collect();
    assert_eq!(rounded.len(), 1, "{rounded:?}");
    assert!(rounded[0].detail.contains("cannot hold a yes or no value"));
    assert!(!params.iter().any(|p| p["name"] == "Rounded"));
    let features = doc["features"].as_array().unwrap();
    let sketch = features.iter().find(|f| f["type"] == "sketch").unwrap();
    let driving: Vec<&str> = sketch["sketch"]["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|constraint| constraint["param"].as_str())
        .collect();
    assert_eq!(driving, ["across", "along"]);
    let pad = features.iter().find(|f| f["type"] == "extrude").unwrap();
    assert_eq!(pad["extent"]["distance"], "Length");
}

/// Two bodies of one document use the same set, whose `Length` has the name and the value of the
/// pads' own `Length`.
#[test]
fn bodies_of_one_document_share_a_variable_set() {
    let _integration_test = crate::parallel_test();
    let (doc, _) = convert(
        &plate("freecad-variable-sets-two-bodies.FCStd"),
        &SolidCraftWriter::new().verification(Verification::Off),
    );
    let params = doc["params"].as_array().unwrap();
    for (comment, expr) in [
        ("Width of each block", "20 mm"),
        ("Height of each block", "10 mm"),
    ] {
        let stated: Vec<_> = params.iter().filter(|p| p["comment"] == comment).collect();
        assert_eq!(stated.len(), 1, "{params:?}");
        assert_eq!(stated[0]["expr"], expr);
    }
    let expression = |name: &Value| {
        let row = params.iter().find(|p| &p["name"] == name);
        assert!(row.is_some(), "{name}: {params:?}");
        row.unwrap()["expr"].clone()
    };
    let pads: Vec<&Value> = doc["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["type"] == "extrude")
        .map(|f| &f["extent"]["distance"])
        .collect();
    assert_eq!(pads.len(), 2);
    assert_ne!(pads[0], pads[1]);
    for pad in pads {
        assert_eq!(expression(pad), "Length");
    }
}

/// The parameters of a document with several modeling timelines cannot be ordered yet.
#[test]
fn variables_left_out_of_loose_bodies_are_reported() {
    let _integration_test = crate::parallel_test();
    let (doc, report) = convert(
        &plate("freecad-variable-sets-loose-bodies.FCStd"),
        &SolidCraftWriter::new().verification(Verification::Off),
    );
    assert_eq!(doc["params"], json!([]));
    let notes: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.subject == "variables and expressions")
        .collect();
    assert!(!notes.is_empty());
    assert_eq!(notes[0].severity, Severity::Dropped);
    assert!(notes[0]
        .detail
        .contains("Put each body in its own App::Part"));
}

#[test]
fn a_changed_variable_gives_the_size_freecad_gives() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let volume = |design: &[u8]| {
        let volumes = volumes(&cli, design);
        assert_eq!(volumes.len(), 1, "{volumes:?}");
        volumes[0]
    };
    let saved = written(&plate("freecad-variable-sets.FCStd")).0;
    assert!((volume(&saved) - 8000.0).abs() < 0.01);
    let changed = written(&plate("freecad-variable-sets-width-50.FCStd")).0;
    assert!((volume(&changed) - 11250.0).abs() < 0.01);
    let edited = with_param(&saved, "Plate_Width", "50 mm");
    assert!((volume(&edited) - 11250.0).abs() < 0.01);
}

#[test]
fn a_changed_variable_changes_every_body_that_uses_it() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let saved = written(&plate("freecad-variable-sets-two-bodies.FCStd")).0;
    // FreeCAD gives each block 2000 mm³ as saved, and 3600 mm³ at Size 24 mm, Length 15 mm.
    let edited = with_param(&with_param(&saved, "Size", "24 mm"), "Length", "15 mm");
    for (design, expected) in [(&saved, 2000.0), (&edited, 3600.0)] {
        let volumes = volumes(&cli, design);
        assert_eq!(volumes.len(), 2, "{volumes:?}");
        assert!(
            volumes
                .iter()
                .all(|volume| (volume - expected).abs() < 0.01),
            "{volumes:?}"
        );
    }
}

/// `log`, signs before powers, powers in a row, and a whole-number property are all read
/// differently by the two programs. FreeCAD saved ln(100), 4, 64, 10,000, and 3
/// (`freecad-variable-formulas.py`), and gives the block 3801.034 mm³.
#[test]
fn a_variable_formula_gives_the_value_freecad_saved() {
    let _integration_test = crate::parallel_test();
    let (doc, report) = convert(
        &plate("freecad-variable-formulas.FCStd"),
        &SolidCraftWriter::new().verification(Verification::Off),
    );
    let params = doc["params"].as_array().unwrap();
    for (name, expr) in [
        ("Base", "100"),
        ("Natural", "ln(Base)"),
        ("Squared", "(-2) ^ 2"),
        ("Tower", "(2 ^ 3) ^ 2"),
        ("Flipped", "(-Base) ^ 2"),
        ("Count", "round(Base / 40)"),
        (
            "Thick",
            "(Natural + Squared) * 1 mm + Tower * 0.1 mm + Flipped * 0.0001 mm + Count * 1 mm",
        ),
    ] {
        let row = params.iter().find(|p| p["name"] == name);
        assert!(row.is_some(), "{name}: {params:?}");
        assert_eq!(row.unwrap()["expr"], expr, "{name}: {:?}", report.losses());
    }
}

#[test]
fn a_variable_formula_gives_the_volume_freecad_gives() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let saved = written(&plate("freecad-variable-formulas.FCStd")).0;
    let found = volumes(&cli, &saved);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0] - 3801.034_037_197_618).abs() < 0.01, "{found:?}");
    // FreeCAD at Base 220: `Count` is 5.5, rounded to 6.
    let found = volumes(&cli, &with_param(&saved, "Base", "220"));
    assert!((found[0] - 5326.725_509_270_473).abs() < 0.01, "{found:?}");
}
