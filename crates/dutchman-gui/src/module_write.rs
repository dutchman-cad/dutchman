//! "Write this design for another program": the button that has an installed module write the
//! design that is picked in Dutchman as a file of that module's program.
//!
//! The steps are the ones `dutchman module write` takes (`dutchman::modules::write_with`), and
//! what the window says at the end is what that command prints:
//!
//! - Nothing of a module is started before the person presses the button. What is offered comes
//!   from the record of what we installed (the extensions the list said the module writes), read
//!   without starting any program. With no such module, nothing at all is drawn.
//! - The button opens a save window. A file that is already there is replaced only after the
//!   person said yes to that question, and the write itself still refuses to replace one it was
//!   not told to.
//! - The work runs on a background thread. The window shows how long it has taken and a Cancel
//!   button that stops the module and keeps nothing.
//! - The result says what became of each step. A module that failed, or a file that could not be
//!   put in place, is never reported as written. Whatever a module said is shown with control
//!   characters removed and cut short.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dutchman::module_list;
use dutchman::modules::{self, Chosen};
use dutchman_core::module_host::{Kept, Outcome, WriteLimits, Written, WRITE_CANCELED};
use dutchman_core::{Format, Severity};
use eframe::egui;

use crate::i18n::{self, Locale, Text};
use crate::modules_panel::{live, tidy};
use crate::theme;

/// The most characters of a design's, module's, or step's name the window shows.
const MAX_NAME: usize = 80;
/// The most unmapped steps and notes listed, as the command line lists.
const LISTED: usize = 20;

// ---------------------------------------------------------------------------------------------
// What the work needs from outside

/// A module we installed that writes files, as the record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Writer {
    pub(crate) name: String,
    /// The extensions it writes, without the dot.
    pub(crate) writes: Vec<String>,
}

/// What the record of what is installed says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    pub(crate) writers: Vec<Writer>,
    /// Modules of ours whose record does not say what they write (made before it was kept).
    pub(crate) unknown: Vec<String>,
}

/// What the save window is asked for.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    design: PathBuf,
    writes: Vec<String>,
    module: String,
    title: String,
}

/// One write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) design: PathBuf,
    pub(crate) module: String,
    pub(crate) output: PathBuf,
    /// The person said that a file there may be replaced.
    pub(crate) replace: bool,
}

/// A file the module wrote, and what it reported.
#[derive(Clone, Debug)]
pub(crate) struct Wrote {
    /// The module's name for people.
    pub(crate) module: String,
    pub(crate) output: PathBuf,
    pub(crate) written: Written,
}

/// How a program's record changed, to notice a module that was installed or removed meanwhile.
type Stamp = (std::time::SystemTime, u64);

/// The record of what is installed, the save window, and the write itself. Tests give their
/// own; [`Env::live`] is the real one.
pub(crate) struct Env {
    folder: Option<PathBuf>,
    scan: Arc<dyn Fn(&Path) -> Scan + Send + Sync>,
    stamp: Arc<dyn Fn(&Path) -> Option<Stamp> + Send + Sync>,
    pick: Arc<dyn Fn(&Ask) -> Option<PathBuf> + Send + Sync>,
    write: Arc<dyn Fn(&Job, &Arc<AtomicBool>) -> Result<Wrote, String> + Send + Sync>,
}

/// The modules we installed, unchanged since, that the record says write files. Starts nothing.
fn live_scan(folder: &Path) -> Scan {
    let ours = module_list::ours(folder);
    let mut scan = Scan::default();
    for seen in module_list::found_in(folder) {
        match seen.writes {
            Some(writes) if !writes.is_empty() => scan.writers.push(Writer {
                name: seen.name,
                writes,
            }),
            Some(_) => {}
            None if ours.contains(&seen.name) => scan.unknown.push(seen.name),
            None => {}
        }
    }
    scan.writers.sort_by(|a, b| a.name.cmp(&b.name));
    scan.unknown.sort();
    scan
}

