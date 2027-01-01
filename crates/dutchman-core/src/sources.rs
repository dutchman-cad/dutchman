//! What on disk one read came from: the files it opened, and what it looked for and found or
//! didn't find. With that, a kept result can be told apart from one that is out of date without
//! reading the design again.
//!
//! Only formats whose reader goes to the disk in ways listed here are followed. For any other
//! format there is no answer, and the caller has to read again.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::export_folder::{self, Inserted};
use crate::locate::{Finder, Told};
use crate::{Format, PartSearch, UpAxisFinding};

/// How long before the read a file must have been left alone. Some file systems store times in
/// steps of two seconds, so a second change within one step would not show.
const SETTLED: Duration = Duration::from_secs(3);

/// Everything on disk that one read came from.
#[derive(Debug)]
pub struct Sources {
    search: PartSearch,
    files: BTreeMap<PathBuf, Stamp>,
    told: Told,
    listings: BTreeMap<PathBuf, Listing>,
}

impl Sources {
    /// Whether reading the design again would open the same unchanged files. It looks at each file,
    /// and it searches for the parts again, so a missing file that has appeared counts as a change.
    /// It opens no design file.
    pub fn unchanged(&self) -> bool {
        self.files
            .iter()
            .all(|(path, stamp)| Stamp::of(path).as_ref() == Some(stamp))
            && self
                .listings
                .iter()
                .all(|(path, listing)| Listing::of(path, &self.search) == *listing)
            && self.told.still(&self.search)
    }
}

/// What a read tells about itself while it runs.
#[derive(Default)]
pub(crate) struct Noted {
    /// Each file as it was before it was opened the first time.
    files: RefCell<BTreeMap<PathBuf, Stamp>>,
    listings: RefCell<BTreeMap<PathBuf, Listing>>,
    told: RefCell<Told>,
    /// Whether something happened that another read may not repeat, or that we can't name.
    unsure: Cell<bool>,
}

impl Noted {
    /// None for a format whose reader opens files that we don't note, or starts a program.
    pub(crate) fn for_format(format: Format) -> Option<Self> {
        matches!(
            format,
            Format::InventorAssembly
                | Format::SolidWorksAssembly
                | Format::SolidEdgeAssembly
                | Format::FreeCadDocument
                | Format::FusionArchive
                | Format::FusionMultiDocument
                | Format::Step
        )
        .then(Self::default)
    }

    /// The file at `path` is about to be opened.
    pub(crate) fn opening(&self, format: Format, path: &Path, search: &PartSearch) {
        if self.files.borrow().contains_key(path) {
            return;
        }
        match Stamp::of(path) {
            Some(stamp) if stamp.settled(SystemTime::now()) => {
                self.files.borrow_mut().insert(path.to_path_buf(), stamp);
            }
            _ => self.unsure.set(true),
        }
        if matches!(format, Format::FusionArchive | Format::FusionMultiDocument) {
            self.listings
                .borrow_mut()
                .insert(path.to_path_buf(), Listing::of(path, search));
        }
    }

    /// A file could not be read. That can be for a reason that passes, such as too little free
    /// memory, so the same files don't promise the same answer.
    pub(crate) fn failed(&self) {
        self.unsure.set(true);
    }

    /// The read is done, and `finder` was asked for every file it looked for.
    pub(crate) fn searched(&self, finder: &Finder) {
        if finder.linked.borrow().values().any(Result::is_err) {
            self.unsure.set(true);
        }
        *self.told.borrow_mut() = finder.told();
    }

    /// Everything noted, when it is all there is.
    pub(crate) fn sources(self, search: &PartSearch) -> Option<Sources> {
        (!self.unsure.get()).then(|| Sources {
            search: search.clone(),
            files: self.files.into_inner(),
            told: self.told.into_inner(),
            listings: self.listings.into_inner(),
        })
    }
}

/// What the file system says about one file.
#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
    /// Not every system has it. It tells a file apart from another one put in its place with the
    /// same size and time.
    created: Option<SystemTime>,
    /// The device, the file's number there, and when its content or its name last changed.
    #[cfg(unix)]
    place: (u64, u64, i64, i64),
}

impl Stamp {
    /// None for anything but a file, and where the system gives no modification time.
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            bytes: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
            #[cfg(unix)]
            place: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
            },
        })
    }

    /// Whether the file's last change is long enough before `now` that the next one would show. A
    /// time in the future says nothing.
    fn settled(&self, now: SystemTime) -> bool {
        now.duration_since(self.modified)
            .is_ok_and(|age| age >= SETTLED)
    }
}

/// What the manifest of a bulk export says about one Fusion design.
#[derive(Debug, PartialEq)]
struct Listing {
    inserted: Option<Result<Inserted, String>>,
    /// The up axis of the design, then of each one it inserts.
    axes: Vec<UpAxisFinding>,
}

impl Listing {
    fn of(path: &Path, search: &PartSearch) -> Self {
        let top = search.project.as_deref();
        let inserted = export_folder::inserted(path, top);
        let mut axes = vec![export_folder::up_axis(path, top)];
        if let Some(Ok(listing)) = &inserted {
            axes.extend(
                listing
                    .references
                    .iter()
                    .map(|reference| export_folder::up_axis(&reference.file, top)),
            );
        }
        Self { inserted, axes }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Report;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    /// Says that `path` was last changed an hour ago.
    fn age(path: &Path) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
    }

