//! Tests for the community module list. The network, the clock, and a program's `info` are
//! served by `Fake`, so none of them is needed. Every file here is made by the test.

use super::*;
use std::cell::{Cell, RefCell};

const LINUX: &str = "x86_64-unknown-linux-gnu";

type Answer = Box<dyn Fn() -> Result<ModuleInfo, String>>;

fn boxed(f: impl Fn() -> Result<ModuleInfo, String> + 'static) -> Answer {
    Box::new(f)
}

type InfoFn = Box<dyn Fn(&Path, &str) -> Result<ModuleInfo, String>>;

struct Fake {
    served: RefCell<BTreeMap<String, Vec<u8>>>,
    now: Cell<u64>,
    gets: Cell<usize>,
    infos: Cell<usize>,
    info_fn: RefCell<InfoFn>,
}

fn module_info(name: &str, version: &str, interface: u64) -> ModuleInfo {
    ModuleInfo {
        name: name.to_owned(),
        display_name: None,
        version: semver::Version::parse(version).unwrap(),
        interface,
        reads: Vec::new(),
        writes: Vec::new(),
        assemblies: false,
        author: None,
        homepage: None,
    }
}

impl Fake {
    fn new() -> Self {
        Self {
            served: RefCell::new(BTreeMap::new()),
            now: Cell::new(1_700_000_000),
            gets: Cell::new(0),
            infos: Cell::new(0),
            info_fn: RefCell::new(Box::new(|_, _| Err("not set".into()))),
        }
    }

    fn serve(&self, url: &str, bytes: Vec<u8>) {
        self.served.borrow_mut().insert(url.to_owned(), bytes);
    }

    fn unserve(&self, url: &str) {
        self.served.borrow_mut().remove(url);
    }

    fn answer(&self, name: &str, version: &str, interface: u64) {
        let (name, version) = (name.to_owned(), version.to_owned());
        *self.info_fn.borrow_mut() = Box::new(move |program, _| {
            assert!(program.is_file(), "info runs a file that is there");
            Ok(module_info(&name, &version, interface))
        });
    }

    fn fail_info(&self, why: &str) {
        let why = why.to_owned();
        *self.info_fn.borrow_mut() = Box::new(move |_, _| Err(why.clone()));
    }
}

impl World for Fake {
    fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<(), String> {
        self.gets.set(self.gets.get() + 1);
        let served = self.served.borrow();
        let bytes = served.get(url).ok_or("there is no connection (test)")?;
        if bytes.len() as u64 > limit {
            return Err("the download is larger than the list says".into());
        }
        out.write_all(bytes).map_err(|e| e.to_string())
    }

    fn info(&self, program: &Path, name: &str) -> Result<ModuleInfo, String> {
        self.infos.set(self.infos.get() + 1);
        (self.info_fn.borrow())(program, name)
    }

    fn now(&self) -> u64 {
        self.now.get()
    }
}

/// A module the tests can list, serve, and install.
struct Module {
    name: String,
    version: String,
    program: Vec<u8>,
    file: String,
    download: Vec<u8>,
}

fn module(name: &str, version: &str) -> Module {
    let program = format!("program {name} {version}").into_bytes();
    Module {
        name: name.to_owned(),
        version: version.to_owned(),
        file: format!("dutchman-{name}-{version}-{LINUX}"),
        download: program.clone(),
        program,
    }
}

fn url_of(module: &Module) -> String {
    format!(
        "https://github.com/acme/widget/releases/download/v{}/{}",
        module.version, module.file
    )
}

fn entry_of(module: &Module) -> Value {
    let mut files = Map::new();
    files.insert(
        LINUX.to_owned(),
        json!({
            "url": url_of(module),
            "sha256": module_package::sha256_hex(&module.download),
            "size": module.download.len(),
        }),
    );
    json!({
        "name": module.name,
        "display_name": "Widget",
        "description": "Reads widget files.",
        "author": "Acme",
        "repository": "https://github.com/acme/widget",
        "license": "MIT",
        "standing": "community",
        "reads": ["wdg"],
        "writes": ["step"],
        "interface": 1,
        "version": module.version,
        "files": files,
    })
}

fn index(entries: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema": SCHEMA, "modules": entries})).unwrap()
}

fn list_of(modules: &[&Module]) -> List {
    parse(&index(modules.iter().map(|m| entry_of(m)).collect())).unwrap()
}

fn world_serving(modules: &[&Module]) -> Fake {
    let world = Fake::new();
    for module in modules {
        world.serve(&url_of(module), module.download.clone());
    }
    world
}

fn ready(list: &List, name: &str, folder: &Path, force: bool) -> Plan {
    match prepare(list, name, folder, Some(LINUX), force).unwrap() {
        Prepared::Ready(plan) => *plan,
        other => panic!("expected a plan, got {other:?}"),
    }
}

fn with(mut entry: Value, key: &str, value: Value) -> Value {
    entry[key] = value;
    entry
}

fn with_url(mut entry: Value, url: &str) -> Value {
    entry["files"][LINUX]["url"] = json!(url);
    entry
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let modules = dir.path().join("modules");
    std::fs::create_dir_all(&modules).unwrap();
    (dir, modules)
}

fn names(list: &List) -> Vec<&str> {
    list.entries.iter().map(|e| e.name.as_str()).collect()
}

// ---------------------------------------------------------------------------------------------
// Reading the list

#[test]
fn a_good_list_is_read_in_full() {
    let m = module("widget", "1.2.3");
    let list = list_of(&[&m]);
    assert!(list.notes.is_empty());
    let entry = list.entries.first().unwrap();
    assert_eq!(entry.name, "widget");
    assert_eq!(entry.version, semver::Version::new(1, 2, 3));
    assert_eq!(entry.standing, Standing::Community);
    assert_eq!(entry.reads, ["wdg"]);
    assert_eq!(
        entry.files.get(LINUX).unwrap().size,
        m.download.len() as u64
    );
    assert_eq!(entry.withdrawn, None);
}

