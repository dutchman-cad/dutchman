//! Notes for what is read from a SketchUp file and has no place in the converted design, and for
//! bodies that were put together or divided to make solids of them.

use dutchman_skp::Document;

use crate::{Report, Severity};

/// Code for texts, dimensions, guides, and section planes, which are not written.
pub const DRAWN_NOT_WRITTEN: &str = "sketchup/drawn-not-written";
/// Code for pieces in groups of their own that are one body here.
pub const PIECES_JOINED: &str = "sketchup/pieces-joined";
/// Code for bodies divided along the walls inside them.
pub const BODIES_DIVIDED: &str = "sketchup/bodies-divided";

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub(super) fn report(document: &Document, report: &mut Report) {
    let sum = |count: fn(&dutchman_skp::Part) -> usize| document.parts.iter().map(count).sum();
    let kinds: [(usize, &str, &str); 4] = [
        (sum(|part| part.notes.len()), "text", "texts"),
        (sum(|part| part.dimensions.len()), "dimension", "dimensions"),
        (sum(|part| part.guides.len()), "guide", "guides"),
        (
            sum(|part| part.section_planes.len()),
            "section plane",
            "section planes",
        ),
    ];
    let drawn: Vec<String> = kinds
        .iter()
        .filter(|(count, ..)| *count > 0)
        .map(|&(count, one, many)| counted(count, one, many))
        .collect();
    if !drawn.is_empty() {
        report.push_coded(
            Severity::Info,
            "contents",
            DRAWN_NOT_WRITTEN,
            format!(
                "drawn in the file and not in the converted design, counted once per component and size: {}",
                drawn.join(", ")
            ),
        );
    }
    let sewn = document.sewn;
    if sewn.pieces > 0 {
        report.push_coded(
            Severity::Info,
            "bodies",
            PIECES_JOINED,
            format!(
                "{} joined into {}, as their faces meet along the same edges; the joined pieces have no names of their own",
                counted(sewn.pieces, "group or component is", "groups or components are"),
                counted(sewn.bodies, "body", "bodies"),
            ),
        );
    }
    let cells = document.cells;
    let divided: Vec<String> = [
        (
            cells.divided_bodies,
            "body with walls inside is several solids, one for each room, and each has its own copy of the walls",
            "bodies with walls inside are several solids each, one for each room, and each has its own copy of the walls",
        ),
        (
            cells.touching_bodies,
            "body is several, as solids in it touch along edges only",
            "bodies are several each, as solids in them touch along edges only",
        ),
        (
            cells.loose_faces,
            "face of a wall that divides nothing is a surface of its own",
            "faces of walls that divide nothing are surfaces of their own",
        ),
        (
            cells.doubled_faces,
            "face that lies exactly on another is left out",
            "faces that lie exactly on others are left out",
        ),
    ]
    .iter()
    .filter(|(count, ..)| *count > 0)
    .map(|&(count, one, many)| counted(count, one, many))
    .collect();
    if !divided.is_empty() {
        report.push_coded(
            Severity::Info,
            "bodies",
            BODIES_DIVIDED,
            format!("counted once per component: {}", divided.join("; ")),
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_skp::{Cells, Guide, GuideShape, Note, Part, SectionPlane, Sewn};

    use super::super::build;
    use super::*;

    fn said(document: &Document, code: &str) -> Vec<String> {
        let mut report = Report::default();
        build(document, &mut report).unwrap();
        let losses = report.losses().iter();
        losses
            .filter(|loss| loss.code.as_deref() == Some(code))
            .map(|loss| loss.detail.clone())
            .collect()
    }

    #[test]
    fn what_is_drawn_and_not_written_is_counted_by_kind() {
        let guide = Guide {
            shape: GuideShape::Point([0.0; 3]),
            layer: None,
            hidden: false,
        };
        let document = Document {
            parts: vec![Part {
                notes: vec![Note::default(), Note::default()],
                guides: vec![guide],
                section_planes: vec![SectionPlane::default()],
                ..Part::default()
            }],
            root: Some(0),
            ..Document::default()
        };
        assert_eq!(
            said(&document, DRAWN_NOT_WRITTEN),
            ["drawn in the file and not in the converted design, counted once per component and size: 2 texts, 1 guide, 1 section plane"]
        );
        assert!(said(&Document::default(), DRAWN_NOT_WRITTEN).is_empty());
    }

    #[test]
    fn joined_and_divided_bodies_are_said() {
        let document = Document {
            sewn: Sewn {
                pieces: 6,
                bodies: 1,
            },
            cells: Cells {
                divided_bodies: 1,
                loose_faces: 2,
                ..Cells::default()
            },
            ..Document::default()
        };
        assert_eq!(
            said(&document, PIECES_JOINED),
            ["6 groups or components are joined into 1 body, as their faces meet along the same edges; the joined pieces have no names of their own"]
        );
        assert_eq!(
            said(&document, BODIES_DIVIDED),
            ["counted once per component: 1 body with walls inside is several solids, one for each room, and each has its own copy of the walls; 2 faces of walls that divide nothing are surfaces of their own"]
        );
        let none = Document::default();
        assert!(said(&none, PIECES_JOINED).is_empty() && said(&none, BODIES_DIVIDED).is_empty());
    }
}
