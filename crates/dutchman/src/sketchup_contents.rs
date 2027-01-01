//! What `dutchman inspect` says about a SketchUp file, besides what it says about every file.

use dutchman_core::SketchUpContents;
use serde_json::{json, Value};

/// The `sketchup` section of the `dutchman.inspect/1` report. The version that saved the file is
/// the report's `source_version`.
pub fn json(contents: &SketchUpContents) -> Value {
    json!({
        "unit": contents.unit,
        "parts": contents.parts,
        "placements": contents.placements,
        "closed_bodies": contents.closed_bodies,
        "open_bodies": contents.open_bodies,
        "drawn_lines": contents.drawn_lines,
    })
}

/// The same as lines of text; `version` is the SketchUp version that saved the file.
pub fn lines(contents: &SketchUpContents, version: Option<&str>) -> Vec<String> {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut lines = vec![
        format!(
            "{}, {}",
            count(contents.parts, "part", "parts"),
            count(contents.placements, "placement", "placements")
        ),
        format!(
            "bodies: {} closed (solids), {} open (surfaces)",
            contents.closed_bodies, contents.open_bodies
        ),
        format!(
            "saved by: {}",
            version.map_or_else(
                || "a SketchUp version the file does not state".to_owned(),
                |version| format!("SketchUp {version}")
            )
        ),
        format!(
            "lengths shown in: {}",
            contents.unit.unwrap_or("a unit that was not read")
        ),
    ];
    if contents.drawn_lines > 0 {
        lines.insert(
            2,
            format!("drawn lines without faces: {}", contents.drawn_lines),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUSE: SketchUpContents = SketchUpContents {
        unit: Some("inch"),
        parts: 3,
        placements: 7,
        closed_bodies: 4,
        open_bodies: 1,
        drawn_lines: 2,
    };

    #[test]
    fn the_text_and_the_report_say_the_same() {
        assert_eq!(
            lines(&HOUSE, Some("17.0.1")),
            [
                "3 parts, 7 placements",
                "bodies: 4 closed (solids), 1 open (surfaces)",
                "drawn lines without faces: 2",
                "saved by: SketchUp 17.0.1",
                "lengths shown in: inch",
            ]
        );
        assert_eq!(
            json(&HOUSE),
            json!({
                "unit": "inch",
                "parts": 3,
                "placements": 7,
                "closed_bodies": 4,
                "open_bodies": 1,
                "drawn_lines": 2,
            })
        );
    }

    #[test]
    fn what_the_file_does_not_state_is_said() {
        let bare = SketchUpContents {
            unit: None,
            parts: 1,
            placements: 1,
            drawn_lines: 0,
            ..HOUSE
        };
        let lines = lines(&bare, None);
        assert_eq!(lines[0], "1 part, 1 placement");
        assert_eq!(
            lines[2],
            "saved by: a SketchUp version the file does not state"
        );
        assert_eq!(lines[3], "lengths shown in: a unit that was not read");
        assert_eq!(json(&bare)["unit"], Value::Null);
    }

    /// Our own fixture: a 100 x 60 x 40 mm box in a group.
    #[cfg(feature = "import-skp")]
    #[test]
    fn inspecting_a_sketchup_file_says_what_it_holds() {
        let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/sketchup_box_group.skp");
        let inspection = crate::inspect(&input, &dutchman_core::PartSearch::default()).unwrap();
        let report = inspection.json(&input);
        assert_eq!(report["source_version"], "17.0.1");
        let found = &report["sketchup"];
        for (key, count) in [
            ("parts", 1),
            ("placements", 1),
            ("closed_bodies", 1),
            ("open_bodies", 0),
            ("drawn_lines", 0),
        ] {
            assert_eq!(found[key], count, "{key}");
        }
    }
}
