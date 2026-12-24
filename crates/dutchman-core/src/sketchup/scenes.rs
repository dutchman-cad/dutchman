//! Scenes, which are counted and not written.
//!
//! The neutral model has views of drawings only, and the SolidCraft writer states no camera. So a
//! scene has no place to go, neither its camera nor what it hides. The design shows what the model
//! itself shows, whichever scene was selected.

use dutchman_skp::Scene;

use crate::{Report, Severity};

/// Code for scenes, which a converted design has no place for.
pub const SCENES_NOT_WRITTEN: &str = "sketchup/scenes-not-written";

/// One note for the scenes of a file.
pub(super) fn report(scenes: &[Scene], report: &mut Report) {
    let text = match scenes.len() {
        0 => return,
        1 => "1 scene is not in the converted design: its camera, and what only it hides, are left out. Set up the view again in SolidCraft if you need it".to_owned(),
        count => format!("{count} scenes are not in the converted design: their cameras, and what only they hide, are left out. Set up the views again in SolidCraft if you need them"),
    };
    report.push_coded(Severity::Info, "scenes", SCENES_NOT_WRITTEN, text);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_skp::{Document, Projection, View};

    use super::super::build;
    use super::*;

    fn scene(name: &str, projection: Projection) -> Scene {
        Scene {
            name: name.to_owned(),
            view: Some(View {
                eye: [0.0, -100.0, 50.0],
                target: [0.0; 3],
                up: [0.0, 0.0, 1.0],
                projection,
            }),
            ..Default::default()
        }
    }

    /// The notes about scenes for a file with these.
    fn notes(scenes: Vec<Scene>) -> Vec<String> {
        let document = Document {
            scenes,
            ..Default::default()
        };
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        let losses = report.losses().iter();
        losses
            .filter(|loss| loss.code.as_deref() == Some(SCENES_NOT_WRITTEN))
            .map(|loss| loss.detail.clone())
            .collect()
    }

    #[test]
    fn scenes_are_one_note_with_their_number() {
        let front = scene("Front", Projection::Parallel { height: 500.0 });
        let view = Projection::Perspective {
            field_of_view: 35.0,
        };
        assert!(notes(Vec::new()).is_empty());
        let one = notes(vec![front.clone()]);
        assert!(one[0].starts_with("1 scene is not"), "{one:?}");
        let two = notes(vec![front, scene("Room", view)]);
        assert_eq!(two.len(), 1);
        assert!(two[0].starts_with("2 scenes are not"), "{two:?}");
    }
}
