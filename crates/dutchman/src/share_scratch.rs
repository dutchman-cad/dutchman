//! CLI share downloads need cleanup even when an intentional exit bypasses destructors.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

static HANDLER: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();

pub(super) fn install_handler() -> Result<(), String> {
    HANDLER
        .get_or_init(|| ctrlc::set_handler(on_signal).map_err(cannot_listen))
        .clone()
}

/// [`install_handler`] for a program that had no handler before: when one of the signals is
/// ignored, as under `nohup`, all of them are left as they are.
#[cfg(unix)]
pub(super) fn install_handler_unless_ignored() -> Result<(), String> {
    if HANDLER.get().is_some() {
        return Ok(());
    }
    match ctrlc::try_set_handler(on_signal) {
        Ok(()) => {
            let _ = HANDLER.set(Ok(()));
            Ok(())
        }
        Err(ctrlc::Error::MultipleHandlers) => Ok(()),
        Err(error) => Err(cannot_listen(error)),
    }
}

fn cannot_listen(error: ctrlc::Error) -> String {
    format!("Cannot listen for cancellation: {error}. Retry the command.")
}

fn on_signal() {
    if let Some(stop) = crate::shutdown::graceful_flag() {
        stop.store(true, Ordering::Relaxed);
        return;
    }
    dutchman_core::stop_modules();
    dutchman_core::safe_output::cancel_pending();
    if let Ok(message) = BATCH_RESUME.lock() {
        if let Some(message) = message.as_ref() {
            eprintln!("dutchman: {message}");
        }
    }
    exit(i32::from(crate::exit_codes::CANCELLED));
}

static BATCH_RESUME: Mutex<Option<String>> = Mutex::new(None);

/// Keep interruption guidance active only while the CLI batch command runs.
pub(super) struct BatchResume;

impl BatchResume {
    pub(super) fn new(journal: Option<&Path>) -> Self {
        let message = if journal.is_some() {
            "Conversion interrupted. Finished outputs and journal entries are kept. Run the same convert-all command again with the same --journal path to resume."
        } else {
            "Conversion interrupted. Finished outputs are kept. Run the same convert-all command again to retry; without --journal, finished files are converted again. Use --journal FILE to resume future batches."
        };
        if let Ok(mut active) = BATCH_RESUME.lock() {
            *active = Some(message.into());
        }
        Self
    }
}

impl Drop for BatchResume {
    fn drop(&mut self) {
        if let Ok(mut active) = BATCH_RESUME.lock() {
            *active = None;
        }
    }
}

static ACTIVE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub(super) struct Scratch(tempfile::TempDir);

impl Scratch {
    pub(super) fn new() -> Result<Self, String> {
        install_handler()?;
        let mut active = ACTIVE.lock().unwrap_or_else(|error| error.into_inner());
        let folder = tempfile::Builder::new()
            .prefix("dutchman-share-cli-")
            .tempdir()
            .map_err(|_| {
                "Cannot create a temporary download folder. Check free disk space.".to_owned()
            })?;
        *active = Some(folder.path().to_path_buf());
        Ok(Self(folder))
    }

    pub(super) fn path(&self) -> &Path {
        self.0.path()
    }
}

/// Also used before broken-pipe and memory-refusal exits. Only the private scratch root
/// is registered here; converted outputs are never owned by this cleanup path.
pub(super) fn cleanup() {
    let mut active = ACTIVE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(path) = active.as_ref() {
        // Keep the path registered if removal fails, so Drop can retry it.
        if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
            *active = None;
        }
    }
}

/// Private folders in use, beside the one share download. A signal removes them too.
static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// A temporary folder only this user can open. It is removed when it is dropped, and also when a
/// signal ends the program through [`exit`].
pub(super) struct Folder(tempfile::TempDir);

impl Folder {
    pub(super) fn new_in(base: &Path, prefix: &str) -> Result<Self, String> {
        let mut builder = tempfile::Builder::new();
        builder.prefix(prefix);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let mut folders = FOLDERS.lock().unwrap_or_else(|error| error.into_inner());
        let folder = builder
            .tempdir_in(base)
            .map_err(|err| format!("could not make a temporary folder: {err}"))?;
        folders.push(folder.path().to_path_buf());
        Ok(Self(folder))
    }