#[test]
fn a_list_in_another_schema_or_form_is_refused() {
    for text in [
        r#"{"schema":"dutchman.module-list/2","modules":[]}"#,
        r#"{"modules":[]}"#,
        r#"{"schema":"dutchman.module-list/1"}"#,
        r#"{"schema":"dutchman.module-list/1","modules":{}}"#,
        r#"[1,2,3]"#,
        "not json",
        "",
    ] {
        assert!(parse(text.as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn a_huge_list_is_refused_before_it_is_read() {
    let big = vec![b' '; MAX_INDEX as usize + 1];
    assert!(parse(&big).unwrap_err().contains("4 MiB"));
    let m = module("widget", "1.0.0");
    let mut entries = Vec::new();
    for n in 0..=MAX_ENTRIES {
        entries.push(with(entry_of(&m), "name", json!(format!("m{n}"))));
    }
    assert!(parse(&index(entries)).unwrap_err().contains("2000"));
}

#[test]
fn a_list_of_exactly_the_most_entries_is_read() {
    let m = module("widget", "1.0.0");
    let entries: Vec<Value> = (0..MAX_ENTRIES)
        .map(|n| with(entry_of(&m), "name", json!(format!("m{n}"))))
        .collect();
    let list = parse(&index(entries)).unwrap();
    assert_eq!(list.entries.len(), MAX_ENTRIES);
}

#[test]
fn a_hostile_entry_is_left_out_and_the_rest_stays() {
    let good = module("widget", "1.0.0");
    let base = entry_of(&good);
    let named = |n: usize, key: &str, value: Value| {
        with(
            with(base.clone(), "name", json!(format!("bad{n}"))),
            key,
            value,
        )
    };
    let hostile = vec![
        with(base.clone(), "name", json!("../evil")),
        with(base.clone(), "name", json!("a/b")),
        with(base.clone(), "name", json!("a\\b")),
        with(base.clone(), "name", json!("UPPER")),
        with(base.clone(), "name", json!("two words")),
        with(base.clone(), "name", json!("")),
        with(base.clone(), "name", json!("x".repeat(65))),
        with(base.clone(), "name", json!("electronics")),
        with(base.clone(), "name", json!("print")),
        named(1, "description", json!("red \u{1b}[31mtext")),
        named(2, "author", json!("line\nbreak")),
        named(3, "display_name", json!("flip \u{202e}text")),
        named(4, "description", json!("d".repeat(501))),
        named(5, "repository", json!("http://github.com/acme/widget")),
        named(6, "repository", json!("https://gitlab.com/acme/widget")),
        named(
            7,
            "repository",
            json!("https://github.com/acme/widget/tree/main"),
        ),
        named(8, "repository", json!("https://github.com/acme/..")),
        named(9, "standing", json!("trusted")),
        named(10, "version", json!("one")),
        named(11, "interface", json!("1")),
        named(12, "license", json!("MIT\u{1b}[0m")),
        named(13, "reads", json!(["ok", "../x"])),
        named(14, "withdrawn", json!("yes")),
        with_url(
            named(15, "files", entry_of(&good)["files"].clone()),
            "http://github.com/acme/widget/releases/download/v1/x",
        ),
    ];
    let count = hostile.len();
    let mut entries = hostile;
    entries.push(base);
    let list = parse(&index(entries)).unwrap();
    assert_eq!(names(&list), ["widget"]);
    // One note for each, and the notes stop at a cap with a count of the rest.
    assert_eq!(list.notes.len(), MAX_NOTES + 1);
    assert!(list
        .notes
        .last()
        .unwrap()
        .contains(&format!("{} more", count - MAX_NOTES)));
    assert!(list.notes.iter().all(|note| super::plain(note)));
}

#[test]
fn every_download_must_be_a_release_file_of_the_entrys_own_repository() {
    let m = module("widget", "1.0.0");
    let good = "https://github.com/acme/widget/releases/download/v1.0.0/file.zip";
    let bad = [
        "http://github.com/acme/widget/releases/download/v1.0.0/file.zip",
        "https://github.com/evil/widget/releases/download/v1.0.0/file.zip",
        "https://github.com/acme/other/releases/download/v1.0.0/file.zip",
        "https://example.com/acme/widget/releases/download/v1.0.0/file.zip",
        "https://github.com@example.com/acme/widget/releases/download/v1.0.0/file.zip",
        "https://github.com:8443/acme/widget/releases/download/v1.0.0/file.zip",
        "https://github.com/acme/widget/archive/main.zip",
        "https://github.com/acme/widget/releases/latest/download/file.zip",
        "https://github.com/acme/widget/releases/download/v1.0.0/file.zip?x=1",
        "https://github.com/acme/widget/releases/download/v1.0.0/file.zip#top",
        "https://github.com/acme/widget/releases/download/v1.0.0/../../../../evil/x/file.zip",
        "https://github.com/acme/widget/releases/download/v1.0.0/a%2Fb.zip",
        "https://github.com/acme/widget/releases/download/v1.0.0/a\\b.zip",
        "https://github.com/acme/widget/releases/download/v1.0.0/",
        "ftp://github.com/acme/widget/releases/download/v1.0.0/file.zip",
    ];
    let mut entries = vec![with_url(entry_of(&m), good)];
    for (n, url) in bad.iter().enumerate() {
        let e = with(entry_of(&m), "name", json!(format!("w{n}")));
        entries.push(with_url(e, url));
    }
    let list = parse(&index(entries)).unwrap();
    assert_eq!(names(&list), ["widget"], "{:?}", list.notes);
    // The owner and repository compare without regard to case.
    let upper = with_url(
        entry_of(&m),
        "https://github.com/ACME/Widget/releases/download/v1.0.0/file.zip",
    );
    assert_eq!(parse(&index(vec![upper])).unwrap().entries.len(), 1);
}

#[test]
fn a_checksum_or_size_that_is_not_one_is_left_out() {
    let m = module("widget", "1.0.0");
    let mut entries = Vec::new();
    for (n, (key, value)) in [
        ("sha256", json!("abc")),
        ("sha256", json!("z".repeat(64))),
        ("size", json!(0)),
        ("size", json!(MAX_PROGRAM + 1)),
        ("size", json!("12")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut e = with(entry_of(&m), "name", json!(format!("w{n}")));
        e["files"][LINUX][key] = value;
        entries.push(e);
    }
    let list = parse(&index(entries)).unwrap();
    assert!(list.entries.is_empty());
    assert_eq!(list.notes.len(), 5);
}

#[test]
fn two_entries_with_one_name_are_both_left_out() {
    let a = module("widget", "1.0.0");
    let b = module("widget", "2.0.0");
    let other = module("gadget", "1.0.0");
    let list = parse(&index(vec![entry_of(&a), entry_of(&other), entry_of(&b)])).unwrap();
    assert_eq!(names(&list), ["gadget"]);
    assert_eq!(list.notes.len(), 2);
    assert!(list.notes.iter().all(|n| n.contains("more than once")));
}

#[test]
fn a_platform_this_dutchman_does_not_know_is_ignored() {
    let m = module("widget", "1.0.0");
    let mut e = entry_of(&m);
    e["files"]["riscv-unknown"] = json!({"anything": true});
    let list = parse(&index(vec![e])).unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries.first().unwrap().files.len(), 1);
    // An entry with no platform at all is not usable.
    let mut none = entry_of(&m);
    none["files"] = json!({});
    assert!(parse(&index(vec![none])).unwrap().entries.is_empty());
}

#[test]
fn a_withdrawn_entry_keeps_its_reason() {
    let m = module("widget", "1.0.0");
    let e = with(
        entry_of(&m),
        "withdrawn",
        json!({"reason": "It wrote wrong files."}),
    );
    let list = parse(&index(vec![e])).unwrap();
    assert_eq!(
        list.entries.first().unwrap().withdrawn.as_deref(),
        Some("It wrote wrong files.")
    );
}

// ---------------------------------------------------------------------------------------------
// Fetching, and the copy kept for when there is no connection

#[test]
fn a_fresh_list_is_kept_and_used_when_there_is_no_connection() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache").join("module-list.json");
    let m = module("widget", "1.0.0");
    let world = Fake::new();
    world.serve(LIST_URL, index(vec![entry_of(&m)]));
    let fresh = load(&world, Some(&cache), true).unwrap();
    assert_eq!(fresh.saved_age, None);
    assert_eq!(fresh.problem, None);
    assert!(cache.is_file());

    world.unserve(LIST_URL);
    world.now.set(world.now.get() + 3 * 86_400 + 5);
    let offline = load(&world, Some(&cache), true).unwrap();
    assert_eq!(offline.saved_age, Some(3 * 86_400 + 5));
    assert!(offline.problem.unwrap().contains("could not get the list"));
    assert_eq!(names(&offline.list), ["widget"]);
}

#[test]
fn without_a_connection_or_a_saved_copy_there_is_a_plain_error() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("module-list.json");
    let world = Fake::new();
    let error = load(&world, Some(&cache), true).unwrap_err();
    assert!(error.contains("no saved copy"), "{error}");
    let error = load(&world, None, true).unwrap_err();
    assert!(error.contains("no saved copy"), "{error}");
}

#[test]
fn with_downloads_off_only_the_saved_copy_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("module-list.json");
    let m = module("widget", "1.0.0");
    let world = Fake::new();
    world.serve(LIST_URL, index(vec![entry_of(&m)]));
    assert!(load(&world, Some(&cache), false).is_err());
    assert_eq!(world.gets.get(), 0);
    load(&world, Some(&cache), true).unwrap();
    let before = world.gets.get();
    let off = load(&world, Some(&cache), false).unwrap();
    assert_eq!(world.gets.get(), before);
    assert!(off.saved_age.is_some());
    assert!(off.problem.unwrap().contains(NO_DOWNLOADS));
}

#[test]
fn a_hostile_fresh_list_is_not_kept_and_the_old_copy_stays() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("module-list.json");
    let m = module("widget", "1.0.0");
    let world = Fake::new();
    world.serve(LIST_URL, index(vec![entry_of(&m)]));
    load(&world, Some(&cache), true).unwrap();
    let kept = std::fs::read(&cache).unwrap();
    for hostile in [
        vec![b' '; MAX_INDEX as usize + 1],
        b"{\"schema\":\"other\"}".to_vec(),
        b"nonsense".to_vec(),
    ] {
        world.serve(LIST_URL, hostile);
        let listing = load(&world, Some(&cache), true).unwrap();
        assert!(listing.saved_age.is_some());
        assert!(listing.problem.is_some());
        assert_eq!(names(&listing.list), ["widget"]);
        assert_eq!(std::fs::read(&cache).unwrap(), kept);
    }
}

#[test]
fn a_saved_copy_is_checked_again_when_it_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("module-list.json");
    let world = Fake::new();
    for text in [
        r#"{"schema":"dutchman.module-list-cache/1","fetched":1,"index":{"schema":"x","modules":[]}}"#,
        r#"{"schema":"other","fetched":1,"index":{}}"#,
        r#"{"schema":"dutchman.module-list-cache/1","index":{"schema":"dutchman.module-list/1","modules":[]}}"#,
        "garbage",
    ] {
        std::fs::write(&cache, text).unwrap();
        assert!(load(&world, Some(&cache), true).is_err(), "{text}");
    }
    std::fs::write(&cache, vec![b'x'; MAX_SMALL as usize + 1]).unwrap();
    assert!(load(&world, Some(&cache), true).is_err());
}

// ---------------------------------------------------------------------------------------------
// The list beside what is installed

fn found(name: &str, version: Option<&str>) -> Seen {
    Seen {
        name: name.to_owned(),
        version: version.map(|v| semver::Version::parse(v).unwrap()),
        path: PathBuf::from(format!("/modules/dutchman-{name}")),
        problem: version.is_none().then(|| "did not answer".to_owned()),
        reads: None,
        writes: None,
    }
}

