use super::{
    model::{Preferences, Snapshot},
    source::{Checked, Context, Source},
};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
type Completion = (String, Result<Checked, String>);
type Active = (
    u64,
    Instant,
    mpsc::Receiver<Completion>,
    BTreeMap<String, u64>,
);
pub struct Scheduler {
    context: Context,
    sources: Vec<Arc<dyn Source>>,
    pub preferences: Preferences,
    pub snapshot: Snapshot,
    next: u64,
    generation: u64,
    active: Option<Active>,
    due: BTreeMap<String, u64>,
    timeout: Duration,
    partial: Option<Snapshot>,
    pending_due: BTreeMap<String, u64>,
}
impl Scheduler {
    pub fn new(
        context: Context,
        sources: Vec<Arc<dyn Source>>,
        preferences: Preferences,
        timeout: Duration,
    ) -> Self {
        let mut snapshot = Snapshot::default();
        let due = if let Ok(cache) = context.cache.lock() {
            snapshot.errors = cache.errors.clone();
            if let Some(entry) = cache.get("policy", dutchman::report_policy::REFRESH_URL) {
                if super::sources::policy::validate(&entry.body).is_ok() {
                    snapshot.silent.insert("policy".into(), entry.body.clone());
                }
            }
            cache.due.clone()
        } else {
            BTreeMap::new()
        };
        Self {
            context,
            sources,
            preferences,
            snapshot,
            partial: None,
            pending_due: BTreeMap::new(),
            next: 0,
            generation: 0,
            active: None,
            due,
            timeout: timeout.min(Duration::from_secs(60)),
        }
    }
    pub(crate) fn wake_after(&self) -> Option<Duration> {
        if !self.preferences.automatic || !crate::update::network_allowed() {
            return None;
        }
        Some(if self.active.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(self.next.saturating_sub(self.context.clock.now()).max(1))
        })
    }
    pub(crate) fn context(&self) -> Context {
        self.context.clone()
    }
    pub fn persist(&self, directory: &std::path::Path) -> Result<(), String> {
        self.preferences.save(directory)?;
        let cache = self
            .context
            .cache
            .lock()
            .map_err(|_| "Update cache is busy. Try again.")?;
        cache.save(directory)
    }
    /// Production entry point; debug builds and the global opt-out cannot start a pass.
    pub fn poll(&mut self, manual: bool) {
        self.tick(manual, crate::update::network_allowed());
    }
    /// Inject network eligibility for headless tests and development hosts.
    pub fn tick(&mut self, manual: bool, network_allowed: bool) {
        let now = self.context.clock.now();
        if std::env::var("DUTCHMAN_UPDATE_CHECK").as_deref() == Ok("0")
            || !network_allowed
            || !self.preferences.automatic
        {
            self.active = None;
            self.partial = None;
            self.pending_due.clear();
            self.generation = self.generation.saturating_add(1);
            if let Ok(mut cache) = self.context.cache.lock() {
                cache.generation = self.generation;
            }
            return;
        }
        if self.active.is_none() && (manual || now >= self.next) {
            self.generation = self.generation.saturating_add(1);
            if let Ok(mut cache) = self.context.cache.lock() {
                cache.generation = self.generation;
            }
            self.next = now.saturating_add(3600);
            let (tx, rx) = mpsc::channel();
            let mut pending = BTreeMap::new();
            for source in &self.sources {
                if !source.applicable()
                    || ((!manual || source.cadence() >= 86400)
                        && self.due.get(source.id()).is_some_and(|t| {
                            now < *t && *t <= now.saturating_add(source.cadence())
                        }))
                {
                    continue;
                }
                pending.insert(source.id().into(), source.cadence());
                let source = source.clone();
                let mut context = self.context.clone();
                context.generation = Some(self.generation);
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let result = source.check(&context);
                    let _ = tx.send((source.id().into(), result));
                });
            }
            self.active = Some((self.generation, Instant::now(), rx, pending));
        }
        let Some((generation, started, rx, pending)) = &mut self.active else {
            return;
        };
        // Accumulate privately; only publish after every source has completed or timed out.
        let mut working = self.partial.take().unwrap_or_else(|| self.snapshot.clone());
        while let Ok((id, result)) = rx.try_recv() {
            let Some(cadence) = pending.remove(&id) else {
                continue;
            };
            match result {
                Ok(result) => {
                    self.pending_due
                        .insert(id.clone(), now.saturating_add(cadence));
                    working.errors.remove(&id);
                    working.offers.remove(&id);
                    match result {
                        Checked::Offer(o) => {
                            working.installed.insert(id.clone(), o.installed.clone());
                            working.offers.insert(id, o);
                        }
                        Checked::Silent(bytes) => {
                            working.silent.insert(id, bytes);
                        }
                        Checked::Electronics { installed, offer } => {
                            working
                                .installed
                                .insert(id.clone(), installed.version().to_owned());
                            working.electronics = Some(installed);
                            working.module_updated = None;
                            if let Some(offer) = offer {
                                working.offers.insert(id, offer);
                            }
                        }
                        Checked::Current => {}
                        Checked::CurrentVersion(version) => {
                            working.installed.insert(id, version);
                        }
                    }
                }
                Err(error) => {
                    self.pending_due
                        .insert(id.clone(), now.saturating_add(3600));
                    working.errors.insert(
                        id,
                        format!("The update check could not finish: {error} Try again later."),
                    );
                }
            }
        }
        if started.elapsed() >= self.timeout {
            for id in pending.keys() {
                self.pending_due
                    .insert(id.clone(), now.saturating_add(3600));
                working.errors.insert(
                    id.clone(),
                    "The update check timed out. Try again later.".into(),
                );
            }
            pending.clear();
        }
        working.generation = *generation;
        self.staged(working);
    }
    fn staged(&mut self, mut working: Snapshot) {
        if self
            .active
            .as_ref()
            .is_some_and(|(_, _, _, pending)| pending.is_empty())
        {
            if let Some(policy) = working.silent.get("policy") {
                if let Some(offer) = working.offers.remove("fusion") {
                    if let Some(offer) = super::sources::fusion::apply_policy(offer, policy) {
                        working.offers.insert("fusion".into(), offer);
                    }
                }
            }
            self.due.append(&mut self.pending_due);
            if let Ok(mut cache) = self.context.cache.lock() {
                cache.generation = self.generation.saturating_add(1);
                cache.due = self.due.clone();
                cache.errors = working.errors.clone();
            }
            self.snapshot = working;
            self.active = None;
        } else {
            self.partial = Some(working);
        }
    }
}
