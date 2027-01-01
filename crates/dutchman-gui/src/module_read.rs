//! "Convert with an installed module": the card for a file of a type Dutchman doesn't read
//! itself, when a module the person installed is recorded to read it.
//!
//! It is `dutchman convert FILE --with MODULE` (`dutchman_core::read_with_module`) behind one
//! button:
//!
//! - Nothing of a module is started before the person presses the button. What is offered comes
//!   from the record of what we installed (the extensions the list said the module reads), and
//!   only for a program that is still the one we installed. Looking at both starts no program.
//! - A file Dutchman reads itself never gets here. A file no module reads goes back to the app
//!   ([`Panel::returned`]), which treats it as it always did.
//! - The conversion is a run of the app like any other, with its Stop, its result card, and its
//!   report. The module's program is checked against the recorded SHA-256 again right before each
//!   time it is started.
//! - The choice is not remembered: the next file, and the same file again, need another press.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dutchman::module_list;
use dutchman_core::Format;
use eframe::egui;
use serde_json::Value;

use crate::i18n::{self, Locale, Text};
use crate::module_write::{choice, file_name, live_stamp, short, GiveBack, Stamp};
use crate::modules_panel::live;
use crate::theme;

// ---------------------------------------------------------------------------------------------
// What the work needs from outside

/// A module we installed, unchanged since, that reads files, as the record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reader {
    pub(crate) name: String,
    pub(crate) version: String,
    /// Who the list said made it, when the record kept that.
    pub(crate) author: Option<String>,
    /// The path of its program.
    pub(crate) program: String,
    /// The SHA-256 of the program we installed.
    pub(crate) sha256: String,
    /// The extensions it reads, without the dot.
    pub(crate) reads: Vec<String>,
}

/// The record of what is installed. Tests give their own; [`Env::live`] is the real one.
pub(crate) struct Env {
    folder: Option<PathBuf>,
    /// The extensions the record names, whether or not the programs are still ours.
    recorded: Arc<dyn Fn(&Path) -> Vec<String> + Send + Sync>,
    scan: Arc<dyn Fn(&Path) -> Vec<Reader> + Send + Sync>,
    stamp: Arc<dyn Fn(&Path) -> Option<Stamp> + Send + Sync>,
}

/// Reads one small file, so the window can ask it for each file that is added.
fn live_recorded(folder: &Path) -> Vec<String> {
    module_list::read_records(folder)
        .into_iter()
        .filter_map(|record| record.reads)
        .flatten()
        .collect()
}

/// Hashes the installed programs, so it runs on a background thread. Starts nothing.
fn live_scan(folder: &Path) -> Vec<Reader> {
    let records = module_list::read_records(folder);
    let mut readers: Vec<Reader> = module_list::found_in(folder)
        .into_iter()
        .filter_map(|seen| {
            // `reads` is known only for a program that is still the one we installed.
            let reads = seen.reads.filter(|reads| !reads.is_empty())?;
            let record = records.iter().find(|record| record.name == seen.name)?;
            Some(Reader {
                name: seen.name,
                version: record.version.clone(),
                author: record.author.clone(),
                program: seen.path.to_str()?.to_owned(),
                sha256: record.sha256.clone(),
                reads,
            })
        })
        .collect();
    readers.sort_by(|a, b| a.name.cmp(&b.name));
    readers
}

impl Env {
    /// The real record. Reads nothing yet.
    fn live() -> Self {
        // Tests and screenshots never look at the modules of the computer they run on.
        #[cfg(any(test, feature = "test-support"))]
        let folder = None;
        #[cfg(not(any(test, feature = "test-support")))]
        let folder = dutchman_launcher::modules_folder();
        Self {
            folder,
            recorded: Arc::new(live_recorded),
            scan: Arc::new(live_scan),
            stamp: Arc::new(live_stamp),
        }
    }

    /// A record that names the extensions `recorded`, with `readers` still installed.
    #[cfg(test)]
    pub(crate) fn holding(recorded: &[&str], readers: Vec<Reader>) -> Self {
        let recorded: Vec<String> = recorded.iter().map(|ext| (*ext).to_owned()).collect();
        Self {
            folder: Some(PathBuf::from("modules")),
            recorded: Arc::new(move |_| recorded.clone()),
            scan: Arc::new(move |_| readers.clone()),
            stamp: Arc::new(|_| None),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The state

/// A file whose type Dutchman doesn't read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) path: PathBuf,
    /// It was dropped on the window, rather than added another way.
    pub(crate) dropped: bool,
}

/// One conversion with a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) file: PathBuf,
    pub(crate) reader: Reader,
}

/// What the person pressed on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pressed {
    Convert(Job),
    Cancel,
}

