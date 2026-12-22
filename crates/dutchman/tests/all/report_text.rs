//! Golden text for the loss report of a wholly synthetic two-body design.
//! Keep this independent of decoder findings and installed SolidCraft versions:
//! the report is authored in code, with no native file or private design data.

#![allow(clippy::unwrap_used)]

use dutchman::json;
use dutchman_core::{Report, Severity};

#[test]
fn conversion_with_different_loss_codes_keeps_text_and_order() {
    let _integration_test = crate::parallel_test();
    let mut source = Report::default();
    // Deliberately record the missing body last. The text view puts it first,
    // then preserves the order of the other losses, even across severity levels.
    source.push_coded(
        Severity::Degraded,
        "appearance",
        "dutchman/appearance.wire",
        "The wire's color was left out.",
    );
    source.push_coded(
        Severity::Info,
        "appearance",
        "dutchman/appearance.redundant-face",
        "The face repeats the body's color.",
    );
    source.push_coded(
        Severity::Dropped,
        "material",
        "f3d/material.not-transferred",
        "Materials and appearances were not carried over.",
    );
    source.push_coded(
        Severity::Dropped,
        "body \"Wire\"",
        "dutchman/body.not-written",
        "No writable geometry. The wire is left out.",
    );
    let report = serde_json::json!({"ok": true, "losses": json::losses(&source)});
    for (verbose, expected) in [
        (false, include_str!("../golden/conversion-losses.txt")),
        (
            true,
            include_str!("../golden/conversion-losses-verbose.txt"),
        ),
    ] {
        let losses = json::listed_losses(&report, verbose);
        let mut actual = String::new();
        let mut cut = false;
        for (line, shortened) in json::loss_lines(&losses, verbose) {
            actual.push_str(&format!("dutchman: {line}\n"));
            cut |= shortened;
        }
        if cut {
            actual.push_str(&format!("dutchman: ({})\n", json::CUT_NOTE));
        }
        assert_eq!(actual, expected, "verbose={verbose}");
    }
}
