//! The codes of the notes about a SketchUp file, and the sentences that refuse one.
//!
//! They are here, and not with the reader, so that a build without the reader can check that each
//! has its plain sentence and its German one. The sentences for the notes are in
//! [`PLAIN_NOTES`](crate::PLAIN_NOTES).

/// Code for bodies divided along the walls inside them.
pub const BODIES_DIVIDED: &str = "sketchup/bodies-divided";
/// Code for placements that could not be given their own color.
pub const COLOR_LIMIT: &str = "sketchup/color-limit";
/// Code for countersinks, chamfered rims, and tapered pins written as true cones.
pub const CONES: &str = "sketchup/cones";
/// Code for components repeated so that each color has its own.
pub const COPIED_FOR_COLOR: &str = "sketchup/copied-for-color";
/// Code for texts, dimensions, guides, and section planes, which are not written.
pub const DRAWN_NOT_WRITTEN: &str = "sketchup/drawn-not-written";
/// Code for a face too thin to have a plane.
pub const FACE_DEGENERATE: &str = "sketchup/face-degenerate";
/// Code for a face that lies exactly on another one of its body.
pub const FACE_DOUBLED: &str = "sketchup/face-doubled";
/// Code for faces the reader found a fault in, or could not check for one.
pub const FACE_FAULTS: &str = "sketchup/face-faults";
/// Code for edges whose two faces have their front sides facing opposite ways.
pub const FACES_OPPOSED: &str = "sketchup/faces-opposed";
/// Code for faces of an older file that the reader did not reach.
pub const FACES_UNREAD: &str = "sketchup/faces-unread";
/// Code for hidden faces that show, as others of their body are not hidden.
pub const HIDDEN_FACES_SHOWN: &str = "sketchup/hidden-faces-shown";
/// Code for hidden lines, as a sketch cannot be marked hidden.
pub const HIDDEN_LINES: &str = "sketchup/hidden-lines";
/// Code for parts that keep their shape without a worked-out history, though it was asked for.
pub const HISTORY_LEFT_OUT: &str = "sketchup/history-left-out";
/// Code for sketches and extrusions that are worked out from the shape and are not in the file.
pub const HISTORY_WORKED_OUT: &str = "sketchup/history-worked-out";
/// Code for what the file holds that is not read, such as pictures and textures.
pub const LEFT_OUT: &str = "sketchup/left-out";
/// Code for drawn lines that are in sketches.
pub const LINES_IN_SKETCHES: &str = "sketchup/lines-in-sketches";
/// Code for drawn lines that are in no sketch.
pub const LINES_NOT_WRITTEN: &str = "sketchup/lines-not-written";
/// Code for placements left out, as nothing inside them has a face or a drawn line.
pub const NO_FACES_INSIDE: &str = "sketchup/no-faces-inside";
/// Code for an older file so large that reading it can take minutes.
pub const OLDER_LARGE: &str = "sketchup/older-large";
/// Code for bodies that stay surfaces, as their faces do not close.
pub const OPEN_BODIES: &str = "sketchup/open-bodies";
/// Code for pieces in groups of their own that are one body here.
pub const PIECES_JOINED: &str = "sketchup/pieces-joined";
/// Code for round holes, rods, and rounded edges written as true cylinders.
pub const ROUND_FACES: &str = "sketchup/round-faces";
/// Code for scenes, which a converted design has no place for.
pub const SCENES_NOT_WRITTEN: &str = "sketchup/scenes-not-written";
/// Code for balls, domes, and rings written as true spheres and tori.
pub const SPHERES_AND_TORI: &str = "sketchup/spheres-and-tori";
/// Code for a file whose tag folders could not be read.
pub const TAG_FOLDERS_UNREAD: &str = "sketchup/tag-folders-unread";
/// Code for placements, faces, or drawn lines whose tag the file does not name.
pub const TAG_UNNAMED: &str = "sketchup/tag-unnamed";
/// Code for tags, which a SolidCraft design has no place for.
pub const TAGS_NOT_WRITTEN: &str = "sketchup/tags-not-written";

/// Every code above.
pub const CODES: &[&str] = &[
    BODIES_DIVIDED,
    COLOR_LIMIT,
    CONES,
    COPIED_FOR_COLOR,
    DRAWN_NOT_WRITTEN,
    FACE_DEGENERATE,
    FACE_DOUBLED,
    FACE_FAULTS,
    FACES_OPPOSED,
    FACES_UNREAD,
    HIDDEN_FACES_SHOWN,
    HIDDEN_LINES,
    HISTORY_LEFT_OUT,
    HISTORY_WORKED_OUT,
    LEFT_OUT,
    LINES_IN_SKETCHES,
    LINES_NOT_WRITTEN,
    NO_FACES_INSIDE,
    OLDER_LARGE,
    OPEN_BODIES,
    PIECES_JOINED,
    ROUND_FACES,
    SCENES_NOT_WRITTEN,
    SPHERES_AND_TORI,
    TAG_FOLDERS_UNREAD,
    TAG_UNNAMED,
    TAGS_NOT_WRITTEN,
];