/// The conversion under way.
struct Reading {
    file: PathBuf,
    module: String,
    started: Instant,
}

pub(crate) struct Panel {
    env: Env,
    /// Files whose modules are still being looked for.
    waiting: Vec<Held>,
    /// Files that at least one of `readers` reads.
    files: Vec<Held>,
    /// Files no module reads after all, for the app to take back.
    unread: Vec<Held>,
    readers: Vec<Reader>,
    scanning: bool,
    stamp: Option<Stamp>,
    file: Option<PathBuf>,
    module: Option<String>,
    reading: Option<Reading>,
    canceled: Option<PathBuf>,
    /// Gives the focus back after a conversion that was started with the keyboard.
    give_back: GiveBack,
    sender: Sender<Vec<Reader>>,
    receiver: Receiver<Vec<Reader>>,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new(Env::live())
    }
}

/// Whether `path` is one file of a type Dutchman doesn't read itself: not a design, drawing,
/// board, tool library, or ZIP, and not an Office-style lock file, which a run skips.
fn unread_type(path: &Path) -> bool {
    // A SolidCraft design is not converted, but Dutchman reads it to write other programs' files.
    let design = path.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("sc") || ext.eq_ignore_ascii_case("solidcraft")
    });
    path.is_file()
        && !design
        && Format::from_path(path).is_none()
        && !dutchman::tool_library::is_library(path)
        && dutchman::batch::extension_of(path) != "zip"
        && !path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("~$"))
}

fn reads(extensions: &[String], path: &Path) -> bool {
    dutchman_core::module::name_suffix(path, extensions.iter().map(String::as_str)).is_some()
}

impl Panel {
    pub(crate) fn new(env: Env) -> Self {
        let (sender, receiver) = channel();
        Self {
            env,
            waiting: Vec::new(),
            files: Vec::new(),
            unread: Vec::new(),
            readers: Vec::new(),
            scanning: false,
            stamp: None,
            file: None,
            module: None,
            reading: None,
            canceled: None,
            give_back: GiveBack::default(),
            sender,
            receiver,
        }
    }

    /// Takes a file that was added, when Dutchman doesn't read its type and the record names a
    /// module that does. False leaves the file to the app. Starts nothing.
    pub(crate) fn take(&mut self, path: &Path, dropped: bool) -> bool {
        let Some(folder) = &self.env.folder else {
            return false;
        };
        if self.holds(path) {
            return true;
        }
        if !unread_type(path) || !reads(&(self.env.recorded)(folder), path) {
            return false;
        }
        self.waiting.push(Held {
            path: path.to_path_buf(),
            dropped,
        });
        true
    }

    /// Whether `path` is on the card, or about to be.
    pub(crate) fn holds(&self, path: &Path) -> bool {
        self.any(|held| held == path)
    }

    /// Whether `wanted` is true of a file on the card, or about to be.
    pub(crate) fn any(&self, wanted: impl Fn(&Path) -> bool) -> bool {
        self.waiting
            .iter()
            .chain(&self.files)
            .any(|held| wanted(&held.path))
    }

    /// The first file on the card.
    pub(crate) fn first(&self) -> Option<&Path> {
        self.files.first().map(|held| held.path.as_path())
    }

    /// The files that turned out to have no module, each given back once.
    pub(crate) fn returned(&mut self) -> Vec<Held> {
        std::mem::take(&mut self.unread)
    }

    /// The conversion of `job` started.
    pub(crate) fn began(&mut self, job: &Job) {
        self.module = None;
        self.canceled = None;
        self.reading = Some(Reading {
            file: job.file.clone(),
            module: job.reader.name.clone(),
            started: Instant::now(),
        });
    }

    /// A conversion with a module is under way.
    pub(crate) fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// The app's run ended. `canceled` when it was stopped before the file was converted.
    pub(crate) fn ended(&mut self, canceled: bool) {
        if let Some(reading) = self.reading.take() {
            self.canceled = canceled.then_some(reading.file);
            self.give_back.ended();
        }
    }

