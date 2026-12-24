//! Text tests for designs with several components.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use dutchman_core::{Error, Report, Writer};
use dutchman_solidcraft::saved::{self, Finished, SavedPart};

use super::{vba_tests, SolidWorksWriter};

/// A ball, and a knob that stands twice, the second time turned a quarter about Z and moved.
fn design(knob_extra: &str) -> Vec<u8> {
    format!(
        r#"{{"format": "solidcraft/98", "name": "Pair", "features": [
        {{"id": 1, "name": "A", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm",
          "body_names": ["Body1"]}},
        {{"id": 2, "name": "B", "type": "sphere", "component": 3, "center": [0, 0, 0],
          "radius": "2 mm", "body_names": ["Body2"]}}{knob_extra}],
        "components": [{{"id": 3, "name": "Knob", "parent": 0}}],
        "occurrences": [
          {{"id": 1, "component": 3, "parent": 0, "name": "Knob:1",
            "transform": [[1,0,0,0],[0,1,0,0],[0,0,1,0],[20,0,0,1]]}},
          {{"id": 2, "component": 3, "parent": 0, "name": "Knob:2",
            "transform": [[0,1,0,0],[-1,0,0,0],[0,0,1,0],[0,30,0,1]]}}]}}"#
    )
    .into_bytes()
}

fn finished(volume: f64) -> Finished {
    Finished {
        step: format!("ISO-10303-21; {volume}"),
        volume_mm3: volume,
        area_mm2: 1.0,
        bbox_mm: [[0.0; 3], [1.0; 3]],
        center_mm: [0.0; 3],
        bodies: 1,
        faces: 1,
        steps: Vec::new(),
    }
}

fn written(
    bytes: &[u8],
    shapes: Option<&(Finished, Finished)>,
    whole: Option<&Finished>,
) -> Result<(String, Vec<String>), Error> {
    let design = saved::read(bytes).unwrap();
    let parts: Vec<(&SavedPart, Option<&Finished>)> = design
        .parts
        .iter()
        .enumerate()
        .map(|(number, part)| {
            let shape = shapes.map(|(a, b)| if number == 0 { a } else { b });
            (part, shape)
        })
        .collect();
    let (writer, mut out, mut report) = (SolidWorksWriter::new(), Vec::new(), Report::default());
    writer.write_parts("Pair", &parts, whole, &mut out, &mut report)?;
    let files = writer.companion_files(&out)?;
    let script = String::from_utf8(out).unwrap();
    assert_eq!(vba_tests::check(&script), Vec::<String>::new());
    Ok((script, files.into_iter().map(|(name, _)| name).collect()))
}

#[test]
fn each_component_is_a_part_and_each_place_is_in_the_assembly() {
    let (script, files) = written(&design(""), None, None).unwrap();
    assert!(script.contains("Sub Component1()"));
    assert!(script.contains("Sub Component2()"));
    assert!(!script.contains("Sub Component3()"));
    assert_eq!(script.matches("    PlacePart 1, ").count(), 1);
    assert_eq!(script.matches("    PlacePart 2, ").count(), 2);
    // Knob:2's X axis is the design's Y, and it stands 30 mm up Y.
    assert!(script.contains("    PlacePart 2, 0, 1, 0, -1, 0, 0, 0, 0, 1, 0, 0.03, 0\n"));
    assert!(!script.contains("    CheckPart "));
    assert!(script.contains("The assembly was not compared"));
    // Part files and the assembly take free names.
    assert!(script.contains("Path = FreeName(Stem, \".SLDPRT\")"));
    assert!(script.contains("Path = FreeName(Stem, \".SLDASM\")"));
    assert!(files.is_empty());
}

#[test]
fn measured_components_are_checked_and_can_fall_back() {
    let shapes = (finished(523.0), finished(33.0));
    let whole = finished(589.0);
    let (script, files) = written(&design(""), Some(&shapes), Some(&whole)).unwrap();
    assert_eq!(script.matches("    CheckPart Title, ").count(), 4);
    assert!(script.contains("    CheckWhole 589, "));
    assert!(script.contains("ImportFinished(MacroFolder() & StepFile)"));
    assert!(!script.contains("EXPECTED_"));
    assert_eq!(files.len(), 2);
}

#[test]
fn a_step_that_reaches_into_another_component_is_refused() {
    let reach = r#",
        {"id": 3, "name": "Take", "type": "combine", "component": 3, "target": "Body2",
         "tools": ["Body1"], "operation": "cut"}"#;
    let refused = written(&design(reach), None, None).unwrap_err().to_string();
    assert!(refused.contains("Take"), "{refused}");
    // The reader says why, before the macro is written.
    assert!(refused.contains("own bodies"), "{refused}");
    // With the finished shape, the component's history ends there instead.
    let shapes = (finished(523.0), finished(33.0));
    let (script, _) = written(&design(reach), Some(&shapes), None).unwrap();
    assert!(script.contains("Err.Raise vbObjectError + 513, \"Dutchman\", StopReason"));
}

#[test]
fn the_result_file_lists_the_steps_of_every_component() {
    let shapes = (finished(523.0), finished(33.0));
    let (script, _) = written(&design(""), Some(&shapes), None).unwrap();
    assert_eq!(script.matches("' DUTCHMAN_SCRIPT_ID\n").count(), 1);
    assert_eq!(script.matches("Private Sub WriteResult(").count(), 1);
    assert_eq!(script.matches("    StepRow 0, \"").count(), 2);
    for (component, id) in [(1, 1), (2, 2)] {
        let rows = script
            .split_once(&format!("\nPrivate Sub Rows{component}()\n"))
            .and_then(|(_, rest)| rest.split_once("End Sub\n"))
            .unwrap()
            .0;
        assert!(
            rows.contains(&format!("    StepRow 0, \"{id}\"\n")),
            "{rows}"
        );
        // Listed once its steps are over: when they finish, or when the finished shape is in.
        assert_eq!(
            script.matches(&format!("\n    Rows{component}\n")).count(),
            2
        );
        // A macro that stops lists the components it did not come to.
        assert!(script.contains(&format!(
            "    If Listed < {component} Then Rows{component}\n"
        )));
    }
    assert!(script.contains("    BuildAssembly\n    WriteResult True\n"));
    assert!(script.contains("    RestRows\n    WriteResult False\n"));
    // Without finished shapes there is no second way for a component to end.
    let (script, _) = written(&design(""), None, None).unwrap();
    assert_eq!(script.matches("\n    Rows1\n").count(), 1);
}
