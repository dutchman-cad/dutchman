//! A FreeCAD array that comes over without its copies, from the file to the exit code.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// The repository's one-Body design with an array of the Body beside it, at the top level. The
/// array says 4 copies and the file places 3 of them, so no reader can take the copies.
fn with_array(input: &Path, visible: bool) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/design_history.FCStd");
    let mut source = zip::ZipArchive::new(std::fs::File::open(source).unwrap()).unwrap();
    let mut copy = zip::ZipWriter::new(std::fs::File::create(input).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Document.xml" {
            bytes = add_array(&String::from_utf8(bytes).unwrap(), visible).into_bytes();
        }
        copy.start_file(name, options).unwrap();
        copy.write_all(&bytes).unwrap();
    }
    copy.start_file("PlacementList", options).unwrap();
    copy.write_all(&3_u32.to_le_bytes()).unwrap();
    for x in [0.0_f64, 100.0, 200.0] {
        for value in [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            copy.write_all(&value.to_le_bytes()).unwrap();
        }
    }
    copy.finish().unwrap();
}

fn add_array(xml: &str, visible: bool) -> String {
    let changes = [
        (
            r#"<Objects Count="15" Dependencies="1">"#,
            r#"<Objects Count="16" Dependencies="1">"#.to_owned(),
        ),
        // The file lists what each object needs first, in the order of the objects.
        (
            r#"<Object type="App::FeaturePython" name="CorpusMetadata" id="1" />"#,
            r#"<ObjectDeps Name="Array" Count="1"><Dep Name="Body"/></ObjectDeps><Object type="App::FeaturePython" name="CorpusMetadata" id="1" />"#.to_owned(),
        ),
        (
            "</Objects>",
            r#"<Object type="Part::FeaturePython" name="Array" id="16"/></Objects>"#.to_owned(),
        ),
        (
            r#"<ObjectData Count="15">"#,
            r#"<ObjectData Count="16">"#.to_owned(),
        ),
        (
            "</ObjectData>",
            format!(
                r#"<Object name="Array"><Properties Count="6" TransientCount="0">
<Property name="Label" type="App::PropertyString"><String value="Row of plates"/></Property>
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="draftobjects.array" class="Array"/></Property>
<Property name="Base" type="App::PropertyLink"><Link value="Body"/></Property>
<Property name="Count" type="App::PropertyInteger"><Integer value="4"/></Property>
<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="PlacementList"/></Property>
<Property name="Visibility" type="App::PropertyBool"><Bool value="{visible}"/></Property>
</Properties></Object></ObjectData>"#
            ),
        ),
    ];
    let mut xml = xml.to_owned();
    for (from, to) in changes {
        assert_eq!(xml.matches(from).count(), 1, "{from}");
        xml = xml.replace(from, &to);
    }
    xml
}

fn convert(folder: &Path, visible: bool) -> (Output, Value) {
    let input: PathBuf = folder.join(format!("array-{visible}.FCStd"));
    with_array(&input, visible);
    let out = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .env("DUTCHMAN_NO_TRASH", "1")
        // Never pick up a SolidCraft installed on the test machine.
        .env("DUTCHMAN_SOLIDCRAFT_SEARCH", "none")
        .arg("convert")
        .arg(&input)
        .arg("-o")
        .arg(folder.join(format!("array-{visible}.sc")))
        .args(["--json", "--quiet", "--yes"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let report = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|why| panic!("{why}: {}", String::from_utf8_lossy(&out.stderr)));
    (out, report)
}

#[test]
fn an_array_that_is_not_there_is_named_and_the_exit_code_says_incomplete() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();

    let (out, report) = convert(dir.path(), true);
    assert_eq!(out.status.code(), Some(3), "{report}");
    assert_eq!(report["ok"], false);
    let parts = report["missing_geometry"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!(parts[0]["name"], "Row of plates");
    assert_eq!(parts[0]["missing_copies"]["kind"], "array");
    assert_eq!(parts[0]["missing_copies"]["count"], 4);
    let message = report["missing_geometry"]["message"].as_str().unwrap();
    assert!(
        message.contains("\"Row of plates\" is missing: it is an array of 4 copies"),
        "{message}"
    );

    // The same file with the array hidden lacks nothing.
    let (out, report) = convert(dir.path(), false);
    assert!(out.status.success(), "{report}");
    assert!(report.get("missing_geometry").is_none(), "{report}");
}