    /// Looks at the installed programs, on a background thread, for each file that is added and
    /// whenever the record changed. Starts no module.
    fn tick(&mut self, ctx: &egui::Context) {
        if self.scanning
            || self.reading.is_some()
            || (self.waiting.is_empty() && self.files.is_empty())
        {
            return;
        }
        let Some(folder) = self.env.folder.clone() else {
            return;
        };
        let stamp = (self.env.stamp)(&folder);
        if self.waiting.is_empty() && stamp == self.stamp {
            return;
        }
        self.scanning = true;
        self.stamp = stamp;
        let (scan, sender, ctx) = (Arc::clone(&self.env.scan), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scan(&folder)))
                .unwrap_or_default();
            sender.send(found).ok();
            ctx.request_repaint();
        });
    }

    /// Takes in what a look found: which files stay on the card, and which go back.
    fn receive(&mut self) {
        while let Ok(readers) = self.receiver.try_recv() {
            self.scanning = false;
            let (files, unread): (Vec<Held>, Vec<Held>) = std::mem::take(&mut self.files)
                .into_iter()
                .chain(std::mem::take(&mut self.waiting))
                .partition(|held| {
                    readers
                        .iter()
                        .any(|reader| reads(&reader.reads, &held.path))
                });
            self.files = files;
            self.unread.extend(unread);
            self.readers = readers;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Drawing

    /// The card. Draws nothing when no added file needs a module and none is being read. `free`
    /// says that a conversion may start now, and `stopping` that the one under way was told to
    /// stop.
    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        locale: Locale,
        free: bool,
        stopping: bool,
    ) -> Option<Pressed> {
        let ctx = ui.ctx().clone();
        self.receive();
        self.tick(&ctx);
        if self.files.is_empty() && self.reading.is_none() && self.canceled.is_none() {
            return None;
        }
        let mut file = self
            .file
            .clone()
            .filter(|chosen| self.files.iter().any(|held| held.path == *chosen))
            .or_else(|| self.first().map(Path::to_path_buf));
        let mut pressed = None;
        let mut remove = None;
        ui.add_space(theme::SPACE_2);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong(i18n::text(locale, Text::ModuleReadHeading));
            if self.reading.is_none() {
                if let Some(chosen) = &mut file {
                    if self.files.len() > 1 {
                        let names: Vec<(PathBuf, String)> = self
                            .files
                            .iter()
                            .map(|held| (held.path.clone(), file_name(&held.path)))
                            .collect();
                        choice(
                            ui,
                            locale,
                            Text::ModuleReadFileLabel,
                            "module-read-file",
                            chosen,
                            &names,
                        );
                    }
                    let readers: Vec<&Reader> = self
                        .readers
                        .iter()
                        .filter(|reader| reads(&reader.reads, chosen))
                        .collect();
                    pressed = offer_ui(
                        ui,
                        locale,
                        chosen,
                        &readers,
                        &mut self.module,
                        free,
                        &mut self.give_back,
                    );
                    if remove_button(ui, locale, chosen, free) {
                        remove = Some(chosen.clone());
                    }
                }
            }
            if let Some(reading) = &self.reading {
                if working_ui(ui, locale, reading, stopping) {
                    pressed = Some(Pressed::Cancel);
                }
            }
            if let Some(file) = &self.canceled {
                live(ui.label(i18n::format(
                    locale,
                    Text::ModuleReadCanceled,
                    &[("file", &file_name(file))],
                )));
            }
        });
        self.file = file;
        if let Some(gone) = remove {
            self.files.retain(|held| held.path != gone);
            self.canceled = None;
        }
        pressed
    }
}

