//! Folder picker and live Sync status window. Runs separately from the tray helper.

use std::path::{Path, PathBuf};

use dutchman::sync_state::{self, State};
use eframe::egui;

use super::login;
use crate::theme;

/// The window's title.
pub const TITLE: &str = "Dutchman Sync";
/// The heading.
pub const HEADING: &str = "Choose a folder of CAD files to keep converted";
const SIZE: [f32; 2] = [720.0, 520.0];

/// Why a choice of folders cannot start.
pub fn check(source: &str, output: &str) -> Result<(PathBuf, PathBuf), String> {
    let (source, output) = (source.trim(), output.trim());
    if source.is_empty() {
        return Err("Choose the folder your CAD files are in.".to_owned());
    }
    if output.is_empty() {
        return Err("Choose the folder the converted designs go in.".to_owned());
    }
    let (source, output) = (PathBuf::from(source), PathBuf::from(output));
    if !source.is_dir() {
        return Err(format!("{} is not a folder.", source.display()));
    }
    if output.exists() && !output.is_dir() {
        return Err(format!("{} is not a folder.", output.display()));
    }
    if output.starts_with(&source) || source.starts_with(&output) {
        return Err("Choose an output folder that is not inside the source folder, nor the other way round.".to_owned());
    }
    Ok((source, output))
}

/// Adds the chosen folders to `state`, turned on.
pub fn start(state_file: &Path, source: PathBuf, output: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&output)
        .map_err(|e| format!("Cannot create {}: {e}", output.display()))?;
    sync_state::update_at(state_file, |state| {
        state.add_folder(output, Some(source));
        state.paused = false;
    })
}

fn started(ctx: &egui::Context, notifier: &dyn super::engine::Notifier, source: &str) {
    notifier.notify(
        "Dutchman Sync",
        &format!("Dutchman Sync is keeping {source} up to date"),
    );
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}

/// Relative age of an engine timestamp, without depending on the machine's time zone.
fn relative(timestamp: Option<&str>) -> String {
    let Some(timestamp) = timestamp else {
        return "Never".to_owned();
    };
    let numbers: Vec<u64> = timestamp
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok())
        .collect();
    let [year, month, day, hour, minute, second] = numbers.as_slice() else {
        return timestamp.to_owned();
    };
    if !(1970..=9999).contains(year) || !(1..=12).contains(month) || !(1..=31).contains(day) {
        return timestamp.to_owned();
    }
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut days: u64 = (1970..*year).map(|y| if leap(y) { 366 } else { 365 }).sum();
    for m in 1..*month {
        days += match m {
            2 if leap(*year) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
    }
    let then =
        (days + day - 1) * 86400 + hour.min(&23) * 3600 + minute.min(&59) * 60 + second.min(&59);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let age = now.saturating_sub(then);
    let (n, unit) = if age < 60 {
        (age, "s")
    } else if age < 3600 {
        (age / 60, "min")
    } else if age < 86400 {
        (age / 3600, "h")
    } else {
        (age / 86400, "d")
    };
    format!("{n}{unit} ago")
}

struct Window {
    state_file: PathBuf,
    state: State,
    source: String,
    output: String,
    error: Option<String>,
    adding: bool,
}