#[test]
fn the_overview_shows_installed_updates_unlisted_and_withdrawn() {
    let widget = module("widget", "2.0.0");
    let gadget = module("gadget", "1.0.0");
    let gone = module("gone", "1.0.0");
    let list = parse(&index(vec![
        entry_of(&widget),
        entry_of(&gadget),
        with(
            entry_of(&gone),
            "withdrawn",
            json!({"reason": "It lost data."}),
        ),
    ]))
    .unwrap();
    let have = [
        found("widget", Some("1.0.0")),
        found("gone", Some("1.0.0")),
        found("electronics", Some("0.3.0")),
        found("mystery", None),
    ];
    let view = overview(&list, &have, Some(LINUX));
    let row = |name: &str| view.rows.iter().find(|r| r.entry.name == name).unwrap();
    assert!(row("widget").installed && row("widget").update);
    assert!(!row("gadget").installed && !row("gadget").update && row("gadget").here);
    assert!(row("gone").installed && !row("gone").update);
    let unlisted: Vec<&str> = view.unlisted.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(unlisted, ["electronics", "mystery"]);
    assert_eq!(view.warnings.len(), 1);
    assert_eq!(view.warnings.first().unwrap().name, "gone");
    assert_eq!(view.warnings.first().unwrap().reason, "It lost data.");
    // On a computer with no download, nothing is installable and nothing is an update.
    let elsewhere = overview(&list, &have, Some("macos-universal"));
    assert!(elsewhere.rows.iter().all(|r| !r.here && !r.update));
}

#[test]
fn an_entry_for_another_interface_is_listed_but_not_installable() {
    let m = module("widget", "1.0.0");
    let list = parse(&index(vec![with(entry_of(&m), "interface", json!(2))])).unwrap();
    let view = overview(&list, &[], Some(LINUX));
    assert!(!view.rows.first().unwrap().here);
    let (_dir, modules) = folder();
    let error = prepare(&list, "widget", &modules, Some(LINUX), false).unwrap_err();
    assert!(error.contains("different version of Dutchman"), "{error}");
}

// ---------------------------------------------------------------------------------------------
// The record, and the time in it

#[test]
fn the_time_in_the_record_is_a_utc_date() {
    assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_time(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(iso_time(4_102_444_799), "2099-12-31T23:59:59Z");
}

#[test]
fn an_unreadable_record_means_nothing_was_recorded() {
    let (_dir, modules) = folder();
    assert!(read_records(&modules).is_empty());
    let path = modules.join(INSTALLED_FILE);
    for text in ["", "nonsense", r#"{"schema":"other","modules":[]}"#, "[]"] {
        std::fs::write(&path, text).unwrap();
        assert!(read_records(&modules).is_empty(), "{text}");
    }
    let record = Record {
        name: "widget".into(),
        version: "1.0.0".into(),
        sha256: "a".repeat(64),
        repository: "https://github.com/acme/widget".into(),
        author: None,
        time: iso_time(0),
        reads: None,
        writes: Some(vec!["wpc".into()]),
    };
    write_records(&modules, std::slice::from_ref(&record)).unwrap();
    assert_eq!(read_records(&modules), [record]);
    // An entry with a name that is not allowed, or an escape code, is ignored.
    std::fs::write(
        &path,
        r#"{"schema":"dutchman.modules-installed/1","modules":[{"name":"../x","version":"1","sha256":"a","repository":"r","time":"t"},{"name":"ok","version":"1\u001b[0m","sha256":"a","repository":"r","time":"t"}]}"#,
    )
    .unwrap();
    assert!(read_records(&modules).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Installing

fn with_record(name: &str) -> Vec<String> {
    let mut files = vec![INSTALLED_FILE.to_owned(), program_file(name)];
    files.sort();
    files
}

fn modules_files(folder: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn a_plain_program_is_checked_run_once_and_installed_with_a_record() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let list = list_of(&[&m]);
    let world = world_serving(&[&m]);
    world.answer("widget", "1.0.0", 1);
    let plan = ready(&list, "widget", &modules, false);
    assert_eq!(plan.replaces, None);
    let done = install(&world, &plan, &modules).unwrap();
    assert!(done.recorded);
    assert_eq!(done.path, modules.join(program_file("widget")));
    assert_eq!(std::fs::read(&done.path).unwrap(), m.program);
    assert_eq!(world.infos.get(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&done.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
    let records = read_records(&modules);
    assert_eq!(records.len(), 1);
    let record = records.first().unwrap();
    assert_eq!(record.name, "widget");
    assert_eq!(record.version, "1.0.0");
    assert_eq!(record.sha256, module_package::sha256_hex(&m.program));
    assert_eq!(record.repository, "https://github.com/acme/widget");
    assert_eq!(record.time, "2023-11-14T22:13:20Z");
    // Nothing is left over but the program and the record.
    assert_eq!(modules_files(&modules), with_record("widget"));
}

#[test]
fn a_program_that_appears_or_changes_after_the_question_is_left_alone() {
    let one = module("widget", "1.0.0");
    let two = module("widget", "2.0.0");
    let theirs = b"someone else's program".as_slice();

    // Nothing was there when the plan was made.
    let (_dir, modules) = folder();
    let world = world_serving(&[&one]);
    world.answer("widget", "1.0.0", 1);
    let plan = ready(&list_of(&[&one]), "widget", &modules, false);
    let target = modules.join(program_file("widget"));
    std::fs::write(&target, theirs).unwrap();
    let error = install(&world, &plan, &modules).unwrap_err();
    assert!(error.contains("left it alone"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), theirs);
    assert!(read_records(&modules).is_empty());

    // Our own program was there, and was replaced since.
    let (_dir, modules) = folder();
    let world = world_serving(&[&one, &two]);
    world.answer("widget", "1.0.0", 1);
    let plan = ready(&list_of(&[&one]), "widget", &modules, false);
    install(&world, &plan, &modules).unwrap();
    let plan = ready(&list_of(&[&two]), "widget", &modules, false);
    let target = modules.join(program_file("widget"));
    std::fs::write(&target, theirs).unwrap();
    world.answer("widget", "2.0.0", 1);
    let error = install(&world, &plan, &modules).unwrap_err();
    assert!(error.contains("left it alone"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), theirs);

    // With force, the plan says so and replaces it.
    let plan = ready(&list_of(&[&two]), "widget", &modules, true);
    assert!(plan.replaces_other);
    install(&world, &plan, &modules).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), two.program);
}

#[test]
fn a_fresh_download_folder_is_not_swept() {
    let (_dir, modules) = folder();
    let running = modules.join(".dutchman-download-running");
    std::fs::create_dir(&running).unwrap();
    std::fs::write(modules.join("dutchman-mine"), "x").unwrap();
    sweep(&modules);
    assert!(running.is_dir());
    assert!(modules.join("dutchman-mine").is_file());
}

#[test]
fn installing_again_updates_and_the_same_or_an_older_version_does_nothing() {
    let (_dir, modules) = folder();
    let one = module("widget", "1.0.0");
    let two = module("widget", "2.0.0");
    let world = world_serving(&[&one, &two]);
    world.answer("widget", "1.0.0", 1);
    install(
        &world,
        &ready(&list_of(&[&one]), "widget", &modules, false),
        &modules,
    )
    .unwrap();

    // Same version: nothing to do.
    match prepare(&list_of(&[&one]), "widget", &modules, Some(LINUX), false).unwrap() {
        Prepared::Current { installed, listed } => {
            assert_eq!((installed.as_str(), listed.as_str()), ("1.0.0", "1.0.0"));
        }
        other => panic!("{other:?}"),
    }
    // Newer: replaces the recorded version.
    let plan = ready(&list_of(&[&two]), "widget", &modules, false);
    assert_eq!(plan.replaces.as_deref(), Some("1.0.0"));
    world.answer("widget", "2.0.0", 1);
    install(&world, &plan, &modules).unwrap();
    assert_eq!(
        std::fs::read(modules.join(program_file("widget"))).unwrap(),
        two.program
    );
    assert_eq!(read_records(&modules).len(), 1);
    // The older one is now the one on the list: nothing to do either.
    assert!(matches!(
        prepare(&list_of(&[&one]), "widget", &modules, Some(LINUX), false).unwrap(),
        Prepared::Current { .. }
    ));
    // --force installs it anyway.
    assert!(matches!(
        prepare(&list_of(&[&one]), "widget", &modules, Some(LINUX), true).unwrap(),
        Prepared::Ready(_)
    ));
}

#[test]
fn a_program_nobody_told_us_about_is_not_replaced_without_force() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let list = list_of(&[&m]);
    let theirs = modules.join(program_file("widget"));
    std::fs::write(&theirs, b"their own build").unwrap();
    let error = prepare(&list, "widget", &modules, Some(LINUX), false).unwrap_err();
    assert!(error.contains("--force"), "{error}");
    assert_eq!(std::fs::read(&theirs).unwrap(), b"their own build");
    let plan = ready(&list, "widget", &modules, true);
    assert!(plan.replaces_other);
    let world = world_serving(&[&m]);
    world.answer("widget", "1.0.0", 1);
    install(&world, &plan, &modules).unwrap();
    assert_eq!(std::fs::read(&theirs).unwrap(), m.program);
}

#[test]
fn a_program_we_installed_and_that_changed_since_counts_as_not_ours() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let world = world_serving(&[&m]);
    world.answer("widget", "1.0.0", 1);
    install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    std::fs::write(modules.join(program_file("widget")), b"edited by hand").unwrap();
    let newer = module("widget", "3.0.0");
    let error = prepare(&list_of(&[&newer]), "widget", &modules, Some(LINUX), false).unwrap_err();
    assert!(error.contains("changed"), "{error}");
}

#[test]
fn withdrawn_unknown_reserved_and_other_platform_modules_are_refused() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let gone = with(
        entry_of(&module("gone", "1.0.0")),
        "withdrawn",
        json!({"reason": "It lost data."}),
    );
    let list = parse(&index(vec![entry_of(&m), gone])).unwrap();
    let refused = |name: &str, platform: Option<&str>| {
        prepare(&list, name, &modules, platform, false).unwrap_err()
    };
    let error = refused("gone", Some(LINUX));
    assert!(
        error.contains("withdrawn") && error.contains("It lost data."),
        "{error}"
    );
    assert!(refused("nothing", Some(LINUX)).contains("not on the list"));
    assert!(refused("electronics", Some(LINUX)).contains("own updater"));
    assert!(refused("../x", Some(LINUX)).contains("not a name"));
    assert!(refused("widget", Some("macos-universal")).contains("not supported yet"));
    assert!(refused("widget", None).contains("no module download for this computer"));
    assert!(!modules.join(program_file("widget")).exists());
}

