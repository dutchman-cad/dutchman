//! Desktop ownership of the shared pass and sequential installation reservation.
use super::{cache::Cache, model::*, prompt::Prompt, scheduler::Scheduler, source::*, sources::*};
use eframe::egui;
use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

// Read local installed state in the pass worker, leaving feed adapters deterministic.
struct InstalledApp;
impl Source for InstalledApp {
    fn id(&self) -> &'static str {
        "app"
    }
    fn check(&self, context: &Context) -> Result<Checked, String> {
        app::App::new(dutchman::BUILD_VERSION.into())?.check(context)
    }
}
struct InstalledElectronics;
impl Source for InstalledElectronics {
    fn id(&self) -> &'static str {
        "electronics"
    }
    fn applicable(&self) -> bool {
        crate::module_update::platform().is_some()
    }
    fn check(&self, context: &Context) -> Result<Checked, String> {
        let installed =
            crate::module_update::current().unwrap_or(crate::module_update::Installed::NotFound);
        let result = electronics::Electronics {
            installed: installed.version().to_owned(),
        }
        .check(context)?;
        let offer = match result {
            Checked::Offer(offer) => Some(offer),
            Checked::Current => None,
            other => return Ok(other),
        };
        Ok(Checked::Electronics { installed, offer })
    }
}
struct InstalledLifeboat;
impl Source for InstalledLifeboat {
    fn id(&self) -> &'static str {
        "lifeboat"
    }
    fn check(&self, context: &Context) -> Result<Checked, String> {
        lifeboat::Lifeboat::detect().check(context)
    }
}

/// Reads the installed module's version off the window's thread, since it runs the module.
fn read_module(
    current: fn() -> Result<crate::module_update::Installed, String>,
) -> mpsc::Receiver<crate::module_update::Installed> {
    let (sent, found) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(installed) = current() {
            let _ = sent.send(installed);
        }
    });
    found
}

