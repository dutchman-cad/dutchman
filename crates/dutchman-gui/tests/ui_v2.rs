//! The three-column pipeline prototype: `1 · INPUT → 2 · SETTINGS → 3 · OUTPUT`, the cards and
//! their controls, and the foot that starts the run. The switch is `DUTCHMAN_UI_V2` (and
//! `App::show_pipeline_ui` here); until it is on, the pages in `ui.rs` stay what people see,
//! and the last test here proves the current page keeps its own layout.

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::PathBuf;

use dutchman_gui::App;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

/// An app showing the pipeline page, with run logs kept out of the real diagnostics folder.
fn pipeline_app(cc: &mut eframe::CreationContext<'_>) -> App {
    dutchman_gui::worker::convert_in_process_for_tests();
    static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let folder = FOLDER.get_or_init(|| {
        std::env::temp_dir().join(format!(
            "dutchman-gui-ui-v2-diagnostics-{}",
            std::process::id()
        ))
    });
    dutchman_gui::set_diagnostics_folder(folder.clone());
    let mut app = App::new(cc);
    app.show_pipeline_ui(true);
    app
}

fn pipeline_harness(width: f32, height: f32) -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(width, height))
        .build_eframe(pipeline_app)
}

#[test]
fn the_pipeline_page_stands_in_three_columns() {
    let mut harness = pipeline_harness(1180.0, 760.0);
    harness.run_steps(8);
    let input = harness.get_by_label("1 · INPUT").rect();
    let settings = harness.get_by_label("2 · SETTINGS").rect();
    let output = harness.get_by_label("3 · OUTPUT").rect();
    assert!(input.left() < settings.left());
    assert!(settings.left() < output.left());
    assert!((input.top() - settings.top()).abs() < 1.0);
    assert!((settings.top() - output.top()).abs() < 1.0);
    // The three columns are evenly spaced: label left edges one column apart each.
    assert!(((settings.left() - input.left()) - (output.left() - settings.left())).abs() < 1.0);
    // The INPUT card leads its column, and the ways to add a design stand at its foot.
    let drop = harness.get_by_label("Drop designs here").rect();
    assert!(drop.top() > input.top());
    assert!(drop.left() > 0.0 && drop.left() < settings.left());
    for label in ["Files", "Folder", "Link", "Onshape"] {
        let button = harness.get_by_label(label).rect();
        assert!(
            button.left() < settings.left(),
            "{label} stands in the input column"
        );
        assert!(
            button.top() > drop.top(),
            "{label} stands under the drop zone"
        );
    }
    // The settings card shows what a first pass needs; the rest waits behind More options.
    for label in [
        "Preset",
        "Output format",
        "Save to",
        "Choose a folder...",
        "Check feature history",
        "More options",
    ] {
        let rect = harness.get_by_label(label).rect();
        assert!(rect.left() >= settings.left() - 4.0);
        assert!(rect.left() < output.left());
    }
    // The output column shows its empty state, and the memory line stands at its foot.
    let placeholder = harness
        .get_by_label("Converted designs appear here.")
        .rect();
    assert!(placeholder.top() > output.top());
    assert!(placeholder.left() >= output.left() - 4.0);
}

#[test]
fn more_options_and_the_link_field_open_in_place() {
    let mut harness = pipeline_harness(1180.0, 760.0);
    harness.run_steps(8);
    assert!(harness.query_by_label("Part positions").is_none());
    assert!(harness.query_by_label("Add link").is_none());
    harness.get_by_label("More options").click();
    harness.step();
    harness.get_by_label("Part positions");
    harness.get_by_label("Replace existing files");
    harness.get_by_label("Fewer options");
    harness.get_by_label("Link").click();
    harness.step();
    harness.get_by_label("Add link");
}