impl Window {
    fn new(cc: &eframe::CreationContext<'_>, state_file: PathBuf) -> Self {
        cc.egui_ctx.request_repaint();
        cc.egui_ctx
            .request_repaint_after(std::time::Duration::from_millis(100));
        theme::install(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let state = sync_state::read_from(&state_file);
        let adding = state.folders.is_empty();
        Self {
            adding,
            state_file,
            state,
            source: String::new(),
            output: String::new(),
            error: None,
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let state = sync_state::read_from(&self.state_file);
        if state != self.state {
            self.state = state;
            ctx.request_repaint();
        }
        if std::fs::remove_file(self.state_file.with_extension("show")).is_ok() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        let t = |s| s;
        ui.horizontal(|ui| {
            let mark = if ui.visuals().dark_mode {
                egui::include_image!("../../assets/dutchman-mark-night.svg")
            } else {
                egui::include_image!("../../assets/dutchman-mark.svg")
            };
            ui.add(egui::Image::new(mark).fit_to_exact_size(egui::vec2(40.0, 40.0)));
            ui.label(egui::RichText::new(TITLE).text_style(theme::title()));
            ui.weak(dutchman::BUILD_VERSION);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let p = theme::palette(ui);
                if theme::header_button_with(
                    ui,
                    egui::Button::new(egui::RichText::new("Add folder").color(p.on_spectre))
                        .fill(p.spectre),
                )
                .clicked()
                {
                    self.adding = true;
                }
            });
        });
        ui.add_space(theme::SPACE_4);
        let mut edits = Vec::new();
        for folder in &self.state.folders {
            let p = *theme::palette(ui);
            egui::Frame::new()
                .fill(p.surface_2)
                .stroke(egui::Stroke::new(1.0_f32, p.hairline))
                .corner_radius(theme::RADIUS_LG)
                .inner_margin(16.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading(
                        folder
                            .source
                            .as_ref()
                            .unwrap_or(&folder.output)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    );
                    ui.weak(
                        folder
                            .source
                            .as_ref()
                            .unwrap_or(&folder.output)
                            .display()
                            .to_string(),
                    );
                    ui.horizontal(|ui| {
                        let mut auto = folder.auto_update;
                        if ui.checkbox(&mut auto, t("Auto-update")).changed() {
                            edits.push((folder.output.clone(), Some(auto), None));
                        }
                        if ui
                            .button(t(if folder.enabled { "Pause" } else { "Resume" }))
                            .clicked()
                        {
                            edits.push((folder.output.clone(), None, Some(!folder.enabled)));
                        }
                        ui.label(format!(
                            "{}: {}",
                            t("Last checked"),
                            relative(folder.last_checked.as_deref())
                        ));
                    });
                    let mut requests = Vec::new();
                    if ui.button(t("Update all changed")).clicked() {
                        requests.extend(
                            folder
                                .designs
                                .iter()
                                .filter(|d| d.status == "changed")
                                .map(|d| d.design.clone()),
                        );
                    }
                    if folder.designs.is_empty() {
                        ui.weak("No designs in this folder yet.");
                    }
                    let column_width = ((ui.available_width() - 24.0) / 4.0).max(80.0);
                    egui::Grid::new((&folder.output, "designs"))
                        .num_columns(4)
                        .min_col_width(column_width)
                        .max_col_width(column_width)
                        .min_row_height(36.0)
                        .striped(true)
                        .show(ui, |ui| {
                            for heading in ["Design", "Program", "Status"] {
                                ui.strong(heading);
                            }
                            ui.allocate_ui_with_layout(
                                egui::vec2(column_width, 32.0),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.strong("Action");
                                },
                            );
                            ui.end_row();
                            for design in &folder.designs {
                                ui.label(
                                    design
                                        .design
                                        .file_stem()
                                        .unwrap_or_default()
                                        .to_string_lossy(),
                                );
                                ui.label(&design.program);
                                let (word, color) = match design.status.as_str() {
                                    "onshape" => (dutchman::sync::ONSHAPE_STATUS, theme::palette(ui).tide),
                                    "changed" => {
                                        ("Source changed", theme::palette(ui).lantern_text)
                                    }
                                    "updating" => ("Updating…", theme::palette(ui).tide),
                                    "failed" => ("Update failed", theme::palette(ui).danger),
                                    "missing" => {
                                        ("Source missing", theme::palette(ui).lantern_text)
                                    }
                                    "up_to_date" => ("Up to date", theme::palette(ui).spectre),
                                    _ => ("Not checked yet", theme::palette(ui).tide),
                                };
                                let text = if design.status == "updating" {
                                    format!("{word} {}%", design.percent.min(100))
                                } else {
                                    word.to_owned()
                                };
                                egui::Frame::new()
                                    .fill(color.gamma_multiply(0.12))
                                    .corner_radius(12)
                                    .inner_margin(egui::Margin::symmetric(8, 4))
                                    .show(ui, |ui| {
                                        ui.colored_label(color, text);
                                    });
                                ui.allocate_ui_with_layout(
                                    egui::vec2(column_width, 32.0),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if design.status == "onshape" && ui.button(t("Fetch again")).clicked() {
                                            let launched = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| {
                                                let app = exe.with_file_name(if cfg!(windows) { "dutchman-gui.exe" } else { "dutchman-gui" });
                                                // visible: Open the app, file, folder or installer requested by the user.
                                                dutchman_launcher::visible_command(app).arg("--fetch-again").arg(dutchman::link::path_for(&design.design)).spawn().map(|_| ()).map_err(|e| format!("Could not open Dutchman: {e}. Open the app and fetch the Onshape link again."))
                                            });
                                            if let Err(why) = launched { self.error = Some(why); }
                                        }
                                        if design.status == "changed"
                                            && ui.button(t("Update")).clicked()
                                        {
                                            requests.push(design.design.clone());
                                        }
                                        if design.status == "failed"
                                            && ui.button(t("Why?")).clicked()
                                        {
                                            if let Err(why) = crate::platform::open(
                                                design.report.as_deref().unwrap_or(&folder.output),
                                            ) {
                                                self.error = Some(why);
                                            }
                                        }
                                    },
                                );
                                ui.end_row();
                            }
                        });
                    if !requests.is_empty() {
                        if let Err(why) = sync_state::update_at(&self.state_file, |state| {
                            if let Some(f) = state.folder_mut(&folder.output) {
                                for d in &mut f.designs {
                                    if requests.contains(&d.design) {
                                        d.update_requested = true;
                                    }
                                }
                            }
                        }) {
                            self.error = Some(why);
                        }
                    }
                });
            ui.add_space(theme::SPACE_4);
        }
        for (output, auto, enabled) in edits {
            if let Err(why) = sync_state::update_at(&self.state_file, |state| {
                if let Some(f) = state.folder_mut(&output) {
                    if let Some(auto) = auto {
                        f.auto_update = auto;
                    }
                    if let Some(enabled) = enabled {
                        f.enabled = enabled;
                    }
                }
            }) {
                self.error = Some(why);
            }
        }
    }

    fn folder_row(ui: &mut egui::Ui, label: &str, value: &mut String) {
        ui.label(label);
        theme::control_row(ui, |ui| {
            let width = (ui.available_width() - 100.0).max(120.0);
            ui.add_sized(
                [width, theme::control_height(ui)],
                egui::TextEdit::singleline(&mut *value),
            );
            if ui.button("Choose\u{2026}").clicked() {
                let mut dialog = rfd::FileDialog::new().set_title(label);
                if Path::new(value.as_str()).is_dir() {
                    dialog = dialog.set_directory(value.as_str());
                }
                if let Some(folder) = dialog.pick_folder() {
                    *value = folder.to_string_lossy().into_owned();
                }
            }
        });
    }
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.refresh(ctx);
        theme::apply_shared(ctx, &self.state);
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        egui::CentralPanel::default().show(ctx, |ui| {
            if !self.adding {
                egui::ScrollArea::vertical().show(ui, |ui| self.status(ui));
                if let Some(error) = &self.error {
                    ui.colored_label(theme::palette(ui).danger, error);
                }
                return;
            }
            if !self.state.folders.is_empty() && ui.button("Back").clicked() {
                self.adding = false;
            }
            ui.add_space(theme::SPACE_2);
            ui.label(egui::RichText::new(HEADING).text_style(theme::title()));
            ui.add_space(theme::SPACE_4);
            Self::folder_row(ui, "Source folder", &mut self.source);
            ui.add_space(theme::SPACE_2);
            Self::folder_row(ui, "Output folder", &mut self.output);
            ui.add_space(theme::SPACE_4);
            if let Some(error) = &self.error {
                ui.colored_label(theme::palette(ui).danger, error);
                ui.add_space(theme::SPACE_2);
            }
            ui.horizontal(|ui| {
                let start_button =
                    ui.add(egui::Button::new("Start").fill(ui.visuals().selection.bg_fill));
                if start_button.clicked() {
                    match check(&self.source, &self.output)
                        .and_then(|(source, output)| start(&self.state_file, source, output))
                    {
                        Ok(()) => {
                            started(
                                ctx,
                                &super::notify::Relay(self.state_file.clone()),
                                &self.source,
                            );
                        }
                        Err(why) => self.error = Some(why),
                    }
                }
            });
            ui.add_space(theme::SPACE_4);
            let mut login_on = self.state.start_at_login;
            if ui
                .checkbox(&mut login_on, "Start Dutchman Sync when I log in")
                .changed()
            {
                match login::set(login_on) {
                    Ok(()) => {
                        self.state.start_at_login = login_on;
                        self.error = sync_state::update_at(&self.state_file, |state| {
                            state.start_at_login = login_on
                        })
                        .err()
                        .map(|why| format!("Sync could not save this setting: {why}"));
                    }
                    Err(why) => self.error = Some(why),
                }
            }
            if !self.state.folders.is_empty() {
                ui.add_space(theme::SPACE_4);
                ui.label(egui::RichText::new("Folders").text_style(theme::label()));
                let mut changed = None;
                for (index, folder) in self.state.folders.iter().enumerate() {
                    let mut enabled = folder.enabled;
                    if ui
                        .checkbox(&mut enabled, folder.output.display().to_string())
                        .changed()
                    {
                        changed = Some((index, enabled));
                    }
                }
                if let Some((index, enabled)) = changed {
                    if let Some(folder) = self.state.folders.get_mut(index) {
                        folder.enabled = enabled;
                        let output = folder.output.clone();
                        if let Err(why) = sync_state::update(|state| {
                            if let Some(folder) = state.folder_mut(&output) {
                                folder.enabled = enabled;
                            }
                        }) {
                            self.error =
                                Some(format!("Sync could not save this folder's switch: {why}"));
                        }
                    }
                }
            }
        });
    }
}

