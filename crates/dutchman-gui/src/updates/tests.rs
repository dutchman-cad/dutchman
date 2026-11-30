use super::{cache::Cache, model::*, scheduler::Scheduler, source::*, sources::*};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
struct Time(AtomicU64);
impl Clock for Time {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}
struct Net(Mutex<Vec<Option<String>>>);
impl Transport for Net {
    fn get(&self, _: &str, tag: Option<&str>) -> Result<Response, String> {
        self.0.lock().unwrap().push(tag.map(str::to_owned));
        Ok(if tag.is_some() {
            Response::Unchanged
        } else {
            Response::Body {
                bytes: b"ok".to_vec(),
                etag: Some("tag".into()),
            }
        })
    }
}
fn context() -> Context {
    Context {
        generation: None,
        clock: Arc::new(Time(AtomicU64::new(100))),
        transport: Arc::new(Net(Mutex::new(vec![]))),
        cache: Arc::new(Mutex::new(Cache::default())),
    }
}
struct Fake(&'static str, bool);
impl Source for Fake {
    fn id(&self) -> &'static str {
        self.0
    }
    fn check(&self, _: &Context) -> Result<Checked, String> {
        if self.1 {
            Err("Try again later.".into())
        } else {
            Ok(Checked::Offer(Offer {
                item: self.0.into(),
                installed: "1.0.0".into(),
                version: "2.0.0".into(),
                summary: "Update".into(),
                action: Action::Releases("https://example.com".into()),
            }))
        }
    }
}
#[test]
fn collects_many_and_isolates_failure() {
    let mut scheduler = Scheduler::new(
        context(),
        vec![
            Arc::new(Fake("a", false)),
            Arc::new(Fake("b", false)),
            Arc::new(Fake("c", true)),
        ],
        Preferences::default(),
        std::time::Duration::from_secs(1),
    );
    scheduler.tick(true, true);
    for _ in 0..1000 {
        if scheduler.snapshot.generation > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        scheduler.tick(true, true);
    }
    assert_eq!(scheduler.snapshot.offers.len(), 2);
    assert_eq!(scheduler.snapshot.errors.len(), 1);
    assert_eq!(scheduler.snapshot.generation, 1);
}
#[test]
fn conditional_cache_is_per_endpoint_and_survives_serialization() {
    let c = context();
    for endpoint in ["a", "a", "b"] {
        assert_eq!(c.fetch("app", endpoint, |_| Ok(())).unwrap(), b"ok");
    }
    let bytes = serde_json::to_vec(&*c.cache.lock().unwrap()).unwrap();
    let cache: Cache = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(cache.get("app", "a").unwrap().etag.as_deref(), Some("tag"));
    assert!(cache.get("other", "a").is_none());
    let net = Arc::new(Net(Mutex::new(vec![])));
    let mut c = context();
    c.transport = net.clone();
    c.cache.lock().unwrap().put(
        "app",
        "a",
        b"ok".to_vec(),
        Some("bad\r\nheader".into()),
        100,
    );
    c.fetch("app", "a", |_| Ok(())).unwrap();
    assert_eq!(*net.0.lock().unwrap(), vec![None]);
}
#[test]
fn preferences_persist_per_version_and_item() {
    let mut p = Preferences::migrate(
        &serde_json::json!({"skipped":"1.0.0","remind_at":200}),
        "2.0.0",
    );
    p.remind("electronics", "1.0.0", 100);
    let p: Preferences = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(!p.eligible("app", "1.0.0", 300));
    assert!(p.eligible("app", "3.0.0", 100));
    assert!(!p.eligible("app", "2.0.0", 100));
    assert!(p.eligible("app", "2.0.0", 200));
    assert!(!p.eligible("electronics", "1.0.0", 101));
    assert!(p.eligible("electronics", "1.0.0", 100 + 3 * 86400));
    let file = tempfile::NamedTempFile::new().unwrap();
    serde_json::to_writer(
        file.as_file(),
        &serde_json::json!({"schema":1,"preferences":p}),
    )
    .unwrap();
    let loaded = Preferences::load(file.path()).unwrap();
    assert!(!loaded.eligible("app", "1.0.0", 300));
}
#[test]
fn disabled_pass_and_platforms() {
    struct Observed(Arc<AtomicU64>);
    impl Source for Observed {
        fn id(&self) -> &'static str {
            "observed"
        }
        fn applicable(&self) -> bool {
            self.0.fetch_add(1, Ordering::SeqCst);
            true
        }
        fn check(&self, _: &Context) -> Result<Checked, String> {
            Ok(Checked::Current)
        }
    }
    let calls = Arc::new(AtomicU64::new(0));
    let mut s = Scheduler::new(
        context(),
        vec![Arc::new(Observed(calls.clone()))],
        Preferences::default(),
        std::time::Duration::ZERO,
    );
    s.tick(true, false);
    assert_eq!(s.snapshot.generation, 0);
    s.preferences.automatic = false;
    s.tick(true, true);
    assert_eq!(s.snapshot.generation, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!fusion::Fusion {
        installed: "0.4.1".into(),
        known_bad: vec![],
        os: "linux".into()
    }
    .applicable());
    assert_eq!(policy::Policy.cadence(), 86400);
    let Checked::Offer(o) = solidcraft::SolidCraft {
        installed: Some([0, 18]),
    }
    .check(&context())
    .unwrap() else {
        panic!()
    };
    assert_eq!(
        o.action,
        Action::Releases("https://github.com/tangency-labs/solidcraft/releases".into())
    );
}

