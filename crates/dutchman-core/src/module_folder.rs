//! The temporary folder a module works in, and removing it whatever the module did to it.
//!
//! The plain way to remove a folder with everything in it fails on a folder without write or read
//! rights, and on Linux and macOS it keeps one file open for each folder it is in, so it also fails
//! below some hundred nested folders. A module can leave both. So before we remove its folder, we
//! give its folders their rights back, and we move folders that are nested deep to the top.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::time::Instant;

/// The start of the folder's name.
const PREFIX: &str = "dutchman-module-";
/// Folders nested deeper than this move to the top first.
const MAX_DEPTH: u32 = 32;
/// So do folders whose path is longer than this many bytes: with one more name of 255 bytes a path
/// still fits the 1,024 bytes macOS allows.
const MAX_PATH_BYTES: usize = 600;
/// How often we try. On Windows a file stays for a moment after the program that had it open ended.
const TRIES: u32 = 5;
/// The wait between two tries.
const PAUSE: Duration = Duration::from_millis(100);
/// How long one try may go through the folders, in case a program the module left behind keeps
/// making new ones.
const LOOK_TIME: Duration = Duration::from_secs(30);

/// A temporary folder for one run of a module. Dropping it removes it.
pub(crate) struct ModuleFolder(tempfile::TempDir);

impl ModuleFolder {
    pub(crate) fn new() -> std::io::Result<Self> {
        tempfile::Builder::new().prefix(PREFIX).tempdir().map(Self)
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for ModuleFolder {
    fn drop(&mut self) {
        // What is still there afterwards, `TempDir` tries to remove once more.
        remove(self.0.path());
    }
}

/// This program's working folder, when that is one a [`ModuleFolder`] made. A holder asks for it
/// before its module starts, and removes it when no Dutchman is left to do so.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn working_folder() -> Option<PathBuf> {
    let folder = std::env::current_dir().ok()?;
    is_ours(&folder, &std::env::temp_dir()).then_some(folder)
}

/// Whether `folder` has our name and is directly in `temp`. Any other folder is not ours to remove.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_ours(folder: &Path, temp: &Path) -> bool {
    folder
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.starts_with(PREFIX))
        && std::fs::canonicalize(temp).is_ok_and(|temp| folder.parent() == Some(temp.as_path()))
}

/// Removes `top` with everything in it. Gives up on what the system does not let go.
pub(crate) fn remove(top: &Path) {
    // A module can put a link in the place of its folder. What that points to is not ours.
    if !std::fs::symlink_metadata(top).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    let mut moved = 0;
    for attempt in 0..TRIES {
        if attempt > 0 {
            std::thread::sleep(PAUSE);
        }
        open_up(top, &mut moved);
        match std::fs::remove_dir_all(top) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && !top.exists() => return,
            Err(_) => {}
        }
    }
}

/// Gives every folder in `top` its rights back, and moves deep ones up into `top`. A link is left
/// as it is: what it points to is not the module's. `moved` counts the moves, for new names.
fn open_up(top: &Path, moved: &mut u64) {
    let deadline = Instant::now() + LOOK_TIME;
    give_rights(top);
    let mut pending: Vec<(PathBuf, u32)> = vec![(top.to_path_buf(), 0)];
    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if Instant::now() >= deadline {
                return;
            }
            // Says "link" for a link to a folder, so we never leave the module's folder.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let path = entry.path();
            give_rights(&path);
            // Not the folders directly in `top`: they are at the top already, and one moved while
            // we list `top` could be listed again.
            let deep = depth >= MAX_DEPTH || path.as_os_str().len() > MAX_PATH_BYTES;
            if depth > 0 && deep {
                *moved += 1;
                let up = top.join(format!("dutchman-moved-{moved}"));
                if std::fs::rename(&path, &up).is_ok() {
                    pending.push((up, 1));
                    continue;
                }
            }
            pending.push((path, depth + 1));
        }
    }
}