/// Which module can read `file`, who made it, what a module is, and the button.
fn offer_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    file: &Path,
    readers: &[&Reader],
    module: &mut Option<String>,
    free: bool,
    give_back: &mut GiveBack,
) -> Option<Pressed> {
    let mut chosen = module
        .clone()
        .filter(|name| readers.iter().any(|reader| reader.name == *name))
        .or_else(|| readers.first().map(|reader| reader.name.clone()))?;
    if readers.len() > 1 {
        let names: Vec<(String, String)> = readers
            .iter()
            .map(|reader| {
                let words = format!("{} {}", short(&reader.name), short(&reader.version));
                (reader.name.clone(), words)
            })
            .collect();
        choice(
            ui,
            locale,
            Text::ModuleWriteModuleLabel,
            "module-read-module",
            &mut chosen,
            &names,
        );
    }
    let reader = *readers.iter().find(|reader| reader.name == chosen)?;
    *module = Some(chosen);
    let (name, shown) = (short(&reader.name), file_name(file));
    let version = short(&reader.version);
    let author = reader.author.as_deref().map(short);
    let mut values = vec![
        ("file", shown.as_str()),
        ("name", name.as_str()),
        ("version", version.as_str()),
    ];
    let sentence = match &author {
        Some(author) => {
            values.push(("author", author.as_str()));
            Text::ModuleReadOffer
        }
        None => Text::ModuleReadOfferUnknownAuthor,
    };
    live(ui.label(i18n::format(locale, sentence, &values)));
    ui.label(i18n::text(locale, Text::ModuleReadWarning));
    let words = i18n::format(
        locale,
        Text::ModuleReadButtonAccessible,
        &[("file", &shown), ("name", &name)],
    );
    let label = i18n::format(locale, Text::ModuleReadButton, &[("name", &name)]);
    let response = ui.add_enabled(free, egui::Button::new(label));
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words.clone()));
    if free && give_back.due(ui.ctx()) {
        response.request_focus();
    }
    let focused = response.has_focus();
    let clicked = if free {
        response.on_hover_text(words).clicked()
    } else {
        response
            .on_disabled_hover_text(i18n::text(locale, Text::ModulesWaitBusy))
            .clicked()
    };
    if clicked {
        give_back.pressed(focused);
    }
    clicked.then(|| {
        Pressed::Convert(Job {
            file: file.to_path_buf(),
            reader: reader.clone(),
        })
    })
}

fn remove_button(ui: &mut egui::Ui, locale: Locale, file: &Path, free: bool) -> bool {
    let response = ui.add_enabled(free, egui::Button::new(i18n::text(locale, Text::Remove)));
    let words = i18n::format(
        locale,
        Text::ModuleReadRemoveAccessible,
        &[("file", &file_name(file))],
    );
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words));
    response.clicked()
}

/// The line while the module works, and its Cancel button. Returns true when Cancel is pressed.
fn working_ui(ui: &mut egui::Ui, locale: Locale, reading: &Reading, stopping: bool) -> bool {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let shown = file_name(&reading.file);
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        // Not a live region: the seconds change all the time and a reader would say each one.
        ui.label(i18n::format(
            locale,
            Text::ModuleReadWorking,
            &[
                ("file", &shown),
                ("name", &short(&reading.module)),
                ("seconds", &reading.started.elapsed().as_secs().to_string()),
            ],
        ));
    });
    if stopping {
        live(ui.label(i18n::text(locale, Text::ModuleWriteStopping)));
        return false;
    }
    let response = ui.button(i18n::text(locale, Text::ModuleWriteCancel));
    let words = i18n::format(
        locale,
        Text::ModuleReadCancelAccessible,
        &[("file", &shown)],
    );
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words));
    response.clicked()
}