#[test]
fn the_foot_still_drives_the_run_and_its_links() {
    let mut harness = pipeline_harness(1180.0, 760.0);
    harness.run_steps(8);
    // Nothing is added yet, so the foot says what to do next; Convert waits disabled for it.
    harness.get_by_label("Add designs to convert.");
    let formats = harness.get_by_label("Formats").rect();
    let convert = harness.get_by_label("Convert").rect();
    // The mockup stands Convert at the right end of the foot, not at its head.
    assert!(convert.left() > formats.left());
    assert!(convert.right() > 1100.0);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 760.0));
    assert!(window.contains_rect(convert));
    assert!(convert.bottom() > window.bottom() - 120.0);
}

#[test]
fn the_header_holds_only_the_mockup_pills() {
    // The busy header controls wait inside the Settings menu instead of the header itself.
    let mut harness = pipeline_harness(1180.0, 760.0);
    harness.run_steps(8);
    harness.get_by_label("Dutchman Convert");
    harness.get_by_label("Settings");
    harness.get_by_label("Discord");
    // The SolidCraft pill says what this machine has, found or not.
    assert!(
        harness.query_by_label("SolidCraft 0.52").is_some()
            || harness.query_by_label("SolidCraft not found").is_some()
    );
    for label in ["System", "Day", "Night", "Donate", "Report a problem"] {
        assert!(
            harness.query_by_label(label).is_none(),
            "{label} is not on the header itself"
        );
    }
    // The Settings menu is where they went.
    harness.get_by_label("Settings").click();
    harness.step();
    harness.get_by_label("System");
    harness.get_by_label("Day");
    harness.get_by_label("Night");
    harness.get_by_label("Report a problem…");
    harness.get_by_label("Donate");
}

#[test]
fn the_page_keeps_its_three_columns_at_the_smallest_window() {
    // The prototype does not reflow: at the pipeline minimum size it stays three columns,
    // and below the old narrow breakpoint it never falls back to the one-column page.
    let mut harness = pipeline_harness(1000.0, 620.0);
    harness.run_steps(8);
    harness.get_by_label("1 · INPUT");
    harness.get_by_label("2 · SETTINGS");
    harness.get_by_label("3 · OUTPUT");
    harness.get_by_label("Drop designs here");
    harness.get_by_label("Files");
    harness.get_by_label("Convert");
    // The full-height cards fit the smallest window: the folder check under the INPUT card
    // and the Convert button in the foot both stay inside it.
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 620.0));
    let folder_check = harness.get_by_label("Check a folder").rect();
    assert!(window.contains_rect(folder_check));
    let convert = harness.get_by_label("Convert").rect();
    assert!(window.contains_rect(convert));
    // As in the mockup, Convert stands at the right end of the foot, while Formats is at
    // the left end of the same row.
    assert!(convert.min.x > window.max.x - 320.0, "{convert:?}");
    let formats = harness.get_by_label("Formats").rect();
    assert!(window.contains_rect(formats));
    assert!(formats.min.x < window.max.x / 2.0, "{formats:?}");
    assert!(harness.query_by_label("1. ADD YOUR DESIGNS").is_none());
}

#[test]
fn the_flag_off_window_keeps_the_current_page() {
    // The shipped default is unchanged: same page, same section labels, no pipeline columns.
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1180.0, 760.0))
        .build_eframe(|cc| {
            dutchman_gui::worker::convert_in_process_for_tests();
            static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
            let folder = FOLDER.get_or_init(|| {
                std::env::temp_dir().join(format!(
                    "dutchman-gui-v2-off-diagnostics-{}",
                    std::process::id()
                ))
            });
            dutchman_gui::set_diagnostics_folder(folder.clone());
            App::new(cc)
        });
    harness.run_steps(8);
    assert!(harness.query_by_label("1 · INPUT").is_none());
    assert!(harness.query_by_label("Drop designs here").is_none());
    harness.get_by_label("1. ADD YOUR DESIGNS");
    harness.get_by_label("RESULTS");
    harness.get_by_label("Convert");
}
