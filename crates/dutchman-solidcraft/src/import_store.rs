//! Where SolidCraft keeps the bodies it imported.
//!
//! SolidCraft stores an imported body even when its own check then refuses it, and later
//! openings take the stored body without that check. So its answer depends on what was opened
//! on the computer before. A conversion therefore gets a store of its own, empty at its start,
//! and the last look at the finished design one more ([`crate::SolidCraftEvaluator::first_opening`]).
//!
//! That one more opening computes every imported body again, which can take as long as the rest
//! of the conversion. It is only needed where SolidCraft refused a body: since the store starts
//! empty, the conversion itself sees the first answer for each of them ([`Watch`]).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde_json::Value;

/// The variable that names the folder of the store.
pub(crate) const VARIABLE: &str = "SOLIDCRAFT_IMPORT_CACHE_DIR";
/// How the name of a conversion's own store starts.
const OWN: &str = "dutchman-imports-";

/// The store of this conversion, when the process that supervises it gave it one.
pub(crate) fn own() -> Option<PathBuf> {
    let store = PathBuf::from(std::env::var_os(VARIABLE)?);
    store
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.starts_with(OWN))
        .then_some(store)
}

/// What is known of one store.
#[derive(Debug, Default)]
struct Account {
    /// The files of bodies that SolidCraft took without an error when it stored them.
    taken: BTreeSet<OsString>,
    /// How many runs have started, and how many of them have not ended.
    started: u64,
    running: u64,
}

static ACCOUNTS: Mutex<BTreeMap<PathBuf, Account>> = Mutex::new(BTreeMap::new());

fn files(store: &Path) -> Option<BTreeSet<OsString>> {
    std::fs::read_dir(store)
        .ok()?
        .map(|entry| entry.map(|entry| entry.file_name()).ok())
        .collect()
}

/// Whether SolidCraft took every body in `store` without an error when it first saw it, so that
/// opening `design` with this store says what a first opening would.
pub(crate) fn all_taken(store: &Path, design: &[u8]) -> bool {
    // The names of an archive's files are not compressed, so an imported body shows here.
    const BLOBS: &[u8] = b"blobs/";
    if !design.windows(BLOBS.len()).any(|part| part == BLOBS) {
        return true;
    }
    let Some(files) = files(store) else {
        return false;
    };
    // An empty store says that nothing was imported yet, or that SolidCraft keeps its bodies
    // elsewhere, as an old version or a Flatpak does.
    !files.is_empty()
        && ACCOUNTS.lock().is_ok_and(|accounts| {
            accounts
                .get(store)
                .is_some_and(|account| files.is_subset(&account.taken))
        })
}

/// Watches one run of SolidCraft with a conversion's own store. A run that ends without an
/// answer, or beside another one, leaves its bodies unknown.
#[derive(Debug)]
pub(crate) struct Watch {
    store: PathBuf,
    before: BTreeSet<OsString>,
    /// Which run this is, when no other one was running at its start.
    alone: Option<u64>,
}

impl Watch {
    pub(crate) fn start(store: PathBuf) -> Option<Self> {
        let mut accounts = ACCOUNTS.lock().ok()?;
        let before = files(&store)?;
        let account = accounts.entry(store.clone()).or_default();
        account.started = account.started.saturating_add(1);
        let alone = (account.running == 0).then_some(account.started);
        account.running = account.running.saturating_add(1);
        Some(Self {
            store,
            before,
            alone,
        })
    }

