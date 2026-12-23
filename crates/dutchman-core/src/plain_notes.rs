//! The plain sentence each kind of import note leads with, in one table.
//!
//! A note's code and message are written for whoever fixes Dutchman. [`PLAIN_NOTES`] says, per
//! code family, what the note means for the person who opens the converted design and what they
//! can do, and whether the note changes anything they would see at all. Front ends show the
//! sentence first, leave notes that change nothing out of the default view, and keep the raw
//! code and message behind "Details" or `--verbose`. The JSON report keeps every note, with the
//! sentence added as `summary`. A note no row matches keeps its own text and stays visible.

use crate::report::Severity;

/// Whether a note appears in the default view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Always.
    Yes,
    /// Never: it changes nothing the person sees (a record not written to STEP).
    No,
    /// Unless every number in its message is zero (a placement statistic of nothing).
    UnlessAllCountsZero,
}

/// One row: which notes it covers, the sentence, and whether they are shown.
#[derive(Clone, Copy, Debug)]
pub struct PlainNote {
    /// The start of the note's loss code (`inventor/rse.`). Empty for a note without a code.
    pub code: &'static str,
    /// For a note without a code: its subject, exactly or after a part file's `name: ` prefix.
    pub subject: &'static str,
    /// For a note without a code: text its message must contain.
    pub message_has: &'static str,
    /// The sentence: what is missing or different, and what to do about it when there is something.
    pub sentence: &'static str,
    /// Whether the note is in the default view.
    pub shown: Shown,
}

const fn coded(code: &'static str, sentence: &'static str, shown: Shown) -> PlainNote {
    PlainNote {
        code,
        subject: "",
        message_has: "",
        sentence,
        shown,
    }
}

const fn uncoded(
    subject: &'static str,
    message_has: &'static str,
    sentence: &'static str,
    shown: Shown,
) -> PlainNote {
    PlainNote {
        code: "",
        subject,
        message_has,
        sentence,
        shown,
    }
}

