//! Settings > "Community modules": the list of programs other people made (see
//! [`dutchman::module_list`]), what is installed, and the buttons to install, update, and remove.
//!
//! All of the logic is `dutchman::module_list`'s, the same code `dutchman module list`,
//! `install`, and `remove` run. This file only puts it on screen:
//!
//! - Nothing is fetched until the person opens the section or presses a button in it.
//! - Getting the list, checking an install, installing, and removing run on one background
//!   thread at a time. The window never waits on them, and a second click while one runs does
//!   nothing.
//! - Install and Update ask first, with the facts and the warning the command line prints.
//!   Nothing is downloaded before the person agrees. The safe choice, Cancel, is the one that has
//!   the keyboard focus. Remove asks once too.
//! - Details shows everything the list says about one module, and why a button is missing. It
//!   reads what is on screen already: it fetches nothing and starts no module.
//! - Closing Settings or the app in the middle leaves nothing half done: a program is put in
//!   place in one step, after it was checked, and the work simply finishes (or is not started).
//! - Replacing or removing a program we did not install needs `--force`, which the app does not
//!   offer; the row says which command does it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use dutchman::module_list::{
    self, AgeUnit, Differs, Entry, Installed, Listing, Overview, Plan, Prepared, Reason, Removed,
    Row, Seen, Standing, World,
};
use dutchman_core::module_package;
use eframe::egui;

use crate::i18n::{self, Locale, Text};
use crate::theme;

/// The most characters of a message from the module code that the window shows.
const MAX_DETAIL: usize = 600;
/// The most characters in the search field.
const MAX_QUERY: usize = 100;

// ---------------------------------------------------------------------------------------------
// What the work needs from outside

/// Finds the programs installed in a folder.
type FindInstalled = dyn Fn(&Path) -> Vec<Seen> + Send + Sync;

/// The network, the clock, the folders, and how installed programs are found. Tests give their
/// own; [`Env::live`] is the real one.
pub(crate) struct Env {
    world: Arc<dyn World + Send + Sync>,
    scan: Arc<FindInstalled>,
    folder: Option<PathBuf>,
    cache: Option<PathBuf>,
    platform: Option<&'static str>,
    /// False when the person turned these downloads off.
    online: bool,
}

fn live_scan(folder: &Path) -> Vec<Seen> {
    module_list::found_in(folder)
}

impl Env {
    /// The real network, folders, and programs. Reads nothing yet.
    fn live() -> Self {
        Self {
            world: Arc::new(module_list::Live),
            scan: Arc::new(live_scan),
            folder: dutchman_launcher::modules_folder(),
            cache: module_list::cache_file(),
            platform: module_package::platform(),
            online: !module_list::downloads_off(),
        }
    }
}

/// Why a piece of work did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    NoFolder,
    /// Downloads are turned off, so nothing can be installed or updated.
    DownloadsOff,
    /// Only the saved copy of the list could be had, and an install needs the current one.
    NeedsList,
    /// A sentence from the module code, as the command line says it.
    Said(String),
    /// The work stopped without an answer.
    Stopped,
}

/// What is installed here, and which of those we installed.
#[derive(Clone, Debug, Default)]
struct Scan {
    found: Vec<Seen>,
    ours: BTreeSet<String>,
}

/// The list, what is installed, and the two put side by side.
#[derive(Clone, Debug)]
struct Loaded {
    listing: Listing,
    scan: Scan,
    overview: Overview,
    platform: Option<&'static str>,
}

impl Loaded {
    fn new(listing: Listing, scan: Scan, platform: Option<&'static str>) -> Self {
        let overview = module_list::overview(&listing.list, &scan.found, platform);
        Self {
            listing,
            scan,
            overview,
            platform,
        }
    }

    /// The same list beside a new look at what is installed.
    fn rescanned(&self, scan: Scan) -> Self {
        Self::new(self.listing.clone(), scan, self.platform)
    }

    /// The list is a current one, not the copy saved earlier.
    fn fresh(&self) -> bool {
        self.listing.saved_age.is_none()
    }
}

// ---------------------------------------------------------------------------------------------
// The work

enum Request {
    Load,
    Prepare(String),
    Install(Box<Plan>),
    Remove(String),
}

/// What is running, for the line the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Loading,
    Checking(String),
    Installing(String),
    Removing(String),
}

impl Doing {
    fn of(request: &Request) -> Self {
        match request {
            Request::Load => Self::Loading,
            Request::Prepare(name) => Self::Checking(name.clone()),
            Request::Install(plan) => Self::Installing(plan.entry.name.clone()),
            Request::Remove(name) => Self::Removing(name.clone()),
        }
    }
}

enum Done {
    Loaded(Result<Box<Loaded>, Problem>),
    Prepared(String, Result<Prepared, Problem>),
    Installed {
        name: String,
        /// The version it replaced, when it replaced one of ours.
        from: Option<String>,
        /// What the program says about itself that the list says otherwise.
        unlike: Vec<Unlike>,
        result: Result<Box<(Installed, Scan)>, Problem>,
    },
    Removed(String, Result<Box<(Removed, Scan)>, Problem>),
    /// The work stopped without an answer. What is installed was looked at again afterwards (no
    /// fetching), because the work may have changed it before it stopped.
    Stopped(Doing, Option<Box<Scan>>),
}

fn scan(env: &Env) -> Scan {
    match &env.folder {
        Some(folder) => Scan {
            found: (env.scan)(folder),
            ours: module_list::ours(folder),
        },
        None => Scan::default(),
    }
}

fn load(env: &Env) -> Result<Box<Loaded>, Problem> {
    let listing = module_list::load(env.world.as_ref(), env.cache.as_deref(), env.online)
        .map_err(Problem::Said)?;
    Ok(Box::new(Loaded::new(listing, scan(env), env.platform)))
}

/// Gets the current list (an install needs it, as on the command line) and checks that `name` can
/// be installed. Changes nothing.
fn prepare(env: &Env, name: &str) -> Result<Prepared, Problem> {
    let folder = env.folder.as_deref().ok_or(Problem::NoFolder)?;
    if !env.online {
        return Err(Problem::DownloadsOff);
    }
    let listing =
        module_list::load(env.world.as_ref(), env.cache.as_deref(), true).map_err(Problem::Said)?;
    if listing.saved_age.is_some() {
        return Err(Problem::NeedsList);
    }
    module_list::prepare(&listing.list, name, folder, env.platform, false).map_err(Problem::Said)
}

fn install(env: &Env, plan: &Plan) -> Result<Box<(Installed, Scan)>, Problem> {
    let folder = env.folder.as_deref().ok_or(Problem::NoFolder)?;
    let done = module_list::install(env.world.as_ref(), plan, folder).map_err(Problem::Said)?;
    Ok(Box::new((done, scan(env))))
}

fn remove(env: &Env, name: &str) -> Result<Box<(Removed, Scan)>, Problem> {
    let folder = env.folder.as_deref().ok_or(Problem::NoFolder)?;
    let gone = module_list::remove(name, folder, false).map_err(Problem::Said)?;
    Ok(Box::new((gone, scan(env))))
}

fn work(env: &Env, request: Request) -> Done {
    match request {
        Request::Load => Done::Loaded(load(env)),
        Request::Prepare(name) => {
            let result = prepare(env, &name);
            Done::Prepared(name, result)
        }
        Request::Install(plan) => {
            let result = install(env, &plan);
            Done::Installed {
                name: plan.entry.name.clone(),
                from: plan.replaces.clone(),
                unlike: result
                    .as_ref()
                    .map(|done| Unlike::of(&plan.entry, &done.0.differs))
                    .unwrap_or_default(),
                result,
            }
        }
        Request::Remove(name) => {
            let result = remove(env, &name);
            Done::Removed(name, result)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What each row offers

/// A button on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Install,
    Update,
    Remove,
}

/// What can be pressed on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Act(Act),
    Details,
}

/// Why a row offers no Install or Update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cannot {
    /// The list withdrew it.
    Withdrawn,
    /// It is made for another module interface than this Dutchman uses.
    OtherDutchman,
    /// It has no download for this computer.
    NoDownload,
    /// We only have the saved copy of the list, and an install needs the current one.
    NeedsList,
    /// A program of that name is here, and we did not install it (or it changed since).
    NotOurs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offer {
    pub(crate) acts: Vec<Act>,
    pub(crate) cannot: Option<Cannot>,
}

/// The buttons for one listed module, and the reason when there is no install or update.
/// `ours` says we installed it and it has not changed; `fresh` says the list is a current one.
pub(crate) fn offer(row: &Row, ours: bool, fresh: bool) -> Offer {
    let entry = &row.entry;
    if row.installed {
        if !ours {
            return Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::NotOurs),
            };
        }
        let mut acts = Vec::new();
        let mut cannot = None;
        if row.update {
            if fresh {
                acts.push(Act::Update);
            } else {
                cannot = Some(Cannot::NeedsList);
            }
        }
        acts.push(Act::Remove);
        return Offer { acts, cannot };
    }
    let cannot = if entry.withdrawn.is_some() {
        Some(Cannot::Withdrawn)
    } else if entry.interface != dutchman_core::module::INTERFACE {
        Some(Cannot::OtherDutchman)
    } else if !row.here {
        Some(Cannot::NoDownload)
    } else if !fresh {
        Some(Cannot::NeedsList)
    } else {
        None
    };
    Offer {
        acts: if cannot.is_none() {
            vec![Act::Install]
        } else {
            Vec::new()
        },
        cannot,
    }
}

/// Why there is no button to install or update a module, for its details.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missing {
    Cannot(Cannot),
    /// The version on the list is the installed one.
    Current,
    /// The installed version is newer than the one on the list.
    Newer,
    /// The installed version is not known.
    Unknown,
}

/// Why `row` has no button to install or update it. `None` when it has one.
fn missing(row: &Row, offered: &Offer) -> Option<Missing> {
    if let Some(cannot) = offered.cannot {
        return Some(Missing::Cannot(cannot));
    }
    if offered
        .acts
        .iter()
        .any(|act| matches!(act, Act::Install | Act::Update))
    {
        return None;
    }
    let entry = &row.entry;
    Some(if entry.withdrawn.is_some() {
        Missing::Cannot(Cannot::Withdrawn)
    } else {
        match &row.installed_version {
            None => Missing::Unknown,
            Some(have) if *have == entry.version => Missing::Current,
            Some(have) if *have > entry.version => Missing::Newer,
            // A newer one is listed, and this computer or this Dutchman can't use it.
            Some(_) if entry.interface != dutchman_core::module::INTERFACE => {
                Missing::Cannot(Cannot::OtherDutchman)
            }
            Some(_) => Missing::Cannot(Cannot::NoDownload),
        }
    })
}

/// Whether `entry` matches what was typed: every word of `query` is in the name, display name,
/// author, description, or an extension it reads or writes (with or without its dot). An empty
/// query matches everything.
pub(crate) fn matches(entry: &Entry, query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let mut hay = String::new();
    for text in [
        entry.name.as_str(),
        entry.display_name.as_str(),
        entry.author.as_str(),
        entry.description.as_str(),
    ] {
        hay.push_str(&text.to_lowercase());
        hay.push('\n');
    }
    for extension in entry.reads.iter().chain(&entry.writes) {
        hay.push_str(extension);
        hay.push('\n');
        hay.push('.');
        hay.push_str(extension);
        hay.push('\n');
    }
    words.iter().all(|word| hay.contains(word.as_str()))
}

// ---------------------------------------------------------------------------------------------
// The section's state

/// What the person is being asked.
#[derive(Clone, Debug)]
pub(crate) enum Confirm {
    Install(Box<Plan>),
    Remove { name: String, display: String },
}

/// One thing an installed program says about itself that the list says otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unlike {
    Reads {
        listed: Vec<String>,
        said: Vec<String>,
    },
    Writes {
        listed: Vec<String>,
        said: Vec<String>,
    },
    /// Whether the program says that it takes assemblies.
    Assemblies(bool),
}

impl Unlike {
    fn of(entry: &Entry, differs: &Differs) -> Vec<Self> {
        let reads = differs.reads.clone().map(|said| Self::Reads {
            listed: entry.reads.clone(),
            said,
        });
        let writes = differs.writes.clone().map(|said| Self::Writes {
            listed: entry.writes.clone(),
            said,
        });
        let assemblies = differs.assemblies.map(Self::Assemblies);
        reads.into_iter().chain(writes).chain(assemblies).collect()
    }

    fn text(&self, locale: Locale) -> String {
        let both = |text: Text, listed: &[String], said: &[String]| {
            i18n::format(
                locale,
                text,
                &[
                    ("listed", &extensions_text(locale, listed)),
                    ("said", &extensions_text(locale, said)),
                ],
            )
        };
        match self {
            Self::Reads { listed, said } => both(Text::ModulesUnlikeReads, listed, said),
            Self::Writes { listed, said } => both(Text::ModulesUnlikeWrites, listed, said),
            Self::Assemblies(true) => {
                i18n::text(locale, Text::ModulesUnlikeAssembliesYes).to_owned()
            }
            Self::Assemblies(false) => {
                i18n::text(locale, Text::ModulesUnlikeAssembliesNo).to_owned()
            }
        }
    }
}

/// What the last piece of work came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Installed {
        name: String,
        version: String,
        from: Option<String>,
        recorded: bool,
        unlike: Vec<Unlike>,
    },
    Removed(String),
    Current {
        name: String,
        installed: String,
        listed: String,
    },
    InstallFailed {
        name: String,
        problem: Problem,
    },
    RemoveFailed {
        name: String,
        problem: Problem,
    },
    /// Getting the list again failed while an earlier one stays on screen.
    ListFailed(Problem),
}

/// The section's state.
pub struct Panel {
    env: Arc<Env>,
    loaded: Option<Loaded>,
    /// Why there is no list to show.
    problem: Option<Problem>,
    query: String,
    doing: Option<Doing>,
    confirm: Option<Confirm>,
    notice: Option<Notice>,
    /// The section has been opened, so the list was asked for.
    asked: bool,
    focus_pending: bool,
    /// The button that opened the question (or started the check), to give the focus back to
    /// once the question is answered and the work is done. Or the button of the details that
    /// were closed.
    restore: Option<(Hit, String)>,
    /// The module whose details are open.
    details: Option<String>,
    details_focus: bool,
    /// The first drawing of the section in this run has happened. The header's open state is
    /// saved with the window's memory, so the first drawing closes it again.
    drawn: bool,
    /// Open the section on the next frame (previews).
    force_open: bool,
    /// No reads, downloads, or installs (screenshots and tests that only look).
    frozen: bool,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new(Env::live())
    }
}