pub(crate) struct Desktop {
    pub locale: crate::i18n::Locale,
    pub scheduler: Scheduler,
    pub prompt: Prompt,
    pub app: Option<Offer>,
    plan: std::collections::VecDeque<Offer>,
    worker: Option<(Offer, mpsc::Receiver<Result<(), String>>)>,
    generation: u64,
    directory: Option<std::path::PathBuf>,
    module: Option<mpsc::Receiver<crate::module_update::Installed>>,
    found_module: Option<crate::module_update::Installed>,
}
impl Desktop {
    pub fn new(legacy: Option<&serde_json::Value>, policy: Option<&serde_json::Value>) -> Self {
        let directory = eframe::storage_dir(crate::APP_ID).map(|p| p.join("updates"));
        let mut cache = directory
            .as_ref()
            .and_then(|p| Cache::load(&p.join("combined-v1.json")).ok())
            .unwrap_or_default();
        if cache
            .get("policy", dutchman::report_policy::REFRESH_URL)
            .is_none()
        {
            if let Some(policy) = policy {
                let _ = cache.migrate_policy(policy);
            }
        }
        let preferences = directory
            .as_ref()
            .and_then(|p| Preferences::load(&p.join("preferences-v1.json")).ok())
            .unwrap_or_else(|| {
                Preferences::migrate(
                    legacy.unwrap_or(&serde_json::Value::Null),
                    dutchman::BUILD_VERSION,
                )
            });
        let sources: Vec<Arc<dyn Source>> = vec![
            Arc::new(InstalledApp),
            Arc::new(InstalledElectronics),
            Arc::new(InstalledLifeboat),
            Arc::new(policy::Policy),
            Arc::new(solidcraft::SolidCraft { installed: None }),
        ];
        Self {
            locale: crate::i18n::Locale::default(),
            scheduler: Scheduler::new(
                Context {
                    clock: Arc::new(SystemClock),
                    transport: Arc::new(Http),
                    cache: Arc::new(Mutex::new(cache)),
                    generation: None,
                },
                sources,
                preferences,
                Duration::from_secs(60),
            ),
            prompt: Prompt::default(),
            app: None,
            plan: Default::default(),
            worker: None,
            generation: 0,
            directory,
            module: crate::update::release_build()
                .then(|| read_module(crate::module_update::current)),
            found_module: None,
        }
    }
    /// Shows the module's version as soon as it is read. A check online comes at most once an
    /// hour, so after a restart it can be a long time before one says which version is here.
    fn show_module(&mut self) {
        if let Some(found) = self.module.as_ref().and_then(|found| found.try_recv().ok()) {
            self.found_module = Some(found);
            self.module = None;
        }
        // A check or an update that ran in this session knows better.
        let snapshot = &mut self.scheduler.snapshot;
        if snapshot.electronics.is_none() {
            snapshot.electronics.clone_from(&self.found_module);
        }
    }
    #[cfg(all(test, feature = "test-support"))]
    pub fn directory_for_preview(&mut self) {
        self.directory = None;
    }
    pub fn preview_without_storage(&mut self) {
        self.directory = None;
    }
    pub fn persist(&mut self) {
        if let Some(directory) = &self.directory {
            if let Err(error) = self.scheduler.persist(directory) {
                self.scheduler
                    .snapshot
                    .errors
                    .insert("storage".into(), error);
            }
        }
    }
    pub fn app_fixes(&self, version: &str) -> Vec<String> {
        let context = self.context();
        let Ok(cache) = context.cache.lock() else {
            return Vec::new();
        };
        let release = cache
            .get(
                "app",
                "https://github.com/dutchman-cad/dutchman/releases.atom",
            )
            .and_then(|entry| crate::update::feed_entries(&entry.body).ok())
            .and_then(|entries| entries.into_iter().find(|release| release.tag == version))
            .or_else(|| {
                cache
                    .get(
                        "app",
                        "https://api.github.com/repos/dutchman-cad/dutchman/releases/latest",
                    )
                    .and_then(|entry| {
                        crate::update::combined_api(&entry.body, dutchman::BUILD_VERSION)
                            .ok()
                            .flatten()
                    })
                    .filter(|release| release.tag == version)
            });
        release
            .map(|release| release.fixes_reports)
            .unwrap_or_default()
    }
    pub fn context(&self) -> Context {
        self.scheduler.context()
    }
    pub fn progress(&self) -> Option<String> {
        self.worker.as_ref().map(|(offer, _)| {
            let locale = self.locale;
            crate::i18n::format(
                locale,
                crate::i18n::Text::UpdatesInstalling,
                &[(
                    "name",
                    super::prompt::name(&offer.item, locale, super::prompt::NamePlace::Progress),
                )],
            )
        })
    }
    pub fn request_item(&mut self, id: &str, busy: bool) {
        if busy || self.installing() || !self.scheduler.snapshot.applicable(id) {
            return;
        }
        if let Some(offer) = self.scheduler.snapshot.offers.get(id) {
            self.plan.push_back(offer.clone());
            self.prompt.dismiss();
        }
    }
    pub fn installing(&self) -> bool {
        self.worker.is_some() || !self.plan.is_empty()
    }
    pub fn poll(&mut self, ctx: &egui::Context, busy: bool) {
        self.scheduler.poll(false);
        self.show_module();
        if let Some(offer) = self.scheduler.snapshot.offers.get("app") {
            self.scheduler
                .preferences
                .bind_legacy_app_reminder(&offer.version);
        }
        if self.generation != self.scheduler.snapshot.generation {
            self.generation = self.scheduler.snapshot.generation;
            if let Some(directory) = &self.directory {
                if let Err(error) = self.scheduler.persist(directory) {
                    self.scheduler
                        .snapshot
                        .errors
                        .insert("storage".into(), error);
                }
            }
        }
        if let Some((offer, rx)) = &self.worker {
            match rx.try_recv() {
                Ok(result) => {
                    let item = offer.item.clone();
                    if result.is_ok() {
                        self.scheduler
                            .snapshot
                            .installed
                            .insert(item.clone(), offer.version.clone());
                        if item == "electronics" {
                            self.scheduler.snapshot.electronics =
                                Some(crate::module_update::Installed::ModulesFolder(
                                    offer.version.clone(),
                                ));
                            self.scheduler.snapshot.module_updated = Some(offer.version.clone());
                        }
                        self.scheduler.snapshot.offers.remove(&item);
                        self.scheduler.snapshot.errors.remove(&item);
                    }
                    self.worker = None;
                    if let Err(error) = result {
                        self.plan.clear();
                        self.scheduler
                            .snapshot
                            .errors
                            .insert("install".into(), error);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.plan.clear();
                    self.scheduler.snapshot.errors.insert(
                        "install".into(),
                        crate::i18n::text(
                            crate::i18n::Locale::default(),
                            crate::i18n::Text::UpdatesStopped,
                        )
                        .into(),
                    );
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !busy && self.worker.is_none() {
            if let Some(offer) = self.plan.pop_front() {
                match &offer.action {
                    Action::App { .. } => self.app = Some(offer),
                    Action::Releases(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                    Action::Install { .. } => {
                        let (tx, rx) = mpsc::channel();
                        self.worker = Some((offer.clone(), rx));
                        let ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(install(&offer));
                            ctx.request_repaint();
                        });
                    }
                }
            }
        }
        let now = self.scheduler.context().clock.now();
        self.prompt.refresh(
            &self.scheduler.snapshot,
            &self.scheduler.preferences,
            now,
            busy || self.installing()
                || !crate::update::network_allowed()
                || self.scheduler.snapshot.generation == 0,
        );
        if let Some(decision) = self
            .prompt
            .window(ctx, busy || self.installing(), self.locale)
        {
            self.plan = self
                .prompt
                .decide(decision, &mut self.scheduler.preferences, now, busy)
                .into();
            if let Some(directory) = &self.directory {
                if let Err(error) = self.scheduler.persist(directory) {
                    self.scheduler
                        .snapshot
                        .errors
                        .insert("storage".into(), error);
                }
            }
        }
        let wake = if self.installing() {
            Some(Duration::from_millis(250))
        } else {
            self.scheduler.wake_after()
        };
        if let Some(delay) = wake {
            ctx.request_repaint_after(delay);
        }
    }
}
fn install(offer: &Offer) -> Result<(), String> {
    if offer.item == "electronics" {
        return crate::module_update::install_offer(offer);
    }
    super::lifeboat_install::install(offer)
}
pub(crate) fn fusion_busy() -> bool {
    use crate::fusion_export::{
        agent::{now_secs, presence_in, Presence},
        Env,
    };
    let env = Env::system();
    match env
        .cad_dir
        .as_deref()
        .map(|p| presence_in(p, now_secs(), &env.pid_alive))
        .unwrap_or(Presence::Absent)
    {
        Presence::Unresponsive(_) => true,
        Presence::Running(a) => a.busy.is_some(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Offline;
    impl Transport for Offline {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Response, String> {
            Err("Tests do not request feeds.".into())
        }
    }
    struct Clock;
    impl super::super::source::Clock for Clock {
        fn now(&self) -> u64 {
            100
        }
    }
    fn desktop() -> Desktop {
        Desktop {
            locale: crate::i18n::Locale::default(),
            scheduler: Scheduler::new(
                Context {
                    clock: Arc::new(Clock),
                    transport: Arc::new(Offline),
                    cache: Arc::new(Mutex::new(Cache::default())),
                    generation: None,
                },
                vec![],
                Preferences::default(),
                Duration::ZERO,
            ),
            prompt: Prompt::default(),
            app: None,
            plan: Default::default(),
            worker: None,
            generation: 0,
            directory: None,
            module: None,
            found_module: None,
        }
    }
    fn app_offer() -> Offer {
        Offer {
            item: "app".into(),
            installed: "0.4.1".into(),
            version: "0.4.4".into(),
            summary: "New release".into(),
            action: Action::App {
                method: AppMethod::Download,
                releases: "https://example.test/releases".into(),
            },
        }
    }
    #[test]
    fn app_notice_uses_metadata_for_the_selected_version_only() {
        let desktop = desktop();
        let hash = "a".repeat(64);
        let feed = format!(
            r#"<feed><entry><id>v0.4.4</id><content>&lt;p&gt;A fix.&lt;/p&gt;&lt;!-- dutchman-release {{&quot;fixes_reports&quot;:[&quot;{hash}&quot;]}} --&gt;</content></entry></feed>"#
        );
        let context = desktop.context();
        context.cache.lock().unwrap().put(
            "app",
            "https://github.com/dutchman-cad/dutchman/releases.atom",
            feed.into_bytes(),
            None,
            100,
        );
        assert_eq!(desktop.app_fixes("v0.4.4"), vec![hash]);
        assert!(desktop.app_fixes("v0.4.5").is_empty());
    }
    #[test]
    fn earlier_install_failure_stops_app_handoff_and_releases_reservation() {
        let mut desktop = desktop();
        desktop.plan.push_back(app_offer());
        let (tx, rx) = mpsc::channel();
        desktop.worker = Some((app_offer(), rx));
        tx.send(Err("The checksum did not match. Try again.".into()))
            .unwrap();
        assert!(desktop.installing());
        desktop.poll(&egui::Context::default(), false);
        assert!(desktop.app.is_none());
        assert!(!desktop.installing());
        assert!(desktop.scheduler.snapshot.errors.contains_key("install"));
    }
    #[test]
    fn the_module_version_shows_without_a_check_online() {
        use crate::module_update::Installed;
        let wait = |desktop: &mut Desktop| {
            for _ in 0..500 {
                desktop.poll(&egui::Context::default(), false);
                if desktop.found_module.is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let mut restarted = desktop();
        assert_eq!(restarted.scheduler.snapshot.installed("electronics"), "—");
        restarted.module = Some(read_module(|| Ok(Installed::ModulesFolder("0.6.1".into()))));
        wait(&mut restarted);
        let shown = &restarted.scheduler.snapshot;
        assert_eq!(shown.installed("electronics"), "0.6.1");
        // What a check or an update found in this session stays.
        let mut updated = desktop();
        updated.scheduler.snapshot.electronics = Some(Installed::ModulesFolder("0.7.0".into()));
        updated.module = Some(read_module(|| Ok(Installed::Included("0.6.1".into()))));
        wait(&mut updated);
        let shown = &updated.scheduler.snapshot;
        assert_eq!(shown.installed("electronics"), "0.7.0");
    }
    #[test]
    fn activity_recheck_retains_plan_until_idle() {
        let mut desktop = desktop();
        desktop.plan.push_back(app_offer());
        desktop.poll(&egui::Context::default(), true);
        assert!(desktop.app.is_none());
        assert!(desktop.installing());
        desktop.poll(&egui::Context::default(), false);
        assert_eq!(desktop.app.unwrap().item, "app");
    }
}
