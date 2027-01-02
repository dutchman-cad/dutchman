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
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The variable that names the folder of the store.
pub(crate) const VARIABLE: &str = "SOLIDCRAFT_IMPORT_CACHE_DIR";
/// How the name of a conversion's own store starts.
const OWN: &str = "dutchman-imports-";

/// The store of this conversion, when the process that supervises it gave it one that `cli` can
/// see. A Flatpak can't ([`show_to_flatpak`]). A writer without one makes its own
/// ([`WriteImports`]).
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

/// What SolidCraft said of the stored bodies when it first saw them, by their files.
#[derive(Debug, Default)]
struct Verdicts {
    taken: BTreeSet<OsString>,
    /// Two runs beside each other can both be the first to see a body.
    refused: BTreeSet<OsString>,
}

/// The verdicts on the bodies in each conversion's own store.
static VERDICTS: Mutex<BTreeMap<PathBuf, Verdicts>> = Mutex::new(BTreeMap::new());

/// The folder in a conversion's own store that holds the views of its runs, so that they go
/// with it when the conversion is stopped.
const RUNS: &str = "runs";
/// Where SolidCraft 0.70 and newer keep copies of whole designs they opened without an error.
/// A run starts without them, so they answer for nothing here, but for one that asks for more
/// about the design the last run opened ([`Opened`]).
const OPENED: &str = "opened-designs";
/// The first SolidCraft that keeps them.
pub(crate) const KEEPS_OPENINGS: crate::SolidCraftVersion = crate::SolidCraftVersion::V0_70_0;