/// Every note family with a plain sentence. The first matching row wins, so a specific code
/// goes before its family. Review and edit the sentences here and nowhere else.
pub const PLAIN_NOTES: &[PlainNote] = &[
    // The feature history could not be used.
    coded(
        "inventor/source.kernel-history-unclosed",
        "This part's feature history couldn't be read, so it was imported as a solid shape you can look at but not edit feature by feature.",
        Shown::Yes,
    ),
    coded(
        "history/body-fallback-imported",
        "A feature couldn't be rebuilt from its sketch, so its stored result was imported as a solid shape; that feature can't be edited, and later features continue on it.",
        Shown::Yes,
    ),
    coded(
        "history/curved-end-imported",
        "A feature that ends on a curved face couldn't be rebuilt, so its stored result was imported as a solid shape; that feature can't be edited, and later features continue on it.",
        Shown::Yes,
    ),
    coded(
        "history/body-mismatch",
        "Rebuilding this history did not reproduce the original shape, so the original shape was kept; compare the result with your source before relying on it.",
        Shown::Yes,
    ),
    coded(
        "history/rebuild-failed",
        "SolidCraft couldn't rebuild a feature, so that part of the editable history is missing and the original shape is kept instead.",
        Shown::Yes,
    ),
    coded(
        "history/profile-region-mismatch",
        "Which part of a sketch a feature uses could not be matched with the source, so that feature was not kept as an editable feature.",
        Shown::Yes,
    ),
    coded(
        "history/profile-region-inferred",
        "Dutchman worked out which part of a sketch a feature uses and the result matched the source; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/profile-region-measured",
        "Dutchman worked out which part of a sketch a feature uses by trying the candidates in SolidCraft; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/flange-edge-inferred",
        "Dutchman worked out which edge a flange is on, and its bend position or width where those weren't read, and the result matched the source; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/sheet-side-from-body",
        "Dutchman read on which side of its sketch a flat sheet lies from the faces of the saved body, because the file doesn't state it; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/modeled-thread-retained",
        "A modeled thread was kept in the shape but is not an editable thread feature yet.",
        Shown::Yes,
    ),
    coded(
        "history/body-scope-confirmed",
        "Dutchman confirmed which bodies a feature acts on; there is nothing to do.",
        Shown::No,
    ),
    // Linked files and appearance.
    coded(
        "f3d/material.not-transferred",
        "The design's materials and appearances weren't carried over, so set them again in SolidCraft if you need them.",
        Shown::Yes,
    ),
    coded(
        "dutchman/appearance.redundant-face",
        "A face color that repeated its body's color was not written; nothing looks different.",
        Shown::No,
    ),
    coded(
        "dutchman/appearance.",
        "Some colors or appearances weren't carried over to the converted design.",
        Shown::Yes,
    ),
    coded(
        "dutchman/configuration.inactive-bodies-left-out",
        "Bodies that belong to configurations that aren't active were left out of the converted design.",
        Shown::Yes,
    ),
    // Without the saved configuration Dutchman can't tell which bodies to leave out.
    coded(
        "f3d/configuration.active-row-unbound",
        "The saved configuration couldn't be read, so bodies from other configurations may be included; check them.",
        Shown::Yes,
    ),
    // A dimension without its position in the sketch isn't written to the converted sketch.
    coded(
        "f3d/dimension.companion-untyped",
        "Some sketch dimensions couldn't be read and may be missing; add any you need again in SolidCraft.",
        Shown::Yes,
    ),
    // Creo: mostly values the reader worked out from the finished shape or assumed, because the
    // file doesn't state them; a row about something unread or left out says so above it. A row
    // names its whole code, so a later code about something that couldn't be read is not called
    // worked out. The reader's note doesn't say whether the result matches the source, so no
    // sentence does.
    coded(
        "creo/feature.blend-edge-inferred",
        "Dutchman worked out the edges or the size of a fillet or chamfer; check both if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.chamfer-distance-assumed",
        "Dutchman worked out the edges or the size of a fillet or chamfer; check both if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.round-sweep-assumed",
        "Dutchman worked out the edges or the size of a fillet or chamfer; check both if the shape looks wrong.",
        Shown::Yes,
    ),
    // Not worked out: the file's two edge lists disagree, or some listed edges can't be found.
    coded(
        "creo/feature.blend-edges-contradicted",
        "Dutchman couldn't tell every edge a fillet or chamfer is on; check its edges and add any that are missing.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.blend-edges-unnamed",
        "Dutchman couldn't tell every edge a fillet or chamfer is on; check its edges and add any that are missing.",
        Shown::Yes,
    ),
    // A later section of a loft, not a fillet: keep it apart from `blend-edge-inferred`.
    coded(
        "creo/feature.blend-section-axes-inferred",
        "Dutchman worked out the path or a section of a sweep or loft; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-path-inferred",
        "Dutchman worked out the path or a section of a sweep or loft; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-profile-inferred",
        "Dutchman worked out the path or a section of a sweep or loft; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-section-constant-assumed",
        "Dutchman worked out the path or a section of a sweep or loft; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-section-frame-inferred",
        "Dutchman worked out the path or a section of a sweep or loft; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-blend-form-only",
        "Dutchman worked out that a step is a sweep or loft, or that it is solid; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.sweep-solid-inferred",
        "Dutchman worked out that a step is a sweep or loft, or that it is solid; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.flange-angle-assumed",
        "Dutchman worked out the size, angle, or material side of a flange or flat wall; check it if the part looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.flange-dimension-roles-assumed",
        "Dutchman worked out the size, angle, or material side of a flange or flat wall; check it if the part looks wrong.",
        Shown::Yes,
    ),
    // Both sizes are in the file; only which one is which was worked out.
    coded(
        "creo/feature.flange-corner-inferred",
        "Dutchman worked out which size is the gap and which is the relief at a flange corner; check both if it looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.wall-side-inferred",
        "Dutchman worked out the size, angle, or material side of a flange or flat wall; check it if the part looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.shell-direction-inferred",
        "Dutchman worked out which face a shell opens or which way its walls go; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.shell-removed-face-assumed",
        "Dutchman worked out which face a shell opens or which way its walls go; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.hole-depth-computed",
        "Dutchman worked out how deep a hole goes or which way it is drilled; check it if the hole looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.hole-direction-assumed",
        "Dutchman worked out how deep a hole goes or which way it is drilled; check it if the hole looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.revolve-sense-inferred",
        "Dutchman worked out the axis and direction of a partial revolve; check them if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.section-construction-inferred",
        "Dutchman worked out a step's sketch, its plane, or its construction lines; check the sketch if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.section-owner-inferred",
        "Dutchman worked out a step's sketch, its plane, or its construction lines; check the sketch if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.section-plane-inferred",
        "Dutchman worked out a step's sketch, its plane, or its construction lines; check the sketch if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.timeline-order-inferred",
        "Dutchman worked out the order of some steps; check the timeline before you change an early step.",
        Shown::Yes,
    ),
    coded(
        "creo/feature.dimension-binding-inferred",
        "Dutchman worked out which parameter sets a size in a step; check that size before you change the parameter.",
        Shown::Yes,
    ),
    coded(
        "creo/geometry.fillet-boundary-curve-inferred",
        "Dutchman worked out the shape or an edge of a face; check the part for gaps or faces that look wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/geometry.periodic-twin-carrier-assumed",
        "Dutchman worked out the shape or an edge of a face; check the part for gaps or faces that look wrong.",
        Shown::Yes,
    ),
    coded(
        "creo/geometry.ruled-line-rail-parameter-assumed",
        "Dutchman worked out the shape or an edge of a face; check the part for gaps or faces that look wrong.",
        Shown::Yes,
    ),
    // Left out, not worked out.
    coded(
        "creo/geometry.ruled-spline-unconfirmed",
        "A surface between two curves couldn't be confirmed, so it was left out; check the part for missing faces or gaps.",
        Shown::Yes,
    ),
    coded(
        "creo/geometry.length-unit-assumed",
        "The file's length unit couldn't be read, so Dutchman used millimeters; check one size you know.",
        Shown::Yes,
    ),
    // Deleted by whoever made the design, so it isn't part of the source's design either.
    coded(
        "creo/feature.deleted-record-omitted",
        "A step that was already deleted in the source was left out; there is nothing to do.",
        Shown::No,
    ),
    // Records the reader kept or could not give a meaning to, and records STEP has no place for.
    // None of these changes the shape or the features.
    coded(
        "inventor/rse.",
        "Some of the file's internal records were kept but not interpreted; the shape and features are not affected.",
        Shown::No,
    ),
    coded(
        "f3d/source.unindexed-records-retained",
        "Some of the file's internal records were kept but not interpreted; the shape and features are not affected.",
        Shown::No,
    ),
    coded(
        "step/native.",
        "Some of the file's internal records have no STEP equivalent and were not written to the STEP copy; the shape is not affected.",
        Shown::No,
    ),
    coded(
        "export/native.records-omitted",
        "Some of the file's internal records have no STEP equivalent and were not written to the STEP copy; the shape is not affected.",
        Shown::No,
    ),
    coded(
        "step/attribute.",
        "Some of the file's internal attributes have no STEP equivalent and were not written to the STEP copy; the shape is not affected.",
        Shown::No,
    ),
    // STEP records that sit in every STEP file (the protocol definition, the product category,
    // the presentation of a representation) are kept as they are, and an edge tolerance has no
    // place in STEP. None of this changes what the person sees.
    coded(
        "step/decode.opaque-record-preserved",
        "Some of the file's standard STEP records were kept but not interpreted; the shape is not affected.",
        Shown::No,
    ),
    coded(
        "step/topology.metadata-not-represented",
        "Some edge tolerances have no STEP equivalent and were not written to the STEP copy; the shape is not affected.",
        Shown::No,
    ),
    // Most files hold no second statement of their shape. That is no finding about the result.
    coded(
        "geometry/shape-not-compared",
        "The source file has nothing reliable to compare the volume of the converted shape with, so it was not compared.",
        Shown::No,
    ),
    coded(
        "creo/feature.flange-width-inferred",
        "The file doesn't say how much of its edge a flange covers, so Dutchman measured it on the saved body; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/flange-corner-form-inferred",
        "The file shows no relief at the corner of a flange, so Dutchman found the form of the corner and its two edges by comparing with the source; check the corner if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "history/flange-corner-inferred",
        "Dutchman worked out which two edges a flange with a corner is on, and its bend position or width where those weren't read, and the result matched the source; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "design-history/loft-correspondence-unstated",
        "The file doesn't say which points of a loft's sections connect, so SolidCraft chose them; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    // Folders in the timeline: a way the converted design is laid out, not something lost.
    uncoded(
        "timeline folders",
        " grouped",
        "The features of each part were grouped into a folder in the timeline.",
        Shown::No,
    ),
    // Assembly placement.
    uncoded(
        "part positions",
        "parts placed as last shown",
        "Parts were placed with the position rule chosen for this conversion.",
        Shown::UnlessAllCountsZero,
    ),
    uncoded(
        "part positions",
        "sit at their design's origin",
        "Some parts sit at their design's origin because their placement couldn't be read, so they may not be where the source has them.",
        Shown::Yes,
    ),
    uncoded(
        "part positions",
        "rest on a stored pose",
        "Some parts use a stored position that nothing else confirms; check them if one looks misplaced.",
        Shown::Yes,
    ),
    coded(
        "design-history/body-form-unstated",
        "The file doesn't say whether a feature makes a solid or a surface, so Dutchman made a solid, as every saved body is one; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "design-history/target-body-inferred",
        "The file doesn't say which body a feature changes, so Dutchman used the only body there was at that point; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "design-history/face-from-producer",
        "Dutchman worked out which face a shell removes from the feature that made the face, because the file doesn't store the model before that step; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "design-history/drill-depth-from-shape",
        "The file doesn't say whether a hole's depth includes its drill point, so Dutchman read it from the drill point in the saved shape; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    coded(
        "design-history/native-options-unread",
        "Some of a feature's settings weren't read; check it if the shape looks wrong.",
        Shown::Yes,
    ),
    uncoded(
        "parameters",
        "left out, because their kind of value",
        "Some of the file's parameters weren't carried over, because their kind of value couldn't be read or can't be written; check the formulas that used them.",
        Shown::Yes,
    ),
    uncoded(
        "history",
        "kept as numbers",
        "A value that a parameter drives in the source was written as a plain number, because Dutchman couldn't confirm that the parameter rebuilds the same shape; editing the parameter won't change it.",
        Shown::Yes,
    ),
];

/// The row that covers a note, from its loss code (or its subject and message when it has no code).
pub fn row_for(code: Option<&str>, subject: &str, message: &str) -> Option<&'static PlainNote> {
    PLAIN_NOTES.iter().find(|row| match code {
        Some(code) => !row.code.is_empty() && code.starts_with(row.code),
        None => {
            row.code.is_empty()
                && (subject == row.subject || subject.ends_with(&format!(": {}", row.subject)))
                && message.contains(row.message_has)
        }
    })
}