impl Panel {
    pub(crate) fn new(env: Env) -> Self {
        let (sender, receiver) = channel();
        Self {
            env: Arc::new(env),
            loaded: None,
            problem: None,
            query: String::new(),
            doing: None,
            confirm: None,
            notice: None,
            asked: false,
            focus_pending: false,
            restore: None,
            details: None,
            details_focus: false,
            drawn: false,
            force_open: false,
            frozen: false,
            sender,
            receiver,
        }
    }

    /// Something is running; nothing else starts until it is done.
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.doing.is_some()
    }

    /// Asks for the list, once, the first time the section is open.
    fn open(&mut self, ctx: &egui::Context) {
        if !self.asked && !self.frozen {
            self.asked = true;
            self.begin(Request::Load, ctx);
        }
    }

    /// Starts `request` on a background thread. Does nothing, and says so, when other work is
    /// running.
    fn begin(&mut self, request: Request, ctx: &egui::Context) -> bool {
        if self.frozen || self.doing.is_some() {
            return false;
        }
        let doing = Doing::of(&request);
        self.doing = Some(doing.clone());
        self.notice = None;
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&env, request)))
                    .unwrap_or_else(|_| {
                        let again =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scan(&env)))
                                .ok()
                                .map(Box::new);
                        Done::Stopped(doing, again)
                    });
            sender.send(done).ok();
            ctx.request_repaint();
        });
        true
    }

    /// Takes in what finished work sent back.
    pub(crate) fn receive(&mut self) {
        while let Ok(done) = self.receiver.try_recv() {
            self.apply(done);
        }
    }

    fn apply(&mut self, done: Done) {
        self.doing = None;
        match done {
            Done::Loaded(Ok(loaded)) => {
                self.loaded = Some(*loaded);
                self.problem = None;
            }
            Done::Loaded(Err(problem)) => {
                if self.loaded.is_some() {
                    self.notice = Some(Notice::ListFailed(problem));
                } else {
                    self.problem = Some(problem);
                }
            }
            Done::Prepared(_, Ok(Prepared::Ready(plan))) => {
                // One window at a time: the question takes the place of the details.
                self.details = None;
                self.confirm = Some(Confirm::Install(plan));
                self.focus_pending = true;
            }
            Done::Prepared(
                name,
                Ok(Prepared::Current {
                    installed, listed, ..
                }),
            ) => {
                self.notice = Some(Notice::Current {
                    name,
                    installed,
                    listed,
                });
            }
            Done::Prepared(name, Err(problem)) => {
                self.notice = Some(Notice::InstallFailed { name, problem });
            }
            Done::Installed {
                name,
                from,
                unlike,
                result: Ok(done),
            } => {
                let (installed, scan) = *done;
                self.rescan(scan);
                self.notice = Some(Notice::Installed {
                    name,
                    version: installed.version,
                    from,
                    recorded: installed.recorded,
                    unlike,
                });
            }
            Done::Installed {
                name,
                result: Err(problem),
                ..
            } => {
                self.notice = Some(Notice::InstallFailed { name, problem });
            }
            Done::Removed(name, Ok(done)) => {
                let (_, scan) = *done;
                self.rescan(scan);
                self.notice = Some(Notice::Removed(name));
            }
            Done::Removed(name, Err(problem)) => {
                self.notice = Some(Notice::RemoveFailed { name, problem });
            }
            Done::Stopped(doing, again) => {
                if let Some(again) = again {
                    self.rescan(*again);
                }
                let problem = Problem::Stopped;
                match doing {
                    Doing::Loading => {
                        if self.loaded.is_some() {
                            self.notice = Some(Notice::ListFailed(problem));
                        } else {
                            self.problem = Some(problem);
                        }
                    }
                    Doing::Checking(name) | Doing::Installing(name) => {
                        self.notice = Some(Notice::InstallFailed { name, problem });
                    }
                    Doing::Removing(name) => {
                        self.notice = Some(Notice::RemoveFailed { name, problem });
                    }
                }
            }
        }
    }

    fn rescan(&mut self, scan: Scan) {
        if let Some(loaded) = &self.loaded {
            self.loaded = Some(loaded.rescanned(scan));
        }
    }

    /// The name people know a module by.
    fn display(&self, name: &str) -> String {
        self.loaded
            .as_ref()
            .and_then(|loaded| {
                loaded
                    .overview
                    .rows
                    .iter()
                    .find(|row| row.entry.name == name)
                    .map(|row| row.entry.display_name.clone())
            })
            .unwrap_or_else(|| name.to_owned())
    }

    /// A button was pressed. Install and Update check first and then ask; Remove asks at once.
    /// Nothing is changed here.
    pub(crate) fn press(&mut self, act: Act, name: &str, ctx: &egui::Context) {
        if self.doing.is_some() || self.confirm.is_some() {
            return;
        }
        self.restore = Some((Hit::Act(act), name.to_owned()));
        match act {
            Act::Install | Act::Update => {
                self.begin(Request::Prepare(name.to_owned()), ctx);
            }
            Act::Remove => {
                if self.frozen {
                    return;
                }
                self.notice = None;
                self.confirm = Some(Confirm::Remove {
                    name: name.to_owned(),
                    display: self.display(name),
                });
                self.focus_pending = true;
            }
        }
    }

    /// The person answered the question. Only a yes starts anything.
    pub(crate) fn answer(&mut self, yes: bool, ctx: &egui::Context) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        if !yes {
            return;
        }
        let request = match &confirm {
            Confirm::Install(plan) => Request::Install(plan.clone()),
            Confirm::Remove { name, .. } => Request::Remove(name.clone()),
        };
        if !self.begin(request, ctx) {
            self.confirm = Some(confirm);
        }
    }

    /// Asks for the list again.
    fn check_again(&mut self, ctx: &egui::Context) {
        if self.confirm.is_none() {
            self.begin(Request::Load, ctx);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Drawing

    /// Draws the section: a closed header until the person opens it.
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, locale: Locale) {
        self.receive();
        let heading = i18n::text(locale, Text::ModulesHeading);
        let force = std::mem::take(&mut self.force_open);
        // Closed on every run, whatever the saved memory says: opening it is what fetches.
        let first = !std::mem::replace(&mut self.drawn, true);
        let open = if force {
            Some(true)
        } else if first {
            Some(false)
        } else {
            None
        };
        let header = egui::CollapsingHeader::new(egui::RichText::new(heading).heading())
            .id_salt("community-modules")
            .default_open(false)
            .open(open)
            .show(ui, |ui| self.body(ui, locale));
        if header.body_returned.is_some() {
            // Asked for here, not in the body, so a header that is only closing (it was open in
            // the saved memory) never fetches.
            if open != Some(false) {
                self.open(ui.ctx());
            }
            // The question is drawn while the section is open, whatever is scrolled out of view.
            self.confirm_ui(ui.ctx(), locale);
            self.details_ui(ui.ctx(), locale);
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, locale: Locale) {
        let t = |text: Text| i18n::text(locale, text);
        ui.label(t(Text::ModulesExplain));
        ui.add_space(4.0);
        self.toolbar(ui, locale);
        self.notice_ui(ui, locale);
        if let Some(doing) = &self.doing {
            ui.horizontal(|ui| {
                ui.spinner();
                live(ui.label(doing_text(locale, doing)));
            });
        }
        // The focus goes back once the question is answered and the work is done.
        let details = matches!(&self.restore, Some((Hit::Details, _)));
        let restore = if self.confirm.is_none() && (self.doing.is_none() || details) {
            self.restore.take()
        } else {
            None
        };
        let mut pressed = None;
        match &self.loaded {
            None => {
                if let Some(problem) = &self.problem {
                    let danger = theme::palette(ui).danger;
                    live(
                        ui.label(
                            egui::RichText::new(list_problem_text(
                                locale,
                                problem,
                                self.env.online,
                            ))
                            .color(danger),
                        ),
                    );
                }
            }
            Some(loaded) => {
                let enabled = self.doing.is_none() && self.confirm.is_none();
                pressed = list_ui(
                    ui,
                    locale,
                    loaded,
                    &self.query,
                    self.env.online,
                    enabled,
                    restore.as_ref(),
                );
            }
        }
        match pressed {
            Some((Hit::Act(act), name)) => {
                let ctx = ui.ctx().clone();
                self.press(act, &name, &ctx);
            }
            Some((Hit::Details, name)) => {
                self.details = Some(name);
                self.details_focus = true;
            }
            None => {}
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, locale: Locale) {
        let t = |text: Text| i18n::text(locale, text);
        let mut again = false;
        theme::control_row(ui, |ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(t(Text::ModulesSearchHint))
                    .char_limit(MAX_QUERY)
                    .desired_width(260.0),
            );
            field.ctx.accesskit_node_builder(field.id, |node| {
                node.set_label(t(Text::ModulesSearchLabel));
            });
            let can_check = self.doing.is_none() && self.confirm.is_none() && self.env.online;
            let button = ui.add_enabled(can_check, egui::Button::new(t(Text::ModulesCheckAgain)));
            let button = if can_check {
                button
            } else if self.env.online {
                button.on_disabled_hover_text(t(Text::ModulesWaitBusy))
            } else {
                button.on_disabled_hover_text(i18n::format(
                    locale,
                    Text::ModulesCheckAgainOff,
                    &[("variable", module_list::NO_DOWNLOADS)],
                ))
            };
            again = button.clicked();
        });
        if again {
            let ctx = ui.ctx().clone();
            self.check_again(&ctx);
        }
    }

    fn notice_ui(&self, ui: &mut egui::Ui, locale: Locale) {
        let Some(notice) = &self.notice else { return };
        let (text, bad) = notice_text(locale, notice);
        if bad {
            let danger = theme::palette(ui).danger;
            live(ui.label(egui::RichText::new(text).color(danger)));
        } else {
            live(ui.label(egui::RichText::new(text).strong()));
        }
    }

    fn confirm_ui(&mut self, ctx: &egui::Context, locale: Locale) {
        let focus = std::mem::take(&mut self.focus_pending);
        let Some(confirm) = &self.confirm else {
            return;
        };
        let mut answer = None;
        let title = confirm_title(locale, confirm);
        let modal = egui::Modal::new(egui::Id::new("community-module-confirm")).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0).max(200.0));
            answer = confirm_contents(ui, locale, confirm, focus);
        });
        // The question is a dialog, with the question as its name.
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
        if let Some(yes) = answer {
            self.answer(yes, ctx);
        }
    }

    /// The details of one listed module, in a window that Escape and Close both close.
    fn details_ui(&mut self, ctx: &egui::Context, locale: Locale) {
        let focus = std::mem::take(&mut self.details_focus);
        let (Some(name), Some(loaded)) = (&self.details, &self.loaded) else {
            return;
        };
        // The list may have been read again without the module.
        let Some(row) = loaded
            .overview
            .rows
            .iter()
            .find(|row| row.entry.name == *name)
        else {
            self.details = None;
            return;
        };
        let offered = offer(row, loaded.scan.ours.contains(name), loaded.fresh());
        let title = i18n::format(
            locale,
            Text::ModulesDetailsAccessible,
            &[("name", &row.entry.display_name)],
        );
        let look_alikes = module_list::look_alikes(&loaded.listing.list, name);
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("community-module-details")).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0).max(200.0));
            close = details_contents(ui, locale, row, &offered, &look_alikes, focus);
        });
        modal
            .response
            .ctx
            .accesskit_node_builder(modal.response.id, |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label(title.clone());
            });
        if close || modal.should_close() {
            // The focus goes back to the button that opened it.
            let name = name.clone();
            self.details = None;
            self.restore.get_or_insert((Hit::Details, name));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Words

/// Makes a line a live region, so a screen reader reads it out when it appears or changes.
pub(crate) fn live(response: egui::Response) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_live(egui::accesskit::Live::Polite);
    });
}

/// The question, as its title says it.
fn confirm_title(locale: Locale, confirm: &Confirm) -> String {
    match confirm {
        Confirm::Install(plan) => i18n::format(
            locale,
            if plan.replaces.is_some() {
                Text::ModulesConfirmUpdateTitle
            } else {
                Text::ModulesConfirmInstallTitle
            },
            &[("name", &plan.entry.display_name)],
        ),
        Confirm::Remove { display, .. } => i18n::format(
            locale,
            Text::ModulesConfirmRemoveTitle,
            &[("name", display)],
        ),
    }
}

/// The size of a download in megabytes, to a tenth: "1.0", "12,4" in German.
pub(crate) fn size_text(locale: Locale, bytes: u64) -> String {
    let tenths = (bytes.saturating_add(50_000) / 100_000).max(1);
    let separator = if locale == Locale::De { ',' } else { '.' };
    format!("{}{separator}{}", tenths / 10, tenths % 10)
}

fn count_text(locale: Locale, one: Text, many: Text, count: u64) -> String {
    i18n::format(
        locale,
        if count == 1 { one } else { many },
        &[("count", &count.to_string())],
    )
}

/// An age in plain words: "3 hours", "less than a minute".
pub(crate) fn age_text(locale: Locale, seconds: u64) -> String {
    match module_list::age_parts(seconds) {
        None => i18n::text(locale, Text::ModulesAgeLess).to_owned(),
        Some((count, AgeUnit::Minute)) => count_text(
            locale,
            Text::ModulesAgeMinute,
            Text::ModulesAgeMinutes,
            count,
        ),
        Some((count, AgeUnit::Hour)) => {
            count_text(locale, Text::ModulesAgeHour, Text::ModulesAgeHours, count)
        }
        Some((count, AgeUnit::Day)) => {
            count_text(locale, Text::ModulesAgeDay, Text::ModulesAgeDays, count)
        }
    }
}

/// A message from the module code, safe and short enough to show.
pub(crate) fn tidy(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_DETAIL)
        .collect()
}

/// A message from the module code, worded in the app's language where it has a reason, and
/// otherwise as it is, with a lead-in that says it is in English.
fn said(locale: Locale, text: &str, name: &str) -> String {
    let own = |text: Text| i18n::text(locale, text).to_owned();
    match module_list::reason(text) {
        Some(Reason::NoConnection) => own(Text::ModulesReasonNoConnection),
        Some(Reason::Mismatch) => own(Text::ModulesReasonMismatch),
        Some(Reason::Changed) => own(Text::ModulesReasonChanged),
        Some(Reason::NotOurs) => i18n::format(locale, Text::ModulesNotOurs, &[("name", name)]),
        None if locale == Locale::En => tidy(text),
        None => i18n::format(
            locale,
            Text::ModulesDetailEnglish,
            &[("detail", &tidy(text))],
        ),
    }
}

