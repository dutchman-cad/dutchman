//! The inspect CLI contract, using only an encoder-built synthetic cube.
//! Refresh with DUTCHMAN_UPDATE_GOLDEN=1 after reviewing intentional changes.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::Path;
use std::process::Command;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput};
use cadmpeg_registry::{build_encoder, Format};
use serde_json::Value;

fn documented(value: &Value, path: &str, docs: &str) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let field = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                assert!(docs.contains(&format!("`{field}`")), "document {field}");
                documented(value, &field, docs);
            }
        }
        Value::Array(items) => {
            for item in items {
                documented(item, &format!("{path}[]"), docs);
            }
        }
        _ => {}
    }
}

#[test]
fn inspect_json_matches_documented_golden() {
    let _integration_test = crate::parallel_test();
    let folder = tempfile::tempdir().unwrap();
    let input = folder.path().join("cube.step");
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let encoder = build_encoder(Format::Step);
    let (_, target) = encoder.targets().default().unwrap();
    let plan = encoder
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(target.id.as_str())))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    std::fs::write(&input, bytes).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["inspect", "--json"])
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut actual: Value = serde_json::from_slice(&output.stdout).unwrap();
    // Assert volatile fields before replacing their values; retain every field in the golden.
    assert_eq!(actual["input"]["path"], input.to_str().unwrap());
    actual["input"]["path"] = "cube.step".into();
    for key in ["version", "commit", "os", "arch"] {
        assert!(actual[key].as_str().is_some_and(|text| !text.is_empty()));
        actual[key] = format!("<{key}>").into();
    }
    // `names` lists the temporary input path and its folders, so check it apart from the golden.
    let names = actual["names"].take();
    let names: Vec<_> = names
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert!(names.is_sorted(), "{names:?}");
    for name in [
        input.to_str().unwrap(),
        "cube.step",
        "unit cube",
        "top face",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    actual["names"] = "<names>".into();
    let text = format!("{}\n", serde_json::to_string_pretty(&actual).unwrap());
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/inspect/cube.golden.json");
    if std::env::var_os("DUTCHMAN_UPDATE_GOLDEN").is_some_and(|value| value == "1") {
        std::fs::write(&golden, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(golden).unwrap());
    documented(&actual, "", include_str!("../../../../docs/json.md"));
}
