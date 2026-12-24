//! Where SolidCraft keeps the bodies it imported.
//!
//! SolidCraft stores an imported body even when its own check then refuses it, and later
//! openings take the stored body without that check. So its answer depends on what was opened
//! on the computer before. A conversion therefore gets a store of its own, empty at its start,
//! and the last look at the finished design one more ([`crate::SolidCraftEvaluator::first_opening`]).
//!
//! That one more opening computes every imported body again, which can take as long as the rest
//! of the conversion. It is only needed where SolidCraft refused a body: since the store starts
//! empty, the conversion itself sees the first answer for each of them ([`Shelf`]).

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

/// The store of this conversion, when the process that supervises it gave it one that `cli` can
/// see. A Flatpak can't ([`show_to_flatpak`]).
pub(crate) fn own(cli: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if crate::verify::flatpak_app_of(cli).is_some() {
        return None;
    }
    let _ = cli;
    let store = PathBuf::from(std::env::var_os(VARIABLE)?);
    store
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.starts_with(OWN))
        .then_some(store)
}

/// The files of bodies that SolidCraft took without an error when it first saw them, for each
/// conversion's own store.
static TAKEN: Mutex<BTreeMap<PathBuf, BTreeSet<OsString>>> = Mutex::new(BTreeMap::new());

/// The folder in a conversion's own store that holds the views of its runs, so that they go
/// with it when the conversion is stopped.
const RUNS: &str = "runs";

/// The stored bodies in `store`, or `None` when it holds anything else: then its files don't
/// say which bodies SolidCraft has seen.
fn files(store: &Path) -> Option<BTreeSet<OsString>> {
    std::fs::read_dir(store)
        .ok()?
        .filter(|entry| !entry.as_ref().is_ok_and(|entry| entry.file_name() == RUNS))
        .map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let body = Path::new(&name)
                .extension()
                .is_some_and(|extension| extension == "step-import");
            (body && entry.file_type().ok()?.is_file()).then_some(name)
        })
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
    // An empty store says that nothing was imported yet, or that this SolidCraft keeps its
    // bodies elsewhere, as an old version does.
    !files.is_empty()
        && TAKEN
            .lock()
            .is_ok_and(|taken| taken.get(store).is_some_and(|taken| files.is_subset(taken)))
}

/// One run's view of a conversion's own store. What the run adds to it is its own first look at
/// those bodies, also when other runs work beside it.
#[derive(Debug)]
pub(crate) struct Shelf {
    store: PathBuf,
    /// Removed with the run, or with the store when the conversion is stopped.
    view: tempfile::TempDir,
    before: BTreeSet<OsString>,
}

impl Shelf {
    pub(crate) fn new(store: PathBuf) -> std::io::Result<Self> {
        let runs = store.join(RUNS);
        std::fs::create_dir_all(&runs)?;
        let view = tempfile::tempdir_in(runs)?;
        // A body that can't be shown is only computed once more.
        for name in files(&store).unwrap_or_default() {
            let _ = share(&store.join(&name), &view.path().join(&name));
        }
        let before = files(view.path()).unwrap_or_default();
        Ok(Self {
            store,
            view,
            before,
        })
    }

    pub(crate) fn folder(&self) -> &Path {
        self.view.path()
    }

    /// Keeps the bodies of a run that ended with `answers`. One that ended without any may have
    /// left a body unfinished, so nothing of it is kept. A body that SolidCraft refused is kept
    /// as the build has always found it, but not as taken.
    pub(crate) fn answered(self, answers: &[Value]) {
        let Some(after) = files(self.view.path()) else {
            return;
        };
        let new: BTreeSet<OsString> = after.difference(&self.before).cloned().collect();
        if new.is_empty() {
            return;
        }
        if imports_taken(answers).is_some_and(|imports| new.len() <= imports) {
            if let Ok(mut taken) = TAKEN.lock() {
                taken
                    .entry(self.store.clone())
                    .or_default()
                    .extend(new.iter().cloned());
            }
        }
        for name in &new {
            let _ = share(&self.view.path().join(name), &self.store.join(name));
        }
    }
}

/// Gives the finished file `from` the second name `to`, or copies it where the file system has no
/// second names. A file of that name stays. SolidCraft writes a stored body only once.
fn share(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() || std::fs::hard_link(from, to).is_ok() || to.exists() {
        return Ok(());
    }
    let mut copy = tempfile::NamedTempFile::new_in(from.parent().unwrap_or(from))?;
    std::io::copy(&mut std::fs::File::open(from)?, &mut copy)?;
    copy.persist_noclobber(to)
        .map(drop)
        .map_err(|err| err.error)
}