/// Why work on the module `name` did not finish.
fn detail(locale: Locale, problem: &Problem, name: &str) -> String {
    match problem {
        Problem::NoFolder => i18n::text(locale, Text::ModulesNoFolder).to_owned(),
        Problem::DownloadsOff => i18n::format(
            locale,
            Text::ModulesDownloadsOffInstall,
            &[("variable", module_list::NO_DOWNLOADS)],
        ),
        Problem::NeedsList => i18n::text(locale, Text::ModulesCannotNeedsList).to_owned(),
        Problem::Stopped => i18n::text(locale, Text::ModulesStopped).to_owned(),
        Problem::Said(text) => said(locale, text, name),
    }
}

/// Why the list could not be got: there is no saved copy to fall back on.
fn list_detail(locale: Locale, problem: &Problem) -> String {
    match problem {
        Problem::Said(text) if module_list::reason(text) == Some(Reason::NoConnection) => {
            i18n::text(locale, Text::ModulesReasonListNoConnection).to_owned()
        }
        other => detail(locale, other, ""),
    }
}

/// Why there is no list on screen.
fn list_problem_text(locale: Locale, problem: &Problem, online: bool) -> String {
    if !online && matches!(problem, Problem::Said(_)) {
        return i18n::format(
            locale,
            Text::ModulesDownloadsOffNone,
            &[("variable", module_list::NO_DOWNLOADS)],
        );
    }
    i18n::format(
        locale,
        Text::ModulesListFailed,
        &[("detail", &list_detail(locale, problem))],
    )
}

fn doing_text(locale: Locale, doing: &Doing) -> String {
    let with = |text: Text, name: &str| i18n::format(locale, text, &[("name", name)]);
    match doing {
        Doing::Loading => i18n::text(locale, Text::ModulesLoading).to_owned(),
        Doing::Checking(name) => with(Text::ModulesChecking, name),
        Doing::Installing(name) => with(Text::ModulesInstalling, name),
        Doing::Removing(name) => with(Text::ModulesRemoving, name),
    }
}

/// What the last work came to, and whether it is a failure.
pub(crate) fn notice_text(locale: Locale, notice: &Notice) -> (String, bool) {
    match notice {
        Notice::Installed {
            name,
            version,
            from,
            recorded,
            unlike,
        } => {
            let mut text = match from {
                Some(old) => i18n::format(
                    locale,
                    Text::ModulesDoneUpdated,
                    &[("name", name), ("old", old), ("version", version)],
                ),
                None => i18n::format(
                    locale,
                    Text::ModulesDoneInstalled,
                    &[("name", name), ("version", version)],
                ),
            };
            if !recorded {
                text.push(' ');
                text.push_str(&i18n::format(
                    locale,
                    Text::ModulesNotRecorded,
                    &[("name", name)],
                ));
            }
            for one in unlike {
                text.push(' ');
                text.push_str(&one.text(locale));
            }
            (text, false)
        }
        Notice::Removed(name) => (
            i18n::format(locale, Text::ModulesDoneRemoved, &[("name", name)]),
            false,
        ),
        Notice::Current {
            name,
            installed,
            listed,
        } => (
            i18n::format(
                locale,
                Text::ModulesDoneCurrent,
                &[("name", name), ("installed", installed), ("listed", listed)],
            ),
            false,
        ),
        Notice::InstallFailed { name, problem } => (
            i18n::format(
                locale,
                Text::ModulesFailedInstall,
                &[("name", name), ("detail", &detail(locale, problem, name))],
            ),
            true,
        ),
        Notice::RemoveFailed { name, problem } => {
            let why = match problem {
                // Removing it anyway is a command, and the question is which one.
                Problem::Said(text) if module_list::reason(text) == Some(Reason::Changed) => {
                    i18n::format(locale, Text::ModulesChangedRemove, &[("name", name)])
                }
                other => detail(locale, other, name),
            };
            (
                i18n::format(
                    locale,
                    Text::ModulesFailedRemove,
                    &[("name", name), ("detail", &why)],
                ),
                true,
            )
        }
        Notice::ListFailed(problem) => (
            i18n::format(
                locale,
                Text::ModulesListFailed,
                &[("detail", &list_detail(locale, problem))],
            ),
            true,
        ),
    }
}

fn standing_text(locale: Locale, standing: Standing) -> &'static str {
    i18n::text(
        locale,
        match standing {
            Standing::Official => Text::ModulesStandingOfficial,
            Standing::Community => Text::ModulesStandingCommunity,
            Standing::Unverified => Text::ModulesStandingUnverified,
        },
    )
}

/// `.wdg, .step`, or "nothing".
fn extensions_text(locale: Locale, list: &[String]) -> String {
    if list.is_empty() {
        return i18n::text(locale, Text::ModulesNothing).to_owned();
    }
    list.iter()
        .map(|extension| format!(".{extension}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn cannot_text(locale: Locale, cannot: Cannot, name: &str, unlisted: bool) -> Option<String> {
    let text = match cannot {
        // The row already says it was withdrawn, and why.
        Cannot::Withdrawn => return None,
        Cannot::OtherDutchman => i18n::text(locale, Text::ModulesCannotOther).to_owned(),
        Cannot::NoDownload => i18n::text(locale, Text::ModulesCannotNoDownload).to_owned(),
        Cannot::NeedsList => i18n::text(locale, Text::ModulesCannotNeedsList).to_owned(),
        Cannot::NotOurs => i18n::format(
            locale,
            if unlisted {
                Text::ModulesNotOursRemove
            } else {
                Text::ModulesNotOurs
            },
            &[("name", name)],
        ),
    };
    Some(text)
}

/// The systems a module has a download for, in plain words.
fn platforms_text(locale: Locale, entry: &Entry) -> String {
    let names: Vec<&str> = entry
        .files
        .keys()
        .map(|id| match id.as_str() {
            "x86_64-pc-windows-msvc" => i18n::text(locale, Text::ModulesPlatformWindows),
            "macos-universal" => i18n::text(locale, Text::ModulesPlatformMac),
            "x86_64-unknown-linux-gnu" => i18n::text(locale, Text::ModulesPlatformLinux),
            "aarch64-unknown-linux-gnu" => i18n::text(locale, Text::ModulesPlatformLinuxArm),
            // A system we have no words for yet is named as the list names it.
            other => other,
        })
        .collect();
    if names.is_empty() {
        return i18n::text(locale, Text::ModulesPlatformsNone).to_owned();
    }
    i18n::format(
        locale,
        Text::ModulesPlatforms,
        &[("list", &names.join(", "))],
    )
}

/// Why there is no button to install or update `row`, as its details say it.
fn missing_text(locale: Locale, row: &Row, offered: &Offer) -> Option<String> {
    let entry = &row.entry;
    let own = |text: Text| i18n::text(locale, text).to_owned();
    let reason = match missing(row, offered)? {
        Missing::Cannot(Cannot::Withdrawn) => i18n::format(
            locale,
            Text::ModulesWithdrawnRow,
            &[("reason", entry.withdrawn.as_deref().unwrap_or_default())],
        ),
        Missing::Cannot(cannot) => cannot_text(locale, cannot, &entry.name, false)?,
        Missing::Current => own(Text::ModulesNoButtonCurrent),
        Missing::Newer => own(Text::ModulesNoButtonNewer),
        Missing::Unknown => own(Text::ModulesNoButtonUnknown),
    };
    Some(i18n::format(
        locale,
        Text::ModulesNoButton,
        &[("reason", &reason)],
    ))
}

/// The lines of a module's details after its name and before its repository link.
fn details_lines(locale: Locale, row: &Row, offered: &Offer) -> Vec<String> {
    let entry = &row.entry;
    let fact = |text: Text, key: &str, value: &str| i18n::format(locale, text, &[(key, value)]);
    let mut lines = vec![
        entry.description.clone(),
        fact(
            Text::ModulesFactVersion,
            "value",
            &entry.version.to_string(),
        ),
        fact(Text::ModulesFactMadeBy, "value", &entry.author),
        fact(
            Text::ModulesStandingLine,
            "standing",
            standing_text(locale, entry.standing),
        ),
        fact(Text::ModulesFactLicense, "value", &entry.license),
        platforms_text(locale, entry),
        fact(
            Text::ModulesReads,
            "list",
            &extensions_text(locale, &entry.reads),
        ),
        fact(
            Text::ModulesWrites,
            "list",
            &extensions_text(locale, &entry.writes),
        ),
    ];
    // Only a module that writes is ever given an assembly.
    if !entry.writes.is_empty() {
        let text = match entry.assemblies {
            Some(true) => Text::ModulesAssembliesYes,
            Some(false) => Text::ModulesAssembliesNo,
            None => Text::ModulesAssembliesNotStated,
        };
        lines.push(i18n::text(locale, text).to_owned());
    }
    match (&row.installed_version, row.installed) {
        (Some(version), _) => lines.push(fact(
            Text::ModulesInstalled,
            "version",
            &version.to_string(),
        )),
        (None, true) => {
            lines.push(i18n::text(locale, Text::ModulesInstalledNoVersion).to_owned());
        }
        (None, false) => {}
    }
    lines.extend(missing_text(locale, row, offered));
    lines
}

/// The details of a module, and Close, which has the keyboard focus. True when it is pressed.
fn details_contents(
    ui: &mut egui::Ui,
    locale: Locale,
    row: &Row,
    offered: &Offer,
    look_alikes: &[String],
    focus: bool,
) -> bool {
    let entry = &row.entry;
    ui.heading(entry.display_name.as_str());
    ui.label(egui::RichText::new(entry.name.as_str()).weak());
    look_alikes_line(ui, locale, &entry.name, look_alikes);
    ui.add_space(4.0);
    let height = (ui.ctx().content_rect().height() - 220.0).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt("community-module-details-text")
        .max_height(height)
        .show(ui, |ui| {
            for line in details_lines(locale, row, offered) {
                ui.label(line);
            }
            let address = i18n::format(
                locale,
                Text::ModulesFactRepository,
                &[("value", &entry.repository)],
            );
            repository_link(ui, locale, entry, &address);
            if let Some(help) = &entry.help {
                let text = i18n::format(locale, Text::ModulesFactHelp, &[("value", help)]);
                let words = i18n::format(
                    locale,
                    Text::ModulesHelpAccessible,
                    &[("name", &entry.display_name)],
                );
                named_link(ui, &text, help, words);
            }
        });
    ui.add_space(8.0);
    let close = ui.button(i18n::text(locale, Text::ModulesDetailsClose));
    let words = i18n::format(
        locale,
        Text::ModulesDetailsCloseAccessible,
        &[("name", &entry.display_name)],
    );
    close
        .ctx
        .accesskit_node_builder(close.id, |node| node.set_label(words));
    if focus {
        close.request_focus();
    }
    close.clicked()
}

/// The link to a module's repository, shown as `text`.
fn repository_link(ui: &mut egui::Ui, locale: Locale, entry: &Entry, text: &str) -> egui::Response {
    let words = i18n::format(
        locale,
        Text::ModulesRepositoryAccessible,
        &[("name", &entry.display_name)],
    );
    named_link(ui, text, &entry.repository, words)
}

/// A warning when other names look like this one.
fn look_alikes_line(ui: &mut egui::Ui, locale: Locale, name: &str, others: &[String]) {
    if others.is_empty() {
        return;
    }
    let color = ui.visuals().warn_fg_color;
    ui.colored_label(
        color,
        i18n::format(
            locale,
            Text::ModulesLookAlikes,
            &[("name", name), ("list", &others.join(", "))],
        ),
    );
}

/// A link to `address`, shown as `text`, which a screen reader reads as `words`.
fn named_link(ui: &mut egui::Ui, text: &str, address: &str, words: String) -> egui::Response {
    let link = ui.hyperlink_to(text, address);
    // Selectable text turns the link's node into a plain label that is read by its value.
    link.ctx.accesskit_node_builder(link.id, |node| {
        node.set_role(egui::accesskit::Role::Link);
        node.clear_value();
        node.set_label(words);
    });
    link
}

// ---------------------------------------------------------------------------------------------
// The list

/// A button with its own screen-reader label ("Install Example Viewer"). True when pressed.
/// With `focus`, the keyboard focus goes to it (when it is on).
fn act_button(
    ui: &mut egui::Ui,
    locale: Locale,
    act: Act,
    display: &str,
    enabled: bool,
    focus: bool,
) -> bool {
    let (label, accessible) = match act {
        Act::Install => (Text::ModulesInstall, Text::ModulesInstallAccessible),
        Act::Update => (Text::ModulesUpdate, Text::ModulesUpdateAccessible),
        Act::Remove => (Text::ModulesRemove, Text::ModulesRemoveAccessible),
    };
    let words = i18n::format(locale, accessible, &[("name", display)]);
    let response = ui.add_enabled(enabled, egui::Button::new(i18n::text(locale, label)));
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words.clone()));
    if focus && enabled {
        response.request_focus();
    }
    if enabled {
        response.on_hover_text(words).clicked()
    } else {
        response
            .on_disabled_hover_text(i18n::text(locale, Text::ModulesWaitBusy))
            .clicked()
    }
}

/// The saved-copy line above the list, when this is the saved copy.
fn source_line(locale: Locale, loaded: &Loaded, online: bool) -> Option<String> {
    let age = age_text(locale, loaded.listing.saved_age?);
    Some(if online {
        i18n::format(locale, Text::ModulesSavedCopy, &[("age", &age)])
    } else {
        i18n::format(
            locale,
            Text::ModulesDownloadsOffSaved,
            &[("variable", module_list::NO_DOWNLOADS), ("age", &age)],
        )
    })
}