    fn put(from: &str, to: &Path) {
        std::fs::copy(fixture(from), to).unwrap();
        age(to);
    }

    /// A folder with an assembly of one part file. The project file keeps the search inside it.
    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("top.ipj"), b"").unwrap();
        let input = dir.path().join("top.sldasm");
        put("placed_cubes.sldasm", &input);
        put(
            "solidworks_cube.sldprt",
            &dir.path().join("solidworks_cube.sldprt"),
        );
        (dir, input)
    }

    fn sources(input: &Path) -> Option<Sources> {
        let format = Format::from_path(input).unwrap();
        let (model, sources) = crate::read_with_sources(
            format,
            input,
            &PartSearch::default(),
            &mut Report::default(),
        )
        .unwrap();
        assert!(model.assembly.is_some());
        sources
    }

    #[test]
    fn the_same_files_are_unchanged_and_a_changed_part_is_not() {
        let (dir, input) = project();
        let sources = sources(&input).unwrap();
        assert_eq!(sources.files.len(), 2, "{sources:?}");
        assert!(sources.unchanged());
        // A file that no part of the assembly names.
        std::fs::write(dir.path().join("other.sldprt"), b"x").unwrap();
        assert!(sources.unchanged());

        let part = dir.path().join("solidworks_cube.sldprt");
        let mut bytes = std::fs::read(&part).unwrap();
        bytes.push(0);
        std::fs::write(&part, bytes).unwrap();
        age(&part);
        assert!(!sources.unchanged());
        std::fs::remove_file(&part).unwrap();
        assert!(!sources.unchanged());
    }

    #[test]
    fn another_file_of_the_same_name_is_a_change() {
        let (dir, input) = project();
        let sources = sources(&input).unwrap();
        assert!(sources.unchanged());
        // The report says how many files have the name, or which one was used.
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let moved = dir.path().join("sub/solidworks_cube.sldprt");
        std::fs::rename(dir.path().join("solidworks_cube.sldprt"), moved).unwrap();
        assert!(!sources.unchanged());
    }

    #[test]
    fn a_missing_file_that_appears_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("top.ipj"), b"").unwrap();
        let search = PartSearch::default();
        let finder = Finder::new(&search);
        finder.note_answers();
        assert!(finder.locate(r"C:\Old\Gone.ipt", dir.path()).is_err());
        assert!(finder.inventor(r"C:\Old\Gone.ipt", dir.path()).is_err());
        assert!(finder.sibling_first("Gone.ipt", dir.path()).is_err());
        let told = finder.told();
        assert!(told.still(&search));
        std::fs::create_dir(dir.path().join("Parts")).unwrap();
        assert!(told.still(&search));
        std::fs::write(dir.path().join("Parts/Gone.ipt"), b"").unwrap();
        assert!(!told.still(&search));
    }

    #[test]
    fn a_file_that_was_just_written_is_not_trusted() {
        let (dir, input) = project();
        std::fs::File::options()
            .write(true)
            .open(dir.path().join("solidworks_cube.sldprt"))
            .unwrap()
            .set_modified(SystemTime::now())
            .unwrap();
        assert!(sources(&input).is_none());

        let stamp = Stamp::of(&input).unwrap();
        assert!(stamp.settled(stamp.modified + SETTLED));
        assert!(!stamp.settled(stamp.modified + Duration::from_secs(1)));
        assert!(!stamp.settled(stamp.modified - Duration::from_secs(60)));
        assert!(Stamp::of(dir.path()).is_none());
        assert!(Stamp::of(&dir.path().join("none")).is_none());
    }

    #[test]
    fn a_design_that_a_manifest_begins_to_list_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let design = dir.path().join("Asm v1.f3d");
        std::fs::write(&design, b"x").unwrap();
        std::fs::write(dir.path().join("Pin v1.f3d"), b"x").unwrap();
        let search = PartSearch::project(dir.path());
        let before = Listing::of(&design, &search);
        assert_eq!(before.inserted, None);
        assert!(Listing::of(&design, &search) == before);
        std::fs::write(
            dir.path().join(export_folder::MANIFEST),
            br#"{"entries": [
                {"id": "a", "name": "Asm", "version": 1, "status": "done", "up_axis": "z",
                 "files": [{"path": "Asm v1.f3d"}], "references": [{"id": "p", "version": 1}]},
                {"id": "p", "name": "Pin", "version": 1, "status": "done",
                 "files": [{"path": "Pin v1.f3d"}]}
            ]}"#,
        )
        .unwrap();
        let after = Listing::of(&design, &search);
        assert!(after != before);
        assert_eq!(after.axes.len(), 2);
    }

    #[test]
    fn a_read_that_failed_and_a_format_that_is_not_followed_give_no_sources() {
        let noted = Noted::for_format(Format::InventorAssembly).unwrap();
        noted.failed();
        assert!(noted.sources(&PartSearch::default()).is_none());
        for format in [
            Format::AlibreAssembly,
            Format::OpenScad,
            Format::ModuleBoard,
        ] {
            assert!(Noted::for_format(format).is_none(), "{format:?}");
        }
    }
}