/// How many imports `answers` show as rebuilt, when no step failed and one answer shows the
/// design to its end with a body. `None` otherwise, and when an import is suppressed, since that
/// hides its error. Other steps may be suppressed: they import nothing.
fn imports_taken(answers: &[Value]) -> Option<usize> {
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
    let list = |answer: &Value, key: &str| -> Vec<Value> {
        answer
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    if answers.iter().any(|answer| {
        refused(answer)
            || list(answer, "timeline").iter().any(refused)
            || list(answer, "bodies").iter().any(refused)
    }) {
        return None;
    }
    answers.iter().find_map(|answer| {
        let rows = list(answer, "timeline");
        let imports: Vec<&Value> = rows
            .iter()
            .filter(|row| row.get("type").and_then(Value::as_str) == Some("BaseFeature"))
            .collect();
        let shown = !list(answer, "bodies").is_empty()
            && !rows.iter().any(|row| set(row, "rolled_back"))
            && !imports.iter().any(|row| set(row, "suppressed"));
        shown.then_some(imports.len())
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
        json!({
            "bodies": [{"name": "Body"}],
            "timeline": [{"name": "Body", "type": "BaseFeature", "error": error}],
        })
    }

    /// A conversion's own store, and a run with its copy of it.
    struct Conversion(tempfile::TempDir);

    impl Conversion {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join("store")).unwrap();
            Self(dir)
        }

        fn store(&self) -> PathBuf {
            self.0.path().join("store")
        }

        fn run(&self) -> Shelf {
            Shelf::new(self.store()).unwrap()
        }

        fn all_taken(&self) -> bool {
            all_taken(&self.store(), DESIGN)
        }
    }

    fn import(run: &Shelf, body: &str) {
        std::fs::write(run.folder().join(format!("{body}.step-import")), "stored").unwrap();
    }

    #[test]
    fn only_bodies_whose_first_answer_was_seen_count_as_taken() {
        let conversion = Conversion::new();
        // Nothing stored yet: this SolidCraft may keep its bodies elsewhere.
        assert!(!conversion.all_taken());
        assert!(all_taken(
            &conversion.store(),
            b"a design without imported bodies"
        ));

        let run = conversion.run();
        import(&run, "a");
        run.answered(&[answer(Value::Null)]);
        assert!(conversion.all_taken());
        // The next run finds that body, stores another one, and SolidCraft refuses it.
        let run = conversion.run();
        assert!(run.folder().join("a.step-import").exists());
        import(&run, "b");
        run.answered(&[answer(json!("refused"))]);
        assert!(!conversion.all_taken());
        // Later it takes the body from the store, which says nothing of the first time.
        let run = conversion.run();
        assert!(run.folder().join("b.step-import").exists());
        run.answered(&[answer(Value::Null)]);
        assert!(!conversion.all_taken());
    }

    #[test]
    fn runs_beside_each_other_each_answer_for_their_own_bodies() {
        let conversion = Conversion::new();
        let (taken, refused) = (conversion.run(), conversion.run());
        import(&taken, "a");
        import(&refused, "b");
        taken.answered(&[answer(Value::Null)]);
        assert!(conversion.all_taken());
        refused.answered(&[answer(json!("refused"))]);
        assert!(!conversion.all_taken());
    }

    #[test]
    fn a_run_without_an_answer_leaves_nothing_in_the_store() {
        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        drop(run);
        assert!(!conversion.run().folder().join("a.step-import").exists());
    }

    #[test]
    fn more_new_bodies_than_shown_imports_or_other_files_stay_unknown() {
        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        import(&run, "b");
        run.answered(&[answer(Value::Null)]);
        assert!(!conversion.all_taken());

        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        run.answered(&[answer(Value::Null)]);
        assert!(conversion.all_taken());
        std::fs::create_dir(conversion.store().join("folder")).unwrap();
        assert!(!conversion.all_taken());
    }

    #[test]
    fn an_import_counts_only_where_every_error_would_show() {
        let row = |kind: &str, key: &str| json!({"name": "Step", "type": kind, key: true});
        let with = |row: Value| {
            let mut answer = answer(Value::Null);
            answer["timeline"].as_array_mut().unwrap().push(row);
            answer
        };
        assert_eq!(imports_taken(&[answer(Value::Null)]), Some(1));
        // The original beside its suppressed history steps.
        let original = with(row("Extrude", "suppressed"));
        assert_eq!(imports_taken(&[original]), Some(1));
        // One result of a script shows the whole design, another one a part of it.
        let rolled = with(row("Extrude", "rolled_back"));
        assert_eq!(
            imports_taken(&[answer(Value::Null), rolled.clone()]),
            Some(1)
        );
        let mut empty = answer(Value::Null);
        empty["bodies"] = json!([]);
        let mut unmeasured = answer(Value::Null);
        unmeasured["bodies"][0]["error"] = json!("no volume");
        for hidden in [
            rolled,
            with(row("BaseFeature", "suppressed")),
            empty,
            unmeasured,
            answer(json!("refused")),
            json!({"evaluation_failed": "exited with 1"}),
            json!({"edges": []}),
        ] {
            assert_eq!(
                imports_taken(std::slice::from_ref(&hidden)),
                None,
                "{hidden}"
            );
        }
        assert_eq!(
            imports_taken(&[answer(Value::Null), json!({"ok": false})]),
            None
        );
        assert_eq!(imports_taken(&[]), None);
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