#[test]
fn a_wrong_checksum_stops_everything_before_a_program_is_opened_or_run() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let mut served = module("widget", "1.0.0");
    served.download = b"the same length!!!!".to_vec();
    served.download.resize(m.download.len(), b'x');
    let world = world_serving(&[&served]);
    world.answer("widget", "1.0.0", 1);
    let error = install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap_err();
    assert!(error.contains("checksum"), "{error}");
    assert_eq!(world.infos.get(), 0);
    assert!(modules_files(&modules).is_empty());
}

#[test]
fn a_wrong_size_is_refused_whether_it_is_more_or_less() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let list = list_of(&[&m]);
    for body in [m.download.repeat(2), m.download[..3].to_vec()] {
        let world = Fake::new();
        world.serve(&url_of(&m), body);
        world.answer("widget", "1.0.0", 1);
        let error =
            install(&world, &ready(&list, "widget", &modules, false), &modules).unwrap_err();
        assert!(
            error.contains("bytes") || error.contains("larger"),
            "{error}"
        );
        assert_eq!(world.infos.get(), 0);
        assert!(modules_files(&modules).is_empty());
    }
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn tar_gz_of(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for (name, kind, body) in entries {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[124..136].copy_from_slice(format!("{:011o}\0", body.len()).as_bytes());
        header[156] = *kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[148..156].fill(b' ');
        let sum: u64 = header.iter().map(|b| u64::from(*b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        gzip.write_all(&header).unwrap();
        gzip.write_all(body).unwrap();
        gzip.write_all(&vec![0; (512 - body.len() % 512) % 512])
            .unwrap();
    }
    gzip.write_all(&[0; 1024]).unwrap();
    gzip.finish().unwrap()
}

fn archived(name: &str, file: &str, download: Vec<u8>) -> Module {
    let mut m = module(name, "1.0.0");
    m.file = file.to_owned();
    m.download = download;
    m
}

#[test]
fn a_zip_or_a_tar_gz_with_exactly_the_program_is_unpacked() {
    for (file, build) in [
        ("widget.zip", 0),
        ("widget.tar.gz", 1),
        ("widget.tgz", 1),
        ("WIDGET.ZIP", 0),
    ] {
        let (_dir, modules) = folder();
        let program = b"program widget 1.0.0".as_slice();
        let download = if build == 0 {
            zip_of(&[("dutchman-widget", program)])
        } else {
            tar_gz_of(&[("dutchman-widget", b'0', program)])
        };
        let m = archived("widget", file, download);
        let world = world_serving(&[&m]);
        world.answer("widget", "1.0.0", 1);
        let done = install(
            &world,
            &ready(&list_of(&[&m]), "widget", &modules, false),
            &modules,
        )
        .unwrap();
        assert_eq!(std::fs::read(done.path).unwrap(), program, "{file}");
        assert_eq!(modules_files(&modules), with_record("widget"));
    }
}

#[test]
fn an_archive_with_two_files_a_path_outside_or_a_link_is_refused() {
    let program = b"program widget 1.0.0".as_slice();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a.zip",
            zip_of(&[("dutchman-widget", program), ("README", b"hi".as_slice())]),
        ),
        ("b.zip", zip_of(&[("../dutchman-widget", program)])),
        ("c.zip", zip_of(&[("/dutchman-widget", program)])),
        ("d.zip", zip_of(&[("folder/dutchman-widget", program)])),
        ("e.zip", zip_of(&[("other", program)])),
        (
            "f.tar.gz",
            tar_gz_of(&[
                ("dutchman-widget", b'0', program),
                ("README", b'0', b"hi".as_slice()),
            ]),
        ),
        (
            "g.tar.gz",
            tar_gz_of(&[("../dutchman-widget", b'0', program)]),
        ),
        (
            "h.tar.gz",
            tar_gz_of(&[
                ("README", b'0', b"hi".as_slice()),
                ("dutchman-widget", b'0', program),
            ]),
        ),
        (
            "i.tar.gz",
            tar_gz_of(&[("dutchman-widget", b'2', b"".as_slice())]),
        ),
        (
            "j.tar.gz",
            tar_gz_of(&[("folder/dutchman-widget", b'0', program)]),
        ),
    ];
    for (file, download) in cases {
        let (_dir, modules) = folder();
        let m = archived("widget", file, download);
        let world = world_serving(&[&m]);
        world.answer("widget", "1.0.0", 1);
        let error = install(
            &world,
            &ready(&list_of(&[&m]), "widget", &modules, false),
            &modules,
        )
        .unwrap_err();
        assert!(error.contains("download"), "{file}: {error}");
        assert_eq!(world.infos.get(), 0, "{file}");
        assert!(modules_files(&modules).is_empty(), "{file}");
        assert!(
            !modules.parent().unwrap().join("dutchman-widget").exists(),
            "{file}"
        );
    }
}

