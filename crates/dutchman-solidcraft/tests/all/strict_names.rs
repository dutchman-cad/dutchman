//! Names SolidCraft is strict about: an Import trims the white space around the names it is
//! given. Every design here is made up on the example cube.

use super::*;

const BLOCK: &str = "f3d:model:feature#2";
const PADDED: &str = "Rib ";

fn quiet() -> SolidCraftWriter {
    SolidCraftWriter::new().verification(Verification::Off)
}

/// `model` with its wire form edited by `change`.
fn edited(mut model: Model, change: impl FnOnce(&mut Value)) -> Model {
    let mut wire = unshared_value(&model.ir).unwrap();
    change(&mut wire);
    *model.ir = common::legacy::from_str(&wire.to_string()).unwrap();
    model
}

/// Makes every body a part of the design's component, as a kept body is.
fn owned(wire: &mut Value) {
    let bodies: Vec<Value> = wire["geometry"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["id"].clone())
        .collect();
    wire["model"]["product_definitions"] = json!([{"id": "f3d:model:component#root",
        "kind": "part", "bodies": bodies, "bom_properties": {}, "sketches": [],
        "storage": {"kind": "embedded"}, "occurrences": [], "instance_bodies": []}]);
}

fn run_of(axis: [f64; 3], spacing: f64, count: u32) -> Value {
    json!({"direction": {"x": axis[0], "y": axis[1], "z": axis[2]}, "spacing": spacing,
           "count": count, "symmetric": false})
}

/// A linear pattern of the cube's extrude in the directions `first` and `second`.
fn grid(first: Value, second: Value) -> Model {
    let mut layout = first;
    layout["kind"] = json!("linear");
    layout["omitted_instances"] = json!([]);
    if !second.is_null() {
        layout["second"] = second;
    }
    patterned(layout)
}

