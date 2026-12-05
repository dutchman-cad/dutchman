//! The design actions offered when SolidCraft sends a design to Dutchman.
use eframe::egui;
use std::path::PathBuf;

pub struct Design {
    pub path: PathBuf,
    pub entry: Option<dutchman::sync::Entry>,
    pub message: String,
    evidence: Option<String>,
    focus_pending: bool,
    update: Option<std::sync::mpsc::Receiver<String>>,
}
#[derive(PartialEq, Eq)]
pub enum Action {
    Close,
    Options,
    FetchAgain,
    Report,
}
impl Design {
    pub fn open(path: PathBuf) -> Self {
        Self::open_with_time_formatter(path, local_time)
    }
    /// Inject date formatting for deterministic UI tests.
    pub fn open_with_time_formatter(
        path: PathBuf,
        format: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let mut folders = dutchman::sync_state::read()
            .folders
            .into_iter()
            .map(|f| f.output)
            .collect::<Vec<_>>();
        folders.extend(dutchman::from_solidcraft::remembered_folders());
        folders.sort();
        folders.dedup();
        let entry = dutchman::from_solidcraft::lookup(&path, &folders);
        let message = match entry.as_ref().map(|e| &e.status) {
            Some(dutchman::sync::ScanStatus::Current) => "Up to date",
            Some(dutchman::sync::ScanStatus::Changed) => entry
                .as_ref()
                .and_then(|e| e.input_change.as_ref())
                .map_or("Source changed", |change| {
                    if change.missing {
                        "Input file missing"
                    } else {
                        "Input file changed"
                    }
                }),
            Some(dutchman::sync::ScanStatus::Onshape) => dutchman::sync::ONSHAPE_STATUS,
            Some(_) => "Source unavailable. Check its location and try again.",
            None => "This design wasn't made by Dutchman, or its link record is missing.",
        }
        .to_owned();
        let message = if let Some(entry) = entry
            .as_ref()
            .filter(|e| matches!(e.status, dutchman::sync::ScanStatus::Missing))
        {
            format!("Source unavailable. Looked for {} relative to {}, then the stored original path and registered Sync output folders. Restore the source or convert it again.", entry.source.display(), entry.record.display())
        } else {
            message
        };
        let evidence = entry.as_ref().and_then(|entry| evidence(entry, &format));
        Self {
            evidence,
            focus_pending: true,
            path,
            entry,
            message,
            update: None,
        }
    }
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Action> {
        if let Some(receiver) = &self.update {
            if let Ok(message) = receiver.try_recv() {
                if message == "Up to date" {
                    let refreshed = Self::open(self.path.clone());
                    self.entry = refreshed.entry;
                    self.evidence = refreshed.evidence;
                }
                self.message = message;
                self.update = None;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::new("from-solidcraft")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.strong("From SolidCraft");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui.button("×").on_hover_text("Close dialog");
                    if self.focus_pending {
                        close.request_focus();
                        self.focus_pending = false;
                    }
                    if close.clicked() {
                        action = Some(Action::Close);
                    }
                });
            });
            ui.separator();
            ui.heading(self.path.file_name().unwrap_or_default().to_string_lossy());
            let p = crate::theme::palette(ui);
            let (status, color) = if self.entry.is_none() {
                ("Not made by Dutchman", p.lantern_text)
            } else if self.message == "Up to date" {
                ("Up to date", p.spectre)
            } else {
                (self.message.as_str(), p.lantern_text)
            };
            egui::Frame::new()
                .fill(color.gamma_multiply(0.12))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.colored_label(color, status);
                });
            if let Some(evidence) = &self.evidence {
                ui.label(evidence);
            }
            ui.add_space(12.0);
            if self.entry.is_none() {
                ui.label(&self.message);
            }
            if let Some(entry) = &self.entry {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        entry
                            .source
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    );
                    if ui.link("Show source").clicked() {
                        if let Err(message) = crate::platform::reveal(&entry.source) {
                            self.message = message;
                        }
                    }
                });
                ui.add_space(12.0);
                let current = self.message == "Up to date";
                let onshape = entry.status == dutchman::sync::ScanStatus::Onshape;
                if ui
                    .add_enabled(
                        self.update.is_none() && !current,
                        egui::Button::new(
                            egui::RichText::new(if onshape {
                                "Fetch again"
                            } else if current {
                                "Up to date"
                            } else {
                                "Update from source"
                            })
                            .color(p.on_spectre),
                        )
                        .fill(p.spectre)
                        .min_size(egui::vec2(160.0, 32.0)),
                    )
                    .clicked()
                {
                    if onshape {
                        action = Some(Action::FetchAgain);
                    } else {
                        let path = self.path.clone();
                        let (send, receive) = std::sync::mpsc::channel();
                        self.update = Some(receive);
                        self.message = "Checking source…".into();
                        std::thread::spawn(move || {
                            let design = Self::open(path);
                            let message = match design.entry {
                                Some(entry)
                                    if matches!(
                                        entry.status,
                                        dutchman::sync::ScanStatus::Current
                                    ) =>
                                {
                                    "Up to date".to_owned()
                                }
                                Some(entry) => {
                                    let context = dutchman::sync::Context {
                                        program: std::env::current_exe().ok(),
                                        limits: dutchman::worker::Limits::default(),
                                        no_verify: false,
                                        solidcraft: None,
                                    };
                                    match dutchman::sync::update(&entry, &context, None, &|_| {}) {
                                        Ok(_) => "Up to date".into(),
                                        Err((why, _)) => why,
                                    }
                                }
                                None => design.message,
                            };
                            let _ = send.send(message);
                        });
                    }
                }
                if ui.button("Convert again with other options").clicked() {
                    action = Some(Action::Options);
                }
            }
            if ui.button("Report a problem").clicked() {
                action = Some(Action::Report);
            }
            ui.separator();
            if ui.button("Close").clicked() {
                action = Some(Action::Close);
            }
        });
        if modal.is_top_modal && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = Some(Action::Close);
        }
        action
    }
}