#[test]
fn a_program_that_does_not_match_its_entry_is_not_installed_and_the_old_one_stays() {
    let (_dir, modules) = folder();
    let one = module("widget", "1.0.0");
    let two = module("widget", "2.0.0");
    let world = world_serving(&[&one, &two]);
    world.answer("widget", "1.0.0", 1);
    install(
        &world,
        &ready(&list_of(&[&one]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    let before_record = read_records(&modules);
    let plan = ready(&list_of(&[&two]), "widget", &modules, false);
    let target = modules.join(program_file("widget"));

    let wrong: Vec<(&str, Answer)> = vec![
        (
            "calls itself",
            boxed(|| Ok(module_info("gadget", "2.0.0", 1))),
        ),
        ("version", boxed(|| Ok(module_info("widget", "2.0.1", 1)))),
        ("interface", boxed(|| Ok(module_info("widget", "2.0.0", 2)))),
        ("crashed", boxed(|| Err("it crashed".to_owned()))),
    ];
    for (what, answer) in wrong {
        *world.info_fn.borrow_mut() = Box::new(move |_, _| answer());
        let error = install(&world, &plan, &modules).unwrap_err();
        assert!(
            error.contains(what) || error.contains("crashed"),
            "{what}: {error}"
        );
        assert!(
            error.contains("not install") || error.contains("answer"),
            "{error}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), one.program, "{what}");
        assert_eq!(read_records(&modules), before_record, "{what}");
        assert_eq!(modules_files(&modules), with_record("widget"));
    }
    world.fail_info("it crashed");
    assert!(install(&world, &plan, &modules).is_err());
}

#[test]
fn a_failed_download_keeps_the_old_version() {
    let (_dir, modules) = folder();
    let one = module("widget", "1.0.0");
    let two = module("widget", "2.0.0");
    let world = world_serving(&[&one]);
    world.answer("widget", "1.0.0", 1);
    install(
        &world,
        &ready(&list_of(&[&one]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    // The newer one is not served: there is no connection.
    let plan = ready(&list_of(&[&two]), "widget", &modules, false);
    let error = install(&world, &plan, &modules).unwrap_err();
    assert!(error.contains("download failed"), "{error}");
    assert_eq!(
        std::fs::read(modules.join(program_file("widget"))).unwrap(),
        one.program
    );
    assert_eq!(read_records(&modules).first().unwrap().version, "1.0.0");
    assert_eq!(modules_files(&modules), with_record("widget"));
}

#[test]
fn an_empty_program_is_refused() {
    let (_dir, modules) = folder();
    let m = archived(
        "widget",
        "w.zip",
        zip_of(&[("dutchman-widget", b"".as_slice())]),
    );
    let world = world_serving(&[&m]);
    world.answer("widget", "1.0.0", 1);
    let error = install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap_err();
    assert!(error.contains("empty"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_link_in_the_modules_folder_is_never_written_through() {
    let (dir, modules) = folder();
    let outside = dir.path().join("outside");
    std::fs::write(&outside, b"not a module").unwrap();
    std::os::unix::fs::symlink(&outside, modules.join(program_file("widget"))).unwrap();
    let m = module("widget", "1.0.0");
    for force in [false, true] {
        let error = prepare(&list_of(&[&m]), "widget", &modules, Some(LINUX), force).unwrap_err();
        assert!(error.contains("link"), "{error}");
    }
    assert_eq!(std::fs::read(&outside).unwrap(), b"not a module");
}

// ---------------------------------------------------------------------------------------------
// Removing

fn installed_widget(modules: &Path) -> Module {
    let m = module("widget", "1.0.0");
    let world = world_serving(&[&m]);
    world.answer("widget", "1.0.0", 1);
    install(
        &world,
        &ready(&list_of(&[&m]), "widget", modules, false),
        modules,
    )
    .unwrap();
    m
}

#[test]
fn the_record_keeps_what_the_list_said_the_module_reads_and_writes() {
    let (_dir, modules) = folder();
    installed_widget(&modules);
    let record = read_records(&modules).remove(0);
    assert_eq!(record.writes, Some(vec!["step".to_owned()]));
    assert_eq!(record.reads, Some(vec!["wdg".to_owned()]));
    // The scan hands them on for a program that is still the one we installed.
    let seen = found_in(&modules);
    assert_eq!(seen[0].writes, Some(vec!["step".to_owned()]));
    assert_eq!(seen[0].reads, Some(vec!["wdg".to_owned()]));
    // A record made before this was kept, or with a list that is not allowed, knows nothing;
    // an empty list is a statement that there are none.
    let path = modules.join(INSTALLED_FILE);
    let item = |extra: &str| {
        format!(
            r#"{{"schema":"dutchman.modules-installed/1","modules":[{{"name":"widget","version":"1.0.0","sha256":"a","repository":"r","time":"t"{extra}}}]}}"#
        )
    };
    let some = |list: &[&str]| Some(list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
    for (extra, reads, writes) in [
        ("", None, None),
        (r#","reads":null,"writes":null"#, None, None),
        (
            r#","reads":[],"writes":["wpc","x.y"]"#,
            some(&[]),
            some(&["wpc", "x.y"]),
        ),
        (r#","writes":["WPC"]"#, None, None),
        (r#","writes":"wpc""#, None, None),
    ] {
        std::fs::write(&path, item(extra)).unwrap();
        let record = read_records(&modules).remove(0);
        assert_eq!((record.reads, record.writes), (reads, writes), "{extra}");
    }
}

#[test]
fn a_program_we_installed_and_that_is_unchanged_is_removed_with_its_record() {
    let (_dir, modules) = folder();
    installed_widget(&modules);
    let other = Record {
        name: "gadget".into(),
        version: "1.0.0".into(),
        sha256: "b".repeat(64),
        repository: "https://github.com/acme/gadget".into(),
        author: Some("Acme".into()),
        time: iso_time(0),
        reads: None,
        writes: Some(vec!["wpc".into()]),
    };
    let mut records = read_records(&modules);
    records.push(other.clone());
    write_records(&modules, &records).unwrap();
    let gone = remove("widget", &modules, false).unwrap();
    assert_eq!(gone.path, modules.join(program_file("widget")));
    assert!(!gone.path.exists());
    assert_eq!(read_records(&modules), [other]);
    assert!(remove("widget", &modules, false)
        .unwrap_err()
        .contains("not in your modules folder"));
}

#[test]
fn a_changed_program_is_removed_only_with_force() {
    let (_dir, modules) = folder();
    installed_widget(&modules);
    let target = modules.join(program_file("widget"));
    std::fs::write(&target, b"edited by hand").unwrap();
    let error = remove("widget", &modules, false).unwrap_err();
    assert!(
        error.contains("changed") && error.contains("--force"),
        "{error}"
    );
    assert!(target.exists());
    remove("widget", &modules, true).unwrap();
    assert!(!target.exists());
    assert!(read_records(&modules).is_empty());
}

#[test]
fn a_program_we_did_not_install_is_removed_only_with_force() {
    let (_dir, modules) = folder();
    let target = modules.join(program_file("widget"));
    std::fs::write(&target, b"their own build").unwrap();
    let error = remove("widget", &modules, false).unwrap_err();
    assert!(
        error.contains("did not install") && error.contains("--force"),
        "{error}"
    );
    assert!(target.exists());
    remove("widget", &modules, true).unwrap();
    assert!(!target.exists());
}

#[test]
fn electronics_and_odd_names_are_never_removed() {
    let (dir, modules) = folder();
    let electronics = modules.join(program_file("electronics"));
    std::fs::write(&electronics, b"electronics").unwrap();
    let outside = dir.path().join("dutchman-x");
    std::fs::write(&outside, b"outside").unwrap();
    for force in [false, true] {
        assert!(remove("electronics", &modules, force)
            .unwrap_err()
            .contains("own updater"));
        for name in ["../dutchman-x", "..", "a/b", "", "X"] {
            assert!(remove(name, &modules, force).is_err(), "{name}");
        }
    }
    assert!(electronics.exists());
    assert!(outside.exists());
}

#[cfg(unix)]
#[test]
fn a_link_is_never_followed_even_with_force() {
    let (dir, modules) = folder();
    let outside = dir.path().join("outside");
    std::fs::write(&outside, b"precious").unwrap();
    let link = modules.join(program_file("widget"));
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    for force in [false, true] {
        let error = remove("widget", &modules, force).unwrap_err();
        assert!(error.contains("link"), "{error}");
    }
    assert_eq!(std::fs::read(&outside).unwrap(), b"precious");
    assert!(std::fs::symlink_metadata(&link).is_ok());
}

// ---------------------------------------------------------------------------------------------
// What the person reads

#[test]
fn the_question_defaults_to_no_and_needs_yes_without_a_terminal() {
    let mut never = || -> Option<String> { panic!("asked") };
    assert_eq!(cli::agreed(true, false, &mut never), Ok(true));
    assert_eq!(cli::agreed(true, true, &mut never), Ok(true));
    assert!(cli::agreed(false, false, &mut never)
        .unwrap_err()
        .contains("--yes"));
    for (answer, expected) in [
        ("y\n", true),
        ("Yes\n", true),
        (" YES ", true),
        ("\n", false),
        ("", false),
        ("n\n", false),
        ("yep\n", false),
        ("sure", false),
    ] {
        let mut say = || Some(answer.to_owned());
        assert_eq!(
            cli::agreed(false, true, &mut say),
            Ok(expected),
            "{answer:?}"
        );
    }
    let mut closed = || None;
    assert_eq!(cli::agreed(false, true, &mut closed), Ok(false));
}

#[test]
fn the_notice_says_who_made_it_and_what_it_can_do() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let plan = ready(&list_of(&[&m]), "widget", &modules, false);
    let text = cli::notice(&plan);
    for part in [
        "Widget (widget) 1.0.0",
        "Made by:    Acme",
        "https://github.com/acme/widget",
        "License:    MIT",
        "community",
        ".wdg",
        ".step",
        "full program made by someone else",
        "anything you can do on this computer",
        "do not maintain it",
        "not done a security review",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(!text.contains('\u{1b}'));
}

fn listing_world(entries: Vec<Value>) -> (Fake, tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("module-list.json");
    let world = Fake::new();
    world.serve(LIST_URL, index(entries));
    (world, dir, cache)
}

#[test]
fn the_list_shows_what_is_there_what_is_installed_and_what_is_withdrawn() {
    let widget = module("widget", "2.0.0");
    let gone = module("gone", "1.0.0");
    let (world, _dir, cache) = listing_world(vec![
        entry_of(&widget),
        with(
            entry_of(&gone),
            "withdrawn",
            json!({"reason": "It lost data."}),
        ),
        with(
            with(entry_of(&widget), "name", json!("hostile")),
            "description",
            json!("red \u{1b}[31m"),
        ),
    ]);
    let have = [
        found("widget", Some("1.0.0")),
        found("gone", Some("1.0.0")),
        found("mine", Some("0.1.0")),
    ];
    let text = cli::report(&world, Some(&cache), true, &have, Some(LINUX), false).unwrap();
    assert!(text.contains("widget  2.0.0  community  by Acme"), "{text}");
    assert!(
        text.contains("installed (1.0.0); update to 2.0.0 is available")
            || text.contains("withdrawn"),
        "{text}"
    );
    assert!(
        text.contains("Installed, and not on the list:\n  mine 0.1.0"),
        "{text}"
    );
    assert!(
        text.contains("Warning: gone was withdrawn from the list. Reason given: It lost data."),
        "{text}"
    );
    assert!(text.contains("Left out of the list:"), "{text}");
    assert!(!text.contains('\u{1b}'));

    // With no connection the saved copy is used, and it says how old it is.
    world.unserve(LIST_URL);
    world.now.set(world.now.get() + 2 * 86_400);
    let offline = cli::report(&world, Some(&cache), true, &have, Some(LINUX), false).unwrap();
    assert!(
        offline.contains("Showing the list saved 2 days ago."),
        "{offline}"
    );
}

#[test]
fn the_json_report_has_the_documented_fields() {
    let widget = module("widget", "2.0.0");
    let (world, _dir, cache) = listing_world(vec![entry_of(&widget)]);
    let have = [found("widget", Some("1.0.0")), found("mine", None)];
    let text = cli::report(&world, Some(&cache), true, &have, Some(LINUX), true).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schema"], "dutchman.modules/1");
    assert_eq!(value["source"]["saved_copy"], false);
    assert_eq!(value["source"]["age_seconds"], Value::Null);
    let module = &value["modules"][0];
    assert_eq!(module["name"], "widget");
    assert_eq!(module["standing"], "community");
    assert_eq!(module["version"], "2.0.0");
    assert_eq!(module["installed"], true);
    assert_eq!(module["installed_version"], "1.0.0");
    assert_eq!(module["update_available"], true);
    assert_eq!(module["available_here"], true);
    assert_eq!(module["withdrawn"], Value::Null);
    assert_eq!(module["reads"], json!(["wdg"]));
    assert_eq!(value["installed_not_listed"][0]["name"], "mine");
    assert_eq!(value["installed_not_listed"][0]["version"], Value::Null);
    assert!(value["installed_not_listed"][0]["problem"].is_string());
    assert_eq!(value["withdrawn_installed"], json!([]));
    assert_eq!(value["notes"], json!([]));

    world.unserve(LIST_URL);
    let offline: Value = serde_json::from_str(
        &cli::report(&world, Some(&cache), true, &have, Some(LINUX), true).unwrap(),
    )
    .unwrap();
    assert_eq!(offline["source"]["saved_copy"], true);
    assert!(offline["source"]["age_seconds"].is_u64());
    assert!(offline["source"]["problem"].is_string());
}

#[test]
fn offline_without_a_saved_copy_the_list_says_so() {
    let world = Fake::new();
    let error = cli::report(&world, None, true, &[], Some(LINUX), false).unwrap_err();
    assert!(error.contains("no saved copy"), "{error}");
}

#[test]
fn the_age_of_a_saved_list_is_in_plain_words() {
    assert_eq!(cli::age_words(5), "less than a minute");
    assert_eq!(cli::age_words(60), "1 minute");
    assert_eq!(cli::age_words(3 * 3600), "3 hours");
    assert_eq!(cli::age_words(86_400), "1 day");
    assert_eq!(cli::age_words(10 * 86_400), "10 days");
}

#[test]
fn an_age_is_a_count_of_whole_units_or_nothing_under_a_minute() {
    assert_eq!(age_parts(0), None);
    assert_eq!(age_parts(59), None);
    assert_eq!(age_parts(60), Some((1, AgeUnit::Minute)));
    assert_eq!(age_parts(3599), Some((59, AgeUnit::Minute)));
    assert_eq!(age_parts(3600), Some((1, AgeUnit::Hour)));
    assert_eq!(age_parts(86_399), Some((23, AgeUnit::Hour)));
    assert_eq!(age_parts(86_400 * 3), Some((3, AgeUnit::Day)));
    assert_eq!(age_parts(u64::MAX), Some((u64::MAX / 86_400, AgeUnit::Day)));
}

#[test]
fn ours_names_only_unchanged_programs_we_installed() {
    let (_dir, modules) = folder();
    assert!(ours(&modules).is_empty());
    assert!(ours(&modules.join("missing")).is_empty());
    installed_widget(&modules);
    assert_eq!(ours(&modules), BTreeSet::from(["widget".to_owned()]));
    // A program that changed since is no longer ours.
    std::fs::write(modules.join(program_file("widget")), b"changed").unwrap();
    assert!(ours(&modules).is_empty());
    // Nor is a record whose program is gone, or a program nobody recorded.
    std::fs::remove_file(modules.join(program_file("widget"))).unwrap();
    assert!(ours(&modules).is_empty());
    std::fs::write(modules.join(program_file("other")), b"x").unwrap();
    assert!(ours(&modules).is_empty());
}

#[test]
fn a_message_is_tied_to_its_reason_for_front_ends_that_word_it_themselves() {
    // No connection.
    let world = Fake::new();
    let error = load(&world, None, true).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::NoConnection), "{error}");
    // Not ours: on install, and on remove.
    let (_dir, modules) = folder();
    let m = module("widget", "1.0.0");
    let list = list_of(&[&m]);
    std::fs::write(modules.join(program_file("widget")), b"their own build").unwrap();
    let error = prepare(&list, "widget", &modules, Some(LINUX), false).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::NotOurs), "{error}");
    let error = remove("widget", &modules, false).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::NotOurs), "{error}");
    // Changed since we installed it.
    let (_dir, modules) = folder();
    installed_widget(&modules);
    std::fs::write(modules.join(program_file("widget")), b"edited by hand").unwrap();
    let error = remove("widget", &modules, false).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::Changed), "{error}");
    // Changed while the install was going on.
    let (_dir, modules) = folder();
    let plan = ready(&list, "widget", &modules, false);
    std::fs::write(&plan.target, b"appeared meanwhile").unwrap();
    let error = still_replaceable(&plan, &modules).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::Changed), "{error}");
    // A download that is not what the list says: checksum, size, and the program's own version.
    let (_dir, modules) = folder();
    let mut served = module("widget", "1.0.0");
    served.download = vec![b'x'; m.download.len()];
    let world = world_serving(&[&served]);
    world.answer("widget", "1.0.0", 1);
    let error = install(&world, &ready(&list, "widget", &modules, false), &modules).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::Mismatch), "{error}");
    served.download = vec![b'x'; m.download.len() - 1];
    let world = world_serving(&[&served]);
    let error = install(&world, &ready(&list, "widget", &modules, false), &modules).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::Mismatch), "{error}");
    let world = world_serving(&[&m]);
    world.answer("widget", "2.0.0", 1);
    let error = install(&world, &ready(&list, "widget", &modules, false), &modules).unwrap_err();
    assert_eq!(reason(&error), Some(Reason::Mismatch), "{error}");
    // Anything else has no reason.
    let error = prepare(&list, "unknown", &modules, Some(LINUX), false).unwrap_err();
    assert_eq!(reason(&error), None, "{error}");
    assert_eq!(reason(""), None);
}