/// The list, what is installed and not on it, and the warnings. Returns the button pressed.
fn list_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    loaded: &Loaded,
    query: &str,
    online: bool,
    enabled: bool,
    restore: Option<&(Hit, String)>,
) -> Option<(Hit, String)> {
    let t = |text: Text| i18n::text(locale, text);
    let palette = theme::palette(ui);
    let danger = palette.danger;
    let mut pressed = None;
    if let Some(line) = source_line(locale, loaded, online) {
        ui.label(egui::RichText::new(line).color(palette.lantern_text));
        if online {
            if let Some(why) = &loaded.listing.problem {
                // Worded in the app's language where the module code gives a reason.
                let text = match module_list::reason(why) {
                    Some(Reason::NoConnection) => {
                        i18n::text(locale, Text::ModulesReasonNoConnection).to_owned()
                    }
                    _ => said(locale, why, ""),
                };
                ui.label(egui::RichText::new(text).weak().small());
            }
        }
    }
    for warning in &loaded.overview.warnings {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(i18n::format(
                    locale,
                    Text::ModulesWithdrawnWarning,
                    &[("name", &tidy(&warning.name))],
                ))
                .color(danger)
                .strong(),
            );
            ui.label(t(Text::ModulesWithdrawnAdvice));
        });
    }
    let fresh = loaded.fresh();
    if loaded.overview.rows.is_empty() {
        ui.label(t(Text::ModulesEmpty));
    }
    let mut shown = 0usize;
    for row in &loaded.overview.rows {
        if !matches(&row.entry, query) {
            continue;
        }
        shown += 1;
        let ours = loaded.scan.ours.contains(&row.entry.name);
        let offered = offer(row, ours, fresh);
        let wants = restore
            .filter(|(_, name)| *name == row.entry.name)
            .map(|(hit, _)| *hit);
        if let Some(hit) = row_ui(ui, locale, row, &offered, enabled, wants) {
            pressed = Some((hit, row.entry.name.clone()));
        }
    }
    if shown == 0 && !loaded.overview.rows.is_empty() {
        ui.label(t(Text::ModulesNoMatch));
    }
    let unlisted: Vec<_> = loaded
        .overview
        .unlisted
        .iter()
        .filter(|one| {
            query.trim().is_empty()
                || one
                    .name
                    .to_lowercase()
                    .contains(&query.trim().to_lowercase())
        })
        .collect();
    if !unlisted.is_empty() {
        ui.add_space(4.0);
        ui.strong(t(Text::ModulesUnlistedHeading));
        for one in unlisted {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                let name = tidy(&one.name);
                ui.label(match &one.version {
                    Some(version) => i18n::format(
                        locale,
                        Text::ModulesUnlistedVersion,
                        &[("name", &name), ("version", &version.to_string())],
                    ),
                    None => {
                        i18n::format(locale, Text::ModulesUnlistedNoVersion, &[("name", &name)])
                    }
                });
                if one.name == "electronics" {
                    ui.label(t(Text::ModulesElectronicsNote));
                } else if loaded.scan.ours.contains(&one.name) {
                    theme::control_row(ui, |ui| {
                        let focus = restore.is_some_and(|(_, wanted)| *wanted == one.name);
                        if act_button(ui, locale, Act::Remove, &name, enabled, focus) {
                            pressed = Some((Hit::Act(Act::Remove), one.name.clone()));
                        }
                    });
                } else if let Some(text) = cannot_text(locale, Cannot::NotOurs, &name, true) {
                    ui.label(text);
                }
            });
        }
    }
    for note in &loaded.listing.list.notes {
        ui.label(
            egui::RichText::new(i18n::format(
                locale,
                Text::ModulesLeftOut,
                &[("note", &tidy(note))],
            ))
            .weak()
            .small(),
        );
    }
    pressed
}

/// One listed module. Returns the button pressed.
fn row_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    row: &Row,
    offered: &Offer,
    enabled: bool,
    wants: Option<Hit>,
) -> Option<Hit> {
    let entry = &row.entry;
    let t = |text: Text| i18n::text(locale, text);
    let danger = theme::palette(ui).danger;
    let mut pressed = None;
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.strong(entry.display_name.as_str());
            ui.weak(format!("({})", entry.name));
        });
        ui.label(i18n::format(
            locale,
            Text::ModulesByLine,
            &[
                ("version", &entry.version.to_string()),
                ("author", &entry.author),
            ],
        ));
        ui.label(i18n::format(
            locale,
            Text::ModulesStandingLine,
            &[("standing", standing_text(locale, entry.standing))],
        ));
        ui.label(i18n::format(
            locale,
            Text::ModulesReads,
            &[("list", &extensions_text(locale, &entry.reads))],
        ));
        ui.label(i18n::format(
            locale,
            Text::ModulesWrites,
            &[("list", &extensions_text(locale, &entry.writes))],
        ));
        ui.label(entry.description.as_str());
        let link = repository_link(ui, locale, entry, t(Text::ModulesRepository));
        // The button that opened a question gives way to its row when it is gone.
        let target = match wants {
            Some(Hit::Act(act)) if offered.acts.contains(&act) => Some(Some(act)),
            Some(Hit::Act(_)) => Some(offered.acts.first().copied()),
            Some(Hit::Details) | None => None,
        };
        if target == Some(None) {
            link.request_focus();
        }
        if let Some(reason) = &entry.withdrawn {
            ui.label(
                egui::RichText::new(i18n::format(
                    locale,
                    Text::ModulesWithdrawnRow,
                    &[("reason", reason)],
                ))
                .color(danger)
                .strong(),
            );
        }
        match (&row.installed_version, row.installed) {
            (Some(version), _) => {
                ui.label(i18n::format(
                    locale,
                    Text::ModulesInstalled,
                    &[("version", &version.to_string())],
                ));
            }
            (None, true) => {
                ui.label(t(Text::ModulesInstalledNoVersion));
            }
            (None, false) => {}
        }
        if row.update {
            ui.label(i18n::format(
                locale,
                Text::ModulesUpdateAvailable,
                &[("version", &entry.version.to_string())],
            ));
        }
        if let Some(text) = offered
            .cannot
            .and_then(|cannot| cannot_text(locale, cannot, &entry.name, false))
        {
            ui.label(text);
        }
        theme::control_row(ui, |ui| {
            for act in &offered.acts {
                let focus = target == Some(Some(*act));
                if act_button(ui, locale, *act, &entry.display_name, enabled, focus) {
                    pressed = Some(Hit::Act(*act));
                }
            }
            // Only looks, so it is on while other work runs.
            let details = ui.button(t(Text::ModulesDetails));
            let words = i18n::format(
                locale,
                Text::ModulesDetailsAccessible,
                &[("name", &entry.display_name)],
            );
            details
                .ctx
                .accesskit_node_builder(details.id, |node| node.set_label(words));
            if wants == Some(Hit::Details) {
                details.request_focus();
            }
            if details.clicked() {
                pressed = Some(Hit::Details);
            }
        });
    });
    pressed
}

/// The question, with the facts and the warning the command line prints. Returns the answer.
fn confirm_contents(
    ui: &mut egui::Ui,
    locale: Locale,
    confirm: &Confirm,
    focus: bool,
) -> Option<bool> {
    let t = |text: Text| i18n::text(locale, text);
    let fact = |ui: &mut egui::Ui, text: Text, key: &str, value: &str| {
        ui.label(i18n::format(locale, text, &[(key, value)]));
    };
    match confirm {
        Confirm::Install(plan) => {
            let entry = &plan.entry;
            let (title, act) = if plan.replaces.is_some() {
                (Text::ModulesConfirmUpdateTitle, Act::Update)
            } else {
                (Text::ModulesConfirmInstallTitle, Act::Install)
            };
            ui.heading(i18n::format(
                locale,
                title,
                &[("name", &entry.display_name)],
            ));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(entry.name.as_str()).weak());
            look_alikes_line(ui, locale, &entry.name, &plan.look_alikes);
            fact(
                ui,
                Text::ModulesFactVersion,
                "value",
                &entry.version.to_string(),
            );
            fact(ui, Text::ModulesFactMadeBy, "value", &entry.author);
            fact(ui, Text::ModulesFactRepository, "value", &entry.repository);
            fact(ui, Text::ModulesFactLicense, "value", &entry.license);
            fact(
                ui,
                Text::ModulesStandingLine,
                "standing",
                standing_text(locale, entry.standing),
            );
            fact(
                ui,
                Text::ModulesReads,
                "list",
                &extensions_text(locale, &entry.reads),
            );
            fact(
                ui,
                Text::ModulesWrites,
                "list",
                &extensions_text(locale, &entry.writes),
            );
            fact(
                ui,
                Text::ModulesFactDownload,
                "size",
                &size_text(locale, plan.asset.size),
            );
            if let Some(old) = &plan.replaces {
                fact(ui, Text::ModulesFactReplaces, "version", old);
            }
            if let Some(changed) = &plan.changed {
                let warn = |ui: &mut egui::Ui, text: Text, old: &str, new: &str| {
                    ui.add_space(4.0);
                    let color = ui.visuals().warn_fg_color;
                    ui.colored_label(
                        color,
                        i18n::format(locale, text, &[("old", old), ("new", new)]),
                    );
                };
                if let Some(old) = &changed.repository {
                    warn(ui, Text::ModulesChangedRepository, old, &entry.repository);
                }
                if let Some(old) = &changed.author {
                    warn(ui, Text::ModulesChangedAuthor, old, &entry.author);
                }
            }
            ui.add_space(6.0);
            ui.strong(t(Text::ModulesBefore));
            ui.label(t(match entry.standing {
                Standing::Official => Text::ModulesWarningOfficial,
                Standing::Community | Standing::Unverified => Text::ModulesWarningOther,
            }));
            ui.add_space(8.0);
            buttons(ui, locale, act, &entry.display_name, focus)
        }
        Confirm::Remove { name, display } => {
            ui.heading(i18n::format(
                locale,
                Text::ModulesConfirmRemoveTitle,
                &[("name", display)],
            ));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(name.as_str()).weak());
            ui.label(t(Text::ModulesRemoveBody));
            ui.add_space(8.0);
            buttons(ui, locale, Act::Remove, display, focus)
        }
    }
}

/// Cancel, which has the keyboard focus, and the action.
fn buttons(
    ui: &mut egui::Ui,
    locale: Locale,
    act: Act,
    display: &str,
    focus: bool,
) -> Option<bool> {
    let mut answer = None;
    ui.horizontal(|ui| {
        let cancel = ui.button(i18n::text(locale, Text::ModulesCancel));
        if focus {
            cancel.request_focus();
        }
        if cancel.clicked() {
            answer = Some(false);
        }
        if act_button(ui, locale, act, display, true, false) {
            answer = Some(true);
        }
    });
    answer
}

// ---------------------------------------------------------------------------------------------
// Previews (screenshots and tests that only look)

/// Invented modules in fixed states, for screenshots.
#[cfg(feature = "test-support")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// A current list, one module installed with an update waiting.
    Fresh,
    /// The copy saved earlier, because the current list could not be got.
    Saved,
    /// Downloads turned off, with a saved copy.
    DownloadsOff,
    /// Downloads turned off and nothing saved.
    NoList,
    /// An install is running.
    Installing,
    /// The question before installing a community module.
    ConfirmInstall,
    /// The question before updating one.
    ConfirmUpdate,
    /// The question before removing one.
    ConfirmRemove,
    /// An install that failed.
    Failed,
    /// An installed module the list has withdrawn.
    Withdrawn,
}

#[cfg(feature = "test-support")]
fn invented(
    name: &str,
    display: &str,
    standing: &str,
    version: &str,
    platform: &str,
    interface: u64,
    withdrawn: Option<&str>,
) -> serde_json::Value {
    use serde_json::json;
    let mut files = serde_json::Map::new();
    files.insert(
        platform.to_owned(),
        json!({
            "url": format!(
                "https://github.com/example-studio/{name}/releases/download/v{version}/dutchman-{name}-{version}-{platform}.tar.gz"
            ),
            "sha256": "0".repeat(64),
            "size": 1_048_576,
        }),
    );
    let mut entry = json!({
        "name": name,
        "display_name": display,
        "description": "An invented module that only exists to show this window.",
        "author": "Example Studio",
        "repository": format!("https://github.com/example-studio/{name}"),
        "license": "MIT",
        "standing": standing,
        "reads": ["exv"],
        "writes": ["step", "csv"],
        "interface": interface,
        "version": version,
        "files": files,
    });
    if let (Some(reason), Some(fields)) = (withdrawn, entry.as_object_mut()) {
        fields.insert("withdrawn".to_owned(), json!({ "reason": reason }));
    }
    entry
}

#[cfg(feature = "test-support")]
impl Panel {
    /// Fixed states with invented modules. Nothing is read, fetched, or installed.
    pub fn preview(scene: Scene) -> Self {
        const HERE: &str = "x86_64-unknown-linux-gnu";
        let mut entries = vec![
            invented(
                "example-viewer",
                "Example Viewer",
                "community",
                "1.4.0",
                HERE,
                1,
                None,
            ),
            invented(
                "example-reports",
                "Example Reports",
                "official",
                "0.3.0",
                HERE,
                1,
                None,
            ),
            invented(
                "example-exporter",
                "Example Exporter",
                "unverified",
                "2.0.0",
                "x86_64-pc-windows-msvc",
                1,
                None,
            ),
            invented(
                "example-future",
                "Example Future",
                "community",
                "5.0.0",
                HERE,
                99,
                None,
            ),
        ];
        if scene == Scene::Withdrawn {
            entries.push(invented(
                "example-legacy",
                "Example Legacy",
                "community",
                "0.9.0",
                HERE,
                1,
                Some("It can damage the files it writes."),
            ));
        }
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schema": module_list::SCHEMA,
            "modules": entries,
        }))
        .unwrap_or_default();
        let list = module_list::parse(&bytes).unwrap_or_default();
        let version = |name: &str| {
            list.entries
                .iter()
                .find(|entry| entry.name == name)
                .map(|entry| entry.version.clone())
        };
        let seen = |name: &str, version: Option<module_list::Version>| Seen {
            name: name.to_owned(),
            version,
            path: PathBuf::from(format!("modules/dutchman-{name}")),
            problem: None,
            reads: None,
            writes: None,
        };
        // An older version of the viewer is installed, and a program of ours that the list
        // does not know.
        let old = module_list::Version::parse("1.2.0").ok();
        let mut found = vec![
            seen("example-viewer", old),
            seen("example-local", module_list::Version::parse("0.1.0").ok()),
        ];
        let mut ours = BTreeSet::from(["example-viewer".to_owned()]);
        if scene == Scene::Withdrawn {
            found.push(seen("example-legacy", version("example-legacy")));
            ours.insert("example-legacy".to_owned());
        }
        let saved_age = match scene {
            Scene::Saved => Some(3 * 3600),
            Scene::DownloadsOff => Some(2 * 86_400),
            _ => None,
        };
        let problem = (scene == Scene::Saved).then(|| {
            "We could not get the list of modules: there is no connection (io).".to_owned()
        });
        let listing = Listing {
            list,
            saved_age,
            problem,
        };
        let platform = Some(HERE);
        let env = Env {
            world: Arc::new(module_list::Live),
            scan: Arc::new(live_scan),
            folder: Some(PathBuf::from("modules")),
            cache: None,
            platform,
            online: !matches!(scene, Scene::DownloadsOff | Scene::NoList),
        };
        let mut panel = Self::new(env);
        panel.frozen = true;
        panel.force_open = true;
        if scene == Scene::NoList {
            panel.problem = Some(Problem::Said(String::new()));
            return panel;
        }
        let loaded = Loaded::new(listing, Scan { found, ours }, platform);
        let plan_for = |name: &str, replaces: Option<&str>| {
            loaded
                .overview
                .rows
                .iter()
                .find(|row| row.entry.name == name)
                .and_then(|row| {
                    let asset = row.entry.files.get(HERE)?.clone();
                    Some(Box::new(Plan {
                        entry: row.entry.clone(),
                        asset,
                        platform: HERE.to_owned(),
                        target: PathBuf::from(format!("modules/dutchman-{name}")),
                        replaces: replaces.map(str::to_owned),
                        replaces_other: false,
                        changed: None,
                        look_alikes: Vec::new(),
                    }))
                })
        };
        match scene {
            Scene::Installing => panel.doing = Some(Doing::Installing("example-reports".into())),
            Scene::ConfirmInstall => {
                panel.confirm = plan_for("example-reports", None).map(Confirm::Install)
            }
            Scene::ConfirmUpdate => {
                panel.confirm = plan_for("example-viewer", Some("1.2.0")).map(Confirm::Install)
            }
            Scene::ConfirmRemove => {
                panel.confirm = Some(Confirm::Remove {
                    name: "example-viewer".into(),
                    display: "Example Viewer".into(),
                })
            }
            Scene::Failed => {
                panel.notice = Some(Notice::InstallFailed {
                    name: "example-reports".into(),
                    problem: Problem::Said(
                        "The download's checksum (SHA-256) does not match the list. We stopped before opening it."
                            .into(),
                    ),
                })
            }
            _ => {}
        }
        // The question opens with Cancel focused, as it does when it was asked for.
        panel.focus_pending = panel.confirm.is_some();
        panel.loaded = Some(loaded);
        panel
    }
}

