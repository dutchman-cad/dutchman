//! The real Sync window, one status at a time, in both supported languages.
#![cfg(feature = "test-support")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::PathBuf;

use dutchman::sync_state::{self, DesignStatus};
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

/// Ordinary UI tests check the same window that the screenshot workflow renders.
const CASES: [(&str, &str, &str); 5] = [
    ("up_to_date", "Up to date", "Aktuell"),
    ("changed", "Source changed", "Quelle geändert"),
    ("updating", "Updating… 40%", "Wird aktualisiert… 40%"),
    ("failed", "Update failed", "Aktualisierung fehlgeschlagen"),
    ("missing", "Source missing", "Quelle fehlt"),
];

fn status_window((status, english, german_text): (&str, &str, &str), render: bool) {
    crate::screenshot_state::isolate_diagnostics();
    let out = render.then(|| {
        let out = PathBuf::from(std::env::var_os("DUTCHMAN_GUI_SCREENSHOTS").unwrap());
        std::fs::create_dir_all(&out).unwrap();
        out
    });
    let size = egui::vec2(1280.0, 800.0);
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    for (theme, appearance) in [("light", "day"), ("dark", "night")] {
        for (german, language) in [(false, "en"), (true, "de")] {
            let work = tempfile::tempdir().unwrap();
            let file = work.path().join(sync_state::FILE_NAME);
            let output = PathBuf::from("/demo/Converted");
            let design = output.join("part.sc");
            sync_state::update_at(&file, |state| {
                state.theme = theme.into();
                state.add_folder(output.clone(), Some("/demo/CAD".into()));
                let folder = state.folder_mut(&output).unwrap();
                // No engine runs: this is exactly one persisted status, with a known percent.
                folder.auto_update = false;
                folder.designs.push(DesignStatus {
                    design: design.clone(),
                    program: "Fusion".into(),
                    status: status.into(),
                    percent: 40,
                    ..Default::default()
                });
            })
            .unwrap();
            let path = file.clone();
            let mut h = Harness::builder().with_size(size).build_eframe(move |cc| {
                dutchman_gui::sync_helper::window::first_screen_for_test(cc, path, german)
            });
            h.run_steps(8);
            let label = if german { german_text } else { english };
            let update = if german { "Aktualisieren" } else { "Update" };
            let why = if german { "Warum?" } else { "Why?" };
            let auto = if german {
                "Automatisch aktualisieren"
            } else {
                "Auto-update"
            };
            let all = if german {
                "Alle geänderten aktualisieren"
            } else {
                "Update all changed"
            };
            let checked = if german {
                "Zuletzt geprüft: Nie"
            } else {
                "Last checked: Never"
            };
            for text in [label, auto, all, checked] {
                assert!(
                    bounds.contains_rect(h.get_by_label(text).rect()),
                    "{status} {language}: {text}"
                );
            }
            assert_eq!(h.query_by_label(update).is_some(), status == "changed");
            assert_eq!(h.query_by_label(why).is_some(), status == "failed");
            // Capture before clicking so the status and available action are visible together.
            if let Some(out) = &out {
                h.render()
                    .unwrap()
                    .save(out.join(format!("sync-status-{status}-{language}-{appearance}.png")))
                    .unwrap();
            }
            if status == "changed" {
                h.get_by_label(update).click();
                h.run_steps(3);
                assert!(
                    sync_state::read_from(&file)
                        .folder(&output)
                        .unwrap()
                        .designs[0]
                        .update_requested
                );
            }
            h.get_by_label(all).click();
            h.run_steps(3);
            assert_eq!(
                sync_state::read_from(&file)
                    .folder(&output)
                    .unwrap()
                    .designs[0]
                    .update_requested,
                status == "changed"
            );
        }
    }
}

#[test]
fn up_to_date_window_in_english_and_german() {
    status_window(CASES[0], false);
}

#[test]
fn source_changed_window_in_english_and_german() {
    status_window(CASES[1], false);
}

#[test]
fn updating_window_in_english_and_german() {
    status_window(CASES[2], false);
}

#[test]
fn update_failed_window_in_english_and_german() {
    status_window(CASES[3], false);
}

#[test]
fn source_missing_window_in_english_and_german() {
    status_window(CASES[4], false);
}

/// Selected by the existing screenshots workflow's integration target and screenshot filter.
#[test]
#[ignore = "renders GPU screenshots; set DUTCHMAN_GUI_SCREENSHOTS"]
fn sync_status_screenshots() {
    for case in CASES {
        status_window(case, true);
    }
}