#[test]
fn what_is_installed_is_read_from_the_record_and_nothing_is_started() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.2.0");
    let world = world_serving(&[&m]);
    world.answer("widget", "1.2.0", 1);
    install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    let mine = modules.join(program_file("mine"));
    std::fs::write(&mine, b"not a program that could answer").unwrap();
    let found = found_in(&modules);
    let brief: Vec<_> = found
        .iter()
        .map(|one| {
            (
                one.name.as_str(),
                one.version.clone(),
                one.problem.is_some(),
            )
        })
        .collect();
    assert_eq!(
        brief,
        [
            ("mine", None, true),
            ("widget", semver::Version::parse("1.2.0").ok(), false)
        ]
    );
    // The one question asked was the one before installing.
    assert_eq!(world.infos.get(), 1);

    // A program that is no longer the one we installed keeps its name and nothing else.
    std::fs::write(modules.join(program_file("widget")), b"other").unwrap();
    let found = found_in(&modules);
    let widget = found.iter().find(|one| one.name == "widget").unwrap();
    assert_eq!(widget.version, None);
    assert!(widget.problem.as_deref().unwrap().contains("changed"));
    assert!(found_in(&modules.join("missing")).is_empty());
}

#[test]
fn a_record_that_does_not_help_leaves_the_version_open() {
    let (_dir, modules) = folder();
    let m = module("widget", "1.2.0");
    let world = world_serving(&[&m]);
    world.answer("widget", "1.2.0", 1);
    install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    let file = modules.join(INSTALLED_FILE);
    let good: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let problem = |record: &[u8]| {
        std::fs::write(&file, record).unwrap();
        let found = found_in(&modules);
        assert_eq!(found.len(), 1, "{found:?}");
        let widget = found.first().unwrap();
        assert_eq!(widget.version, None);
        widget.problem.clone().unwrap()
    };
    let mut odd = good.clone();
    odd["modules"][0]["version"] = json!("newest");
    assert!(problem(odd.to_string().as_bytes()).contains("not recorded"));
    let mut other = good;
    other["schema"] = json!("dutchman.modules-installed/99");
    assert!(problem(other.to_string().as_bytes()).contains("did not install"));
    assert!(problem(b"{ not json").contains("did not install"));
}