/// The reader could make nothing of the file.
pub const UNREADABLE: &str =
    "This SketchUp file could not be read. Open it in SketchUp, save it again, and convert the new copy.";
/// The reader would leave part of the design out.
pub const INCOMPLETE: &str =
    "This SketchUp file is not converted, as part of the design would be missing. Save it from a newer SketchUp and convert that copy.";
/// The file holds nothing.
pub const EMPTY: &str =
    "This SketchUp file has no faces or lines, so there is nothing to convert. Draw something in SketchUp, save the file, and convert it again.";
/// The file holds something, but no face, line, or component left to place.
pub const NO_FACES: &str =
    "This SketchUp file has no faces or lines to convert. In SketchUp, add faces or lines to the model, save the file, and convert it again.";
/// The file holds no face, and only edges that no sketch can state.
pub const ONLY_EDGES: &str =
    "This SketchUp file has no faces to convert, and its edges have no length or no usable end. In SketchUp, draw them again, save the file, and convert it again.";
/// All components of the file are placed nowhere.
pub const ONLY_UNPLACED: &str =
    "This SketchUp file has no faces or lines to convert, only components placed nowhere. In SketchUp, place the components in the model, save the file, and convert it again.";
/// The file holds edges that no sketch can state, and components placed nowhere.
pub const EDGES_AND_UNPLACED: &str =
    "This SketchUp file has no faces to convert, only edges with no length or no usable end, and components placed nowhere. In SketchUp, draw the edges again or place the components in the model, save the file, and convert it again.";
/// The file holds lines and no face, and no sketch can hold any of the lines.
pub const NO_SKETCH: &str =
    "This SketchUp file has no faces to convert, and none of its lines can be drawn in a sketch, as they are too short or bend out of their plane too often. In SketchUp, make faces from the lines, save the file, and convert it again.";
/// Any other reason of the reader, such as one of its limits.
pub const NOT_CONVERTED: &str =
    "This SketchUp file is not converted. If it is very large, save parts of it as files of their own in SketchUp and convert those.";
/// A placement names a component that is not there.
pub const MISSING_PART: &str =
    "This SketchUp file is not converted, as it places a component that it does not hold. Open it in SketchUp, save it again, and convert the new copy.";
/// A placement is not a usable one.
pub const NO_PLACEMENT: &str =
    "This SketchUp file is not converted, as the position of a component could not be read. Open it in SketchUp, save it again, and convert the new copy.";
/// A face could not be put into the neutral model.
pub const FACE_NOT_STATED: &str =
    "This SketchUp file is not converted, as the shape of one of its faces could not be read. Open it in SketchUp, save it again, and convert the new copy.";
/// The plane of some lines could not be put into the neutral model.
pub const SKETCH_NOT_STATED: &str =
    "This SketchUp file is not converted, as the plane of some of its lines could not be read. Open it in SketchUp, save it again, and convert the new copy.";

/// Every refusal above. A message starts with one of them, and what the reader says may follow.
pub const REFUSALS: &[&str] = &[
    UNREADABLE,
    INCOMPLETE,
    EMPTY,
    NO_FACES,
    ONLY_EDGES,
    ONLY_UNPLACED,
    EDGES_AND_UNPLACED,
    NO_SKETCH,
    NOT_CONVERTED,
    MISSING_PART,
    NO_PLACEMENT,
    FACE_NOT_STATED,
    SKETCH_NOT_STATED,
];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_code_is_listed_and_has_a_plain_sentence_of_its_own() {
        // The part of this file before its tests.
        let source = include_str!("sketchup_notes.rs");
        let stated = source.split("#[cfg(test)]").next().unwrap();
        assert_eq!(stated.matches("\"sketchup/").count(), CODES.len());
        assert_eq!(
            stated.matches("\"This SketchUp file").count(),
            REFUSALS.len()
        );
        let mut sentences = std::collections::BTreeSet::new();
        for code in CODES {
            let row = crate::row_for(Some(code), "", "").unwrap();
            assert_eq!(row.code, *code);
            assert!(sentences.insert(row.sentence), "{code}");
        }
    }

    #[test]
    fn the_adapter_states_no_code_and_no_refusal_of_its_own() {
        for (name, source) in [
            ("sketchup.rs", include_str!("sketchup.rs")),
            ("cones.rs", include_str!("sketchup/cones.rs")),
            ("contents.rs", include_str!("sketchup/contents.rs")),
            ("history.rs", include_str!("sketchup/history.rs")),
            ("round.rs", include_str!("sketchup/round.rs")),
            ("scenes.rs", include_str!("sketchup/scenes.rs")),
            ("turned.rs", include_str!("sketchup/turned.rs")),
            ("wires.rs", include_str!("sketchup/wires.rs")),
        ] {
            for start in ["\"sketchup/", "\"This SketchUp file"] {
                assert!(!source.contains(start), "{name} has a text with {start}");
            }
        }
    }

    #[test]
    fn no_refusal_starts_another() {
        for refusal in REFUSALS {
            let starts = REFUSALS.iter().filter(|other| other.starts_with(refusal));
            assert_eq!(starts.count(), 1, "{refusal}");
        }
    }
}