fn live_stamp(folder: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(folder.join(module_list::INSTALLED_FILE)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn live_pick(ask: &Ask) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(ask.title.as_str());
    if let Some(folder) = ask.design.parent().filter(|p| !p.as_os_str().is_empty()) {
        dialog = dialog.set_directory(folder);
    }
    if let (Some(stem), Some(first)) = (ask.design.file_stem(), ask.writes.first()) {
        dialog = dialog.set_file_name(format!("{}.{first}", stem.to_string_lossy()));
    }
    dialog = dialog.add_filter(ask.module.as_str(), ask.writes.as_slice());
    pollster::block_on(dialog.save_file()).map(|file| file.path().to_path_buf())
}

/// The write, as the command line does it, with the program that was recorded: the person's
/// press is the first time it is started.
fn live_write(folder: Option<&Path>, job: &Job, cancel: &Arc<AtomicBool>) -> Result<Wrote, String> {
    let folder = folder.ok_or("there is no folder for modules on this computer")?;
    // It may have been replaced since the window looked: only the program we installed is run.
    let verify = || {
        if module_list::ours(folder).contains(&job.module) {
            Ok(())
        } else {
            Err(format!(
                "the {} module changed since we installed it, so we did not start it",
                job.module
            ))
        }
    };
    verify()?;
    let program = folder.join(module_list::program_file(&job.module));
    let limits = WriteLimits {
        cancel: Some(Arc::clone(cancel)),
        ..WriteLimits::default()
    };
    let mut chosen = Chosen::default();
    let written = modules::write_program(
        &job.design,
        &program,
        Some(job.output.as_path()),
        job.replace,
        &mut chosen,
        &limits,
        &verify,
    )?;
    let module = chosen
        .module
        .map(|info| info.display_name.unwrap_or(info.name))
        .unwrap_or_else(|| job.module.clone());
    Ok(Wrote {
        module,
        output: job.output.clone(),
        written,
    })
}

impl Env {
    /// The real record, save window, and modules. Reads nothing yet.
    fn live() -> Self {
        // Tests and screenshots never look at the modules of the computer they run on.
        #[cfg(any(test, feature = "test-support"))]
        let folder = None;
        #[cfg(not(any(test, feature = "test-support")))]
        let folder = dutchman_launcher::modules_folder();
        let write_folder = folder.clone();
        Self {
            folder,
            scan: Arc::new(live_scan),
            stamp: Arc::new(live_stamp),
            pick: Arc::new(live_pick),
            write: Arc::new(move |job, cancel| live_write(write_folder.as_deref(), job, cancel)),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The state

/// What the person chose, kept while the save window and the question are up.
#[derive(Clone, Debug)]
struct Plan {
    design: PathBuf,
    module: String,
    writes: Vec<String>,
}

/// Where the chosen file stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Free,
    Taken,
    /// It is the design itself.
    TheDesign,
}

/// How a write ended.
#[derive(Clone, Debug)]
enum Ended {
    Wrote(Box<Wrote>),
    Failed { output: PathBuf, detail: String },
    Canceled(PathBuf),
    TheDesign,
    Stopped,
}

enum Stage {
    Idle,
    /// The save window is open.
    Picking(Plan),
    /// The file is there. Nothing is written until the person says so.
    Asking(Plan, PathBuf),
    Writing {
        module: String,
        output: PathBuf,
        started: Instant,
        cancel: Arc<AtomicBool>,
        canceling: bool,
    },
    Result(Ended),
}

enum Done {
    Scanned(Scan),
    Picked(Option<(PathBuf, Place)>),
    Written(Result<Wrote, String>),
    /// The work stopped without an answer.
    Stopped,
}

pub(crate) struct Panel {
    env: Arc<Env>,
    /// The modules that write, once looked for.
    writers: Option<Vec<Writer>>,
    /// Modules of ours that may write, but the record does not say.
    unknown: Vec<String>,
    scanning: bool,
    stamp: Option<Stamp>,
    design: Option<PathBuf>,
    module: Option<String>,
    stage: Stage,
    focus_pending: bool,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

impl Drop for Panel {
    /// Closing the app while the module works stops it, and waits a moment for that, so it is
    /// not left running with nobody to keep or throw away what it writes.
    fn drop(&mut self) {
        let Stage::Writing { cancel, .. } = &self.stage else {
            return;
        };
        cancel.store(true, Ordering::Relaxed);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Ok(Done::Written(_) | Done::Stopped) =
                self.receiver.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self::new(Env::live())
    }
}

/// A design that `module write` can read: one file in a format that holds geometry. Folders,
/// ZIPs, links, drawings, and boards that need a module are not offered.
pub(crate) fn writable_design(path: &Path) -> bool {
    Format::from_path(path).is_some_and(|format| {
        format.reads_geometry() && !format.is_drawing() && !format.needs_module()
    }) && path.is_file()
}

/// `path`, with the first extension the module writes when the person typed none.
fn with_extension(path: PathBuf, writes: &[String]) -> PathBuf {
    match writes.first() {
        Some(first) if path.extension().is_none() => path.with_extension(first),
        _ => path,
    }
}

fn short(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

fn file_name(path: &Path) -> String {
    short(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}

impl Panel {
    pub(crate) fn new(env: Env) -> Self {
        let (sender, receiver) = channel();
        Self {
            env: Arc::new(env),
            writers: None,
            unknown: Vec::new(),
            scanning: false,
            stamp: None,
            design: None,
            module: None,
            stage: Stage::Idle,
            focus_pending: false,
            sender,
            receiver,
        }
    }

    /// Something is running.
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.scanning || matches!(self.stage, Stage::Picking(_) | Stage::Writing { .. })
    }

    /// Looks at the record of what is installed, on a background thread, the first time and
    /// whenever the record changed. Starts no module.
    fn tick(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.env.folder.clone() else {
            self.writers.get_or_insert_with(Vec::new);
            return;
        };
        let stamp = (self.env.stamp)(&folder);
        if self.scanning || (self.writers.is_some() && stamp == self.stamp) {
            return;
        }
        self.scanning = true;
        self.stamp = stamp;
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (env.scan)(&folder)))
                    .unwrap_or_default();
            sender.send(Done::Scanned(found)).ok();
            ctx.request_repaint();
        });
    }

    /// Takes in what finished work sent back.
    pub(crate) fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.receiver.try_recv() {
            self.apply(done, ctx);
        }
    }

    fn apply(&mut self, done: Done, ctx: &egui::Context) {
        match done {
            Done::Scanned(found) => {
                self.scanning = false;
                self.writers = Some(found.writers);
                self.unknown = found.unknown;
            }
            Done::Picked(chosen) => {
                if !matches!(self.stage, Stage::Picking(_)) {
                    return;
                }
                let Stage::Picking(plan) = std::mem::replace(&mut self.stage, Stage::Idle) else {
                    return;
                };
                match chosen {
                    None => {}
                    Some((_, Place::TheDesign)) => self.stage = Stage::Result(Ended::TheDesign),
                    Some((output, Place::Taken)) => {
                        self.focus_pending = true;
                        self.stage = Stage::Asking(plan, output);
                    }
                    Some((output, Place::Free)) => self.start(plan, output, false, ctx),
                }
            }
            Done::Written(result) => {
                if !matches!(self.stage, Stage::Writing { .. }) {
                    return;
                }
                let Stage::Writing { output, .. } = std::mem::replace(&mut self.stage, Stage::Idle)
                else {
                    return;
                };
                // What the write returned is what happened, whatever was pressed meanwhile.
                self.stage = Stage::Result(match result {
                    Ok(wrote) => Ended::Wrote(Box::new(wrote)),
                    Err(message) if message == WRITE_CANCELED => Ended::Canceled(output),
                    Err(detail) => Ended::Failed { output, detail },
                });
            }
            Done::Stopped => {
                if matches!(self.stage, Stage::Picking(_) | Stage::Writing { .. }) {
                    self.stage = Stage::Result(Ended::Stopped);
                }
            }
        }
    }

    /// Opens the save window for `design` and the module `module`. Does nothing while a write is
    /// under way, or when the module is not one that writes.
    pub(crate) fn begin(
        &mut self,
        design: PathBuf,
        module: &str,
        title: String,
        ctx: &egui::Context,
    ) -> bool {
        if !matches!(self.stage, Stage::Idle | Stage::Result(_)) {
            return false;
        }
        let Some(writer) = self
            .writers
            .iter()
            .flatten()
            .find(|writer| writer.name == module)
            .cloned()
        else {
            return false;
        };
        let ask = Ask {
            design: design.clone(),
            writes: writer.writes.clone(),
            module: writer.name.clone(),
            title,
        };
        self.stage = Stage::Picking(Plan {
            design: design.clone(),
            module: writer.name,
            writes: writer.writes.clone(),
        });
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let chosen = (env.pick)(&ask)?;
                let output = with_extension(chosen, &writer.writes);
                let place = if dutchman_core::safe_output::same_file(&design, &output) {
                    Place::TheDesign
                } else if dutchman_core::safe_output::present(&output) {
                    Place::Taken
                } else {
                    Place::Free
                };
                Some((output, place))
            }))
            .map_or(Done::Stopped, Done::Picked);
            sender.send(done).ok();
            ctx.request_repaint();
        });
        true
    }

    /// The answer to "replace it?".
    pub(crate) fn answer(&mut self, replace: bool, ctx: &egui::Context) {
        if !matches!(self.stage, Stage::Asking(..)) {
            return;
        }
        let Stage::Asking(plan, output) = std::mem::replace(&mut self.stage, Stage::Idle) else {
            return;
        };
        if replace {
            self.start(plan, output, true, ctx);
        }
    }

    /// Asks the module to stop. What it was writing is not kept.
    pub(crate) fn cancel(&mut self) {
        if let Stage::Writing {
            cancel, canceling, ..
        } = &mut self.stage
        {
            cancel.store(true, Ordering::Relaxed);
            *canceling = true;
        }
    }

    fn start(&mut self, plan: Plan, output: PathBuf, replace: bool, ctx: &egui::Context) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.stage = Stage::Writing {
            module: plan.module.clone(),
            output: output.clone(),
            started: Instant::now(),
            cancel: Arc::clone(&cancel),
            canceling: false,
        };
        let job = Job {
            design: plan.design,
            module: plan.module,
            output,
            replace,
        };
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (env.write)(&job, &cancel)
            }))
            .map_or(Done::Stopped, Done::Written);
            sender.send(done).ok();
            ctx.request_repaint();
        });
    }

    // -----------------------------------------------------------------------------------------
    // Drawing

    /// The card for `designs`, the designs picked in the window. Draws nothing when no module
    /// that writes is installed (or none of the designs can be handed to one), unless a write
    /// is under way or has just ended.
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, locale: Locale, designs: &[PathBuf]) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let candidates: Vec<&Path> = designs
            .iter()
            .map(PathBuf::as_path)
            .filter(|path| writable_design(path))
            .collect();
        let idle = matches!(self.stage, Stage::Idle);
        if !candidates.is_empty() || !idle {
            self.tick(&ctx);
        }
        let writers = self.writers.clone().unwrap_or_default();
        let can_choose = !candidates.is_empty() && !writers.is_empty();
        if !can_choose && idle {
            // A module whose record does not say what it writes: say so quietly, once.
            if !candidates.is_empty() && !self.unknown.is_empty() {
                let list = self
                    .unknown
                    .iter()
                    .map(|name| short(name))
                    .collect::<Vec<_>>()
                    .join(", ");
                ui.add_space(theme::SPACE_2);
                ui.weak(i18n::format(
                    locale,
                    Text::ModuleWriteUnknown,
                    &[("list", &list)],
                ));
            }
            return;
        }
        let design = self
            .design
            .clone()
            .filter(|chosen| candidates.contains(&chosen.as_path()))
            .or_else(|| candidates.first().map(|path| path.to_path_buf()));
        let module = self
            .module
            .clone()
            .filter(|chosen| writers.iter().any(|writer| writer.name == *chosen))
            .or_else(|| writers.first().map(|writer| writer.name.clone()));
        let free = matches!(self.stage, Stage::Idle | Stage::Result(_));
        let mut pressed = false;
        let mut close = false;
        let mut stop = false;
        let (mut design_now, mut module_now) = (design.clone(), module.clone());
        ui.add_space(theme::SPACE_2);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            if can_choose {
                ui.strong(i18n::text(locale, Text::ModuleWriteHeading));
                ui.label(i18n::text(locale, Text::ModuleWriteExplain));
                ui.add_enabled_ui(free, |ui| {
                    if let Some(chosen) = &mut design_now {
                        let names: Vec<(PathBuf, String)> = candidates
                            .iter()
                            .map(|path| (path.to_path_buf(), file_name(path)))
                            .collect();
                        choice(
                            ui,
                            locale,
                            Text::ModuleWriteDesignLabel,
                            "module-write-design",
                            chosen,
                            &names,
                        );
                    }
                    if let Some(chosen) = &mut module_now {
                        let names: Vec<(String, String)> = writers
                            .iter()
                            .map(|writer| {
                                let list = writer
                                    .writes
                                    .iter()
                                    .map(|ext| format!(".{ext}"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let text = i18n::format(
                                    locale,
                                    Text::ModuleWriteOption,
                                    &[("name", &short(&writer.name)), ("list", &list)],
                                );
                                (writer.name.clone(), text)
                            })
                            .collect();
                        choice(
                            ui,
                            locale,
                            Text::ModuleWriteModuleLabel,
                            "module-write-module",
                            chosen,
                            &names,
                        );
                    }
                });
                if let (Some(design), Some(module)) = (&design_now, &module_now) {
                    pressed = write_button(ui, locale, design, module, free);
                }
            }
            match &self.stage {
                Stage::Picking(_) => {
                    live(ui.label(i18n::text(locale, Text::ModuleWriteChoosing)));
                }
                Stage::Writing {
                    module,
                    output,
                    started,
                    canceling,
                    ..
                } => {
                    stop = working_ui(ui, locale, module, output, started.elapsed(), *canceling);
                }
                Stage::Result(ended) => {
                    close = ended_ui(ui, locale, ended);
                }
                Stage::Idle | Stage::Asking(..) => {}
            }
        });
        self.design = design_now.clone();
        self.module = module_now.clone();
        if let Stage::Asking(_, output) = &self.stage {
            let answer = ask_ui(
                &ctx,
                locale,
                output,
                std::mem::take(&mut self.focus_pending),
            );
            if let Some(replace) = answer {
                self.answer(replace, &ctx);
            }
        }
        if pressed {
            if let (Some(design), Some(module)) = (design_now, module_now) {
                let title = i18n::format(
                    locale,
                    Text::ModuleWriteDialogTitle,
                    &[("design", &file_name(&design))],
                );
                self.begin(design, &module, title, &ctx);
            }
        }
        if stop {
            self.cancel();
        }
        if close {
            self.stage = Stage::Idle;
        }
    }
}