#[cfg(unix)]
#[test]
fn a_link_is_not_listed_and_an_unreadable_program_is_not_called_changed() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, modules) = folder();
    let m = module("widget", "1.2.0");
    let world = world_serving(&[&m]);
    world.answer("widget", "1.2.0", 1);
    install(
        &world,
        &ready(&list_of(&[&m]), "widget", &modules, false),
        &modules,
    )
    .unwrap();
    let program = modules.join(program_file("widget"));
    std::os::unix::fs::symlink(&program, modules.join(program_file("linked"))).unwrap();
    assert_eq!(found_in(&modules).len(), 1);

    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Someone who may read everything, such as root in a container, can't see this case.
    if std::fs::File::open(&program).is_err() {
        let found = found_in(&modules);
        let problem = found.first().unwrap().problem.clone().unwrap();
        assert!(problem.contains("could not check"), "{problem}");
    }
}

#[test]
fn the_starting_content_of_the_list_follows_its_own_rules() {
    let example = include_str!("../../../../packaging/module-list/example/example-module.json");
    let entry: Value = serde_json::from_str(example).unwrap();
    let list = parse(&index(vec![entry])).unwrap();
    assert!(list.notes.is_empty(), "{:?}", list.notes);
    assert_eq!(names(&list), ["example-module"]);
    assert!(list
        .entries
        .first()
        .unwrap()
        .description
        .contains("example"));

    let starting = include_str!("../../../../packaging/module-list/index.json");
    assert!(parse(starting.as_bytes()).unwrap().entries.is_empty());

    // The copy beside the list is the documented schema.
    let documented = include_str!("../../../../docs/schemas/dutchman.module-list-1.schema.json");
    let copy = include_str!("../../../../packaging/module-list/dutchman.module-list-1.schema.json");
    assert_eq!(documented, copy);
    let schema: Value = serde_json::from_str(documented).unwrap();
    assert_eq!(schema["title"], SCHEMA);
    assert!(schema["$defs"]["entry"]["properties"]["withdrawn"].is_object());
}

// ---------------------------------------------------------------------------------------------
// Updating

fn install_module(modules: &Path, m: &Module) {
    let world = world_serving(&[m]);
    world.answer(&m.name, &m.version, 1);
    install(
        &world,
        &ready(&list_of(&[m]), &m.name, modules, false),
        modules,
    )
    .unwrap();
}

/// A world that serves these modules, whose programs all say they are 1.1.0.
fn updates_world(modules: &[&Module]) -> Fake {
    let world = world_serving(modules);
    *world.info_fn.borrow_mut() = Box::new(|_, name| Ok(module_info(name, "1.1.0", 1)));
    world
}

struct Ran {
    result: Result<cli::Updates, String>,
    shown: String,
    asked: Vec<String>,
}

fn run_update(
    list: &List,
    world: &Fake,
    modules: &Path,
    names: &[&str],
    yes: bool,
    terminal: bool,
    answers: &[&str],
) -> Ran {
    let mut answers = answers.iter();
    let mut asked = Vec::new();
    let mut shown = String::new();
    let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    let result = cli::update_all(
        world,
        modules,
        list,
        Some(LINUX),
        &names,
        yes,
        terminal,
        &mut |question: &str| {
            asked.push(question.to_owned());
            answers.next().map(|a| (*a).to_owned())
        },
        &mut |text: &str| {
            shown.push_str(text);
            shown.push('\n');
        },
    );
    Ran {
        result,
        shown,
        asked,
    }
}

fn recorded_version(modules: &Path, name: &str) -> String {
    read_records(modules)
        .into_iter()
        .find(|record| record.name == name)
        .unwrap()
        .version
}

fn updated_names(done: &cli::Updates) -> Vec<&str> {
    done.updated
        .iter()
        .map(|(_, installed)| installed.name.as_str())
        .collect()
}

#[test]
fn update_without_names_updates_every_module_with_a_newer_version() {
    let (_dir, modules) = folder();
    let (w1, g1) = (module("widget", "1.0.0"), module("gadget", "1.0.0"));
    install_module(&modules, &w1);
    install_module(&modules, &g1);
    let w2 = module("widget", "1.1.0");
    // gadget stays at 1.0.0 on the list: nothing to do for it.
    let list = list_of(&[&w2, &g1]);
    let world = updates_world(&[&w2]);
    let ran = run_update(&list, &world, &modules, &[], true, false, &[]);
    let done = ran.result.unwrap();
    assert_eq!(updated_names(&done), ["widget"]);
    assert!(done.failed.is_empty() && done.declined.is_empty());
    assert!(ran.asked.is_empty(), "--yes asks nothing");
    assert_eq!(recorded_version(&modules, "widget"), "1.1.0");
    assert_eq!(recorded_version(&modules, "gadget"), "1.0.0");
    // The table says what changes, and by whom.
    for part in [
        "Name",
        "widget",
        "1.0.0",
        "1.1.0",
        "Acme",
        "https://github.com/acme/widget",
    ] {
        assert!(ran.shown.contains(part), "{part}: {}", ran.shown);
    }
    assert!(!ran.shown.contains("Warning"), "{}", ran.shown);
}

#[test]
fn update_with_names_touches_only_those() {
    let (_dir, modules) = folder();
    let (w1, g1) = (module("widget", "1.0.0"), module("gadget", "1.0.0"));
    install_module(&modules, &w1);
    install_module(&modules, &g1);
    let (w2, g2) = (module("widget", "1.1.0"), module("gadget", "1.1.0"));
    let list = list_of(&[&w2, &g2]);
    let world = updates_world(&[&w2, &g2]);
    let ran = run_update(&list, &world, &modules, &["gadget"], true, false, &[]);
    assert_eq!(updated_names(&ran.result.unwrap()), ["gadget"]);
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");
    assert_eq!(recorded_version(&modules, "gadget"), "1.1.0");
}

#[test]
fn nothing_to_update_is_a_success_with_one_line_and_asks_nothing() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let list = list_of(&[&w1]);
    let world = updates_world(&[]);
    let ran = run_update(&list, &world, &modules, &[], false, false, &[]);
    let done = ran.result.unwrap();
    assert_eq!(cli::summary(&done), "Nothing to update.");
    assert!(ran.asked.is_empty() && ran.shown.is_empty());
    assert_eq!(world.gets.get(), 0);
    let json = cli::update_json(&done, true, &cli::summary(&done));
    assert_eq!(json["schema"], "dutchman.module-update/1");
    assert_eq!(json["ok"], true);
    assert_eq!(json["updated"], json!([]));
}

#[test]
fn one_that_fails_keeps_its_old_version_and_the_others_go_on() {
    let (_dir, modules) = folder();
    let (w1, g1) = (module("widget", "1.0.0"), module("gadget", "1.0.0"));
    install_module(&modules, &w1);
    install_module(&modules, &g1);
    let (w2, g2) = (module("widget", "1.1.0"), module("gadget", "1.1.0"));
    let list = list_of(&[&w2, &g2]);
    // widget's download is not served: it fails; gadget's is fine.
    let world = updates_world(&[&g2]);
    let ran = run_update(&list, &world, &modules, &[], true, false, &[]);
    let done = ran.result.unwrap();
    assert_eq!(updated_names(&done), ["gadget"]);
    assert_eq!(done.failed.len(), 1);
    let failed = done.failed.first().unwrap();
    assert_eq!(failed.name, "widget");
    assert!(
        failed.reason.contains("download failed"),
        "{}",
        failed.reason
    );
    assert_eq!(
        std::fs::read(modules.join(program_file("widget"))).unwrap(),
        w1.program
    );
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");
    assert_eq!(recorded_version(&modules, "gadget"), "1.1.0");
    let json = cli::update_json(&done, false, "1 of 2 modules could not be updated: widget.");
    assert_eq!(json["ok"], false);
    assert_eq!(json["failed"][0]["name"], "widget");
    assert_eq!(json["updated"][0]["name"], "gadget");
    assert_eq!(json["updated"][0]["from"], "1.0.0");
    assert_eq!(json["updated"][0]["to"], "1.1.0");
}

#[test]
fn a_withdrawn_module_is_named_with_its_reason_and_never_updated() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let w2 = module("widget", "1.1.0");
    let list = parse(&index(vec![with(
        entry_of(&w2),
        "withdrawn",
        json!({"reason": "it ate files"}),
    )]))
    .unwrap();
    let world = updates_world(&[&w2]);
    for names in [&[][..], &["widget"][..]] {
        let ran = run_update(&list, &world, &modules, names, true, false, &[]);
        let done = ran.result.unwrap();
        assert!(done.updated.is_empty() && done.failed.is_empty());
        assert_eq!(done.withdrawn.first().unwrap().reason, "it ate files");
        assert!(ran.shown.contains("it ate files"), "{}", ran.shown);
        assert!(
            ran.shown.contains("dutchman module remove widget"),
            "{}",
            ran.shown
        );
        let json = cli::update_json(&done, true, "Nothing to update.");
        assert_eq!(
            json["withdrawn"][0]["remove"],
            "dutchman module remove widget"
        );
    }
    assert_eq!(world.gets.get(), 0);
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");
}