/// The result card's line for a file a community module read: which one, and its version.
pub(crate) fn read_by(locale: Locale, report: &Value) -> Option<String> {
    let text = |key: &str| report.pointer(key).and_then(Value::as_str).map(short);
    let name = text("/community_module/name")?;
    let version = text("/community_module/version")?;
    Some(i18n::format(
        locale,
        Text::ModuleReadBy,
        &[("name", &name), ("version", &version)],
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    fn reader(name: &str, reads: &[&str]) -> Reader {
        Reader {
            name: name.into(),
            version: "1.2.0".into(),
            author: Some("A. Person".into()),
            program: format!("/modules/dutchman-{name}"),
            sha256: "ab".repeat(32),
            reads: reads.iter().map(|ext| (*ext).to_owned()).collect(),
        }
    }

    /// The record, and how often it was looked at.
    struct Fake {
        readers: Mutex<Vec<Reader>>,
        recorded: Vec<String>,
        stamp: AtomicUsize,
        scans: AtomicUsize,
    }

    struct Rig {
        dir: tempfile::TempDir,
        fake: Arc<Fake>,
    }

    fn rig(readers: Vec<Reader>) -> Rig {
        Rig {
            dir: tempfile::tempdir().unwrap(),
            fake: Arc::new(Fake {
                recorded: readers.iter().flat_map(|r| r.reads.clone()).collect(),
                readers: Mutex::new(readers),
                stamp: AtomicUsize::new(1),
                scans: AtomicUsize::new(0),
            }),
        }
    }

    impl Rig {
        fn panel(&self) -> Panel {
            let (recorded, scan, stamp) = (self.fake.clone(), self.fake.clone(), self.fake.clone());
            Panel::new(Env {
                folder: Some(self.dir.path().join("modules")),
                recorded: Arc::new(move |_| recorded.recorded.clone()),
                scan: Arc::new(move |_| {
                    scan.scans.fetch_add(1, Ordering::SeqCst);
                    scan.readers.lock().unwrap().clone()
                }),
                stamp: Arc::new(move |_| {
                    let n = stamp.stamp.load(Ordering::SeqCst) as u64;
                    Some((std::time::SystemTime::UNIX_EPOCH, n))
                }),
            })
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.dir.path().join(name);
            std::fs::write(&path, "synthetic").unwrap();
            path
        }
    }

    struct Page {
        panel: Panel,
        free: bool,
        stopping: bool,
        pressed: Vec<Pressed>,
    }

    type Window = egui_kittest::Harness<'static, Page>;

    fn window(panel: Panel, locale: Locale) -> Window {
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 700.0))
            .build_state(
                move |ctx, page: &mut Page| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let pressed = page.panel.ui(ui, locale, page.free, page.stopping);
                        page.pressed.extend(pressed);
                    });
                },
                Page {
                    panel,
                    free: true,
                    stopping: false,
                    pressed: Vec::new(),
                },
            );
        settle(&mut harness);
        harness
    }

    /// Draws until the look at the record is over and shown.
    fn settle(harness: &mut Window) {
        let until = Instant::now() + Duration::from_secs(120);
        harness.run_steps(2);
        while harness.state().panel.scanning {
            assert!(Instant::now() < until, "the look did not finish");
            std::thread::sleep(Duration::from_millis(5));
            harness.run_steps(1);
        }
        harness.run_steps(2);
    }

    fn button(file: &str, name: &str) -> String {
        format!("Convert {file} with the {name} module")
    }

    fn heading(harness: &Window) -> bool {
        harness
            .query_by_label(i18n::text(Locale::En, Text::ModuleReadHeading))
            .is_some()
    }

    #[test]
    fn a_file_dutchman_reads_itself_never_gets_a_module() {
        // The module claims types that are ours; the record can't change who reads them.
        let rig = rig(vec![reader(
            "boxes",
            &["step", "f3d", "zip", "dxf", "sc", "solidcraft", "boxes"],
        )]);
        let mut panel = rig.panel();
        for name in [
            "part.step",
            "part.f3d",
            "parts.zip",
            "plan.dxf",
            "part.sc",
            "old.SolidCraft",
            "~$a.boxes",
        ] {
            assert!(!panel.take(&rig.file(name), true), "{name}");
        }
        let folder = rig.dir.path().join("folder.boxes");
        std::fs::create_dir(&folder).unwrap();
        assert!(!panel.take(&folder, true));
        assert!(!panel.take(&rig.dir.path().join("missing.boxes"), true));
        let harness = window(panel, Locale::En);
        assert!(!heading(&harness));
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn with_no_module_for_the_type_the_file_stays_with_the_app() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(!panel.take(&rig.file("notes.txt"), true));
        // No modules folder: the same, without looking at anything.
        assert!(!Panel::default().take(&rig.file("plate.boxes"), true));
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_module_that_is_not_the_installed_one_any_more_gives_the_file_back() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        rig.fake.readers.lock().unwrap().clear();
        let file = rig.file("plate.boxes");
        let mut panel = rig.panel();
        assert!(panel.take(&file, true));
        let mut harness = window(panel, Locale::En);
        assert!(!heading(&harness));
        let held = Held {
            path: file,
            dropped: true,
        };
        assert_eq!(harness.state_mut().panel.returned(), [held]);
        assert!(harness.state_mut().panel.returned().is_empty());
    }

    #[test]
    fn the_card_says_who_made_the_module_and_waits_for_the_button() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let file = rig.file("Plate.BOXES");
        let mut panel = rig.panel();
        assert!(panel.take(&file, true));
        // Added twice is one file.
        assert!(panel.take(&file, true));
        let mut harness = window(panel, Locale::En);
        assert_eq!(harness.state().panel.files.len(), 1);
        harness.get_by_label(
            "The boxes module 1.2.0, made by A. Person, can read Plate.BOXES. Dutchman can't read this type of file itself.",
        );
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleReadWarning));
        harness.run_steps(5);
        assert!(harness.state().pressed.is_empty());
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 1);
        harness
            .get_by_label(&button("Plate.BOXES", "boxes"))
            .click_accesskit();
        harness.run_steps(2);
        let job = Job {
            file,
            reader: reader("boxes", &["boxes"]),
        };
        assert_eq!(harness.state().pressed, [Pressed::Convert(job)]);
    }

    #[test]
    fn the_button_works_with_the_keyboard() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), true));
        let mut harness = window(panel, Locale::En);
        harness
            .get_by_label(&button("plate.boxes", "boxes"))
            .focus();
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert_eq!(harness.state().pressed.len(), 1);
    }

    #[test]
    fn a_conversion_started_with_the_keyboard_gives_the_focus_back_when_it_ends() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), true));
        let mut harness = window(panel, Locale::En);
        let words = button("plate.boxes", "boxes");
        harness.get_by_label(&words).focus();
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        let Some(Pressed::Convert(job)) = harness.state().pressed.first().cloned() else {
            panic!("the button was pressed");
        };
        // The app starts the run, and the card has only Cancel while it lasts.
        harness.state_mut().free = false;
        harness.state_mut().panel.began(&job);
        harness.run_steps(3);
        assert!(harness.query_by_label(&words).is_none());
        harness.state_mut().panel.ended(false);
        harness.state_mut().free = true;
        harness.run_steps(4);
        assert!(harness.get_by_label(&words).is_focused());
        // Another run that ends later takes the focus from nobody.
        harness.state_mut().panel.began(&job);
        harness.run_steps(3);
        harness.state_mut().panel.ended(false);
        harness.run_steps(4);
        assert!(!harness.get_by_label(&words).is_focused());
    }

    #[test]
    fn an_author_that_was_not_recorded_is_said_to_be_unknown() {
        let mut old = reader("boxes", &["boxes"]);
        old.author = None;
        let rig = rig(vec![old]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), false));
        let harness = window(panel, Locale::En);
        harness.get_by_label_contains("We don't know who made it.");
    }

    #[test]
    fn of_several_modules_only_the_ones_that_read_the_file_are_offered() {
        let rig = rig(vec![
            reader("alpha", &["boxes"]),
            reader("beta", &["boxes"]),
            reader("other", &["xyz"]),
        ]);
        let file = rig.file("plate.boxes");
        let mut panel = rig.panel();
        assert!(panel.take(&file, true));
        panel.module = Some("beta".into());
        let mut harness = window(panel, Locale::En);
        // One button, for the module that is chosen.
        harness.get_by_label(&button("plate.boxes", "beta"));
        assert!(harness
            .query_by_label(&button("plate.boxes", "alpha"))
            .is_none());
        // The choice isn't kept for the next conversion.
        let job = Job {
            file,
            reader: reader("beta", &["boxes"]),
        };
        harness.state_mut().panel.began(&job);
        harness.state_mut().panel.ended(false);
        harness.run_steps(2);
        harness.get_by_label(&button("plate.boxes", "alpha"));
        // A module that doesn't read the type is never the one used.
        harness.state_mut().panel.module = Some("other".into());
        harness.run_steps(2);
        assert!(harness
            .query_by_label(&button("plate.boxes", "other"))
            .is_none());
    }

    #[test]
    fn a_file_can_be_taken_off_the_card() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), true));
        let mut harness = window(panel, Locale::En);
        harness
            .get_by_label("Remove plate.boxes from this card")
            .click_accesskit();
        harness.run_steps(3);
        assert!(!heading(&harness));
        assert!(harness.state_mut().panel.returned().is_empty());
    }

    #[test]
    fn nothing_can_be_started_while_the_app_converts() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), true));
        let mut harness = window(panel, Locale::En);
        harness.state_mut().free = false;
        harness.run_steps(2);
        harness
            .get_by_label(&button("plate.boxes", "boxes"))
            .click_accesskit();
        harness.run_steps(2);
        assert!(harness.state().pressed.is_empty());
    }

    #[test]
    fn cancel_is_offered_while_the_module_works_and_its_end_is_said() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let file = rig.file("plate.boxes");
        let mut panel = rig.panel();
        assert!(panel.take(&file, true));
        let mut harness = window(panel, Locale::En);
        let job = Job {
            file,
            reader: reader("boxes", &["boxes"]),
        };
        harness.state_mut().panel.began(&job);
        harness.state_mut().free = false;
        harness.run_steps(2);
        assert!(harness
            .query_by_label(&button("plate.boxes", "boxes"))
            .is_none());
        harness
            .get_by_label("Cancel converting plate.boxes")
            .click_accesskit();
        harness.run_steps(2);
        assert_eq!(harness.state().pressed, [Pressed::Cancel]);
        harness.state_mut().stopping = true;
        harness.run_steps(2);
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleWriteStopping));
        assert!(harness
            .query_by_label("Cancel converting plate.boxes")
            .is_none());
        harness.state_mut().panel.ended(true);
        harness.state_mut().stopping = false;
        harness.state_mut().free = true;
        harness.run_steps(2);
        harness.get_by_label("Canceled. plate.boxes was not converted.");
        // Another press is needed to try again.
        harness.get_by_label(&button("plate.boxes", "boxes"));
        assert_eq!(harness.state().pressed.len(), 1);
    }

    #[test]
    fn a_module_removed_while_the_card_is_up_takes_its_offer_away() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), false));
        let mut harness = window(panel, Locale::En);
        assert!(heading(&harness));
        rig.fake.readers.lock().unwrap().clear();
        rig.fake.stamp.fetch_add(1, Ordering::SeqCst);
        settle(&mut harness);
        assert!(!heading(&harness));
        assert_eq!(harness.state_mut().panel.returned().len(), 1);
    }

    #[test]
    fn only_an_installed_unchanged_program_is_found_and_none_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let program = folder.join(module_list::program_file("boxes"));
        std::fs::write(&program, "#!/bin/sh\ntouch started\n").unwrap();
        let (hash, _) =
            dutchman_core::module_package::sha256_file(&program, module_list::MAX_PROGRAM).unwrap();
        // A program nobody recorded is never offered.
        std::fs::write(folder.join(module_list::program_file("stray")), "x").unwrap();
        assert!(live_scan(folder).is_empty());
        let record = serde_json::json!({
            "schema": module_list::INSTALLED_SCHEMA,
            "modules": [{
                "name": "boxes",
                "version": "1.2.0",
                "sha256": hash,
                "repository": "https://github.com/example/boxes",
                "author": "A. Person",
                "time": "2026-01-01T00:00:00Z",
                "reads": ["boxes"],
                "writes": [],
            }],
        });
        std::fs::write(folder.join(module_list::INSTALLED_FILE), record.to_string()).unwrap();
        assert_eq!(live_recorded(folder), ["boxes"]);
        let found = live_scan(folder);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].author.as_deref(), Some("A. Person"));
        assert_eq!(found[0].program, program.to_str().unwrap());
        assert_eq!(found[0].sha256, hash);
        // Changed since: still recorded, no longer offered.
        std::fs::write(&program, "#!/bin/sh\ntouch other\n").unwrap();
        assert!(live_scan(folder).is_empty());
        assert!(!folder.join("started").exists());
    }

    #[test]
    fn the_result_line_names_the_module_and_its_version() {
        let report = serde_json::json!({
            "community_module": {"name": "boxes", "version": "1.2.0"}
        });
        assert_eq!(
            read_by(Locale::En, &report).unwrap(),
            "Read by the community module boxes 1.2.0, which is not part of Dutchman."
        );
        assert_eq!(read_by(Locale::En, &serde_json::json!({"ok": true})), None);
    }

    #[test]
    fn the_card_has_german_text() {
        let rig = rig(vec![reader("boxes", &["boxes"])]);
        let mut panel = rig.panel();
        assert!(panel.take(&rig.file("plate.boxes"), true));
        let harness = window(panel, Locale::De);
        harness.get_by_label(i18n::text(Locale::De, Text::ModuleReadHeading));
        assert_ne!(
            i18n::text(Locale::De, Text::ModuleReadWarning),
            i18n::text(Locale::En, Text::ModuleReadWarning)
        );
        harness.get_by_label(&i18n::format(
            Locale::De,
            Text::ModuleReadButtonAccessible,
            &[("file", "plate.boxes"), ("name", "boxes")],
        ));
    }
}