/// Read only the bounded link sidecar and source metadata; never inspect native bytes.
fn evidence(
    entry: &dutchman::sync::Entry,
    format: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(&entry.record).ok()?;
    let mut bytes = Vec::new();
    file.take((1 << 20) + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 1 << 20 {
        return None;
    }
    let record: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let converted = record.get("converted_at")?.as_str()?;
    let saved = std::fs::metadata(&entry.source).ok()?.modified().ok()?;
    evidence_with(
        entry.status == dutchman::sync::ScanStatus::Changed,
        saved,
        converted,
        format,
    )
}

/// Formatter seam keeps tests independent of the machine's clock and timezone.
pub fn evidence_with(
    changed: bool,
    saved: std::time::SystemTime,
    converted: &str,
    format: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let converted = format(converted)?;
    if changed {
        let seconds = saved.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some(format!(
            "Source saved {} · design converted {converted}",
            format(&format!("@{seconds}"))?
        ))
    } else {
        Some(format!("Converted {converted}"))
    }
}

// Use the operating system's timezone database (including historical daylight saving).
fn local_time(value: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    let output = {
        // Values come from a sidecar: pass as an environment value, never as script code.
        let mut command = std::process::Command::new("powershell.exe");
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command.env("DUTCHMAN_DATE", value).args(["-NoProfile", "-Command", "$v=$env:DUTCHMAN_DATE; if ($v.StartsWith('@')) { $d=[DateTimeOffset]::FromUnixTimeSeconds([long]$v.Substring(1)) } else { $d=[DateTimeOffset]::Parse($v) }; $d.LocalDateTime.ToString('MMM d HH:mm', [Globalization.CultureInfo]::InvariantCulture)"]);
        command.output().ok()?
    };
    #[cfg(target_os = "macos")]
    let output = {
        let mut command = std::process::Command::new("date");
        command.env("LC_ALL", "C");
        if let Some(seconds) = value.strip_prefix('@') {
            command.args(["-r", seconds]);
        } else {
            command.args([
                "-j",
                "-f",
                "%Y-%m-%dT%H:%M:%S%z",
                &value.replace('Z', "+0000"),
            ]);
        }
        command.arg("+%b %e %H:%M").output().ok()?
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let output = std::process::Command::new("date")
        .env("LC_ALL", "C")
        .args(["-d", value, "+%b %-d %H:%M"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8(output.stdout)
            .ok()?
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Prepare a local attachment for the existing private report step; sends nothing.
pub fn report_bundle(
    design: &std::path::Path,
    source: Option<&std::path::Path>,
) -> Result<(tempfile::TempDir, PathBuf), String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = folder.path().join("design-and-source.zip");
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    for (name, input) in [("design", Some(design)), ("source", source)] {
        if let Some(input) = input {
            let mut file = std::fs::File::open(input)
                .map_err(|e| format!("Cannot attach {}: {e}", input.display()))?;
            if file.metadata().map_err(|e| e.to_string())?.len() > dutchman_core::MAX_INPUT_BYTES {
                return Err(
                    "The report attachment is too large. Share a smaller reproduction privately."
                        .into(),
                );
            }
            let suffix = input.extension().unwrap_or_default().to_string_lossy();
            zip.start_file(
                format!("{name}.{suffix}"),
                zip::write::SimpleFileOptions::default(),
            )
            .map_err(|e| e.to_string())?;
            std::io::copy(&mut file, &mut zip).map_err(|e| e.to_string())?;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok((folder, path))
}

/// Restore the recorded choices, bounding the amount read from the sidecar.
pub fn original_options(entry: &dutchman::sync::Entry) -> Result<dutchman::ConvertOptions, String> {
    use std::io::Read;
    let folder = entry
        .record
        .parent()
        .ok_or("The link record has no folder. Convert the source again to create a new record.")?;
    let file = std::fs::File::open(&entry.record).map_err(|e| {
        format!(
            "Cannot read the link record: {e}. Convert the source again to create a new record."
        )
    })?;
    let mut bytes = Vec::new();
    file.take((1 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 1 << 20 {
        return Err(
            "The link record is too large. Convert the source again to create a new record.".into(),
        );
    }
    let record = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "Cannot read the link record: {e}. Convert the source again to create a new record."
        )
    })?;
    dutchman::link::options_from_record(&record, folder)
}