// ---------------------------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use dutchman_core::module_host::ModuleInfo;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::{json, Map, Value};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    const LINUX: &str = "x86_64-unknown-linux-gnu";

    /// The network, the clock, and a program's `info`, all made by the test.
    struct Fake {
        served: Mutex<BTreeMap<String, Vec<u8>>>,
        urls: Mutex<Vec<String>>,
        gets: AtomicUsize,
        panic_on_get: AtomicBool,
        now: AtomicU64,
    }

    impl Fake {
        fn serve(&self, url: &str, bytes: Vec<u8>) {
            self.served.lock().unwrap().insert(url.to_owned(), bytes);
        }
        fn unserve(&self, url: &str) {
            self.served.lock().unwrap().remove(url);
        }
        /// Moves the clock on by `seconds`.
        fn pass(&self, seconds: u64) {
            self.now.fetch_add(seconds, Ordering::SeqCst);
        }
        fn gets(&self) -> usize {
            self.gets.load(Ordering::SeqCst)
        }
        fn asked_for(&self, url: &str) -> bool {
            self.urls.lock().unwrap().iter().any(|asked| asked == url)
        }
    }

    impl World for Fake {
        fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<(), String> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            self.urls.lock().unwrap().push(url.to_owned());
            if self.panic_on_get.load(Ordering::SeqCst) {
                panic!("the test stopped the download");
            }
            let served = self.served.lock().unwrap();
            let bytes = served.get(url).ok_or("there is no connection (test)")?;
            if bytes.len() as u64 > limit {
                return Err("the download is larger than the list says".into());
            }
            out.write_all(bytes).map_err(|error| error.to_string())
        }

        fn info(&self, program: &Path, name: &str) -> Result<ModuleInfo, String> {
            let text = std::fs::read_to_string(program).map_err(|error| error.to_string())?;
            let mut words = text.split_whitespace();
            let (Some("program"), Some(found), Some(version)) =
                (words.next(), words.next(), words.next())
            else {
                return Err("not a test program".into());
            };
            assert_eq!(found, name);
            // A program with "unlike" after its version says other things than the list does.
            let unlike = words.next() == Some("unlike");
            Ok(ModuleInfo {
                name: name.to_owned(),
                display_name: None,
                version: module_list::Version::parse(version).map_err(|e| e.to_string())?,
                interface: 1,
                reads: vec!["exv".to_owned()],
                writes: vec![if unlike { "txt" } else { "step" }.to_owned()],
                assemblies: unlike,
                step_shapes: false,
                author: None,
                homepage: None,
            })
        }

        fn now(&self) -> u64 {
            self.now.load(Ordering::SeqCst)
        }
    }

    /// What is installed, read from the test programs' own text.
    fn fake_scan(folder: &Path) -> Vec<Seen> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let Ok(name) = dutchman_core::module_host::program_name(&path) else {
                continue;
            };
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let version = text
                .split_whitespace()
                .nth(2)
                .and_then(|version| module_list::Version::parse(version).ok());
            found.push(Seen {
                name,
                problem: version.is_none().then(|| "it did not answer".to_owned()),
                version,
                path,
                reads: None,
                writes: None,
            });
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }

    /// A module the tests can list, serve, and install.
    struct Module {
        name: String,
        version: String,
        program: Vec<u8>,
    }

    fn module(name: &str, version: &str) -> Module {
        Module {
            name: name.to_owned(),
            version: version.to_owned(),
            program: format!("program {name} {version}").into_bytes(),
        }
    }

    fn url_of(module: &Module) -> String {
        format!(
            "https://github.com/example-studio/{0}/releases/download/v{1}/dutchman-{0}-{1}-{LINUX}",
            module.name, module.version
        )
    }

    fn entry_of(module: &Module, display: &str) -> Value {
        let mut files = Map::new();
        files.insert(
            LINUX.to_owned(),
            json!({
                "url": url_of(module),
                "sha256": module_package::sha256_hex(&module.program),
                "size": module.program.len(),
            }),
        );
        json!({
            "name": module.name,
            "display_name": display,
            "description": "Reads invented viewer files.",
            "author": "Example Studio",
            "repository": format!("https://github.com/example-studio/{}", module.name),
            "license": "MIT",
            "standing": "community",
            "reads": ["exv"],
            "writes": ["step"],
            "interface": 1,
            "version": module.version,
            "files": files,
        })
    }

    fn index(entries: Vec<Value>) -> Vec<u8> {
        serde_json::to_vec(&json!({"schema": module_list::SCHEMA, "modules": entries})).unwrap()
    }

    /// A folder, a fake world, and the way to make a panel on them.
    struct Rig {
        _dir: tempfile::TempDir,
        folder: PathBuf,
        cache: PathBuf,
        world: Arc<Fake>,
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("modules");
        std::fs::create_dir_all(&folder).unwrap();
        Rig {
            cache: dir.path().join("cache").join("module-list.json"),
            folder,
            _dir: dir,
            world: Arc::new(Fake {
                served: Mutex::new(BTreeMap::new()),
                urls: Mutex::new(Vec::new()),
                gets: AtomicUsize::new(0),
                panic_on_get: AtomicBool::new(false),
                now: AtomicU64::new(1_700_000_000),
            }),
        }
    }

    impl Rig {
        /// Serves a list of these modules, and their downloads.
        fn list(&self, modules: &[(&Module, &str)]) {
            let entries = modules
                .iter()
                .map(|(module, display)| entry_of(module, display))
                .collect();
            self.world.serve(module_list::LIST_URL, index(entries));
            for (module, _) in modules {
                self.world.serve(&url_of(module), module.program.clone());
            }
        }

        fn env(&self, online: bool) -> Env {
            Env {
                world: self.world.clone(),
                scan: Arc::new(fake_scan),
                folder: Some(self.folder.clone()),
                cache: Some(self.cache.clone()),
                platform: Some(LINUX),
                online,
            }
        }

        fn panel(&self, online: bool) -> Panel {
            Panel::new(self.env(online))
        }

        /// A panel that has asked for the list and got it.
        fn opened(&self, online: bool) -> Panel {
            let mut panel = self.panel(online);
            panel.open(&egui::Context::default());
            settle(&mut panel);
            panel
        }

        fn program(&self, name: &str) -> PathBuf {
            self.folder.join(module_list::program_file(name))
        }

        /// What is in the modules folder, sorted.
        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.folder)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    /// Waits for the background work to finish and takes in its answer.
    fn settle(panel: &mut Panel) {
        for _ in 0..4000 {
            panel.receive();
            if !panel.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the background work did not finish");
    }

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    fn row<'a>(panel: &'a Panel, name: &str) -> &'a Row {
        panel
            .loaded
            .as_ref()
            .unwrap()
            .overview
            .rows
            .iter()
            .find(|row| row.entry.name == name)
            .unwrap()
    }

    fn offered(panel: &Panel, name: &str) -> Offer {
        let loaded = panel.loaded.as_ref().unwrap();
        offer(
            row(panel, name),
            loaded.scan.ours.contains(name),
            loaded.fresh(),
        )
    }

    /// Installs `module` through the panel, the way a person would: press, then agree.
    fn install_by_hand(panel: &mut Panel, name: &str) {
        let ctx = ctx();
        panel.press(Act::Install, name, &ctx);
        settle(panel);
        assert!(matches!(panel.confirm, Some(Confirm::Install(_))), "asked");
        panel.answer(true, &ctx);
        settle(panel);
    }

    // -----------------------------------------------------------------------------------------
    // Opening, and the three kinds of list

    #[test]
    fn nothing_is_fetched_until_the_section_is_opened_or_a_button_is_pressed() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut panel = rig.panel(true);
        panel.receive();
        assert!(!panel.busy());
        assert_eq!(rig.world.gets(), 0);
        // Drawing the closed section reads and fetches nothing either.
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 500.0))
            .build_state(
                |ctx, panel: &mut Panel| {
                    egui::CentralPanel::default().show(ctx, |ui| panel.ui(ui, Locale::En));
                },
                panel,
            );
        harness.run_steps(4);
        assert!(harness.query_all_by_label("Community modules").count() >= 1);
        assert_eq!(rig.world.gets(), 0);
        assert!(!harness.state().busy());
        assert!(harness.query_by_label("Check again").is_none());
        // Opening it asks for the list, once.
        harness
            .query_all_by_label("Community modules")
            .next()
            .unwrap()
            .click_accesskit();
        harness.run_steps(4);
        settle(harness.state_mut());
        harness.run_steps(4);
        assert_eq!(rig.world.gets(), 1);
        assert!(harness.state().loaded.is_some());
        harness.get_by_label("Check again");
        harness.run_steps(4);
        assert_eq!(rig.world.gets(), 1, "drawing again does not fetch again");
    }

    #[test]
    fn a_fresh_list_is_shown_and_saved_for_later() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let panel = rig.opened(true);
        let loaded = panel.loaded.as_ref().unwrap();
        assert!(loaded.fresh());
        assert_eq!(loaded.overview.rows.len(), 1);
        assert_eq!(source_line(Locale::En, loaded, true), None);
        assert!(rig.cache.is_file(), "the copy is kept for offline use");
        assert_eq!(offered(&panel, "example-viewer").acts, [Act::Install]);
    }

    #[test]
    fn the_saved_copy_is_shown_with_its_age_and_nothing_can_be_installed_from_it() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut first = rig.opened(true);
        install_by_hand(&mut first, "example-viewer");
        // The connection goes away, and five hours pass.
        rig.world.unserve(module_list::LIST_URL);
        rig.world.pass(5 * 3600 + 10);
        let panel = rig.opened(true);
        let loaded = panel.loaded.as_ref().unwrap();
        assert!(!loaded.fresh());
        assert_eq!(loaded.listing.saved_age, Some(5 * 3600 + 10));
        assert!(loaded.listing.problem.is_some());
        let line = source_line(Locale::En, loaded, true).unwrap();
        assert!(line.contains("saved 5 hours ago"), "{line}");
        let line = source_line(Locale::De, loaded, true).unwrap();
        assert!(line.contains("vor 5 Stunden"), "{line}");
        // Two days on, it says days.
        rig.world.pass(2 * 86_400);
        let later = rig.opened(true);
        let line = source_line(Locale::En, later.loaded.as_ref().unwrap(), true).unwrap();
        assert!(line.contains("saved 2 days ago"), "{line}");
        assert!(!line.contains("DUTCHMAN_NO_DOWNLOADS"), "{line}");
        // It can still be removed.
        assert_eq!(offered(&panel, "example-viewer").acts, [Act::Remove]);
        // A module that is not installed cannot be installed from the saved copy.
        let other = module("example-sheets", "1.0.0");
        let mut entries = vec![
            entry_of(&viewer, "Example Viewer"),
            entry_of(&other, "Sheets"),
        ];
        entries.reverse();
        let list = module_list::parse(&index(entries)).unwrap();
        let overview = module_list::overview(&list, &fake_scan(&rig.folder), Some(LINUX));
        let sheets = overview
            .rows
            .iter()
            .find(|row| row.entry.name == "example-sheets")
            .unwrap();
        assert_eq!(
            offer(sheets, false, false),
            Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::NeedsList)
            }
        );
    }

    #[test]
    fn with_no_connection_and_no_saved_copy_the_window_says_so() {
        let rig = rig();
        let panel = rig.opened(true);
        assert!(panel.loaded.is_none());
        let problem = panel.problem.clone().unwrap();
        let text = list_problem_text(Locale::En, &problem, true);
        assert!(text.contains("not available"), "{text}");
        assert!(text.contains("no saved copy"), "{text}");
        assert!(!panel.busy());
    }

    #[test]
    fn with_downloads_off_nothing_is_fetched_and_the_saved_copy_is_shown() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        // No saved copy yet.
        let panel = rig.opened(false);
        assert_eq!(rig.world.gets(), 0);
        assert!(panel.loaded.is_none());
        for locale in [Locale::En, Locale::De] {
            let text = list_problem_text(locale, panel.problem.as_ref().unwrap(), false);
            assert!(text.contains("DUTCHMAN_NO_DOWNLOADS"), "{text}");
            assert!(!text.contains('{'), "{text}");
        }
        // With one, it is shown, and says why.
        drop(rig.opened(true));
        let before = rig.world.gets();
        let panel = rig.opened(false);
        assert_eq!(rig.world.gets(), before, "nothing was fetched");
        let loaded = panel.loaded.as_ref().unwrap();
        for locale in [Locale::En, Locale::De] {
            let line = source_line(locale, loaded, false).unwrap();
            assert!(line.contains("DUTCHMAN_NO_DOWNLOADS"), "{line}");
            assert!(!line.contains('{'), "{line}");
        }
        assert_eq!(
            offered(&panel, "example-viewer"),
            Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::NeedsList)
            }
        );
    }

    #[test]
    fn a_refresh_that_fails_keeps_the_list_on_screen() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut panel = rig.opened(true);
        rig.world.panic_on_get.store(true, Ordering::SeqCst);
        panel.check_again(&ctx());
        settle(&mut panel);
        assert!(panel.loaded.is_some());
        assert_eq!(
            panel.notice,
            Some(Notice::ListFailed(Problem::Stopped)),
            "a worker that stops without an answer is a failure, not a hang"
        );
        assert!(!panel.busy());
    }

    // -----------------------------------------------------------------------------------------
    // What each row offers

    fn rows_for(modules: Vec<Value>, found: &[(&str, &str)], platform: Option<&str>) -> Vec<Row> {
        let list = module_list::parse(&index(modules)).unwrap();
        assert!(list.notes.is_empty(), "{:?}", list.notes);
        let found: Vec<Seen> = found
            .iter()
            .map(|(name, version)| Seen {
                name: (*name).to_owned(),
                version: module_list::Version::parse(version).ok(),
                path: PathBuf::from(format!("/m/dutchman-{name}")),
                problem: None,
                reads: None,
                writes: None,
            })
            .collect();
        module_list::overview(&list, &found, platform).rows
    }

    #[test]
    fn every_row_state_has_its_buttons_or_its_reason() {
        let current = module("example-viewer", "2.0.0");
        let base = entry_of(&current, "Example Viewer");
        let with = |key: &str, value: Value| {
            let mut entry = base.clone();
            entry[key] = value;
            entry
        };
        let only = |rows: Vec<Row>| rows.into_iter().next().unwrap();
        // Not installed and installable.
        let row = only(rows_for(vec![base.clone()], &[], Some(LINUX)));
        assert_eq!(
            offer(&row, false, true),
            Offer {
                acts: vec![Act::Install],
                cannot: None
            }
        );
        // Not installed, and only the saved list.
        assert_eq!(offer(&row, false, false).cannot, Some(Cannot::NeedsList));
        assert!(offer(&row, false, false).acts.is_empty());
        // No download for this computer, or this computer is not known.
        let row = only(rows_for(vec![base.clone()], &[], Some("macos-universal")));
        assert_eq!(offer(&row, false, true).cannot, Some(Cannot::NoDownload));
        let row = only(rows_for(vec![base.clone()], &[], None));
        assert_eq!(offer(&row, false, true).cannot, Some(Cannot::NoDownload));
        // Another module interface.
        let row = only(rows_for(
            vec![with("interface", json!(99))],
            &[],
            Some(LINUX),
        ));
        assert_eq!(offer(&row, false, true).cannot, Some(Cannot::OtherDutchman));
        // Withdrawn and not installed: no install, and no button.
        let row = only(rows_for(
            vec![with("withdrawn", json!({"reason": "It is unsafe."}))],
            &[],
            Some(LINUX),
        ));
        assert_eq!(
            offer(&row, false, true),
            Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::Withdrawn)
            }
        );
        // Installed and current: Remove.
        let row = only(rows_for(
            vec![base.clone()],
            &[("example-viewer", "2.0.0")],
            Some(LINUX),
        ));
        assert_eq!(
            offer(&row, true, true),
            Offer {
                acts: vec![Act::Remove],
                cannot: None
            }
        );
        // Installed and older: Update, with Remove.
        let row = only(rows_for(
            vec![base.clone()],
            &[("example-viewer", "1.0.0")],
            Some(LINUX),
        ));
        assert_eq!(
            offer(&row, true, true),
            Offer {
                acts: vec![Act::Update, Act::Remove],
                cannot: None
            }
        );
        // The same from the saved list: Remove, and why not Update.
        assert_eq!(
            offer(&row, true, false),
            Offer {
                acts: vec![Act::Remove],
                cannot: Some(Cannot::NeedsList)
            }
        );
        // Installed by someone else: nothing, and the command that does it.
        assert_eq!(
            offer(&row, false, true),
            Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::NotOurs)
            }
        );
        // Installed and withdrawn: Remove only, never an update.
        let row = only(rows_for(
            vec![with("withdrawn", json!({"reason": "It is unsafe."}))],
            &[("example-viewer", "1.0.0")],
            Some(LINUX),
        ));
        assert_eq!(
            offer(&row, true, true),
            Offer {
                acts: vec![Act::Remove],
                cannot: None
            }
        );
    }

    #[test]
    fn a_row_that_was_not_installed_by_us_names_the_commands_and_not_a_button() {
        for locale in [Locale::En, Locale::De] {
            let text = cannot_text(locale, Cannot::NotOurs, "example-viewer", false).unwrap();
            assert!(text.contains("dutchman module install example-viewer --force"));
            assert!(text.contains("dutchman module remove example-viewer --force"));
            let text = cannot_text(locale, Cannot::NotOurs, "example-local", true).unwrap();
            assert!(!text.contains("module install"), "{text}");
            assert!(text.contains("dutchman module remove example-local --force"));
            assert!(!text.contains('{'));
            for cannot in [Cannot::OtherDutchman, Cannot::NoDownload, Cannot::NeedsList] {
                let text = cannot_text(locale, cannot, "x", false).unwrap();
                assert!(!text.is_empty() && !text.contains('{'), "{text}");
            }
        }
        // The withdrawn row already says it, with the reason.
        assert_eq!(cannot_text(Locale::En, Cannot::Withdrawn, "x", false), None);
    }

    // -----------------------------------------------------------------------------------------
    // Search

    #[test]
    fn search_finds_by_name_author_description_and_extension() {
        let widget = module("example-viewer", "1.0.0");
        let list = module_list::parse(&index(vec![entry_of(&widget, "Example Viewer")])).unwrap();
        let entry = list.entries.first().unwrap();
        for query in [
            "",
            "   ",
            "viewer",
            "EXAMPLE",
            "studio",
            "invented",
            "exv",
            ".exv",
            ".step",
            "step",
            "example studio",
            "viewer .step",
        ] {
            assert!(matches(entry, query), "{query:?} should match");
        }
        for query in ["missing", "viewer missing", ".dwg", "exvv"] {
            assert!(!matches(entry, query), "{query:?} should not match");
        }
    }

    // -----------------------------------------------------------------------------------------
    // Asking first, one at a time

    #[test]
    fn nothing_is_downloaded_or_installed_until_the_person_agrees() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        let ctx = ctx();
        panel.press(Act::Install, "example-viewer", &ctx);
        settle(&mut panel);
        // The question is up, with the facts, and nothing but the list was fetched.
        let Some(Confirm::Install(plan)) = &panel.confirm else {
            panic!("the question was not asked: {:?}", panel.notice);
        };
        assert_eq!(plan.entry.name, "example-viewer");
        assert!(plan.replaces.is_none());
        assert!(!rig.world.asked_for(&url_of(&viewer)));
        assert!(rig.files().is_empty());
        // Saying no changes nothing, and asks nothing more.
        panel.answer(false, &ctx);
        assert!(panel.confirm.is_none() && !panel.busy());
        assert!(!rig.world.asked_for(&url_of(&viewer)));
        assert!(rig.files().is_empty());
        // Answering when nothing was asked does nothing either.
        panel.answer(true, &ctx);
        assert!(!panel.busy());
        assert!(rig.files().is_empty());
        // Yes installs it, and the row follows.
        install_by_hand(&mut panel, "example-viewer");
        assert!(rig.world.asked_for(&url_of(&viewer)));
        assert!(rig.program("example-viewer").is_file());
        assert_eq!(
            panel.notice,
            Some(Notice::Installed {
                name: "example-viewer".into(),
                version: "1.0.0".into(),
                from: None,
                recorded: true,
                unlike: Vec::new(),
            })
        );
        assert!(row(&panel, "example-viewer").installed);
        assert_eq!(offered(&panel, "example-viewer").acts, [Act::Remove]);
    }

    #[test]
    fn an_update_asks_and_says_which_version_it_replaces() {
        let rig = rig();
        let old = module("example-viewer", "1.0.0");
        rig.list(&[(&old, "Example Viewer")]);
        let mut panel = rig.opened(true);
        install_by_hand(&mut panel, "example-viewer");
        let new = module("example-viewer", "1.1.0");
        rig.list(&[(&new, "Example Viewer")]);
        panel.check_again(&ctx());
        settle(&mut panel);
        assert_eq!(
            offered(&panel, "example-viewer").acts,
            [Act::Update, Act::Remove]
        );
        let ctx = ctx();
        panel.press(Act::Update, "example-viewer", &ctx);
        settle(&mut panel);
        let Some(Confirm::Install(plan)) = &panel.confirm else {
            panic!("not asked");
        };
        assert_eq!(plan.replaces.as_deref(), Some("1.0.0"));
        assert!(!rig.world.asked_for(&url_of(&new)));
        panel.answer(true, &ctx);
        settle(&mut panel);
        let (text, bad) = notice_text(Locale::En, panel.notice.as_ref().unwrap());
        assert_eq!(text, "Updated example-viewer from 1.0.0 to 1.1.0.");
        assert!(!bad);
        assert!(!row(&panel, "example-viewer").update);
    }

    #[test]
    fn an_install_says_what_the_program_says_otherwise() {
        let rig = rig();
        let mut viewer = module("example-viewer", "1.0.0");
        viewer.program = b"program example-viewer 1.0.0 unlike".to_vec();
        let mut entry = entry_of(&viewer, "Example Viewer");
        entry["assemblies"] = json!(false);
        rig.world.serve(module_list::LIST_URL, index(vec![entry]));
        rig.world.serve(&url_of(&viewer), viewer.program.clone());
        let mut panel = rig.opened(true);
        install_by_hand(&mut panel, "example-viewer");
        let (text, bad) = notice_text(Locale::En, panel.notice.as_ref().unwrap());
        assert_eq!(
            text,
            "Installed example-viewer 1.0.0. The list says it writes .step, and the program says \
             it writes .txt. The list says it doesn't take assemblies, and the program says it does."
        );
        assert!(!bad);
        assert!(row(&panel, "example-viewer").installed);
    }

    #[test]
    fn an_update_from_another_repository_carries_the_warning() {
        let rig = rig();
        let old = module("example-viewer", "1.0.0");
        rig.list(&[(&old, "Example Viewer")]);
        let mut panel = rig.opened(true);
        install_by_hand(&mut panel, "example-viewer");
        let new = module("example-viewer", "1.1.0");
        let url = format!(
            "https://github.com/someone-else/example-viewer/releases/download/v1.1.0/dutchman-example-viewer-1.1.0-{LINUX}"
        );
        let mut entry = entry_of(&new, "Example Viewer");
        entry["repository"] = json!("https://github.com/someone-else/example-viewer");
        entry["files"][LINUX]["url"] = json!(url);
        rig.world.serve(module_list::LIST_URL, index(vec![entry]));
        rig.world.serve(&url, new.program.clone());
        panel.check_again(&ctx());
        settle(&mut panel);
        let ctx = ctx();
        panel.press(Act::Update, "example-viewer", &ctx);
        settle(&mut panel);
        let Some(Confirm::Install(plan)) = &panel.confirm else {
            panic!("not asked");
        };
        let changed = plan.changed.as_ref().expect("the change is carried");
        assert_eq!(
            changed.repository.as_deref(),
            Some("https://github.com/example-studio/example-viewer")
        );
        assert_eq!(changed.author, None);
        // Both languages have the words.
        for locale in [Locale::En, Locale::De] {
            let text = i18n::format(
                locale,
                Text::ModulesChangedRepository,
                &[("old", "OLD"), ("new", "NEW")],
            );
            assert!(text.contains("OLD") && text.contains("NEW"), "{text}");
        }
    }

    #[test]
    fn only_one_piece_of_work_runs_at_a_time() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut panel = rig.panel(true);
        let ctx = ctx();
        assert!(panel.begin(Request::Load, &ctx));
        assert!(panel.busy());
        assert!(
            !panel.begin(Request::Load, &ctx),
            "a second load is refused"
        );
        assert!(!panel.begin(Request::Prepare("example-viewer".into()), &ctx));
        // Buttons pressed meanwhile do nothing.
        panel.press(Act::Install, "example-viewer", &ctx);
        panel.press(Act::Remove, "example-viewer", &ctx);
        assert!(panel.confirm.is_none());
        settle(&mut panel);
        assert_eq!(rig.world.gets(), 1, "one list fetch, not three");
        // Two presses before the check comes back start one check.
        panel.press(Act::Install, "example-viewer", &ctx);
        panel.press(Act::Install, "example-viewer", &ctx);
        settle(&mut panel);
        assert_eq!(rig.world.gets(), 2);
        // Two yeses start one install.
        panel.answer(true, &ctx);
        panel.answer(true, &ctx);
        settle(&mut panel);
        assert_eq!(rig.world.gets(), 3, "the download was fetched once");
        assert_eq!(rig.files().len(), 2);
    }

    #[test]
    fn a_failed_install_keeps_the_old_state_and_says_why() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        // The download is not what the list says.
        rig.world
            .serve(&url_of(&viewer), b"something else entirely".to_vec());
        install_by_hand(&mut panel, "example-viewer");
        let Some(Notice::InstallFailed { name, problem }) = panel.notice.clone() else {
            panic!("expected a failure, got {:?}", panel.notice);
        };
        assert_eq!(name, "example-viewer");
        let (text, bad) = notice_text(Locale::En, &Notice::InstallFailed { name, problem });
        assert!(bad);
        assert!(
            text.starts_with("example-viewer was not installed."),
            "{text}"
        );
        assert!(text.contains("not what the list says"), "{text}");
        assert!(rig.files().is_empty(), "nothing was left behind");
        assert!(!row(&panel, "example-viewer").installed);
        assert_eq!(offered(&panel, "example-viewer").acts, [Act::Install]);
        assert!(panel.confirm.is_none() && !panel.busy());
        // The same again with the file served properly works.
        rig.world.serve(&url_of(&viewer), viewer.program.clone());
        install_by_hand(&mut panel, "example-viewer");
        assert!(rig.program("example-viewer").is_file());
    }

    #[test]
    fn an_install_needs_the_current_list_even_when_the_window_has_an_old_one() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        // The connection drops after the list was shown.
        rig.world.unserve(module_list::LIST_URL);
        let ctx = ctx();
        panel.press(Act::Install, "example-viewer", &ctx);
        settle(&mut panel);
        assert!(
            panel.confirm.is_none(),
            "no question without a current list"
        );
        let Some(Notice::InstallFailed { problem, .. }) = &panel.notice else {
            panic!("expected a failure, got {:?}", panel.notice);
        };
        assert_eq!(problem, &Problem::NeedsList);
        for locale in [Locale::En, Locale::De] {
            let text = detail(locale, problem, "example-viewer");
            assert!(!text.is_empty() && !text.contains('{'), "{text}");
        }
        assert!(detail(Locale::En, problem, "x").contains("current list"));
        assert!(rig.files().is_empty());
    }

    #[test]
    fn an_up_to_date_module_is_reported_and_nothing_changes() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        install_by_hand(&mut panel, "example-viewer");
        // Pressed from a window that had not seen the install yet.
        panel.press(Act::Install, "example-viewer", &ctx());
        settle(&mut panel);
        assert!(panel.confirm.is_none());
        let (text, bad) = notice_text(Locale::En, panel.notice.as_ref().unwrap());
        assert!(text.contains("already installed"), "{text}");
        assert!(!bad);
    }

    #[test]
    fn closing_the_window_in_the_middle_of_an_install_leaves_no_half_installed_module() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        let ctx = ctx();
        panel.press(Act::Install, "example-viewer", &ctx);
        settle(&mut panel);
        panel.answer(true, &ctx);
        // The window, and so the receiving end, goes away while the work runs.
        drop(panel);
        let mut expected = vec![
            module_list::INSTALLED_FILE.to_owned(),
            module_list::program_file("example-viewer"),
        ];
        expected.sort();
        let mut settled = false;
        for _ in 0..2000 {
            if rig.files() == expected {
                settled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(settled, "{:?}", rig.files());
        assert_eq!(
            std::fs::read(rig.program("example-viewer")).unwrap(),
            viewer.program
        );
        assert!(module_list::ours(&rig.folder).contains("example-viewer"));
    }

    #[test]
    fn work_that_stops_without_an_answer_ends_as_a_failure_and_frees_the_window() {
        let rig = rig();
        rig.world.panic_on_get.store(true, Ordering::SeqCst);
        let mut panel = rig.panel(true);
        panel.open(&ctx());
        settle(&mut panel);
        assert_eq!(panel.problem, Some(Problem::Stopped));
        let text = list_problem_text(Locale::En, &Problem::Stopped, true);
        assert!(text.contains("stopped unexpectedly"), "{text}");
        // And the next press works.
        rig.world.panic_on_get.store(false, Ordering::SeqCst);
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        panel.check_again(&ctx());
        settle(&mut panel);
        assert!(panel.loaded.is_some());
        assert_eq!(panel.problem, None);
    }

    // -----------------------------------------------------------------------------------------
    // Withdrawn, removing, programs of other people

    fn install_then_withdraw(rig: &Rig) -> Panel {
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut panel = rig.opened(true);
        install_by_hand(&mut panel, "example-viewer");
        let mut withdrawn = entry_of(&viewer, "Example Viewer");
        withdrawn["withdrawn"] = json!({"reason": "It can damage the files it writes."});
        rig.world
            .serve(module_list::LIST_URL, index(vec![withdrawn]));
        panel.check_again(&ctx());
        settle(&mut panel);
        panel
    }

    #[test]
    fn an_installed_module_the_list_withdrew_gets_a_warning_with_the_reason_and_only_remove() {
        let rig = rig();
        let panel = install_then_withdraw(&rig);
        let loaded = panel.loaded.as_ref().unwrap();
        assert_eq!(loaded.overview.warnings.len(), 1);
        let warning = loaded.overview.warnings.first().unwrap();
        assert_eq!(warning.name, "example-viewer");
        assert_eq!(warning.reason, "It can damage the files it writes.");
        assert_eq!(
            offered(&panel, "example-viewer"),
            Offer {
                acts: vec![Act::Remove],
                cannot: None
            }
        );
        // The words, in both languages, carry the reason.
        for locale in [Locale::En, Locale::De] {
            let text = i18n::format(
                locale,
                Text::ModulesWithdrawnWarning,
                &[("name", &warning.name)],
            );
            assert!(text.contains("example-viewer"));
            assert!(
                !text.contains('{') && !text.contains(&warning.reason),
                "{text}"
            );
            // The reason is on the row, once.
            let row_text = i18n::format(
                locale,
                Text::ModulesWithdrawnRow,
                &[("reason", &warning.reason)],
            );
            assert!(row_text.contains(&warning.reason));
        }
    }

    #[test]
    fn a_withdrawn_module_that_is_not_installed_cannot_be_installed() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        let mut withdrawn = entry_of(&viewer, "Example Viewer");
        withdrawn["withdrawn"] = json!({"reason": "It is unsafe."});
        rig.world
            .serve(module_list::LIST_URL, index(vec![withdrawn]));
        rig.world.serve(&url_of(&viewer), viewer.program.clone());
        let mut panel = rig.opened(true);
        assert_eq!(
            offered(&panel, "example-viewer").cannot,
            Some(Cannot::Withdrawn)
        );
        assert!(panel.loaded.as_ref().unwrap().overview.warnings.is_empty());
        // Even if it is pressed anyway, the check refuses it and nothing is asked.
        panel.press(Act::Install, "example-viewer", &ctx());
        settle(&mut panel);
        assert!(panel.confirm.is_none());
        assert!(matches!(panel.notice, Some(Notice::InstallFailed { .. })));
        assert!(rig.files().is_empty());
    }

    #[test]
    fn removing_asks_once_and_only_a_yes_removes() {
        let rig = rig();
        let mut panel = install_then_withdraw(&rig);
        let ctx = ctx();
        panel.press(Act::Remove, "example-viewer", &ctx);
        let Some(Confirm::Remove { name, display }) = &panel.confirm else {
            panic!("not asked");
        };
        assert_eq!(
            (name.as_str(), display.as_str()),
            ("example-viewer", "Example Viewer")
        );
        assert!(!panel.busy());
        assert!(rig.program("example-viewer").is_file());
        panel.answer(false, &ctx);
        assert!(rig.program("example-viewer").is_file());
        assert!(panel.notice.is_none());
        panel.press(Act::Remove, "example-viewer", &ctx);
        panel.answer(true, &ctx);
        settle(&mut panel);
        assert!(!rig.program("example-viewer").exists());
        assert_eq!(panel.notice, Some(Notice::Removed("example-viewer".into())));
        assert!(!row(&panel, "example-viewer").installed);
        assert!(panel.loaded.as_ref().unwrap().overview.warnings.is_empty());
        assert_eq!(rig.files(), [module_list::INSTALLED_FILE]);
    }

    #[test]
    fn a_removal_that_fails_leaves_the_program_and_says_why() {
        let rig = rig();
        let mut panel = install_then_withdraw(&rig);
        let ctx = ctx();
        panel.press(Act::Remove, "example-viewer", &ctx);
        // The program changes while the question is open.
        std::fs::write(
            rig.program("example-viewer"),
            b"program example-viewer 1.0.0 edited",
        )
        .unwrap();
        panel.answer(true, &ctx);
        settle(&mut panel);
        assert!(rig.program("example-viewer").is_file());
        let Some(notice @ Notice::RemoveFailed { .. }) = &panel.notice else {
            panic!("{:?}", panel.notice);
        };
        let (text, bad) = notice_text(Locale::En, notice);
        assert!(
            bad && text.starts_with("example-viewer was not removed."),
            "{text}"
        );
        assert!(text.contains("--force"), "{text}");
        // The window still shows it as installed; the next look sees it is no longer ours.
        assert!(row(&panel, "example-viewer").installed);
    }

    #[test]
    fn a_program_we_did_not_install_has_no_buttons_and_is_not_touched() {
        let rig = rig();
        std::fs::write(rig.program("example-local"), b"program example-local 0.1.0").unwrap();
        std::fs::write(
            rig.program("example-viewer"),
            b"program example-viewer 0.5.0",
        )
        .unwrap();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let panel = rig.opened(true);
        let loaded = panel.loaded.as_ref().unwrap();
        assert!(loaded.scan.ours.is_empty());
        assert_eq!(
            offered(&panel, "example-viewer"),
            Offer {
                acts: Vec::new(),
                cannot: Some(Cannot::NotOurs)
            }
        );
        assert_eq!(loaded.overview.unlisted.len(), 1);
        assert_eq!(
            loaded.overview.unlisted.first().unwrap().name,
            "example-local"
        );
    }

    // -----------------------------------------------------------------------------------------
    // Words

    #[test]
    fn every_notice_and_age_has_words_in_both_languages() {
        let problems = [
            Problem::NoFolder,
            Problem::Stopped,
            Problem::Said("Something plain.\u{1b}[31m".into()),
        ];
        let mut notices = vec![
            Notice::Installed {
                name: "a".into(),
                version: "1.0.0".into(),
                from: None,
                recorded: false,
                unlike: vec![
                    Unlike::Reads {
                        listed: vec!["exv".into()],
                        said: Vec::new(),
                    },
                    Unlike::Writes {
                        listed: vec!["step".into()],
                        said: vec!["txt".into()],
                    },
                    Unlike::Assemblies(true),
                    Unlike::Assemblies(false),
                ],
            },
            Notice::Installed {
                name: "a".into(),
                version: "1.0.0".into(),
                from: Some("0.9.0".into()),
                recorded: true,
                unlike: Vec::new(),
            },
            Notice::Removed("a".into()),
            Notice::Current {
                name: "a".into(),
                installed: "1.0.0".into(),
                listed: "1.0.0".into(),
            },
        ];
        for problem in &problems {
            notices.push(Notice::InstallFailed {
                name: "a".into(),
                problem: problem.clone(),
            });
            notices.push(Notice::RemoveFailed {
                name: "a".into(),
                problem: problem.clone(),
            });
            notices.push(Notice::ListFailed(problem.clone()));
        }
        for locale in [Locale::En, Locale::De] {
            for notice in &notices {
                let (text, _) = notice_text(locale, notice);
                assert!(!text.is_empty() && !text.contains('{'), "{text}");
                assert!(!text.chars().any(char::is_control), "{text:?}");
            }
            for seconds in [0, 59, 60, 119, 3600, 7200, 86_400, 3 * 86_400] {
                let text = age_text(locale, seconds);
                assert!(!text.is_empty() && !text.contains('{'), "{text}");
            }
            for doing in [
                Doing::Loading,
                Doing::Checking("a".into()),
                Doing::Installing("a".into()),
                Doing::Removing("a".into()),
            ] {
                assert!(!doing_text(locale, &doing).contains('{'));
            }
        }
        assert_eq!(age_text(Locale::En, 5), "less than a minute");
        assert_eq!(age_text(Locale::En, 60), "1 minute");
        assert_eq!(age_text(Locale::En, 3 * 3600), "3 hours");
        assert_eq!(age_text(Locale::De, 86_400), "1 Tag");
        assert_eq!(age_text(Locale::De, 2 * 86_400), "2 Tagen");
        // The notice the command line gives for a record that could not be saved says the
        // same thing about `--force`.
        let (text, _) = notice_text(Locale::En, &notices[0]);
        assert!(text.contains("dutchman module remove a --force"), "{text}");
    }

    #[test]
    fn text_from_modules_is_shown_without_control_characters_and_cut_short() {
        assert_eq!(tidy("a\u{1b}[31mb\nc"), "a[31mbc");
        assert_eq!(tidy(&"x".repeat(5000)).chars().count(), MAX_DETAIL);
    }

    // -----------------------------------------------------------------------------------------
    // The window

    fn window(
        rig: &Rig,
        locale: Locale,
        width: f32,
        height: f32,
    ) -> egui_kittest::Harness<'static, Panel> {
        let mut panel = rig.panel(true);
        panel.force_open = true;
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(width, height))
            .build_state(
                move |ctx, panel: &mut Panel| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| panel.ui(ui, locale));
                    });
                },
                panel,
            );
        harness.run_steps(3);
        settle(harness.state_mut());
        harness.run_steps(3);
        harness
    }

    #[test]
    fn the_window_shows_what_a_row_needs_and_a_button_per_state() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut h = window(&rig, Locale::En, 700.0, 900.0);
        assert!(h.query_all_by_label("Community modules").count() >= 1);
        h.get_by_label(i18n::text(Locale::En, Text::ModulesExplain));
        h.get_by_label("Example Viewer");
        h.get_by_label("Version 1.0.0, by Example Studio");
        h.get_by_label("Standing: Community (made by someone else)");
        h.get_by_label("Reads: .exv");
        h.get_by_label("Writes: .step");
        h.get_by_label("Reads invented viewer files.");
        h.get_by_role_and_label(egui::accesskit::Role::Link, "Repository of Example Viewer");
        h.get_by_label("Install Example Viewer");
        assert!(h.query_by_label("Remove Example Viewer").is_none());
        // Search narrows the list, and says when nothing is left.
        h.state_mut().query = "no such module".into();
        h.run_steps(3);
        assert!(h.query_by_label("Install Example Viewer").is_none());
        h.get_by_label(i18n::text(Locale::En, Text::ModulesNoMatch));
        h.state_mut().query = ".exv".into();
        h.run_steps(3);
        h.get_by_label("Install Example Viewer");
    }

    #[test]
    fn pressing_install_asks_first_with_cancel_focused_and_escape_cancels() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut h = window(&rig, Locale::En, 700.0, 900.0);
        h.get_by_label("Install Example Viewer").click_accesskit();
        h.run_steps(3);
        settle(h.state_mut());
        h.run_steps(4);
        // The title is the heading and the dialog's name.
        assert!(h.query_all_by_label("Install Example Viewer?").count() >= 1);
        h.get_by_label(i18n::text(Locale::En, Text::ModulesWarningOther));
        h.get_by_label("Before you install:");
        h.get_by_label("Made by: Example Studio");
        h.get_by_label("License: MIT");
        assert!(h.get_by_label("Cancel").accesskit_node().is_focused());
        assert!(
            !rig.world.asked_for(&url_of(&viewer)),
            "nothing downloaded yet"
        );
        assert!(rig.files().is_empty());
        // Escape is Cancel.
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(h.query_by_label("Install Example Viewer?").is_none());
        // The focus is back on the button that opened it.
        assert!(h
            .get_by_label("Install Example Viewer")
            .accesskit_node()
            .is_focused());
        assert!(!rig.world.asked_for(&url_of(&viewer)));
        assert!(rig.files().is_empty());
        // Ask again and agree: the second "Install Example Viewer" is the dialog's button.
        h.get_by_label("Install Example Viewer").click_accesskit();
        h.run_steps(3);
        settle(h.state_mut());
        h.run_steps(4);
        assert_eq!(h.query_all_by_label("Install Example Viewer").count(), 2);
        // The row's own button waits behind the question; the dialog's is the one that is on.
        h.query_all_by_label("Install Example Viewer")
            .find(|node| !node.accesskit_node().is_disabled())
            .unwrap()
            .click_accesskit();
        h.run_steps(3);
        settle(h.state_mut());
        h.run_steps(4);
        assert!(rig.program("example-viewer").is_file());
        h.get_by_label("Installed example-viewer 1.0.0.");
        h.get_by_label("Remove Example Viewer");
        assert!(h.query_by_label("Install Example Viewer").is_none());
    }

    #[test]
    fn the_german_window_has_german_words_and_labels() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut h = window(&rig, Locale::De, 700.0, 900.0);
        assert!(h.query_all_by_label("Community-Module").count() >= 1);
        h.get_by_label("Example Viewer installieren");
        h.get_by_label("Version 1.0.0, von Example Studio");
        h.get_by_label("Liest: .exv");
        h.get_by_label("Example Viewer installieren")
            .click_accesskit();
        h.run_steps(3);
        settle(h.state_mut());
        h.run_steps(4);
        assert!(h.query_all_by_label("Example Viewer installieren?").count() >= 1);
        h.get_by_label("Abbrechen");
        h.get_by_label(i18n::text(Locale::De, Text::ModulesWarningOther));
    }

    #[test]
    fn the_window_fits_narrow_and_buttons_stay_inside() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        for locale in [Locale::En, Locale::De] {
            let h = window(&rig, locale, 360.0, 900.0);
            let label = match locale {
                Locale::De => "Example Viewer installieren",
                _ => "Install Example Viewer",
            };
            let button = h.get_by_label(label).rect();
            assert!(
                button.left() >= 0.0 && button.right() <= 360.0,
                "{button:?}"
            );
            let heading = h
                .query_all_by_label(i18n::text(locale, Text::ModulesHeading))
                .next()
                .unwrap()
                .rect();
            assert!(heading.right() <= 360.0, "{heading:?}");
        }
    }

    #[test]
    fn a_busy_window_disables_every_button() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut h = window(&rig, Locale::En, 700.0, 900.0);
        h.state_mut().doing = Some(Doing::Installing("example-viewer".into()));
        h.run_steps(3);
        h.get_by_label("Installing example-viewer");
        assert!(h
            .get_by_label("Install Example Viewer")
            .accesskit_node()
            .is_disabled());
        assert!(h.get_by_label("Check again").accesskit_node().is_disabled());
    }

    #[test]
    fn with_downloads_off_check_again_is_disabled_and_the_reason_is_shown() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        drop(rig.opened(true));
        let mut panel = rig.panel(false);
        panel.force_open = true;
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 900.0))
            .build_state(
                |ctx, panel: &mut Panel| {
                    egui::CentralPanel::default().show(ctx, |ui| panel.ui(ui, Locale::En));
                },
                panel,
            );
        h.run_steps(3);
        settle(h.state_mut());
        h.run_steps(3);
        assert!(h.get_by_label("Check again").accesskit_node().is_disabled());
        let loaded = h.state().loaded.as_ref().unwrap();
        let line = source_line(Locale::En, loaded, false).unwrap();
        h.get_by_label(&line);
        assert!(h.query_by_label("Install Example Viewer").is_none());
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn every_preview_scene_draws_in_both_languages_without_touching_anything() {
        for scene in [
            Scene::Fresh,
            Scene::Saved,
            Scene::DownloadsOff,
            Scene::NoList,
            Scene::Installing,
            Scene::ConfirmInstall,
            Scene::ConfirmUpdate,
            Scene::ConfirmRemove,
            Scene::Failed,
            Scene::Withdrawn,
        ] {
            for locale in [Locale::En, Locale::De] {
                let mut h = egui_kittest::Harness::builder()
                    .with_size(egui::vec2(820.0, 900.0))
                    .build_state(
                        move |ctx, panel: &mut Panel| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                egui::ScrollArea::vertical().show(ui, |ui| panel.ui(ui, locale));
                            });
                        },
                        Panel::preview(scene),
                    );
                h.run_steps(4);
                assert!(!h.state().busy() || scene == Scene::Installing);
                assert!(
                    h.query_all_by_label(i18n::text(locale, Text::ModulesHeading))
                        .count()
                        >= 1
                );
            }
        }
        let panel = Panel::preview(Scene::Withdrawn);
        assert_eq!(panel.loaded.as_ref().unwrap().overview.warnings.len(), 1);
    }

    #[test]
    fn the_section_starts_closed_in_every_run_even_when_the_saved_memory_says_open() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 500.0))
            .build_state(
                |ctx, panel: &mut Panel| {
                    egui::CentralPanel::default().show(ctx, |ui| panel.ui(ui, Locale::En));
                },
                rig.panel(true),
            );
        h.run_steps(4);
        h.query_all_by_label("Community modules")
            .next()
            .unwrap()
            .click_accesskit();
        h.run_steps(4);
        settle(h.state_mut());
        h.run_steps(4);
        assert_eq!(rig.world.gets(), 1);
        h.get_by_label("Check again");
        // A new run: the window's memory still says open, and the panel is new.
        *h.state_mut() = rig.panel(true);
        h.run_steps(6);
        assert_eq!(rig.world.gets(), 1, "nothing was fetched");
        assert!(!h.state().busy() && !h.state().asked);
        assert!(h.query_by_label("Check again").is_none());
    }

    #[test]
    fn work_that_stops_looks_at_what_is_installed_again_without_fetching() {
        let rig = rig();
        rig.list(&[(&module("example-viewer", "1.0.0"), "Example Viewer")]);
        let mut panel = rig.opened(true);
        assert!(panel.loaded.as_ref().unwrap().scan.found.is_empty());
        // A program appears, and the next piece of work stops.
        std::fs::write(rig.program("example-local"), b"program example-local 0.1.0").unwrap();
        rig.world.panic_on_get.store(true, Ordering::SeqCst);
        let gets = rig.world.gets();
        panel.press(Act::Install, "example-viewer", &ctx());
        settle(&mut panel);
        assert_eq!(rig.world.gets(), gets + 1, "only the one that stopped");
        let Some(Notice::InstallFailed { problem, .. }) = &panel.notice else {
            panic!("{:?}", panel.notice);
        };
        assert_eq!(problem, &Problem::Stopped);
        let found = &panel.loaded.as_ref().unwrap().scan.found;
        assert_eq!(found.len(), 1, "the window looked again");
        // It does not claim that nothing changed.
        for locale in [Locale::En, Locale::De] {
            let (text, bad) = notice_text(locale, panel.notice.as_ref().unwrap());
            assert!(bad && !text.contains("Nothing else"), "{text}");
            assert!(!text.contains("Sonst wurde nichts"), "{text}");
        }
    }

    #[test]
    fn module_code_messages_are_worded_in_the_app_language_or_marked_as_english() {
        let said = |text: &str| Problem::Said(text.to_owned());
        for (text, wanted) in [
            (
                "there is no connection (io)",
                Text::ModulesReasonNoConnection,
            ),
            (
                "The download does not match the list: x.",
                Text::ModulesReasonMismatch,
            ),
            (
                "changed while this was going on",
                Text::ModulesReasonChanged,
            ),
        ] {
            for locale in [Locale::En, Locale::De] {
                assert_eq!(
                    detail(locale, &said(text), "a"),
                    i18n::text(locale, wanted),
                    "{text}"
                );
            }
        }
        let other = said("Something the program said.");
        assert_eq!(
            detail(Locale::En, &other, "a"),
            "Something the program said."
        );
        let german = detail(Locale::De, &other, "a");
        assert!(
            german.contains("auf Englisch") && german.contains("Something"),
            "{german}"
        );
        // A refused list has its own words for no connection, and the downloads-off reasons too.
        let list = list_detail(Locale::De, &said("there is no connection (io)"));
        assert!(list.contains("Server"), "{list}");
        for locale in [Locale::En, Locale::De] {
            for problem in [Problem::DownloadsOff, Problem::NeedsList] {
                let text = detail(locale, &problem, "a");
                assert!(!text.is_empty() && !text.contains('{'), "{text}");
            }
        }
        assert!(detail(Locale::De, &Problem::DownloadsOff, "a").contains("DUTCHMAN_NO_DOWNLOADS"));
    }

    #[test]
    fn a_download_size_is_in_megabytes_with_the_languages_decimal_mark() {
        assert_eq!(size_text(Locale::En, 1_048_576), "1.0");
        assert_eq!(size_text(Locale::De, 12_400_000), "12,4");
        assert_eq!(size_text(Locale::En, 5), "0.1");
        assert_eq!(size_text(Locale::En, 0), "0.1");
        assert_eq!(size_text(Locale::En, 256 << 20), "268.4");
        assert!(!size_text(Locale::En, u64::MAX).is_empty());
    }

    // -----------------------------------------------------------------------------------------
    // Details

    #[test]
    fn details_say_whether_it_takes_assemblies_link_its_help_and_name_look_alikes() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        let other = module("examp1e-viewer", "1.0.0");
        let mut entry = entry_of(&viewer, "Example Viewer");
        entry["assemblies"] = json!(true);
        entry["help"] = json!("https://example.com/viewer/help");
        let mut second = entry_of(&other, "Other Viewer");
        second["assemblies"] = json!(false);
        rig.world
            .serve(module_list::LIST_URL, index(vec![entry, second]));
        rig.world.serve(&url_of(&viewer), viewer.program.clone());
        let careful = "Careful: example-viewer looks like examp1e-viewer. Check that this is the \
                       one you want.";

        let mut h = window(&rig, Locale::En, 700.0, 900.0);
        h.get_by_label("Details of Example Viewer")
            .click_accesskit();
        h.run_steps(4);
        h.get_by_label(i18n::text(Locale::En, Text::ModulesAssembliesYes));
        h.get_by_label(careful);
        h.get_by_role_and_label(egui::accesskit::Role::Link, "Help for Example Viewer");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        h.get_by_label("Details of Other Viewer").click_accesskit();
        h.run_steps(4);
        h.get_by_label(i18n::text(Locale::En, Text::ModulesAssembliesNo));
        assert!(h.query_by_label("Help for Other Viewer").is_none());

        // The question before an install names it too.
        let mut panel = rig.opened(true);
        panel.press(Act::Install, "example-viewer", &ctx());
        settle(&mut panel);
        let Some(Confirm::Install(plan)) = &panel.confirm else {
            panic!("not asked");
        };
        assert_eq!(plan.look_alikes, ["examp1e-viewer"]);
    }

    #[test]
    fn details_show_what_the_list_says_and_escape_gives_the_focus_back() {
        let rig = rig();
        let viewer = module("example-viewer", "1.0.0");
        rig.list(&[(&viewer, "Example Viewer")]);
        let mut h = window(&rig, Locale::En, 700.0, 900.0);
        let gets = rig.world.gets();
        h.get_by_label("Details of Example Viewer")
            .click_accesskit();
        h.run_steps(4);
        for line in [
            "Version: 1.0.0",
            "Made by: Example Studio",
            "License: MIT",
            "Downloads for: Linux (x86-64)",
            i18n::text(Locale::En, Text::ModulesAssembliesNotStated),
        ] {
            h.get_by_label(line);
        }
        // The row and its details both link to the repository.
        assert_eq!(
            h.query_all_by_role_and_label(
                egui::accesskit::Role::Link,
                "Repository of Example Viewer"
            )
            .count(),
            2
        );
        assert!(h
            .get_by_label("Close the details of Example Viewer")
            .accesskit_node()
            .is_focused());
        // It can be installed, so there is no missing button to explain.
        assert!(h
            .query_by_label_contains("Why there is no button")
            .is_none());
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(h.state().details.is_none());
        assert!(h
            .get_by_label("Details of Example Viewer")
            .accesskit_node()
            .is_focused());
        // Close does the same as Escape.
        h.get_by_label("Details of Example Viewer")
            .click_accesskit();
        h.run_steps(4);
        h.get_by_label("Close the details of Example Viewer")
            .click_accesskit();
        h.run_steps(4);
        assert!(h.state().details.is_none());
        // Looking fetched nothing and put nothing in the modules folder.
        assert_eq!(rig.world.gets(), gets);
        assert!(rig.files().is_empty());
    }

    #[test]
    fn details_say_why_a_button_is_missing_in_every_state_and_both_languages() {
        let current = module("example-viewer", "2.0.0");
        let base = entry_of(&current, "Example Viewer");
        let with = |key: &str, value: Value| {
            let mut entry = base.clone();
            entry[key] = value;
            entry
        };
        let have = |version: &'static str| vec![("example-viewer", version)];
        let other = with("interface", json!(99));
        let gone = with("withdrawn", json!({"reason": "It is unsafe."}));
        let cannot = Missing::Cannot;
        for (entry, found, platform, ours, fresh, wanted) in [
            (&base, vec![], LINUX, false, true, None),
            (&base, have("1.0.0"), LINUX, true, true, None),
            (
                &base,
                vec![],
                LINUX,
                false,
                false,
                Some(cannot(Cannot::NeedsList)),
            ),
            (
                &base,
                vec![],
                "macos-universal",
                false,
                true,
                Some(cannot(Cannot::NoDownload)),
            ),
            (
                &other,
                vec![],
                LINUX,
                false,
                true,
                Some(cannot(Cannot::OtherDutchman)),
            ),
            (
                &gone,
                vec![],
                LINUX,
                false,
                true,
                Some(cannot(Cannot::Withdrawn)),
            ),
            (
                &gone,
                have("1.0.0"),
                LINUX,
                true,
                true,
                Some(cannot(Cannot::Withdrawn)),
            ),
            (
                &base,
                have("1.0.0"),
                LINUX,
                false,
                true,
                Some(cannot(Cannot::NotOurs)),
            ),
            (
                &base,
                have("2.0.0"),
                LINUX,
                true,
                true,
                Some(Missing::Current),
            ),
            (
                &base,
                have("3.0.0"),
                LINUX,
                true,
                true,
                Some(Missing::Newer),
            ),
            (
                &base,
                have("unread"),
                LINUX,
                true,
                true,
                Some(Missing::Unknown),
            ),
            // An update is listed, and it can't be used here: the row alone never said so.
            (
                &other,
                have("1.0.0"),
                LINUX,
                true,
                true,
                Some(cannot(Cannot::OtherDutchman)),
            ),
            (
                &base,
                have("1.0.0"),
                "macos-universal",
                true,
                true,
                Some(cannot(Cannot::NoDownload)),
            ),
        ] {
            let rows = rows_for(vec![entry.clone()], &found, Some(platform));
            let row = rows.first().unwrap();
            let offered = offer(row, ours, fresh);
            assert_eq!(missing(row, &offered), wanted, "{found:?} on {platform}");
            for locale in [Locale::En, Locale::De] {
                let text = missing_text(locale, row, &offered);
                assert_eq!(text.is_some(), wanted.is_some());
                let lines = details_lines(locale, row, &offered);
                assert!(lines.iter().all(|line| !line.contains('{')), "{lines:?}");
                assert_eq!(text.as_ref(), lines.last().filter(|_| wanted.is_some()));
            }
        }
    }

    #[test]
    fn every_system_the_list_can_name_has_words() {
        let current = module("example-viewer", "1.0.0");
        let mut entry = entry_of(&current, "Example Viewer");
        let file = entry["files"][LINUX].clone();
        for platform in module_package::PLATFORMS {
            entry["files"][platform] = file.clone();
        }
        let list = module_list::parse(&index(vec![entry])).unwrap();
        for locale in [Locale::En, Locale::De] {
            let text = platforms_text(locale, &list.entries[0]);
            for platform in module_package::PLATFORMS {
                assert!(!text.contains(platform), "{text}");
            }
            assert!(text.contains("Windows") && text.contains("macOS"), "{text}");
        }
    }
}