/// Lets us read, change, and enter a folder of our own. Windows needs nothing here.
fn give_rights(folder: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Not `metadata`, which follows a link.
        let Ok(meta) = std::fs::symlink_metadata(folder) else {
            return;
        };
        let mode = meta.permissions().mode();
        if meta.is_dir() && mode & 0o700 != 0o700 {
            let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode | 0o700));
        }
    }
    #[cfg(not(unix))]
    let _ = folder;
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_goes_with_everything_in_it() {
        let folder = ModuleFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        std::fs::create_dir_all(path.join("out/a")).unwrap();
        std::fs::write(path.join("out/a/file"), "x").unwrap();
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn a_folder_that_is_gone_already_is_fine() {
        let folder = ModuleFolder::new().unwrap();
        std::fs::remove_dir_all(folder.path()).unwrap();
        let started = std::time::Instant::now();
        drop(folder);
        // It did not try again and again.
        assert!(started.elapsed() < PAUSE * (TRIES - 1));
    }

    #[cfg(unix)]
    #[test]
    fn folders_without_rights_are_removed_too() {
        use std::os::unix::fs::PermissionsExt;
        let folder = ModuleFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        let below = path.join("hidden/below");
        std::fs::create_dir_all(&below).unwrap();
        std::fs::write(below.join("file"), "x").unwrap();
        // From the inside out: read only, no rights at all, and the folder itself read only.
        for (folder, mode) in [(&below, 0o500), (&path.join("hidden"), 0), (&path, 0o500)] {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        drop(folder);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn what_a_link_points_to_stays_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let elsewhere = tempfile::tempdir().unwrap();
        let kept = elsewhere.path().join("kept");
        std::fs::create_dir(&kept).unwrap();
        std::fs::write(kept.join("file"), "x").unwrap();
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o500)).unwrap();
        let folder = ModuleFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        std::os::unix::fs::symlink(&kept, path.join("link")).unwrap();
        drop(folder);
        let mode = std::fs::metadata(&kept).unwrap().permissions().mode() & 0o777;
        let file = std::fs::read_to_string(kept.join("file")).unwrap();
        // So the test's own folder can be removed.
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!path.exists());
        assert_eq!((mode, file.as_str()), (0o500, "x"));
    }

    #[test]
    fn deep_folders_are_moved_to_the_top() {
        let folder = ModuleFolder::new().unwrap();
        let depth = usize::try_from(MAX_DEPTH).unwrap() * 3;
        let mut deep = folder.path().to_path_buf();
        deep.extend(std::iter::repeat_n("d", depth));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("file"), "x").unwrap();
        let mut moved = 0;
        open_up(folder.path(), &mut moved);
        assert!(moved >= 2, "{moved}");
        assert!(!deep.exists());
        let path = folder.path().to_path_buf();
        drop(folder);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_place_of_the_folder_is_not_followed() {
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("file"), "x").unwrap();
        let folder = ModuleFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        std::fs::remove_dir(&path).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &path).unwrap();
        drop(folder);
        let kept = elsewhere.path().join("file").exists();
        let _ = std::fs::remove_file(&path);
        assert!(kept);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn only_a_folder_of_ours_is_removed_by_a_holder() {
        let temp = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(temp.path()).unwrap();
        assert!(is_ours(&real.join("dutchman-module-x"), temp.path()));
        assert!(!is_ours(&real.join("designs"), temp.path()));
        assert!(!is_ours(&real.join("a/dutchman-module-x"), temp.path()));
        assert!(!is_ours(&real, temp.path()));
        // The tests themselves don't run in such a folder.
        assert!(working_folder().is_none());
    }

    /// More levels than a program may have files open on macOS.
    #[cfg(unix)]
    #[test]
    fn very_deep_folders_are_removed_too() {
        let folder = ModuleFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        let mut deep = path.clone();
        deep.extend(std::iter::repeat_n("d", 400));
        std::fs::create_dir_all(&deep).unwrap();
        drop(folder);
        assert!(!path.exists());
    }
}