    pub(super) fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The list keeps a folder that could not be removed, so a later exit tries it again.
        let path = self.0.path();
        let gone = std::fs::remove_dir_all(path).is_ok() || !path.exists();
        if gone {
            FOLDERS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .retain(|folder| folder != path);
        }
    }
}

/// Removes every private folder. Another thread may still be writing into one, which can make a
/// removal fail, so it is tried again for a short time.
fn cleanup_folders() {
    let folders = std::mem::take(&mut *FOLDERS.lock().unwrap_or_else(|error| error.into_inner()));
    for folder in folders {
        for _ in 0..20 {
            if std::fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

pub(super) fn exit(code: i32) -> ! {
    cleanup();
    cleanup_folders();
    std::process::exit(code)
}

impl Drop for Scratch {
    fn drop(&mut self) {
        cleanup();
        // TempDir's destructor is the final backstop, including after a failed removal.
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod cancellation_contract {
    #[test]
    fn interrupted_writer_child() {
        let Some(folder) = std::env::var_os("DUTCHMAN_SIGNAL_TEST_DIR") else {
            return;
        };
        super::install_handler().unwrap();
        let folder = std::path::PathBuf::from(folder);
        let _ = dutchman_core::safe_output::write_with(&folder.join("output.sc"), false, |file| {
            use std::io::Write;
            file.write_all(b"partial container")?;
            std::fs::write(folder.join("ready"), b"ready")?;
            loop {
                std::thread::park();
            }
        });
    }

    #[test]
    fn interrupted_folder_child() {
        let Some(base) = std::env::var_os("DUTCHMAN_SIGNAL_TEST_FOLDER") else {
            return;
        };
        super::install_handler().unwrap();
        let folder = super::Folder::new_in(std::path::Path::new(&base), "private-").unwrap();
        std::fs::create_dir(folder.path().join("ready")).unwrap();
        loop {
            std::thread::park();
        }
    }

    #[test]
    fn unix_signals_remove_a_private_folder() {
        let base = tempfile::tempdir().unwrap();
        let mut child = dutchman_core::background_command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "share_scratch::cancellation_contract::interrupted_folder_child",
            ])
            .env("DUTCHMAN_SIGNAL_TEST_FOLDER", base.path())
            .spawn()
            .unwrap();
        let ready = || {
            std::fs::read_dir(base.path())
                .unwrap()
                .flatten()
                .any(|entry| entry.path().join("ready").exists())
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ready() {
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the folder was not made");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(dutchman_core::background_command("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap()
            .success());
        assert_eq!(child.wait().unwrap().code(), Some(130));
        assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_private_folder_is_removed_when_it_is_dropped() {
        let base = tempfile::tempdir().unwrap();
        let folder = super::Folder::new_in(base.path(), "private-").unwrap();
        let path = folder.path().to_path_buf();
        std::fs::write(path.join("a"), b"x").unwrap();
        assert!(super::FOLDERS.lock().unwrap().contains(&path));
        drop(folder);
        assert!(!path.exists());
        assert!(!super::FOLDERS.lock().unwrap().contains(&path));
    }

    #[test]
    fn unix_signals_remove_pending_output() {
        for signal in ["-TERM", "-INT"] {
            let folder = tempfile::tempdir().unwrap();
            let mut child = dutchman_core::background_command(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "share_scratch::cancellation_contract::interrupted_writer_child",
                ])
                .env("DUTCHMAN_SIGNAL_TEST_DIR", folder.path())
                .spawn()
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !folder.path().join("ready").exists() {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("writer did not become ready");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(dutchman_core::background_command("kill")
                .args([signal, &child.id().to_string()])
                .status()
                .unwrap()
                .success());
            assert_eq!(child.wait().unwrap().code(), Some(130));
            assert!(!folder.path().join("output.sc").exists());
            assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }
}