    /// Takes the answers of the run that has just ended.
    pub(crate) fn answered(self, answers: &[Value]) {
        if !clean(answers) {
            return;
        }
        let (Some(after), Ok(mut accounts)) = (files(&self.store), ACCOUNTS.lock()) else {
            return;
        };
        if let Some(account) = accounts.get_mut(&self.store) {
            if self.alone == Some(account.started) {
                account
                    .taken
                    .extend(after.difference(&self.before).cloned());
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Ok(mut accounts) = ACCOUNTS.lock() {
            if let Some(account) = accounts.get_mut(&self.store) {
                account.running = account.running.saturating_sub(1);
            }
        }
    }
}

/// Whether `answers` show the whole design with every step rebuilt and at least one body. A
/// step that is rolled back or suppressed can hide its error.
fn clean(answers: &[Value]) -> bool {
    let rows = |answer: &Value| -> Option<Vec<Value>> {
        Some(answer.get("timeline")?.as_array()?.clone())
    };
    let set = |value: &Value, key: &str| {
        value
            .get(key)
            .is_some_and(|value| !value.is_null() && *value != Value::Bool(false))
    };
    let refused = |value: &Value| {
        set(value, "error")
            || set(value, "evaluation_failed")
            || value.get("ok") == Some(&Value::Bool(false))
    };
    let whole = |answer: &Value| {
        rows(answer).is_some_and(|rows| {
            !rows.is_empty()
                && !rows
                    .iter()
                    .any(|row| set(row, "rolled_back") || set(row, "suppressed"))
        }) && answer
            .get("bodies")
            .and_then(Value::as_array)
            .is_some_and(|bodies| !bodies.is_empty() && !bodies.iter().any(refused))
    };
    answers.iter().any(whole)
        && !answers.iter().any(|answer| {
            refused(answer) || rows(answer).is_some_and(|rows| rows.iter().any(refused))
        })
}

/// The store of one conversion, removed with it. The process that supervises the conversion
/// owns it, so it also goes when the conversion crashes or is stopped.
#[derive(Debug)]
pub struct ConversionImports(tempfile::TempDir);

impl ConversionImports {
    pub fn new() -> std::io::Result<Self> {
        tempfile::Builder::new().prefix(OWN).tempdir().map(Self)
    }

    /// Every SolidCraft that `converter` starts uses this store.
    pub fn pass_on(&self, converter: &mut Command) {
        converter.env(VARIABLE, self.0.path());
    }
}

#[cfg(target_os = "linux")]
impl Drop for ConversionImports {
    fn drop(&mut self) {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        for folder in in_flatpaks(Path::new(&home), self.0.path()) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// A Flatpak doesn't see the temporary folder, so its store of the same name lies in its own
/// cache.
#[cfg(target_os = "linux")]
fn in_flatpak(home: &Path, id: &std::ffi::OsStr, store: &Path) -> Option<PathBuf> {
    let app = home.join(".var/app").join(id);
    Some(app.join("cache/dutchman").join(store.file_name()?))
}

/// The folders that `store` has in the caches of the Flatpaks.
#[cfg(target_os = "linux")]
fn in_flatpaks(home: &Path, store: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join(".var/app"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|app| in_flatpak(home, &app.file_name(), store))
        .filter(|folder| folder.is_dir())
        .collect()
}

/// Gives the Flatpak SolidCraft of the launcher `cli` a store that it can see, when the
/// conversion has one and `command` names no other.
#[cfg(target_os = "linux")]
pub(crate) fn show_to_flatpak(cli: &Path, command: &mut Command) -> std::io::Result<()> {
    let Some(id) = crate::verify::flatpak_app_of(cli) else {
        return Ok(());
    };
    if command.get_envs().any(|(name, _)| name == VARIABLE) {
        return Ok(());
    }
    let folder = std::env::var_os(VARIABLE)
        .zip(std::env::var_os("HOME"))
        .and_then(|(store, home)| in_flatpak(Path::new(&home), id.as_ref(), Path::new(&store)));
    if let Some(folder) = folder {
        std::fs::create_dir_all(&folder)?;
        command.env(VARIABLE, folder);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    const DESIGN: &[u8] = b"blobs/body.step";

    fn answer(error: Value) -> Value {
        json!({"bodies": [{"name": "Body"}], "timeline": [{"name": "Body", "error": error}]})
    }

    #[test]
    fn only_bodies_whose_first_answer_was_seen_count_as_taken() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().to_path_buf();
        let body = |name: &str| std::fs::write(store.join(name), "stored").unwrap();
        let watch = || Watch::start(store.clone()).unwrap();
        // Nothing stored yet: SolidCraft may keep its bodies elsewhere.
        assert!(!all_taken(&store, DESIGN));
        assert!(all_taken(&store, b"a design without imported bodies"));

        let run = watch();
        body("a");
        run.answered(&[answer(Value::Null)]);
        assert!(all_taken(&store, DESIGN));
        // The next run stores a body and SolidCraft refuses it.
        let run = watch();
        body("b");
        run.answered(&[answer(json!("refused"))]);
        assert!(!all_taken(&store, DESIGN));
        // Later it takes the body from the store, which says nothing of the first time.
        watch().answered(&[answer(Value::Null)]);
        assert!(!all_taken(&store, DESIGN));
    }

    #[test]
    fn a_run_without_an_answer_or_beside_another_leaves_its_bodies_unknown() {
        for beside in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let store = dir.path().to_path_buf();
            let run = Watch::start(store.clone()).unwrap();
            let other = beside.then(|| Watch::start(store.clone()).unwrap());
            std::fs::write(store.join("body"), "stored").unwrap();
            if beside {
                run.answered(&[answer(Value::Null)]);
                other.unwrap().answered(&[answer(Value::Null)]);
            } else {
                drop(run);
            }
            assert!(!all_taken(&store, DESIGN), "{beside}");
        }
    }

    #[test]
    fn an_answer_is_clean_only_when_it_shows_every_step_rebuilt() {
        assert!(clean(&[answer(Value::Null)]));
        // One result of a script shows the whole design, another one a part of it.
        let mut rolled = answer(Value::Null);
        rolled["timeline"][0]["rolled_back"] = json!(true);
        assert!(clean(&[answer(Value::Null), rolled.clone()]));
        let mut suppressed = answer(Value::Null);
        suppressed["timeline"][0]["suppressed"] = json!(true);
        let mut empty = answer(Value::Null);
        empty["bodies"] = json!([]);
        let mut unmeasured = answer(Value::Null);
        unmeasured["bodies"][0]["error"] = json!("no volume");
        for hidden in [
            rolled,
            suppressed,
            empty,
            unmeasured,
            answer(json!("refused")),
            json!({"evaluation_failed": "exited with 1"}),
            json!({"edges": []}),
        ] {
            assert!(!clean(std::slice::from_ref(&hidden)), "{hidden}");
        }
        assert!(!clean(&[answer(Value::Null), json!({"ok": false})]));
        assert!(!clean(&[]));
    }

    #[test]
    fn a_conversion_has_an_empty_store_of_its_own_that_goes_with_it() {
        let folders = [(); 2].map(|()| {
            let imports = ConversionImports::new().unwrap();
            let mut converter = dutchman_core::background_command("dutchman");
            imports.pass_on(&mut converter);
            let (name, folder) = converter.get_envs().next().unwrap();
            assert_eq!(name, VARIABLE);
            let folder = std::path::PathBuf::from(folder.unwrap());
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
            std::fs::write(folder.join("body"), "stored").unwrap();
            folder
        });
        assert_ne!(folders[0], folders[1]);
        assert!(folders.iter().all(|folder| !folder.exists()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_flatpak_has_the_store_in_its_own_cache() {
        let home = tempfile::tempdir().unwrap();
        let store = Path::new("/tmp/dutchman-imports-a");
        assert_eq!(in_flatpaks(home.path(), store), Vec::<PathBuf>::new());
        let own = in_flatpak(home.path(), "org.example.SolidCraft".as_ref(), store).unwrap();
        assert!(own.ends_with("org.example.SolidCraft/cache/dutchman/dutchman-imports-a"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(home.path().join(".var/app/org.example.Other/cache")).unwrap();
        assert_eq!(in_flatpaks(home.path(), store), [own]);
    }
}