/// A note as the default view shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainView {
    /// The plain sentence, or the note's own message when no row covers it.
    pub summary: String,
    /// Whether a row gave the sentence (the raw message is then detail).
    pub rewritten: bool,
    /// Whether the note is in the default view.
    pub shown: bool,
}

/// How a note reads in the default view. A note that was dropped is never hidden, whatever its
/// row says: only notes that change nothing are left out.
pub fn plain_view(
    severity: Severity,
    code: Option<&str>,
    subject: &str,
    message: &str,
) -> PlainView {
    let Some(row) = row_for(code, subject, message) else {
        // No sentence: the note keeps its own words and stays visible, unless it is a count
        // of nothing (every number zero), which says nothing to the person.
        return PlainView {
            summary: crate::counted_text(message),
            rewritten: false,
            shown: severity != Severity::Info || !all_counts_zero(message),
        };
    };
    let shown = severity == Severity::Dropped
        || match row.shown {
            Shown::Yes => true,
            Shown::No => false,
            Shown::UnlessAllCountsZero => !all_counts_zero(message),
        };
    PlainView {
        summary: row.sentence.to_owned(),
        rewritten: true,
        shown,
    }
}

/// Whether every number in `text` is zero, and there is at least one.
fn all_counts_zero(text: &str) -> bool {
    let mut any = false;
    for number in text.split(|c: char| !c.is_ascii_digit()) {
        if number.is_empty() {
            continue;
        }
        any = true;
        if !number.trim_start_matches('0').is_empty() {
            return false;
        }
    }
    any
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn view(code: Option<&str>, subject: &str, message: &str) -> PlainView {
        plain_view(Severity::Info, code, subject, message)
    }

    #[test]
    fn the_notes_from_issue_926_get_a_sentence() {
        let history = view(
            Some("inventor/source.kernel-history-unclosed"),
            "inventor/source.kernel-history-unclosed",
            "The kernel carrier's delta_state chain does not frame or close",
        );
        assert!(history.shown && history.rewritten);
        assert!(history
            .summary
            .starts_with("This part's feature history couldn't be read"));
        assert!(!history.summary.contains("delta_state"));
    }

    #[test]
    fn fusion_configuration_and_dimension_notes_get_a_sentence() {
        let configuration = view(
            Some("f3d/configuration.active-row-unbound"),
            "f3d/configuration.active-row-unbound",
            "1 Design configuration root record was retained without an admitted active row of a unique table document.",
        );
        assert!(configuration.shown && configuration.rewritten);
        assert!(configuration
            .summary
            .starts_with("The saved configuration couldn't be read"));
        let dimension = view(
            Some("f3d/dimension.companion-untyped"),
            "f3d/dimension.companion-untyped",
            "2 payload-bearing Design dimension companions were retained without a typed locus frame.",
        );
        assert!(dimension.shown && dimension.rewritten);
        assert!(dimension.summary.starts_with("Some sketch dimensions"));
        for note in [&configuration, &dimension] {
            assert!(!note.summary.contains("record"), "{}", note.summary);
            assert!(!note.summary.contains("companion"), "{}", note.summary);
        }
        // Their sibling codes say other things and keep their own words.
        assert!(row_for(Some("f3d/configuration.member-unassigned"), "", "").is_none());
    }

    #[test]
    fn notes_that_change_nothing_are_left_out() {
        for code in [
            "inventor/rse.segment-pair-untyped",
            "step/attribute.source-record-not-written",
            "step/native.source-record-omitted",
            "export/native.records-omitted",
            "f3d/source.unindexed-records-retained",
            "history/body-scope-confirmed",
            "step/decode.opaque-record-preserved",
            "step/topology.metadata-not-represented",
        ] {
            let note = view(Some(code), code, "7 records");
            assert!(note.rewritten && !note.shown, "{code}");
        }
    }

    #[test]
    fn timeline_folder_notes_are_left_out() {
        let folder = view(None, "timeline folders", "\"model-1\": 1 feature grouped");
        assert!(folder.rewritten && !folder.shown);
        // A dropped note is never hidden, whatever its row says.
        let dropped = plain_view(
            Severity::Dropped,
            Some("step/decode.opaque-record-preserved"),
            "x",
            "preserved 1 FOO instance as named opaque STEP records",
        );
        assert!(dropped.shown);
    }

    #[test]
    fn zero_count_placement_statistics_are_left_out_but_real_ones_stay() {
        let zeros = "0 parts placed as last shown in the original program (0 directly bound, 0 holders derived from displayed children), 0 at current poses, 0 as first placed (smart); first-placement reasons: 0 without a current pose, 0 ambiguous, 0 unsupported, 0 joint checks, 0 bounds checks, 0 inserted-design checks; 0 holder conflicts";
        assert!(!view(None, "part positions", zeros).shown);
        let some = zeros.replace("0 holder conflicts", "2 holder conflicts");
        assert!(view(None, "part positions", &some).shown);
        let moved = view(
            None,
            "part positions",
            "3 parts sit at their design's origin because their placement could not be read",
        );
        assert!(moved.shown);
    }

    #[test]
    fn unknown_notes_keep_their_text_and_stay_visible() {
        let note = view(Some("f3d/something.new"), "f3d/something.new", "Raw words.");
        assert_eq!(
            note,
            PlainView {
                summary: "Raw words.".into(),
                rewritten: false,
                shown: true
            }
        );
        assert!(view(None, "joints", "2 joints").shown);
        // A count of nothing says nothing, whichever note it is on.
        assert!(!view(None, "joints", "0 joints, 0 loops").shown);
        assert!(!view(Some("f3d/something.new"), "x", "0 things").shown);
        // Unless the note was dropped.
        assert!(plain_view(Severity::Dropped, None, "joints", "0 joints").shown);
    }

    #[test]
    fn a_dropped_note_is_never_hidden() {
        let note = plain_view(
            Severity::Dropped,
            Some("step/native.source-record-omitted"),
            "",
            "1 record",
        );
        assert!(note.shown);
    }

    #[test]
    fn a_value_kept_as_a_number_gets_a_sentence() {
        let message = "2 feature value(s) kept as numbers: not confirmed to rebuild the same \
                       with the parameter's name";
        let row = row_for(None, "history", message).map(|row| row.sentence);
        assert!(row.is_some_and(|sentence| sentence.starts_with("A value that a parameter")));
    }

    #[test]
    fn a_specific_code_beats_its_family() {
        let redundant = row_for(Some("dutchman/appearance.redundant-face"), "", "").unwrap();
        assert_eq!(redundant.shown, Shown::No);
        let wire = row_for(Some("dutchman/appearance.wire"), "", "").unwrap();
        assert_eq!(wire.shown, Shown::Yes);
    }

    /// The Creo codes that have a sentence.
    const CREO_WITH_SENTENCE: &[&str] = &[
        "creo/feature.blend-edge-inferred",
        "creo/feature.blend-edges-contradicted",
        "creo/feature.blend-edges-unnamed",
        "creo/feature.blend-section-axes-inferred",
        "creo/feature.chamfer-distance-assumed",
        "creo/feature.deleted-record-omitted",
        "creo/feature.dimension-binding-inferred",
        "creo/feature.flange-angle-assumed",
        "creo/feature.flange-corner-inferred",
        "creo/feature.flange-dimension-roles-assumed",
        "creo/feature.flange-width-inferred",
        "creo/feature.hole-depth-computed",
        "creo/feature.hole-direction-assumed",
        "creo/feature.revolve-sense-inferred",
        "creo/feature.round-sweep-assumed",
        "creo/feature.section-construction-inferred",
        "creo/feature.section-owner-inferred",
        "creo/feature.section-plane-inferred",
        "creo/feature.shell-direction-inferred",
        "creo/feature.shell-removed-face-assumed",
        "creo/feature.sweep-blend-form-only",
        "creo/feature.sweep-path-inferred",
        "creo/feature.sweep-profile-inferred",
        "creo/feature.sweep-section-constant-assumed",
        "creo/feature.sweep-section-frame-inferred",
        "creo/feature.sweep-solid-inferred",
        "creo/feature.timeline-order-inferred",
        "creo/feature.wall-side-inferred",
        "creo/geometry.fillet-boundary-curve-inferred",
        "creo/geometry.length-unit-assumed",
        "creo/geometry.periodic-twin-carrier-assumed",
        "creo/geometry.ruled-line-rail-parameter-assumed",
        "creo/geometry.ruled-spline-unconfirmed",
    ];

    /// Those left out on purpose. The number a component file was saved under only counts its
    /// saves: it changes nothing in the converted design, and there is nothing to check. The
    /// others are about dimensions and tolerances noted on the model, which the converted design
    /// doesn't have.
    const CREO_LEFT_OUT: &[&str] = &[
        "creo/assembly.member-save-number-inferred",
        "creo/pmi.angular-unit-assumed",
        "creo/pmi.attribute-unit-assumed",
        "creo/pmi.datum-definition-slot-assumed",
        "creo/pmi.datum-identity-inferred",
        "creo/pmi.datum-tag-boundary-assumed",
        "creo/pmi.datum-target-inferred",
        "creo/pmi.dimension-kind-inferred",
        "creo/pmi.dimension-limit-form-assumed",
        "creo/pmi.dimension-target-inferred",
        "creo/pmi.first-attribute-assumed",
        "creo/pmi.length-unit-assumed",
        "creo/pmi.text-magnitude-inferred",
        "creo/pmi.tolerance-target-inferred",
    ];

    #[test]
    fn every_creo_code_has_a_sentence_or_is_left_out_on_purpose() {
        for code in CREO_WITH_SENTENCE {
            assert_eq!(row_for(Some(code), "", "").unwrap().code, *code);
        }
        for code in CREO_LEFT_OUT {
            assert!(row_for(Some(code), "", "").is_none(), "{code}");
        }
        let rows = PLAIN_NOTES.iter().filter(|r| r.code.starts_with("creo/"));
        for row in rows {
            assert!(CREO_WITH_SENTENCE.contains(&row.code), "{}", row.code);
            assert!(!row.sentence.contains("match"), "{}", row.sentence);
        }
    }

    #[test]
    fn a_creo_step_that_was_deleted_is_hidden_unless_it_was_dropped() {
        let code = "creo/feature.deleted-record-omitted";
        assert!(!view(Some(code), code, "1 operation").shown);
        assert!(plain_view(Severity::Dropped, Some(code), code, "1 operation").shown);
        for code in CREO_WITH_SENTENCE.iter().filter(|c| **c != code) {
            assert!(view(Some(code), code, "1 value").shown, "{code}");
        }
    }

    #[test]
    fn a_creo_loft_section_is_not_called_a_fillet() {
        let sentence = |code| row_for(Some(code), "", "").unwrap().sentence;
        assert!(sentence("creo/feature.blend-edge-inferred").contains("fillet"));
        assert!(sentence("creo/feature.blend-section-axes-inferred").contains("loft"));
        // A code of the same family that says something else keeps its own words.
        assert!(row_for(Some("creo/feature.blend-unread"), "", "").is_none());
    }

    #[test]
    fn a_creo_note_about_something_unread_does_not_say_it_was_worked_out() {
        let sentence = |code| row_for(Some(code), "", "").unwrap().sentence;
        let edges = sentence("creo/feature.blend-edges-contradicted");
        assert_eq!(edges, sentence("creo/feature.blend-edges-unnamed"));
        assert_ne!(edges, sentence("creo/feature.blend-edge-inferred"));
        assert!(edges.contains("couldn't tell"), "{edges}");
        let surface = sentence("creo/geometry.ruled-spline-unconfirmed");
        assert!(surface.contains("left out"), "{surface}");
        for sentence in [edges, surface] {
            assert!(!sentence.contains("worked out"), "{sentence}");
        }
        // The corner's own two sizes, not the size of the flange.
        let corner = sentence("creo/feature.flange-corner-inferred");
        assert!(corner.contains("gap") && corner.contains("relief"));
        assert_ne!(
            corner,
            sentence("creo/feature.flange-dimension-roles-assumed")
        );
    }

    #[test]
    fn no_row_is_hidden_behind_an_earlier_one() {
        for row in PLAIN_NOTES.iter().filter(|row| !row.code.is_empty()) {
            assert_eq!(row_for(Some(row.code), "", "").unwrap().code, row.code);
        }
    }

    #[test]
    fn every_row_has_a_sentence_that_ends_like_one() {
        for row in PLAIN_NOTES {
            assert!(row.sentence.ends_with('.'), "{}", row.sentence);
            assert!(row.code.is_empty() != row.subject.is_empty());
        }
    }
}