/// A row with a label and a drop-down of `items` (value, text). Changes `chosen`.
fn choice<T: Clone + PartialEq>(
    ui: &mut egui::Ui,
    locale: Locale,
    label: Text,
    id: &str,
    chosen: &mut T,
    items: &[(T, String)],
) {
    let words = i18n::text(locale, label);
    let current = items
        .iter()
        .find(|(value, _)| value == chosen)
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    theme::control_row(ui, |ui| {
        ui.label(words);
        let combo = egui::ComboBox::from_id_salt(id)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (value, text) in items {
                    ui.selectable_value(chosen, value.clone(), text.as_str());
                }
            });
        combo
            .response
            .ctx
            .accesskit_node_builder(combo.response.id, |node| {
                node.set_label(words);
            });
    });
}

fn write_button(
    ui: &mut egui::Ui,
    locale: Locale,
    design: &Path,
    module: &str,
    free: bool,
) -> bool {
    let words = i18n::format(
        locale,
        Text::ModuleWriteButtonAccessible,
        &[("design", &file_name(design)), ("name", &short(module))],
    );
    let label = i18n::format(locale, Text::ModuleWriteButton, &[("name", &short(module))]);
    let response = ui.add_enabled(free, egui::Button::new(label));
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words.clone()));
    if free {
        response.on_hover_text(words).clicked()
    } else {
        response
            .on_disabled_hover_text(i18n::text(locale, Text::ModulesWaitBusy))
            .clicked()
    }
}