/// Opens the window and returns when it is closed.
pub fn run() -> Result<(), String> {
    let state_file = sync_state::path().ok_or("cannot find the per-user config folder")?;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("dutchman-sync")
        .with_inner_size(SIZE)
        .with_min_inner_size([480.0, 300.0]);
    if let Some(rgba) = super::icon::mark_rgba(64) {
        viewport = viewport.with_icon(egui::IconData {
            rgba,
            width: 64,
            height: 64,
        });
    }
    eframe::run_native(
        TITLE,
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(Window::new(cc, state_file)))),
    )
    .map_err(|e| format!("cannot open the window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_closes_the_picker_and_announces_the_folder() {
        struct Notes(std::sync::Mutex<Vec<String>>);
        impl super::super::engine::Notifier for Notes {
            fn notify(&self, _title: &str, body: &str) {
                self.0.lock().unwrap().push(body.to_owned());
            }
        }
        let notes = Notes(Default::default());
        let ctx = egui::Context::default();
        let output = ctx.run(Default::default(), |ctx| started(ctx, &notes, "/demo/CAD"));
        assert_eq!(
            *notes.0.lock().unwrap(),
            ["Dutchman Sync is keeping /demo/CAD up to date"]
        );
        assert!(output.viewport_output.values().any(|viewport| viewport
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::Close))));
    }

    #[test]
    fn start_needs_two_distinct_folders_and_the_source_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("cad");
        std::fs::create_dir(&src).unwrap();
        let src_text = src.to_string_lossy().into_owned();
        assert!(check("", "x").unwrap_err().contains("CAD files"));
        assert!(check(&src_text, " ")
            .unwrap_err()
            .contains("converted designs"));
        assert!(check("/no/such/folder", "/o")
            .unwrap_err()
            .contains("not a folder"));
        let inside = src.join("out").to_string_lossy().into_owned();
        assert!(check(&src_text, &inside)
            .unwrap_err()
            .contains("not inside"));
        let out = dir.path().join("sc").to_string_lossy().into_owned();
        assert_eq!(check(&src_text, &out).unwrap(), (src, PathBuf::from(out)));
    }

    #[test]
    fn start_writes_the_folder_into_the_shared_state_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cfg").join(sync_state::FILE_NAME);
        let output = dir.path().join("out");
        start(&file, dir.path().join("cad"), output.clone()).unwrap();
        assert!(output.is_dir());
        let state = sync_state::read_from(&file);
        let folder = state.enabled().next().unwrap();
        assert_eq!(folder.output, output);
        assert_eq!(
            folder.source.as_deref(),
            Some(dir.path().join("cad").as_path())
        );
        assert!(folder.auto_update && !state.paused);
    }

    #[allow(clippy::unwrap_used)]
    fn status_fixture(file: &Path) {
        let mut state = State::default();
        state.add_folder("/demo/Converted".into(), Some("/demo/CAD".into()));
        let folder = state.folders.first_mut().unwrap();
        for (name, status) in [
            ("Bracket", "up_to_date"),
            ("Plate", "changed"),
            ("Housing", "updating"),
            ("Pin", "failed"),
            ("Cover", "missing"),
            ("Cloud", "onshape"),
        ] {
            folder.designs.push(dutchman::sync_state::DesignStatus {
                design: PathBuf::from(format!("/demo/Converted/{name}.sc")),
                program: "Fusion".into(),
                status: status.into(),
                percent: 40,
                ..Default::default()
            });
        }
        sync_state::write_to(file, &state).unwrap();
    }

    #[test]
    fn status_rows_and_controls() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(sync_state::FILE_NAME);
        status_fixture(&file);
        let path = file.clone();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .build_eframe(move |cc| Window::new(cc, path));
        harness.run_steps(3);
        for label in [
            "Design",
            "Program",
            "Status",
            "Action",
            "Up to date",
            "Source changed",
            "Updating… 40%",
            "Update failed",
            "Source missing",
            dutchman::sync::ONSHAPE_STATUS,
            "Fetch again",
            "Why?",
            "Last checked: Never",
        ] {
            assert!(harness.query_by_label(label).is_some(), "{label}");
        }
        assert!(harness.query_by_label("Deutsch").is_none());
        assert!(harness.query_by_label("English").is_none());
        harness.get_by_label("Auto-update").click();
        harness.run_steps(2);
        assert!(!sync_state::read_from(&file).folders[0].auto_update);
        harness.get_by_label("Pause").click();
        harness.run_steps(2);
        assert!(!sync_state::read_from(&file).folders[0].enabled);
        harness.get_by_label("Update").click();
        harness.run_steps(2);
        assert!(sync_state::read_from(&file).folders[0].designs[1].update_requested);
        harness.get_by_label("Update all changed").click();
        harness.run_steps(2);
        assert!(sync_state::read_from(&file).folders[0].designs[1].update_requested);
        sync_state::update_at(&file, |state| {
            state.folders.first_mut().unwrap().designs.clear()
        })
        .unwrap();
        harness.run_steps(2);
        assert!(harness
            .query_by_label("No designs in this folder yet.")
            .is_some());
        harness.get_by_label("Add folder").click();
        harness.run_steps(2);
        assert!(harness.query_by_label(HEADING).is_some());
    }

    #[test]
    #[ignore = "renders GPU screenshots; set DUTCHMAN_GUI_SCREENSHOTS"]
    fn sync_window_screenshots() {
        let out = PathBuf::from(std::env::var_os("DUTCHMAN_GUI_SCREENSHOTS").unwrap());
        std::fs::create_dir_all(&out).unwrap();
        for (german, code) in [(false, "en"), (true, "de")] {
            for (theme, name) in [
                (egui::ThemePreference::Light, "light"),
                (egui::ThemePreference::Dark, "dark"),
            ] {
                let dir = tempfile::tempdir().unwrap();
                let file = dir.path().join(sync_state::FILE_NAME);
                status_fixture(&file);
                sync_state::update_at(&file, |state| {
                    state.theme = if theme == egui::ThemePreference::Light {
                        "light"
                    } else {
                        "dark"
                    }
                    .into();
                })
                .unwrap();
                let mut harness = egui_kittest::Harness::builder()
                    .with_size(egui::vec2(720.0, 520.0))
                    .build_eframe(move |cc| {
                        let mut window = Window::new(cc, file);
                        if german {
                            for folder in &mut window.state.folders {
                                if let Some(design) = folder.designs.first_mut() {
                                    design.design = "/demo/Converted/Befestigungswinkel.sc".into();
                                }
                            }
                            sync_state::write_to(&window.state_file, &window.state).unwrap();
                        }
                        window
                    });
                harness.run_steps(8);
                let rendered = harness.render().unwrap();
                let mut canvas =
                    image::RgbaImage::from_pixel(1280, 800, image::Rgba([100, 110, 115, 255]));
                image::imageops::overlay(&mut canvas, &rendered, 280, 140);
                canvas
                    .save(out.join(format!("sync-{code}-{name}.png")))
                    .unwrap();
            }
        }
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;

    #[test]
    fn state_change_repaints_and_show_restores_and_focuses() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sync-state.json");
        let mut window = Window {
            state_file: file.clone(),
            state: State::default(),
            source: String::new(),
            output: String::new(),
            error: None,
            adding: false,
        };
        let ctx = egui::Context::default();
        let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = requests.clone();
        ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        sync_state::update_at(&file, |state| state.paused = true).unwrap();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            window.refresh(ctx);
        });
        assert!(window.state.paused);
        assert!(requests.load(std::sync::atomic::Ordering::SeqCst) > 0);
        assert_eq!(
            output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .unwrap()
                .repaint_delay,
            std::time::Duration::ZERO
        );
        std::fs::write(file.with_extension("show"), b"show").unwrap();
        let output = ctx.run(egui::RawInput::default(), |ctx| window.refresh(ctx));
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .commands;
        assert!(commands.contains(&egui::ViewportCommand::Focus));
        assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
        assert!(!file.with_extension("show").exists());
    }
}