#[test]
fn daily_eligibility_survives_restart() {
    let c = context();
    c.cache.lock().unwrap().due.insert("a".into(), 200);
    let mut scheduler = Scheduler::new(
        c,
        vec![Arc::new(Fake("a", false))],
        Preferences::default(),
        std::time::Duration::ZERO,
    );
    scheduler.tick(false, true);
    assert!(scheduler.snapshot.offers.is_empty());
}
#[test]
fn etags_are_sent_only_to_the_matching_endpoint() {
    let net = Arc::new(Net(Mutex::new(vec![])));
    let mut c = context();
    c.transport = net.clone();
    for (source, endpoint) in [("a", "one"), ("a", "one"), ("a", "two"), ("b", "one")] {
        c.fetch(source, endpoint, |_| Ok(())).unwrap();
    }
    assert_eq!(
        *net.0.lock().unwrap(),
        vec![None, Some("tag".into()), None, None]
    );
    assert!(c
        .fetch("a", "one", |_| Err("Unsupported response".into()))
        .is_err());
    assert_eq!(c.cache.lock().unwrap().get("a", "one").unwrap().body, b"ok");
}

#[test]
fn policy_runs_daily_not_hourly() {
    struct Daily(Arc<AtomicU64>);
    impl Source for Daily {
        fn id(&self) -> &'static str {
            "policy"
        }
        fn cadence(&self) -> u64 {
            86400
        }
        fn check(&self, _: &Context) -> Result<Checked, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Checked::Silent(vec![]))
        }
    }
    let time = Arc::new(Time(AtomicU64::new(100)));
    let mut c = context();
    c.clock = time.clone();
    let count = Arc::new(AtomicU64::new(0));
    let mut s = Scheduler::new(
        c,
        vec![Arc::new(Daily(count.clone()))],
        Preferences::default(),
        std::time::Duration::from_secs(1),
    );
    fn finish(s: &mut Scheduler) {
        let generation = s.snapshot.generation;
        s.tick(true, true);
        for _ in 0..1000 {
            if s.snapshot.generation > generation {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            s.tick(false, true);
        }
        panic!("pass did not finish");
    }
    finish(&mut s);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    time.0.store(3700, Ordering::SeqCst);
    finish(&mut s);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    time.0.store(86500, Ordering::SeqCst);
    finish(&mut s);
    assert_eq!(count.load(Ordering::SeqCst), 2);
}
#[test]
fn missing_304_body_retries_unconditionally() {
    struct Missing(AtomicU64);
    impl Transport for Missing {
        fn get(&self, _: &str, tag: Option<&str>) -> Result<Response, String> {
            assert!(tag.is_none());
            Ok(if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                Response::Unchanged
            } else {
                Response::Body {
                    bytes: b"ok".to_vec(),
                    etag: None,
                }
            })
        }
    }
    for orphan in [false, true] {
        let mut c = context();
        if orphan {
            c.cache
                .lock()
                .unwrap()
                .put("app", "a", vec![], Some("orphan".into()), 0);
        }
        c.transport = Arc::new(Missing(AtomicU64::new(0)));
        assert_eq!(
            c.fetch("app", "a", |bytes| if bytes.is_empty() {
                Err("Missing cached content".into())
            } else {
                Ok(())
            })
            .unwrap(),
            b"ok"
        );
    }
}
#[test]
fn timeout_publishes_one_snapshot_and_discards_late_generation() {
    struct Slow(Mutex<std::sync::mpsc::Receiver<()>>);
    impl Source for Slow {
        fn id(&self) -> &'static str {
            "slow"
        }
        fn check(&self, _: &Context) -> Result<Checked, String> {
            self.0.lock().unwrap().recv().unwrap();
            Ok(Checked::Current)
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut s = Scheduler::new(
        context(),
        vec![Arc::new(Slow(Mutex::new(rx)))],
        Preferences::default(),
        std::time::Duration::ZERO,
    );
    s.tick(true, true);
    assert_eq!(s.snapshot.generation, 1);
    assert!(s.snapshot.errors.contains_key("slow"));
    tx.send(()).unwrap();
    s.tick(false, true);
    assert_eq!(s.snapshot.generation, 1);
    assert!(s.snapshot.errors.contains_key("slow"));
}

#[test]
fn migrates_validated_policy_and_cache_round_trips() {
    let text = include_str!("../../../dutchman/assets/report-policy.json");
    let mut cache = Cache::default();
    cache
        .migrate_policy(&serde_json::json!({"text":text,"etag":"policy-tag","next":900}))
        .unwrap();
    assert_eq!(cache.due.get("policy"), Some(&900));
    assert_eq!(
        cache
            .get("policy", dutchman::report_policy::REFRESH_URL)
            .unwrap()
            .etag
            .as_deref(),
        Some("policy-tag")
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    serde_json::to_writer(file.as_file(), &cache).unwrap();
    let loaded = Cache::load(file.path()).unwrap();
    assert_eq!(loaded.due.get("policy"), Some(&900));
    let c = context();
    *c.cache.lock().unwrap() = loaded;
    let scheduler = Scheduler::new(c, vec![], Preferences::default(), std::time::Duration::ZERO);
    assert!(scheduler.snapshot.silent.contains_key("policy"));
    assert!(cache
        .migrate_policy(&serde_json::json!({"text":"{}"}))
        .is_err());
    let directory = tempfile::tempdir().unwrap();
    assert!(cache.save(directory.path()).is_err());
}
#[test]
fn development_build_comparison_does_not_offer_older_stable_versions() {
    assert!(version("0.3.0") < installed_version("v0.4.0-rc.2+build"));
    assert_eq!(installed_version("0.4.0-rc.2"), Some((0, 4, 0)));
    assert!(newer("0.4.0", "0.4.0-rc.2"));
    assert!(!newer("0.4.0", "0.4.0+build-pre"));
    assert!(!newer("0.3.0", "unknown"));
}

#[test]
fn superseded_generation_cannot_replace_endpoint_cache() {
    struct Supersede(Arc<Mutex<Cache>>);
    impl Transport for Supersede {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Response, String> {
            self.0.lock().unwrap().generation = 2;
            Ok(Response::Body {
                bytes: b"late".to_vec(),
                etag: Some("late".into()),
            })
        }
    }
    let mut c = context();
    c.generation = Some(1);
    c.cache.lock().unwrap().generation = 1;
    c.transport = Arc::new(Supersede(c.cache.clone()));
    assert!(c.fetch("app", "one", |_| Ok(())).is_err());
    assert!(c.cache.lock().unwrap().get("app", "one").is_none());
}

#[test]
fn concurrent_policy_blocks_exporter_before_snapshot_publication() {
    struct Daily;
    impl Source for Daily {
        fn id(&self) -> &'static str {
            "policy"
        }
        fn check(&self, _: &Context) -> Result<Checked, String> {
            Ok(Checked::Silent(
                br#"{"fusion_exporter_known_bad":["2.0.0"]}"#.to_vec(),
            ))
        }
    }
    let mut s = Scheduler::new(
        context(),
        vec![
            Arc::new(Fake("fusion", false)),
            Arc::new(Daily),
            Arc::new(Fake("healthy", false)),
        ],
        Preferences::default(),
        std::time::Duration::from_secs(1),
    );
    s.tick(true, true);
    for _ in 0..1000 {
        if s.snapshot.generation > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        s.tick(false, true);
    }
    assert!(!s.snapshot.offers.contains_key("fusion"));
    assert!(s.snapshot.offers.contains_key("healthy"));
}

#[test]
fn app_offer_waits_for_package_manager_and_matches_its_notes() {
    struct Feeds;
    impl Transport for Feeds {
        fn get(&self, endpoint: &str, _: Option<&str>) -> Result<Response, String> {
            let bytes = if endpoint.ends_with(".rb") {
                b"version \"2.0.0\"".to_vec()
            } else {
                br#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>tag:github.com,2008:Repository/1/v3.0.0</id><content type="html">upstream notes</content></entry><entry><id>tag:github.com,2008:Repository/1/v2.0.0</id><content type="html">package notes</content></entry></feed>"#.to_vec()
            };
            Ok(Response::Body { bytes, etag: None })
        }
    }
    let mut c = context();
    c.transport = Arc::new(Feeds);
    let mut source = app::App {
        installed: "1.0.0".into(),
        install: crate::update::package::Install::Cask("/synthetic".into()),
    };
    let Checked::Offer(offer) = source.check(&c).unwrap() else {
        panic!()
    };
    assert_eq!(offer.version, "v2.0.0");
    assert_eq!(offer.summary, "package notes");
    assert!(matches!(
        offer.action,
        Action::App {
            method: AppMethod::Homebrew,
            ..
        }
    ));
    source.installed = "3.0.0-rc.1".into();
    assert!(matches!(source.check(&c).unwrap(), Checked::Current));
}

#[test]
fn legacy_reminder_survives_restart_until_the_offered_version_is_known() {
    let preferences = Preferences::migrate(&serde_json::json!({"remind_at":200}), "0.4.1");
    let mut preferences: Preferences =
        serde_json::from_slice(&serde_json::to_vec(&preferences).unwrap()).unwrap();
    preferences.bind_legacy_app_reminder("v0.4.4");
    assert!(!preferences.eligible("app", "v0.4.4", 199));
    assert!(preferences.eligible("app", "v0.4.4", 200));
    preferences.bind_legacy_app_reminder("v0.4.5");
    assert!(preferences.eligible("app", "v0.4.5", 199));
}