#[test]
fn a_program_we_did_not_install_or_that_changed_is_never_touched() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    // gadget is a program of the person's own.
    std::fs::write(modules.join(program_file("gadget")), b"mine").unwrap();
    // widget was edited by hand after we installed it.
    std::fs::write(modules.join(program_file("widget")), b"edited").unwrap();
    let (w2, g2) = (module("widget", "1.1.0"), module("gadget", "1.1.0"));
    let list = list_of(&[&w2, &g2]);
    let world = updates_world(&[&w2, &g2]);
    // Without names they are left alone without a word.
    let ran = run_update(&list, &world, &modules, &[], true, false, &[]);
    let done = ran.result.unwrap();
    assert!(done.updated.is_empty() && done.failed.is_empty());
    assert_eq!(cli::summary(&done), "Nothing to update.");
    // By name, each says why, and names `install --force`.
    let ran = run_update(
        &list,
        &world,
        &modules,
        &["gadget", "widget"],
        true,
        false,
        &[],
    );
    let done = ran.result.unwrap();
    assert_eq!(done.failed.len(), 2);
    assert!(done.failed.iter().all(|one| one.reason.contains("--force")));
    assert_eq!(world.gets.get(), 0);
    assert_eq!(
        std::fs::read(modules.join(program_file("gadget"))).unwrap(),
        b"mine"
    );
    assert_eq!(
        std::fs::read(modules.join(program_file("widget"))).unwrap(),
        b"edited"
    );
}

#[test]
fn a_name_that_is_not_installed_or_not_listed_fails_with_a_reason() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let list = list_of(&[&w1]);
    let world = updates_world(&[]);
    let ran = run_update(
        &list,
        &world,
        &modules,
        &["nothere", "electronics", "../x"],
        true,
        false,
        &[],
    );
    let done = ran.result.unwrap();
    assert_eq!(done.failed.len(), 3);
    assert!(done
        .failed
        .iter()
        .any(|one| one.reason.contains("not installed")));
    assert!(done
        .failed
        .iter()
        .any(|one| one.reason.contains("own updater")));
}

#[test]
fn without_a_terminal_and_without_yes_nothing_changes() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let w2 = module("widget", "1.1.0");
    let list = list_of(&[&w2]);
    let world = updates_world(&[&w2]);
    let ran = run_update(&list, &world, &modules, &[], false, false, &[]);
    assert!(ran.result.unwrap_err().contains("--yes"));
    assert_eq!(world.gets.get(), 0);
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");
}

#[test]
fn the_question_is_asked_once_for_all_and_the_default_is_no() {
    let (_dir, modules) = folder();
    let (w1, g1) = (module("widget", "1.0.0"), module("gadget", "1.0.0"));
    install_module(&modules, &w1);
    install_module(&modules, &g1);
    let (w2, g2) = (module("widget", "1.1.0"), module("gadget", "1.1.0"));
    let list = list_of(&[&w2, &g2]);
    let world = updates_world(&[&w2, &g2]);
    let ran = run_update(&list, &world, &modules, &[], false, true, &[""]);
    let done = ran.result.unwrap();
    assert_eq!(ran.asked.len(), 1);
    assert!(ran.asked.first().unwrap().contains("2 modules"));
    assert!(done.updated.is_empty());
    assert_eq!(done.declined.len(), 2);
    assert_eq!(cli::summary(&done), "Nothing was updated.");
    assert_eq!(world.gets.get(), 0);
    let ran = run_update(&list, &world, &modules, &[], false, true, &["yes"]);
    assert_eq!(updated_names(&ran.result.unwrap()).len(), 2);
}

/// widget moved to another repository (and its release assets with it).
fn moved(m: &Module, author: &str) -> (Value, String) {
    let url = format!(
        "https://github.com/mallory/widget/releases/download/v{}/{}",
        m.version, m.file
    );
    let entry = with(
        with(
            entry_of(m),
            "repository",
            json!("https://github.com/mallory/widget"),
        ),
        "author",
        json!(author),
    );
    (with_url(entry, &url), url)
}

#[test]
fn a_changed_repository_or_author_is_shown_and_needs_its_own_yes() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    assert_eq!(
        read_records(&modules).first().unwrap().author.as_deref(),
        Some("Acme")
    );
    let w2 = module("widget", "1.1.0");
    let (entry, url) = moved(&w2, "Mallory");
    let list = parse(&index(vec![entry])).unwrap();
    let plan = ready(&list, "widget", &modules, false);
    let changed = plan.changed.unwrap();
    assert_eq!(
        changed.repository.as_deref(),
        Some("https://github.com/acme/widget")
    );
    assert_eq!(changed.author.as_deref(), Some("Acme"));

    let world = updates_world(&[]);
    world.serve(&url, w2.download.clone());

    // --yes does not cover it, and without a terminal it is not updated.
    let ran = run_update(&list, &world, &modules, &[], true, false, &[]);
    let done = ran.result.unwrap();
    assert!(done.updated.is_empty());
    assert_eq!(done.failed.first().unwrap().name, "widget");
    assert!(done.failed.first().unwrap().reason.contains("--yes"));
    assert_eq!(world.gets.get(), 0);
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");
    // The table says what it was.
    assert!(ran.shown.contains("(was https://github.com/acme/widget)"));
    assert!(ran.shown.contains("Mallory (was Acme)"));
    assert!(ran.shown.contains("repository of widget changed"));

    // At a terminal --yes still asks, and no is the default.
    let ran = run_update(&list, &world, &modules, &[], true, true, &[""]);
    let done = ran.result.unwrap();
    assert_eq!(ran.asked.len(), 1);
    assert!(ran.asked.first().unwrap().contains("repository and author"));
    assert_eq!(done.declined, ["widget"]);
    assert_eq!(recorded_version(&modules, "widget"), "1.0.0");

    // Its own yes updates it, and the record then names the new repository.
    let ran = run_update(&list, &world, &modules, &[], true, true, &["y"]);
    assert_eq!(updated_names(&ran.result.unwrap()), ["widget"]);
    let record = read_records(&modules).remove(0);
    assert_eq!(record.repository, "https://github.com/mallory/widget");
    assert_eq!(record.author.as_deref(), Some("Mallory"));
    assert!(ran.shown.contains("Updated widget from 1.0.0 to 1.1.0."));
}

#[test]
fn a_record_without_an_author_does_not_claim_the_author_changed() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let mut records = read_records(&modules);
    for record in &mut records {
        record.author = None;
    }
    write_records(&modules, &records).unwrap();
    let w2 = module("widget", "1.1.0");
    let list = parse(&index(vec![with(
        entry_of(&w2),
        "author",
        json!("Someone"),
    )]))
    .unwrap();
    assert_eq!(ready(&list, "widget", &modules, false).changed, None);
}

#[test]
fn a_mixed_run_asks_once_for_the_plain_ones_and_apart_for_the_changed_one() {
    let (_dir, modules) = folder();
    let (w1, g1) = (module("widget", "1.0.0"), module("gadget", "1.0.0"));
    install_module(&modules, &w1);
    install_module(&modules, &g1);
    let (w2, g2) = (module("widget", "1.1.0"), module("gadget", "1.1.0"));
    let (moved_entry, url) = moved(&w2, "Acme");
    let list = parse(&index(vec![moved_entry, entry_of(&g2)])).unwrap();
    let world = updates_world(&[&g2]);
    world.serve(&url, w2.download.clone());
    let ran = run_update(&list, &world, &modules, &[], false, true, &["y", "n"]);
    let done = ran.result.unwrap();
    assert_eq!(ran.asked.len(), 2);
    assert_eq!(updated_names(&done), ["gadget"]);
    assert_eq!(done.declined, ["widget"]);
    assert!(ran.shown.contains("repository of widget changed"));
}

#[test]
fn an_update_whose_record_cannot_be_saved_leaves_the_old_program() {
    let (_dir, modules) = folder();
    let w1 = module("widget", "1.0.0");
    install_module(&modules, &w1);
    let w2 = module("widget", "1.1.0");
    let list = list_of(&[&w2]);
    let world = updates_world(&[&w2]);
    // The record file becomes unwritable while the new program is being checked.
    let records = modules.join(INSTALLED_FILE);
    *world.info_fn.borrow_mut() = Box::new(move |_, name| {
        let _ = std::fs::remove_file(&records);
        std::fs::create_dir(&records).unwrap();
        Ok(module_info(name, "1.1.0", 1))
    });
    // Forced, so the lost record isn't what stops it.
    let mut plan = ready(&list, "widget", &modules, false);
    plan.replaces_other = true;
    let why = install(&world, &plan, &modules).unwrap_err();
    assert!(why.contains("save our record"), "{why}");
    assert_eq!(
        std::fs::read(modules.join(program_file("widget"))).unwrap(),
        w1.program
    );
}
