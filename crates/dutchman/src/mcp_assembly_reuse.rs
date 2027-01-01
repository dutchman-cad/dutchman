//! The exported folder of the last assembly, kept while the server runs, so that the next question
//! about the same file doesn't read it again.
//!
//! It is used only when everything on disk that it came from is unchanged. When we can't be sure of
//! that, nothing is kept. There is at most one folder, and it is private to the user.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dutchman_core::Sources;

use super::super::module_tools::cleaned;
use crate::share_scratch::Folder;

/// The most bytes a kept folder holds. A larger one is removed when its question is answered.
const MAX_KEPT_BYTES: u64 = 512 << 20;
/// How long a folder is kept without a question.
const IDLE: Duration = Duration::from_secs(15 * 60);
/// The folder with the export, inside the private one.
const HANDOVER: &str = "handover";

/// Where the exports are written, and the one that is kept.
pub(super) struct Store {
    /// None is the system's folder for temporary files.
    base: Option<PathBuf>,
    max_bytes: u64,
    idle: Duration,
    kept: Mutex<Option<Kept>>,
}

/// One kept export.
struct Kept {
    /// The path as the request wrote it. The tools have no search option, so nothing else in a
    /// request changes the export. The sources hold the options of the search.
    input: PathBuf,
    sources: Sources,
    scratch: Folder,
    size: Size,
    used: Instant,
}

/// What a folder holds: the number of its files, and their bytes together.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    files: u64,
    bytes: u64,
}

impl Store {
    pub(super) const fn new() -> Self {
        Self {
            base: None,
            max_bytes: MAX_KEPT_BYTES,
            idle: IDLE,
            kept: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Kept>> {
        self.kept.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Hands the exported folder of the assembly at `input` to `read`: the kept one when it is still
    /// right, else a new one. `go_on` can end the export. One that ended early, or that failed, is
    /// removed and never used again.
    pub(super) fn with<T>(
        &self,
        input: &Path,
        go_on: &dyn Fn() -> Result<(), String>,
        read: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut slot = self.lock();
        // Taken out while it is in use, so nothing stays if this fails unexpectedly. One that can't
        // answer is removed here, before another folder is written.
        if let Some(mut kept) = slot.take().filter(|kept| kept.answers(input, self.idle)) {
            let answer = go_on().and_then(|()| read(&kept.folder()));
            kept.used = Instant::now();
            *slot = Some(kept);
            return answer.map_err(cleaned);
        }
        let base = self.base.clone().unwrap_or_else(std::env::temp_dir);
        let scratch = Folder::new_in(&base, "dutchman-assembly-")?;
        let folder = scratch.path().join(HANDOVER);
        let sources = crate::modules::export_assembly(input, &folder, go_on).map_err(cleaned)?;
        let answer = read(&folder).map_err(cleaned);
        let size = Size::of(&folder).filter(|it| it.bytes <= self.max_bytes);
        if let (Some(sources), Some(size)) = (sources, size) {
            *slot = Some(Kept {
                input: input.to_path_buf(),
                sources,
                scratch,
                size,
                used: Instant::now(),
            });
        }
        answer
    }

    /// Removes the kept folder when it had no question for too long. Returns how long it may still
    /// stay, or None when nothing is kept.
    pub(super) fn expire(&self) -> Option<Duration> {
        let mut slot = self.lock();
        let left = self.idle.saturating_sub(slot.as_ref()?.used.elapsed());
        if left.is_zero() {
            *slot = None;
            return None;
        }
        Some(left)
    }

    /// Removes the kept folder.
    pub(super) fn forget(&self) {
        *self.lock() = None;
    }
}

impl Kept {
    fn folder(&self) -> PathBuf {
        self.scratch.path().join(HANDOVER)
    }

    /// Whether a new export of `input` would be the same as this one.
    fn answers(&self, input: &Path, idle: Duration) -> bool {
        self.input == input
            && self.used.elapsed() < idle
            // Something else may have cleaned up the folder for temporary files.
            && Size::of(&self.folder()) == Some(self.size)
            && self.sources.unchanged()
    }
}

impl Size {
    /// None when the folder can't be read.
    fn of(folder: &Path) -> Option<Self> {
        let mut size = Self { files: 0, bytes: 0 };
        let mut folders = vec![folder.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).ok()? {
                let entry = entry.ok()?;
                let meta = entry.metadata().ok()?;
                if meta.is_dir() {
                    folders.push(entry.path());
                } else {
                    size.files = size.files.saturating_add(1);
                    size.bytes = size.bytes.saturating_add(meta.len());
                }
            }
        }
        Some(size)
    }
}

#[cfg(test)]
impl Store {
    /// A store that writes into `base`.
    pub(super) fn in_folder(base: &Path) -> Self {
        Self {
            base: Some(base.to_path_buf()),
            ..Self::new()
        }
    }

    pub(super) fn with_limits(base: &Path, max_bytes: u64, idle: Duration) -> Self {
        Self {
            max_bytes,
            idle,
            ..Self::in_folder(base)
        }
    }
}