/// The stored bodies in `store`, or `None` when it holds anything else: then its files don't
/// say which bodies SolidCraft has seen.
fn files(store: &Path) -> Option<BTreeSet<OsString>> {
    std::fs::read_dir(store)
        .ok()?
        .filter(|entry| {
            !entry
                .as_ref()
                .is_ok_and(|entry| [RUNS, OPENED].iter().any(|own| entry.file_name() == **own))
        })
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

/// Whether the written design may hold a body that SolidCraft imports. The names of an
/// archive's files are not compressed, so a design with such a body always says so here.
pub(crate) fn may_import(design: &[u8]) -> bool {
    const BLOBS: &[u8] = b"blobs/";
    design.windows(BLOBS.len()).any(|part| part == BLOBS)
}

/// Whether SolidCraft took every body in `store` without an error when it first saw it, so that
/// opening `design` with this store says what a first opening would.
pub(crate) fn all_taken(store: &Path, design: &[u8]) -> bool {
    if !may_import(design) {
        return true;
    }
    let Some(files) = files(store) else {
        return false;
    };
    // An empty store says that nothing was imported yet, or that this SolidCraft keeps its
    // bodies elsewhere, as an old version does.
    !files.is_empty()
        && VERDICTS.lock().is_ok_and(|verdicts| {
            verdicts.get(store).is_some_and(|verdicts| {
                files.is_subset(&verdicts.taken) && files.is_disjoint(&verdicts.refused)
            })
        })
}

/// Whether SolidCraft refused a body when this conversion first showed it one. A later opening
/// with `store` says nothing of it.
pub(crate) fn saw_refusal(store: &Path) -> bool {
    VERDICTS.lock().is_ok_and(|verdicts| {
        verdicts
            .get(store)
            .is_some_and(|verdicts| !verdicts.refused.is_empty())
    })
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
            let _ = share(&store.join(&name), &view.path().join(&name), view.path());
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

    /// A folder to stage a run in. It goes with the store when the conversion is stopped.
    pub(crate) fn scratch(&self) -> std::io::Result<tempfile::TempDir> {
        tempfile::tempdir_in(self.store.join(RUNS))
    }

    /// Keeps the bodies of a run that ended with `answers`. One that ended without any may have
    /// left a body unfinished, so nothing of it is kept. A body that SolidCraft refused is kept
    /// as the build has always found it, but not as taken. Where the answers don't show whether
    /// it was refused, it isn't kept either, so the next run is the first to see it.
    pub(crate) fn answered(self, answers: &[Value]) {
        let Some(after) = files(self.view.path()) else {
            return;
        };
        let new: BTreeSet<OsString> = after.difference(&self.before).cloned().collect();
        let ended = !answers
            .iter()
            .any(|answer| set(answer, "evaluation_failed"));
        if new.is_empty() || !ended {
            return;
        }
        let failed = answers.iter().any(shows_failure);
        let shown = imports_shown(answers);
        if !failed && shown.is_none() {
            return;
        }
        if failed || shown.is_some_and(|imports| new.len() <= imports) {
            if let Ok(mut verdicts) = VERDICTS.lock() {
                let verdicts = verdicts.entry(self.store.clone()).or_default();
                if failed {
                    verdicts.refused.extend(new.iter().cloned());
                } else {
                    verdicts.taken.extend(new.iter().cloned());
                }
            }
        }
        for name in &new {
            let (from, to) = (self.view.path().join(name), self.store.join(name));
            let _ = share(&from, &to, self.view.path());
        }
    }
}

/// A design as SolidCraft kept it when a run opened it, for the next run on the same bytes.
/// Only a run that asks for it gets it ([`crate::SolidCraftEvaluator::run_more`]): every other
/// one computes the steps itself.
#[derive(Debug)]
pub(crate) struct Opened {
    design: [u8; 32],
    /// The folder the design was staged in ([`Shelf::scratch`]). SolidCraft finds its copy by the
    /// path of the design as well as by its bytes, so the next run opens the same file.
    scratch: tempfile::TempDir,
}

impl Opened {
    /// Keeps what the run with the view `shelf` opened from `scratch`. `None` where this
    /// SolidCraft keeps no such copies.
    pub(crate) fn of(design: &[u8], shelf: &Shelf, scratch: tempfile::TempDir) -> Option<Self> {
        let from = shelf.folder().join(OPENED);
        if !from.is_dir() {
            return None;
        }
        std::fs::rename(from, scratch.path().join(OPENED)).ok()?;
        Some(Self {
            design: Sha256::digest(design).into(),
            scratch,
        })
    }

    /// Gives the copy to the run with the view `shelf`, when that run is on the same bytes, and
    /// returns the folder with the staged design. A run that doesn't get it opens the design
    /// itself.
    pub(crate) fn show(self, design: &[u8], shelf: &Shelf) -> Option<tempfile::TempDir> {
        let hash: [u8; 32] = Sha256::digest(design).into();
        if self.design != hash {
            return None;
        }
        let to = shelf.folder().join(OPENED);
        std::fs::rename(self.scratch.path().join(OPENED), to).ok()?;
        Some(self.scratch)
    }
}

/// Gives the finished file `from` the second name `to`, or copies it where the file system has no
/// second names. A file of that name stays. SolidCraft writes a stored body only once.
/// `view` is the folder that no other run looks into.
fn share(from: &Path, to: &Path, view: &Path) -> std::io::Result<()> {
    if to.exists() || std::fs::hard_link(from, to).is_ok() || to.exists() {
        return Ok(());
    }
    let mut copy = tempfile::NamedTempFile::new_in(view)?;
    std::io::copy(&mut std::fs::File::open(from)?, &mut copy)?;
    copy.persist_noclobber(to)
        .map(drop)
        .map_err(|err| err.error)
}

/// Whether `value` holds more than nothing under `key`.
fn set(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .is_some_and(|value| !value.is_null() && *value != Value::Bool(false))
}

fn list<'a>(answer: &'a Value, key: &str) -> &'a [Value] {
    answer
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The type SolidCraft gives a step that imports bodies.
const IMPORT: &str = "BaseFeature";

/// Whether `answer` names an error of its own or of an import, which is where a refused body
/// shows. Another step that fails says nothing of the bodies: the build tries many that do. A
/// body that can't be measured was taken: SolidCraft stores it without its measures and gives the
/// same error again when it opens the stored one. A solid that the kernel refused within an import
/// that went through is only in the list of what the imports noted. One that can't be read stands
/// there too, but the stored import says the same of it.
fn shows_failure(answer: &Value) -> bool {
    let failed =
        |value: &Value| set(value, "error") || value.get("ok") == Some(&Value::Bool(false));
    let other = |row: &Value| {
        let kind = row.get("type").and_then(Value::as_str);
        kind.is_some_and(|kind| kind != IMPORT)
    };
    let refused = |defect: &Value| defect.get("kind").and_then(Value::as_str) == Some("refused");
    failed(answer)
        || list(answer, "defects").iter().any(refused)
        || list(answer, "timeline")
            .iter()
            .any(|row| failed(row) && !other(row))
}

