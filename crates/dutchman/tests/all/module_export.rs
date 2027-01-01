//! `dutchman module export`: the folder a module gets, on public test files.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name)
}

fn export(name: &str, out: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["module", "export"])
        .arg(fixture(name))
        .arg("--out")
        .arg(out)
        .output()
        .unwrap()
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The history of a fixture, and the folder it was read from.
fn history(name: &str) -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let out = export(name, &dir.path().join("out"));
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let history = read(&dir.path().join("out/history.json"));
    assert_eq!(history["schema"], "dutchman.history/1", "{name}");
    (dir, history)
}

fn step<'a>(history: &'a Value, name: &str) -> &'a Value {
    let mut steps = history["steps"].as_array().unwrap().iter();
    let found = steps.find(|step| step["name"] == name);
    assert!(found.is_some(), "no step {name}: {history}");
    found.unwrap()
}

/// Equal, with room for the last digits of a number to differ between systems.
#[cfg(feature = "freecad")]
fn alike(at: &str, a: &Value, b: &Value) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!(
                (x - y).abs() <= 1e-9 * x.abs().max(1.0),
                "{at}: {x} and {y}"
            );
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}");
            for (index, (x, y)) in x.iter().zip(y).enumerate() {
                alike(&format!("{at}/{index}"), x, y);
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let keys = |fields: &serde_json::Map<String, Value>| -> Vec<String> {
                fields.keys().cloned().collect()
            };
            assert_eq!(keys(x), keys(y), "{at}");
            for (key, x) in x {
                alike(&format!("{at}/{key}"), x, &y[key]);
            }
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

#[cfg(feature = "freecad")]
#[test]
fn the_examples_in_the_docs_are_what_the_command_writes() {
    let _integration_test = crate::parallel_test();
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/module-history");
    for (name, folder) in [
        ("design_history.FCStd", "freecad-pad-pocket-fillet"),
        ("inventor_parameter_expressions.ipt", "inventor-parameters"),
    ] {
        let (dir, history) = history(name);
        alike(
            name,
            &unnumbered(&history),
            &unnumbered(&read(&docs.join(folder).join("history.json"))),
        );
        let mut manifest = read(&dir.path().join("out/manifest.json"));
        let mut expected = read(&docs.join(folder).join("manifest.json"));
        // Only the version of the program that wrote it may differ.
        manifest["dutchman"] = Value::Null;
        expected["dutchman"] = Value::Null;
        alike(name, &manifest, &expected);
        let shape = std::fs::read_to_string(dir.path().join("out/shape.step")).unwrap();
        assert!(shape.starts_with("ISO-10303-21;"), "{name}");
        assert_the_items_are_in_the_file(&history, &shape);
    }
}

/// The history without the entity numbers of `shape.step`. The writer counts them anew when it
/// changes, so the numbers in the docs are an example.
fn unnumbered(history: &Value) -> Value {
    let mut history = history.clone();
    for body in history["bodies"].as_array_mut().into_iter().flatten() {
        for item in body["shape_items"]["items"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            item["entity"] = Value::Null;
        }
    }
    history
}

/// Every body that says where it is in `shape.step` is right about the entity and its type.
/// Returns how many items were checked.
fn assert_the_items_are_in_the_file(history: &Value, shape: &str) -> usize {
    let mut checked = 0;
    for body in history["bodies"].as_array().unwrap() {
        let row = &body["shape_items"];
        assert!(row["state"].is_string(), "{body}");
        for item in row["items"].as_array().into_iter().flatten() {
            let entity = item["entity"].as_str().unwrap();
            let kind = item["type"].as_str().unwrap();
            assert!(shape.contains(&format!("\n{entity} = {kind}(")), "{item}");
            checked += 1;
        }
    }
    checked
}

#[test]
fn a_body_says_which_solid_of_the_shape_it_is() {
    let _integration_test = crate::parallel_test();
    let (dir, history) = history("inventor_parameter_expressions.ipt");
    let shape = std::fs::read_to_string(dir.path().join("out/shape.step")).unwrap();
    assert_eq!(assert_the_items_are_in_the_file(&history, &shape), 1);
    let row = &history["bodies"][0]["shape_items"];
    assert_eq!(row["state"], "found");
    assert_eq!(row["items"][0]["type"], "MANIFOLD_SOLID_BREP");
}

#[cfg(feature = "freecad")]
#[test]
fn a_fillet_names_the_edge_as_it_was_before_the_step() {
    let _integration_test = crate::parallel_test();
    let (_dir, history) = history("design_history.FCStd");
    assert_eq!(history["state"], "read");
    let fillet = &step(&history, "Fillet")["operation"];
    assert_eq!(fillet["kind"], "fillet");
    let set = &fillet["sets"][0];
    assert_eq!(set["size"]["kind"], "radius");
    assert_eq!(set["size"]["radius"]["value"], 1.0);
    assert_eq!(set["size"]["radius"]["unit"], "mm");
    assert!(set["size"]["radius"]["parameter"].is_string());
    let pick = &set["edges"][0];
    assert_eq!(pick["known"], "stored");
    let edge = &pick["edge"];
    // The upright edge at the origin of a block 10 mm high.
    assert_eq!(edge["curve"]["kind"], "line");
    assert_eq!(edge["from"], 0.0);
    assert_eq!(edge["to"], 1.0);
    assert_eq!(edge["curve"]["start"], edge["start"]);
    alike("end", &edge["end"], &serde_json::json!([0.0, 0.0, 10.0]));
    let normals: Vec<&Value> = edge["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|face| &face["surface"]["normal"])
        .collect();
    assert_eq!(normals.len(), 2);
    alike("first", normals[0], &serde_json::json!([-1.0, 0.0, 0.0]));
    alike("second", normals[1], &serde_json::json!([0.0, -1.0, 0.0]));
}

/// Twice the signed area of a boundary of straight pieces.
fn turning(boundary: &Value) -> f64 {
    boundary
        .as_array()
        .unwrap()
        .iter()
        .map(|piece| {
            let at = |key: &str, axis: usize| piece[key][axis].as_f64().unwrap();
            at("start", 0) * at("end", 1) - at("end", 0) * at("start", 1)
        })
        .sum()
}

#[test]
fn areas_run_counterclockwise_with_clockwise_holes_and_expressions_name_what_they_read() {
    let _integration_test = crate::parallel_test();
    let (_dir, history) = history("inventor_parameter_expressions.ipt");
    let area = &step(&history, "Block")["operation"]["profile"]["areas"][0];
    // A 40 by 25 mm outline.
    assert!((turning(&area["outer"]) - 2.0 * 40.0 * 25.0).abs() < 1e-6);
    let holes = area["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 2);
    for hole in holes {
        let [circle] = hole.as_array().unwrap().as_slice() else {
            panic!("{hole}");
        };
        // Walked from the end of its range to the start, a circle runs clockwise.
        assert_eq!(circle["reversed"], true);
        assert!(circle["from"].as_f64().unwrap() < circle["to"].as_f64().unwrap());
    }
    let parameters = history["parameters"].as_array().unwrap();
    let named = |name: &str| parameters.iter().find(|row| row["name"] == name).unwrap();
    assert_eq!(named("Height")["expression"], "Width / 2");
    assert_eq!(named("Height")["reads"][0], named("Width")["id"]);
}

#[test]
fn a_step_that_cannot_be_read_stays_in_its_place_with_a_reason() {
    let _integration_test = crate::parallel_test();
    let (dir, history) = history("onshape-unsupported.onshape-bundle");
    assert_eq!(history["state"], "partial");
    let steps = history["steps"].as_array().unwrap();
    let last = steps.last().unwrap();
    assert_eq!(last["name"], "Custom feature");
    assert_eq!(last["operation"]["kind"], "unread");
    assert!(!last["operation"]["reason"].as_str().unwrap().is_empty());
    let manifest = read(&dir.path().join("out/manifest.json"));
    assert_eq!(manifest["steps"]["total"], steps.len());
    assert_eq!(manifest["steps"]["unread"], 1);
}

#[cfg(feature = "freecad")]
#[test]
fn every_constraint_is_in_the_list_and_symmetry_has_its_own_kind() {
    let _integration_test = crate::parallel_test();
    let (_dir, history) = history("freecad-1.1.4-P04/P04a.FCStd");
    let constraints: Vec<&Value> = history["sketches"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|sketch| sketch["constraints"].as_array().unwrap())
        .collect();
    let symmetric: Vec<_> = constraints
        .iter()
        .filter(|row| row["kind"] == "symmetric")
        .collect();
    assert_eq!(symmetric.len(), 1, "{constraints:?}");
    assert_eq!(symmetric[0]["on"].as_array().unwrap().len(), 3);
    assert!(constraints.iter().all(|row| row["kind"] != "unread"));
}

#[test]
fn a_file_without_history_says_so() {
    let _integration_test = crate::parallel_test();
    let (_dir, history) = history("generated_unit_cube.f3d");
    assert_eq!(history["state"], "none");
    assert!(!history["reason"].as_str().unwrap().is_empty());
    assert_eq!(history["steps"], serde_json::json!([]));
    assert_eq!(history["bodies"].as_array().unwrap().len(), 1);
}

#[cfg(feature = "freecad")]
#[test]
fn a_folder_with_something_in_it_is_left_alone() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mine.txt"), "mine").unwrap();
    let out = export("design_history.FCStd", dir.path());
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not empty"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(feature = "freecad")]
#[test]
fn an_assembly_gets_a_folder_and_an_assembly_json() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("out");
    let out = export("core_design_product.FCStd", &folder);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = read(&folder.join("manifest.json"));
    assert_eq!(manifest["kind"], "assembly");
    let assembly = read(&folder.join("assembly.json"));
    assert_eq!(assembly["schema"], "dutchman.assembly/1");
    assert_eq!(assembly["joints"], "not_described");
    assert!(!assembly["instances"].as_array().unwrap().is_empty());
    for part in assembly["parts"].as_array().unwrap() {
        match part["folder"].as_str() {
            Some(folder_name) => assert!(folder.join(folder_name).join("manifest.json").is_file()),
            None => assert!(!part["reason"].as_str().unwrap().is_empty()),
        }
    }
}

#[test]
fn a_note_names_only_steps_that_are_in_the_list() {
    let _integration_test = crate::parallel_test();
    for name in [
        "onshape-derived.onshape-bundle",
        "design_sketch_constraints.f3d",
    ] {
        let (_dir, history) = history(name);
        let ids: Vec<&Value> = history["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| &step["id"])
            .collect();
        for note in history["notes"].as_array().unwrap() {
            assert!(!note["message"].as_str().unwrap().is_empty());
            for step in note["steps"].as_array().into_iter().flatten() {
                assert!(ids.contains(&step), "{note}");
            }
        }
    }
}

/// The Python template, run by Dutchman itself, as an author tries a module.
#[cfg(unix)]
#[test]
fn the_python_template_writes_every_step() {
    let _integration_test = crate::parallel_test();
    let python = Command::new("python3").arg("--version").output();
    if !python.is_ok_and(|out| out.status.success()) {
        eprintln!("skipped: there is no python3 here");
        return;
    }
    let name = "design_sketch_constraints.f3d";
    let (dir, history) = history(name);
    let file = dir.path().join("steps.csv");
    let out = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["module", "write"])
        .arg(fixture(name))
        .arg("--with")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/module-python/dutchman-steps-csv"),
        )
        .arg("--out")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.starts_with("number,id,name,kind"), "{written}");
    for step in history["steps"].as_array().unwrap() {
        assert!(written.contains(step["id"].as_str().unwrap()), "{step}");
    }
}