/// The names SolidCraft gives the bodies of `design`.
fn body_names(cli: &Path, design: &[u8]) -> Vec<String> {
    evaluated(cli, design)["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["name"].as_str().unwrap().to_owned())
        .collect()
}

/// Every feature and sketch name keeps its white space in a stored design, and a later step
/// finds the feature by it.
#[test]
fn timeline_names_with_spaces_stay_and_later_steps_find_them() {
    let _integration_test = crate::parallel_test();
    let model = edited(
        grid(run_of([1.0, 0.0, 0.0], 20.0, 3), Value::Null),
        |wire| {
            feature_row(wire, "f3d:model:feature#1")["name"] = json!("Block");
            feature_row(wire, BLOCK)["name"] = json!("Block ");
        },
    );
    let (document, report) = convert(&model, &quiet());
    assert_eq!(
        timeline_names(&document)[..3],
        ["Block", "Block ", "Copies"]
    );
    assert_eq!(document["features"][2]["features"], json!(["Block "]));
    let names: Vec<_> = report
        .outcome()
        .unwrap()
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
        .collect();
    assert_eq!(names, ["Block", "Block ", "Copies"]);
    if let Some(cli) = solidcraft() {
        assert_eq!(volumes(&cli, &written(&model).0), [1000.0; 3]);
    }
}

/// A modeled body with a space after its name is hidden, colored, and patterned under the
/// one name the document gives it.
#[test]
fn a_modeled_body_with_a_space_in_its_name_is_found_by_every_use() {
    let _integration_test = crate::parallel_test();
    let seeds = json!([{"kind": "bodies",
        "value": {"kind": "bodies", "value": ["synthetic:cube:body#0"]}}]);
    let model = pattern_seeds(grid(run_of([1.0, 0.0, 0.0], 20.0, 3), Value::Null), seeds);
    let model = edited(model, |wire| {
        wire["geometry"]["bodies"][0]["name"] = json!(PADDED);
        wire["geometry"]["bodies"][0]["visible"] = json!(false);
        owned(wire);
    });
    if let Some(cli) = solidcraft() {
        let design = written(&model).0;
        let bodies = crate::assembly::listed(&cli, &design);
        assert_eq!(bodies[0], ("Rib".to_owned(), false), "{bodies:?}");
        assert_eq!(volumes(&cli, &design), [1000.0; 3]);
    }
    let (document, _) = convert(&model, &quiet());
    assert_eq!(document["features"][1]["body_names"], json!(["Rib"]));
    assert_eq!(document["features"][2]["bodies"], json!(["Rib"]));
    assert_eq!(document["visibility"]["hidden_bodies"], json!(["Rib"]));
    assert!(document["appearances"]["bodies"].get("Rib").is_some());
}

/// SolidCraft trims the names of imported bodies, so the look and the hidden entry must use
/// the trimmed name, numbered where another body already has it.
#[test]
fn imported_bodies_that_differ_by_a_space_keep_their_looks_and_visibility() {
    let _integration_test = crate::parallel_test();
    let model = edited(cube_with_history(10.0, first_profile(), None), |wire| {
        let text = wire["geometry"]
            .to_string()
            .replace("synthetic:cube:", "synthetic:rib:");
        let mut copy: Value = serde_json::from_str(&text).unwrap();
        copy["bodies"][0]["name"] = json!(PADDED);
        copy["bodies"][0]["visible"] = json!(false);
        wire["geometry"]["bodies"][0]["name"] = json!("Rib");
        for (arena, rows) in wire["geometry"].as_object_mut().unwrap() {
            if let (Some(rows), Some(more)) = (rows.as_array_mut(), copy[arena].as_array()) {
                rows.extend(more.iter().cloned());
                rows.sort_by_key(|row| row["id"].as_str().unwrap_or_default().to_owned());
            }
        }
        owned(wire);
    });
    let writer = quiet().import_only(true).sketches(false);
    if let Some(cli) = solidcraft() {
        assert_eq!(
            crate::assembly::listed(&cli, &written_with(&model, &writer).0),
            [("Rib".to_owned(), true), ("Rib (2)".to_owned(), false)]
        );
    }
    let (document, _) = convert(&model, &writer);
    let import = &document["features"][0];
    assert_eq!(import["type"], "import");
    assert_eq!(import["body_names"], json!(["Rib", "Rib (2)"]));
    assert_eq!(document["visibility"]["hidden_bodies"], json!(["Rib (2)"]));
}

/// A step after an imported body names the body as SolidCraft's Import does.
#[test]
fn a_step_after_an_imported_body_finds_it_by_its_trimmed_name() {
    let _integration_test = crate::parallel_test();
    let (model, wire) = split_of_a_based_cube_fixture();
    let wire = wire
        .to_string()
        .replace("\"unit cube\"", &format!("\"{PADDED}\""));
    let model = Model {
        ir: common::legacy::from_str(&wire).unwrap().into(),
        ..model
    };
    if let Some(cli) = split_history_cli() {
        assert_eq!(volumes(&cli, &written(&model).0).len(), 2);
    }
    let (document, report) = convert(&model, &split_writer());
    let features = document["features"].as_array().unwrap();
    let import = features.iter().find(|f| f["type"] == "import").unwrap();
    let split = features.iter().find(|f| f["type"] == "split");
    let split = split.unwrap_or_else(|| panic!("{}", history_line(&report)));
    let name = import["body_names"][0].as_str().unwrap();
    assert_eq!(name, name.trim());
    assert_eq!(split["body"], name);
}

/// A step that moves a body, or keeps it and makes a moved copy, uses the name the document
/// gives the body.
#[test]
fn a_moved_body_with_a_space_in_its_name_is_found() {
    let _integration_test = crate::parallel_test();
    for copies in [0, 1] {
        let mut definition = body_move([20.0, 0.0, 0.0], None);
        definition["value"]["copies"] = json!(copies);
        let model = edited(modifying(definition), |wire| {
            wire["geometry"]["bodies"][0]["name"] = json!(PADDED);
            if copies == 1 {
                wire["model"]["features"][2]["outputs"] = json!(["synthetic:copy:body#0"]);
            }
        });
        let writer = quiet().target_version(Some(dutchman_solidcraft::SolidCraftVersion::V0_45_0));
        if let Some(cli) = solidcraft() {
            let names = body_names(&cli, &written_with(&model, &writer).0);
            assert_eq!(names, ["Rib", "Rib (2)"][..=copies]);
        }
        let (document, report) = convert(&model, &writer);
        let moved = &document["features"][2];
        assert_eq!(moved["type"], "move", "{}", history_line(&report));
        assert_eq!(document["features"][1]["body_names"], json!(["Rib"]));
        assert_eq!(moved["bodies"], json!(["Rib"]));
        if copies == 1 {
            assert_eq!(moved["body_names"], json!(["Rib (2)"]));
        }
    }
}

/// A body the source stores as it stood before a later step is imported under a name without
/// spaces, and the later step finds it.
#[test]
fn a_stored_state_of_a_body_with_a_space_in_its_name_is_found() {
    let _integration_test = crate::parallel_test();
    let (mut model, wire) = based_cube_changed_later_fixture(true);
    let mut wire: Value = serde_json::from_str(
        &wire
            .to_string()
            .replace("\"unit cube\"", &format!("\"{PADDED}\"")),
    )
    .unwrap();
    let features = wire["model"]["features"].as_array_mut().unwrap();
    let last = features.last_mut().unwrap();
    last["name"] = json!("Move");
    last["definition"]["value"] = body_move([5.0, 0.0, 0.0], None);
    *model.ir = common::legacy::from_str(&wire.to_string()).unwrap();
    let writer = quiet().target_version(Some(dutchman_solidcraft::SolidCraftVersion::V0_45_0));
    if let Some(cli) = solidcraft() {
        assert_eq!(body_names(&cli, &written_with(&model, &writer).0), ["Rib"]);
    }
    let (document, report) = convert(&model, &writer);
    let features = document["features"].as_array().unwrap();
    assert_eq!(features[0]["body_names"], json!(["Rib"]));
    let moved = features.iter().find(|feature| feature["type"] == "move");
    let moved = moved.unwrap_or_else(|| panic!("{}", history_line(&report)));
    assert_eq!(moved["bodies"], json!(["Rib"]));
}

/// The report names a body as the source does.
#[test]
fn the_report_keeps_the_name_the_source_gives_a_body() {
    let _integration_test = crate::parallel_test();
    let name = |name: &str| {
        let model = edited(cube_with_history(10.0, first_profile(), None), |wire| {
            wire["geometry"]["bodies"][0]["name"] = json!(name);
        });
        convert(&model, &quiet()).1
    };
    let (padded, plain) = (name(PADDED), name("Rib"));
    let told = |report: &Report| {
        let losses = report.losses().iter();
        losses
            .map(|loss| format!("{}: {}", loss.subject, loss.detail))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(told(&padded).replace(PADDED, "Rib"), told(&plain));
    assert!(!told(&padded).contains("trimmed"));
}