/// The line while the module works, and its Cancel button. Returns true when Cancel is pressed.
fn working_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    module: &str,
    output: &Path,
    elapsed: Duration,
    canceling: bool,
) -> bool {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let path = tidy(&output.display().to_string());
    let mut stop = false;
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        // Not a live region: the seconds change all the time and a reader would say each one.
        ui.label(i18n::format(
            locale,
            Text::ModuleWriteWorking,
            &[
                ("path", &path),
                ("name", &short(module)),
                ("seconds", &elapsed.as_secs().to_string()),
            ],
        ));
    });
    if canceling {
        live(ui.label(i18n::text(locale, Text::ModuleWriteStopping)));
    } else {
        let response = ui.button(i18n::text(locale, Text::ModuleWriteCancel));
        let words = i18n::format(
            locale,
            Text::ModuleWriteCancelAccessible,
            &[("path", &path)],
        );
        response
            .ctx
            .accesskit_node_builder(response.id, |node| node.set_label(words));
        stop = response.clicked();
    }
    stop
}

/// What became of the write, as `dutchman module write` says it. Returns true when Close is
/// pressed.
fn ended_ui(ui: &mut egui::Ui, locale: Locale, ended: &Ended) -> bool {
    let danger = theme::palette(ui).danger;
    let t = |text: Text| i18n::text(locale, text);
    match ended {
        Ended::Wrote(wrote) => wrote_ui(ui, locale, wrote),
        Ended::Failed { output, detail } => {
            live(
                ui.label(
                    egui::RichText::new(i18n::format(
                        locale,
                        Text::ModuleWriteFailed,
                        &[
                            ("path", &tidy(&output.display().to_string())),
                            ("detail", &tidy(detail)),
                        ],
                    ))
                    .color(danger),
                ),
            );
        }
        Ended::Canceled(output) => {
            live(ui.label(i18n::format(
                locale,
                Text::ModuleWriteCanceled,
                &[("path", &tidy(&output.display().to_string()))],
            )));
        }
        Ended::TheDesign => {
            live(ui.label(egui::RichText::new(t(Text::ModuleWriteTheDesign)).color(danger)));
        }
        Ended::Stopped => {
            live(ui.label(egui::RichText::new(t(Text::ModuleWriteStopped)).color(danger)));
        }
    }
    let close = ui.button(t(Text::ModuleWriteClose));
    close.ctx.accesskit_node_builder(close.id, |node| {
        node.set_label(t(Text::ModuleWriteCloseAccessible))
    });
    close.clicked()
}

/// The words for how a step ended.
fn step_text(locale: Locale, outcome: Outcome, label: &str) -> Option<String> {
    let text = match outcome {
        Outcome::Mapped => return None,
        Outcome::Frozen => Text::ModuleWriteStepFrozen,
        Outcome::Dropped => Text::ModuleWriteStepDropped,
        Outcome::NotReported => Text::ModuleWriteStepUnreported,
    };
    Some(i18n::format(locale, text, &[("step", label)]))
}