/// How many imports the first answer shows that has a body and every import. A suppressed one
/// isn't computed, and one behind the timeline's marker would not show its error.
fn imports_shown(answers: &[Value]) -> Option<usize> {
    let computed = |row: &&Value| {
        row.get("type").and_then(Value::as_str) == Some(IMPORT) && !set(row, "suppressed")
    };
    answers.iter().find_map(|answer| {
        let imports: Vec<&Value> = list(answer, "timeline").iter().filter(computed).collect();
        let whole = !list(answer, "bodies").is_empty()
            && !imports.iter().any(|row| set(row, "rolled_back"));
        whole.then_some(imports.len())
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

/// The store of the design that a writer writes. It is made with the first SolidCraft that needs
/// it, unless the process that supervises the conversion gave one, and removed with the last
/// copy of the writer.
#[derive(Clone, Debug, Default)]
pub(crate) struct WriteImports(Arc<OnceLock<Option<ConversionImports>>>);

impl WriteImports {
    /// `None` where `cli` could not see the store, or none can be made.
    pub(crate) fn store(&self, cli: &Path) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        if crate::verify::flatpak_app_of(cli).is_some() {
            return None;
        }
        own(cli).or_else(|| {
            let made = self.0.get_or_init(|| ConversionImports::new().ok());
            made.as_ref().map(|imports| imports.0.path().to_owned())
        })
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
        assert!(conversion.all_taken() && !saw_refusal(&conversion.store()));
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
        assert!(!conversion.all_taken() && saw_refusal(&conversion.store()));
    }

    #[test]
    fn a_written_design_has_a_store_that_goes_with_its_writer() {
        let (one, other) = (WriteImports::default(), WriteImports::default());
        let cli = Path::new("solidcraft-cli");
        let store = one.store(cli).unwrap();
        assert!(store.is_dir());
        assert_eq!(one.clone().store(cli).unwrap(), store);
        // A process with a store from its supervisor uses that one for each design.
        let given = own(cli).is_some();
        assert_eq!(other.store(cli).unwrap() == store, given);
        drop(one);
        assert_eq!(store.is_dir(), given);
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

    /// The import of three solids went through without one of them.
    #[test]
    fn a_solid_the_kernel_refused_within_an_import_counts_as_a_failure() {
        let without = |kind: &str| {
            json!({
                "timeline": [{"name": "Body", "type": "BaseFeature"}],
                "bodies": [{"name": "A"}, {"name": "B"}],
                "defects": [{"component": 1, "kind": kind, "detail": "solid 'C': not imported: why"}],
            })
        };
        assert!(shows_failure(&without("refused")));
        // The stored import has the same bodies and says the same of these.
        for kind in ["not_imported", "repaired", "imported_as_surfaces"] {
            assert!(!shows_failure(&without(kind)), "{kind}");
        }
    }

    #[test]
    fn a_body_that_one_of_two_first_looks_refused_is_not_taken() {
        for refused_first in [false, true] {
            let conversion = Conversion::new();
            let (one, other) = (conversion.run(), conversion.run());
            import(&one, "a");
            import(&other, "a");
            let mut answers = [answer(Value::Null), answer(json!("refused"))];
            if refused_first {
                answers.reverse();
            }
            let [first, second] = answers;
            one.answered(&[first]);
            other.answered(&[second]);
            assert!(!conversion.all_taken(), "{refused_first}");
        }
    }

    #[test]
    fn a_run_without_an_answer_leaves_nothing_in_the_store() {
        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        drop(run);
        let run = conversion.run();
        import(&run, "a");
        run.answered(&[json!({"evaluation_failed": "exited with 1"})]);
        assert!(!conversion.run().folder().join("a.step-import").exists());
    }

    #[test]
    fn a_body_whose_first_answer_says_nothing_of_it_is_seen_anew() {
        let mut hidden = answer(Value::Null);
        hidden["bodies"] = json!([]);
        let mut behind = answer(Value::Null);
        behind["timeline"][0]["rolled_back"] = json!(true);
        for silent in [hidden, behind, json!({"edges": []})] {
            let conversion = Conversion::new();
            let run = conversion.run();
            import(&run, "a");
            run.answered(&[answer(Value::Null)]);
            let run = conversion.run();
            import(&run, "b");
            run.answered(std::slice::from_ref(&silent));
            // It does not make the other bodies unknown, and the next run computes it.
            assert!(conversion.all_taken(), "{silent}");
            let run = conversion.run();
            assert!(run.folder().join("a.step-import").exists());
            assert!(!run.folder().join("b.step-import").exists());
            import(&run, "b");
            run.answered(&[answer(json!("refused"))]);
            assert!(!conversion.all_taken() && saw_refusal(&conversion.store()));
        }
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
        std::fs::create_dir(run.folder().join(OPENED)).unwrap();
        run.answered(&[answer(Value::Null)]);
        assert!(conversion.all_taken());
        assert!(!conversion.run().folder().join(OPENED).exists());
        std::fs::create_dir(conversion.store().join(OPENED)).unwrap();
        assert!(conversion.all_taken());
        std::fs::create_dir(conversion.store().join("folder")).unwrap();
        assert!(!conversion.all_taken());
    }

    #[test]
    fn an_import_counts_only_where_its_error_would_show() {
        let with = |kind: &str, key: &str| {
            let mut answer = answer(Value::Null);
            let row = json!({"name": "Step", "type": kind, key: true});
            answer["timeline"].as_array_mut().unwrap().push(row);
            answer
        };
        assert_eq!(imports_shown(&[answer(Value::Null)]), Some(1));
        // The original beside its suppressed history, and a history beside its suppressed original.
        assert_eq!(imports_shown(&[with("Extrude", "suppressed")]), Some(1));
        assert_eq!(imports_shown(&[with("BaseFeature", "suppressed")]), Some(1));
        // Only an import behind the marker hides an error of an import.
        assert_eq!(imports_shown(&[with("Extrude", "rolled_back")]), Some(1));
        // One result of a script shows every import, another one a part of them.
        let rolled = with("BaseFeature", "rolled_back");
        assert_eq!(
            imports_shown(&[rolled.clone(), answer(Value::Null)]),
            Some(1)
        );
        let mut empty = answer(Value::Null);
        empty["bodies"] = json!([]);
        for part in [rolled, empty, json!({"edges": []})] {
            assert_eq!(imports_shown(&[part]), None);
        }
        assert_eq!(imports_shown(&[]), None);

        let mut unmeasured = answer(Value::Null);
        unmeasured["bodies"][0]["error"] = json!("no volume");
        for failure in [answer(json!("refused")), json!({"ok": false})] {
            assert!(shows_failure(&failure), "{failure}");
        }
        for taken in [unmeasured.clone(), answer(Value::Null)] {
            assert!(!shows_failure(&taken), "{taken}");
        }

        // A step that fails after an import isn't the import's refusal, but doesn't hide one.
        let mut step = with("Fillet", "visible");
        step["timeline"][1]["error"] = json!("no such edge");
        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        run.answered(&[step.clone()]);
        assert!(conversion.all_taken() && !saw_refusal(&conversion.store()));
        let run = conversion.run();
        import(&run, "b");
        step["timeline"][0]["error"] = json!("refused");
        run.answered(&[step]);
        assert!(!conversion.all_taken() && saw_refusal(&conversion.store()));
        assert!(shows_failure(
            &json!({"timeline": [{"error": "of a step without a type"}]})
        ));

        // A body that can't be measured beside a refused one doesn't hide the refusal.
        let conversion = Conversion::new();
        let run = conversion.run();
        import(&run, "a");
        run.answered(&[unmeasured.clone()]);
        assert!(conversion.all_taken() && !saw_refusal(&conversion.store()));
        let run = conversion.run();
        import(&run, "b");
        unmeasured["timeline"][0]["error"] = json!("refused");
        run.answered(&[unmeasured]);
        assert!(!conversion.all_taken() && saw_refusal(&conversion.store()));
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