fn severity_text(locale: Locale, severity: Severity) -> &'static str {
    i18n::text(
        locale,
        match severity {
            Severity::Info => Text::ResultInfo,
            Severity::Degraded => Text::ResultDegraded,
            Severity::Dropped => Text::ResultDropped,
        },
    )
}

fn more_text(locale: Locale, count: usize) -> String {
    i18n::format(
        locale,
        Text::ModuleWriteMore,
        &[("count", &count.to_string())],
    )
}

/// The lines of a write that worked: the file, the counts, the history, the steps that are not
/// mapped, and the notes. The same facts, in the same order, as the command prints.
fn wrote_lines(locale: Locale, wrote: &Wrote) -> Vec<String> {
    let written = &wrote.written;
    let [mapped, frozen, dropped, unreported] = modules::counts(written);
    let mut lines = vec![
        i18n::format(
            locale,
            Text::ModuleWriteWrote,
            &[
                ("path", &tidy(&wrote.output.display().to_string())),
                ("name", &short(&wrote.module)),
            ],
        ),
        i18n::format(
            locale,
            Text::ModuleWriteCounts,
            &[
                ("total", &written.steps.len().to_string()),
                ("mapped", &mapped.to_string()),
                ("frozen", &frozen.to_string()),
                ("dropped", &dropped.to_string()),
                ("unreported", &unreported.to_string()),
            ],
        ),
        i18n::text(
            locale,
            match written.history {
                Kept::All => Text::ModuleWriteHistoryAll,
                Kept::Partly => Text::ModuleWriteHistoryPartly,
                Kept::Nothing => Text::ModuleWriteHistoryNone,
            },
        )
        .to_owned(),
    ];
    let unmapped: Vec<_> = written
        .steps
        .iter()
        .filter(|step| step.outcome != Outcome::Mapped)
        .collect();
    if !unmapped.is_empty() {
        lines.push(i18n::text(locale, Text::ModuleWriteUnmapped).to_owned());
    }
    for step in unmapped.iter().take(LISTED) {
        let label = step
            .name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(&step.id);
        let Some(line) = step_text(locale, step.outcome, &short(label)) else {
            continue;
        };
        lines.push(match &step.reason {
            Some(reason) => i18n::format(
                locale,
                Text::ModuleWriteStepReason,
                &[("line", &line), ("reason", &tidy(reason))],
            ),
            None => line,
        });
    }
    if unmapped.len() > LISTED {
        lines.push(more_text(locale, unmapped.len() - LISTED));
    }
    if !written.notes.is_empty() {
        lines.push(i18n::text(locale, Text::ModuleWriteNotes).to_owned());
    }
    for note in written.notes.iter().take(LISTED) {
        lines.push(i18n::format(
            locale,
            Text::ModuleWriteNoteLine,
            &[
                ("severity", severity_text(locale, note.severity)),
                ("message", &tidy(&note.message)),
            ],
        ));
    }
    if written.notes.len() > LISTED {
        lines.push(more_text(locale, written.notes.len() - LISTED));
    }
    lines
}

fn wrote_ui(ui: &mut egui::Ui, locale: Locale, wrote: &Wrote) {
    for (index, line) in wrote_lines(locale, wrote).into_iter().enumerate() {
        if index == 0 {
            live(ui.label(egui::RichText::new(line).strong()));
        } else {
            ui.label(line);
        }
    }
}

/// The question before a file is replaced. Returns the answer. "Keep it" has the focus.
fn ask_ui(ctx: &egui::Context, locale: Locale, output: &Path, focus: bool) -> Option<bool> {
    let path = tidy(&output.display().to_string());
    let title = i18n::format(locale, Text::ModuleWriteAskTitle, &[("path", &path)]);
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("module-write-replace")).show(ctx, |ui| {
        ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0).max(200.0));
        ui.heading(title.as_str());
        ui.add_space(4.0);
        ui.label(i18n::text(locale, Text::ModuleWriteAskBody));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let keep = ui.button(i18n::text(locale, Text::ModuleWriteKeep));
            let words = i18n::format(locale, Text::ModuleWriteKeepAccessible, &[("path", &path)]);
            keep.ctx
                .accesskit_node_builder(keep.id, |node| node.set_label(words));
            if focus {
                keep.request_focus();
            }
            if keep.clicked() {
                answer = Some(false);
            }
            let replace = ui.button(i18n::text(locale, Text::ModuleWriteReplace));
            let words = i18n::format(
                locale,
                Text::ModuleWriteReplaceAccessible,
                &[("path", &path)],
            );
            replace
                .ctx
                .accesskit_node_builder(replace.id, |node| node.set_label(words));
            if replace.clicked() {
                answer = Some(true);
            }
        });
    });
    modal
        .response
        .ctx
        .accesskit_node_builder(modal.response.id, |node| {
            node.set_role(egui::accesskit::Role::Dialog);
            node.set_label(title.clone());
        });
    if modal.should_close() {
        answer = Some(false);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use dutchman_core::module_host::{Note, StepOutcome};
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    /// What the fake saw and what it should do.
    struct Fake {
        folder: PathBuf,
        writers: Mutex<Vec<Writer>>,
        unknown: Mutex<Vec<String>>,
        stamp: AtomicUsize,
        scans: AtomicUsize,
        picks: AtomicUsize,
        writes: Mutex<Vec<Job>>,
        /// The path the person chooses in the save window; none means the window is closed.
        chosen: Mutex<Option<PathBuf>>,
        /// What a write returns. None: wait for the cancel and report it.
        result: Mutex<Option<Result<Wrote, String>>>,
    }

    impl Fake {
        fn calls(&self) -> usize {
            self.scans.load(Ordering::SeqCst)
                + self.picks.load(Ordering::SeqCst)
                + self.writes.lock().unwrap().len()
        }
    }

    fn writer() -> Writer {
        Writer {
            name: "workpiece".into(),
            writes: vec!["wpc".into()],
        }
    }

    fn wrote(output: &Path, steps: Vec<StepOutcome>, notes: Vec<Note>, history: Kept) -> Wrote {
        Wrote {
            module: "Workpiece".into(),
            output: output.to_path_buf(),
            written: Written {
                steps,
                notes,
                history,
            },
        }
    }

    fn step(id: &str, outcome: Outcome, reason: Option<&str>) -> StepOutcome {
        StepOutcome {
            id: id.into(),
            name: Some(format!("Step {id}")),
            outcome,
            reason: reason.map(str::to_owned),
        }
    }

    struct Rig {
        dir: tempfile::TempDir,
        fake: Arc<Fake>,
        design: PathBuf,
    }

    fn rig(writers: Vec<Writer>) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        // A design the app reads: any file named for a format that holds geometry.
        let design = dir.path().join("part.step");
        std::fs::write(&design, "ISO-10303-21;").unwrap();
        let fake = Arc::new(Fake {
            folder: dir.path().join("modules"),
            writers: Mutex::new(writers),
            unknown: Mutex::new(Vec::new()),
            stamp: AtomicUsize::new(1),
            scans: AtomicUsize::new(0),
            picks: AtomicUsize::new(0),
            writes: Mutex::new(Vec::new()),
            chosen: Mutex::new(None),
            result: Mutex::new(None),
        });
        Rig { dir, fake, design }
    }

    impl Rig {
        fn env(&self) -> Env {
            let (scan, stamp, pick, write) = (
                self.fake.clone(),
                self.fake.clone(),
                self.fake.clone(),
                self.fake.clone(),
            );
            Env {
                folder: Some(self.fake.folder.clone()),
                scan: Arc::new(move |_| {
                    scan.scans.fetch_add(1, Ordering::SeqCst);
                    Scan {
                        writers: scan.writers.lock().unwrap().clone(),
                        unknown: scan.unknown.lock().unwrap().clone(),
                    }
                }),
                stamp: Arc::new(move |_| {
                    let n = stamp.stamp.load(Ordering::SeqCst) as u64;
                    Some((std::time::SystemTime::UNIX_EPOCH, n))
                }),
                pick: Arc::new(move |_| {
                    pick.picks.fetch_add(1, Ordering::SeqCst);
                    pick.chosen.lock().unwrap().clone()
                }),
                write: Arc::new(move |job, cancel| {
                    write.writes.lock().unwrap().push(job.clone());
                    let ready = write.result.lock().unwrap().take();
                    match ready {
                        Some(result) => result,
                        None => {
                            // A canceled write ends at once; only a hung test waits this long.
                            let until = Instant::now() + Duration::from_secs(120);
                            while Instant::now() < until {
                                if cancel.load(Ordering::Relaxed) {
                                    return Err(WRITE_CANCELED.to_owned());
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err("the test never canceled".to_owned())
                        }
                    }
                }),
            }
        }

        fn panel(&self) -> Panel {
            Panel::new(self.env())
        }

        fn designs(&self) -> Vec<PathBuf> {
            vec![self.design.clone()]
        }

        fn out(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }
    }

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    /// Waits for the background work to finish and takes in its answer.
    fn settle(panel: &mut Panel) {
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            panel.receive(&ctx());
            if !panel.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the background work did not finish");
    }

    /// Draws the card once and settles what that started.
    fn look(panel: &mut Panel, designs: &[PathBuf]) {
        let context = ctx();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| panel.ui(ui, Locale::En, designs));
        });
        settle(panel);
    }

    fn press(panel: &mut Panel, rig: &Rig) {
        let context = ctx();
        assert!(panel.begin(rig.design.clone(), "workpiece", "Save".into(), &context));
        settle(panel);
    }

    struct Page {
        panel: Panel,
        designs: Vec<PathBuf>,
    }

    fn window(rig: &Rig, locale: Locale) -> egui_kittest::Harness<'static, Page> {
        let page = Page {
            panel: rig.panel(),
            designs: rig.designs(),
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 700.0))
            .build_state(
                move |ctx, page: &mut Page| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let Page { panel, designs } = page;
                        panel.ui(ui, locale, designs)
                    });
                },
                page,
            );
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        harness
    }

    fn button_words(name: &str) -> String {
        format!("Write part.step with the {name} module. A window opens to choose where to save the file.")
    }

    // -----------------------------------------------------------------------------------------

    #[test]
    fn with_no_writing_module_nothing_is_shown_and_nothing_is_started() {
        let rig = rig(Vec::new());
        let mut harness = window(&rig, Locale::En);
        assert!(harness
            .query_by_label(i18n::text(Locale::En, Text::ModuleWriteHeading))
            .is_none());
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_record_that_does_not_say_what_a_module_writes_gets_one_quiet_line() {
        let rig = rig(Vec::new());
        *rig.fake.unknown.lock().unwrap() = vec!["workpiece".into()];
        let mut harness = window(&rig, Locale::En);
        let line = i18n::format(
            Locale::En,
            Text::ModuleWriteUnknown,
            &[("list", "workpiece")],
        );
        harness.get_by_label(&line);
        // It offers nothing to press, and starts nothing.
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_module_is_offered_only_for_a_design_it_can_be_given() {
        let rig = rig(vec![writer()]);
        let folder = rig.out("a-folder");
        std::fs::create_dir(&folder).unwrap();
        let unknown = rig.out("notes.txt");
        std::fs::write(&unknown, "x").unwrap();
        assert!(writable_design(&rig.design));
        assert!(!writable_design(&folder));
        assert!(!writable_design(&unknown));
        assert!(!writable_design(&rig.out("missing.step")));
        // Nothing is looked at while there is no design that can be written.
        let mut panel = rig.panel();
        look(&mut panel, &[folder, unknown]);
        assert_eq!(rig.fake.calls(), 0);
    }

    #[test]
    fn the_button_is_there_but_nothing_of_a_module_starts_until_it_is_pressed() {
        let rig = rig(vec![writer()]);
        let mut harness = window(&rig, Locale::En);
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleWriteHeading));
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleWriteExplain));
        harness.get_by_label(&button_words("workpiece"));
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // Looking at the record is not starting a module, and it happens once.
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 1);
        harness.run_steps(5);
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_module_installed_while_the_window_is_open_shows_up() {
        let rig = rig(Vec::new());
        let mut harness = window(&rig, Locale::En);
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        *rig.fake.writers.lock().unwrap() = vec![writer()];
        rig.fake.stamp.fetch_add(1, Ordering::SeqCst);
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        harness.get_by_label(&button_words("workpiece"));
    }

    #[test]
    fn a_write_into_a_free_name_reports_each_step_and_cleans_what_the_module_said() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let long = "r".repeat(2000);
        *rig.fake.result.lock().unwrap() = Some(Ok(wrote(
            &output,
            vec![
                step("s1", Outcome::Mapped, None),
                step("s2", Outcome::Frozen, Some("a\u{1b}[31mred\u{7} reason")),
                step("s3", Outcome::Dropped, Some(&long)),
                step("s4", Outcome::NotReported, None),
            ],
            vec![Note {
                severity: Severity::Degraded,
                message: "careful\nnow".into(),
            }],
            Kept::Partly,
        )));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        let jobs = rig.fake.writes.lock().unwrap().clone();
        assert_eq!(
            jobs,
            [Job {
                design: rig.design.clone(),
                module: "workpiece".into(),
                output: output.clone(),
                replace: false,
            }]
        );
        let Stage::Result(Ended::Wrote(done)) = &panel.stage else {
            panic!("the write should have worked");
        };
        let lines = wrote_lines(Locale::En, done);
        assert_eq!(
            lines[0],
            format!("Wrote {} with the Workpiece module.", output.display())
        );
        assert_eq!(
            lines[1],
            "4 steps: 1 mapped, 1 frozen, 1 dropped, 1 not reported."
        );
        assert_eq!(lines[2], "History: part of it is in the file.");
        assert_eq!(lines[3], "Steps that are not mapped:");
        assert_eq!(
            lines[4],
            "Step s2: frozen (kept as imported geometry). a[31mred reason"
        );
        assert!(lines[5].starts_with("Step s3: dropped. rrr"));
        assert_eq!(lines[5].chars().count(), "Step s3: dropped. ".len() + 600);
        assert_eq!(lines[6], "Step s4: not reported");
        assert_eq!(lines[7], "Notes:");
        assert_eq!(lines[8], "Degraded: carefulnow");
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
    }

    #[test]
    fn the_steps_and_notes_listed_are_cut_off_like_the_command_line_does() {
        let steps = (0..25)
            .map(|n| step(&format!("s{n}"), Outcome::Dropped, None))
            .collect();
        let notes = (0..22)
            .map(|n| Note {
                severity: Severity::Info,
                message: format!("n{n}"),
            })
            .collect();
        let done = wrote(Path::new("/x/part.wpc"), steps, notes, Kept::Nothing);
        let lines = wrote_lines(Locale::En, &done);
        assert_eq!(lines[2], "History: none of it is in the file.");
        assert_eq!(lines.iter().filter(|l| l.contains(": dropped")).count(), 20);
        assert_eq!(lines.iter().filter(|l| *l == "and 5 more").count(), 1);
        assert_eq!(lines.iter().filter(|l| l.starts_with("Info: ")).count(), 20);
        assert_eq!(lines.iter().filter(|l| *l == "and 2 more").count(), 1);
    }

    #[test]
    fn a_name_with_no_extension_gets_the_one_the_module_writes() {
        let writes = vec!["wpc".to_owned(), "wpx".to_owned()];
        assert_eq!(
            with_extension(PathBuf::from("/a/part"), &writes),
            PathBuf::from("/a/part.wpc")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part.wpx"), &writes),
            PathBuf::from("/a/part.wpx")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part.txt"), &writes),
            PathBuf::from("/a/part.txt")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part"), &[]),
            PathBuf::from("/a/part")
        );
    }

    #[test]
    fn closing_the_save_window_writes_nothing() {
        let rig = rig(vec![writer()]);
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 1);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert!(matches!(panel.stage, Stage::Idle));
    }

    #[test]
    fn a_file_that_is_there_is_replaced_only_after_a_yes() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        std::fs::write(&output, "mine").unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        // The question is up and nothing was started.
        assert!(matches!(panel.stage, Stage::Asking(..)));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // No leaves the file alone and starts nothing.
        panel.answer(false, &ctx());
        settle(&mut panel);
        assert!(matches!(panel.stage, Stage::Idle));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "mine");
        // Yes writes with permission to replace, and only then.
        *rig.fake.result.lock().unwrap() =
            Some(Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All)));
        press(&mut panel, &rig);
        panel.answer(true, &ctx());
        settle(&mut panel);
        let jobs = rig.fake.writes.lock().unwrap().clone();
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].replace);
        assert!(matches!(panel.stage, Stage::Result(Ended::Wrote(_))));
    }

    #[test]
    fn the_question_is_a_dialog_with_keep_it_focused() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        std::fs::write(&output, "mine").unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
        let words = |text: Text| i18n::text(Locale::En, text);
        harness.get_by_label(words(Text::ModuleWriteAskBody));
        assert!(harness
            .get_by_label(&format!("Keep {} and do not write", output.display()))
            .accesskit_node()
            .is_focused());
        harness.get_by_label(&format!(
            "Replace {} with the file the module writes",
            output.display()
        ));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // Escape is a no.
        harness.key_press(egui::Key::Escape);
        harness.run_steps(4);
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "mine");
    }

    #[test]
    fn the_design_itself_is_never_the_file_to_write() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.design.clone());
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert!(matches!(panel.stage, Stage::Result(Ended::TheDesign)));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(
            std::fs::read_to_string(&rig.design).unwrap(),
            "ISO-10303-21;"
        );
    }

    #[test]
    fn a_module_that_failed_is_never_reported_as_success() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        *rig.fake.result.lock().unwrap() = Some(Err(format!(
            "the workpiece module could not write this design: bad\u{1b}[0m {}",
            "x".repeat(2000)
        )));
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
        let Stage::Result(Ended::Failed { detail, .. }) = &harness.state().panel.stage else {
            panic!("this is a failure");
        };
        assert!(detail.starts_with("the workpiece module could not write"));
        assert!(harness.query_by_label_contains("Wrote ").is_none());
        let shown = format!(
            "{} was not written. the workpiece module could not write this design: bad[0m {}",
            output.display(),
            "x".repeat(600 - "the workpiece module could not write this design: bad[0m ".len())
        );
        harness.get_by_label(&shown);
        // It can be closed, and the button is back.
        harness
            .get_by_label(i18n::text(Locale::En, Text::ModuleWriteCloseAccessible))
            .click_accesskit();
        harness.run_steps(3);
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        harness.get_by_label(&button_words("workpiece"));
    }

    #[test]
    fn cancel_stops_the_write_and_says_nothing_was_changed() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        // No result is set: the fake waits until it is canceled.
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            harness.run_steps(1);
            if matches!(harness.state().panel.stage, Stage::Writing { .. }) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(harness.state().panel.stage, Stage::Writing { .. }));
        harness
            .get_by_label(&format!("Cancel writing {}", output.display()))
            .click_accesskit();
        harness.run_steps(2);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        assert!(matches!(
            harness.state().panel.stage,
            Stage::Result(Ended::Canceled(_))
        ));
        harness.get_by_label(&format!("Canceled. {} was not changed.", output.display()));
        assert!(!output.exists());
    }

    #[test]
    fn a_cancel_that_came_too_late_does_not_hide_a_write_that_worked() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        *rig.fake.result.lock().unwrap() =
            Some(Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All)));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        panel.cancel();
        assert!(matches!(panel.stage, Stage::Result(Ended::Wrote(_))));
    }

    #[test]
    fn work_that_stops_without_an_answer_is_not_a_success() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.out("part.wpc"));
        let mut env = rig.env();
        env.write = Arc::new(|_, _| panic!("the test stopped the write"));
        let mut panel = Panel::new(env);
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert!(matches!(panel.stage, Stage::Result(Ended::Stopped)));
    }

    #[test]
    fn an_answer_or_a_result_that_comes_at_the_wrong_time_changes_nothing() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        // Nobody asked a question, so an answer is ignored, also in the middle of a write.
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        panel.answer(true, &ctx());
        assert!(matches!(panel.stage, Stage::Idle));
        press(&mut panel, &rig);
        panel.stage = Stage::Writing {
            module: "workpiece".into(),
            output: output.clone(),
            started: Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            canceling: false,
        };
        panel.answer(true, &ctx());
        assert!(matches!(panel.stage, Stage::Writing { .. }));
        // A late answer from the save window does not end a write either.
        panel.apply(Done::Picked(None), &ctx());
        assert!(matches!(panel.stage, Stage::Writing { .. }));
        let sent = Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All));
        panel.stage = Stage::Idle;
        panel.apply(Done::Written(sent), &ctx());
        assert!(matches!(panel.stage, Stage::Idle));
    }

    #[test]
    fn the_program_is_checked_against_the_record_before_it_is_started() {
        let rig = rig(vec![writer()]);
        let job = Job {
            design: rig.design.clone(),
            module: "workpiece".into(),
            output: rig.out("part.wpc"),
            replace: false,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        // No record and no program: nothing is started and nothing is made.
        let folder = rig.out("modules");
        std::fs::create_dir(&folder).unwrap();
        let err = live_write(Some(&folder), &job, &cancel).unwrap_err();
        assert!(err.contains("changed since we installed it"), "{err}");
        // A program that is there but was not recorded is not started either.
        let program = folder.join(module_list::program_file("workpiece"));
        std::fs::write(&program, "#!/bin/sh\ntouch started\n").unwrap();
        assert!(live_write(Some(&folder), &job, &cancel).is_err());
        assert!(live_write(None, &job, &cancel).is_err());
        assert!(!job.output.exists());
        assert!(!folder.join("started").exists());
        assert!(!rig.dir.path().join("started").exists());
    }

    #[test]
    fn closing_the_app_stops_a_write_that_is_under_way() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.out("part.wpc"));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        let context = ctx();
        assert!(panel.begin(rig.design.clone(), "workpiece", "Save".into(), &context));
        // The fake waits for a cancel, so this returns only because dropping asked for one.
        let until = Instant::now() + Duration::from_secs(120);
        while !matches!(panel.stage, Stage::Writing { .. }) && Instant::now() < until {
            panel.receive(&context);
            std::thread::sleep(Duration::from_millis(5));
        }
        let Stage::Writing { cancel, .. } = &panel.stage else {
            panic!("the write should be under way");
        };
        let cancel = Arc::clone(cancel);
        drop(panel);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn the_card_has_german_text() {
        let rig = rig(vec![writer()]);
        let mut harness = window(&rig, Locale::De);
        harness.get_by_label(i18n::text(Locale::De, Text::ModuleWriteHeading));
        assert_ne!(
            i18n::text(Locale::De, Text::ModuleWriteHeading),
            i18n::text(Locale::En, Text::ModuleWriteHeading)
        );
        harness.get_by_label(&i18n::format(
            Locale::De,
            Text::ModuleWriteButtonAccessible,
            &[("design", "part.step"), ("name", "workpiece")],
        ));
    }
}
