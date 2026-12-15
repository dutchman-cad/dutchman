//! The state file Dutchman Sync shares with the Dutchman app: which folders are kept up to
//! date, whether syncing is paused, and whether Sync starts at login.
//!
//! One file, `<platform config dir>/dutchman/sync-state.json`, read and written by the app's
//! switch, the Sync tray menu and the launcher, so they always agree. It is written
//! atomically; a missing or unreadable file reads as the empty state, and is replaced whole the
//! next time something is saved.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's schema.
pub const SCHEMA: &str = "dutchman.sync-state/1";

/// The file's name inside the Dutchman config folder.
pub const FILE_NAME: &str = "sync-state.json";

/// A design outcome published by the helper for its separate status window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignStatus {
    pub design: PathBuf,
    pub program: String,
    /// up_to_date, changed, updating, failed, or missing.
    pub status: String,
    pub percent: u8,
    pub report: Option<PathBuf>,
    #[serde(default)]
    pub update_requested: bool,
}

/// One folder of converted designs that Sync watches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    /// The output folder: the one that holds the designs and their link records.
    #[serde(default)]
    pub output: PathBuf,
    /// The folder of CAD files the designs were converted from, when it was chosen as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    /// Whether a changed source is converted again. Off: Sync only tells you.
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Whether Sync watches the folder. Quitting Dutchman Sync turns this off for every folder.
    #[serde(default)]
    pub enabled: bool,
    /// When Sync last looked at the folder, as RFC 3339 UTC (`2026-11-22T09:30:00Z`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked: Option<String>,
    #[serde(default)]
    pub designs: Vec<DesignStatus>,
}

/// What the state file holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// Shared appearance: system, light, or dark.
    #[serde(default)]
    pub theme: String,
    #[serde(default = "schema")]
    pub schema: String,
    #[serde(default)]
    pub folders: Vec<Folder>,
    /// Sync is paused: nothing is checked or converted.
    #[serde(default)]
    pub paused: bool,
    /// Dutchman Sync starts when the user logs in.
    #[serde(default)]
    pub start_at_login: bool,
}

fn yes() -> bool {
    true
}

fn schema() -> String {
    SCHEMA.to_owned()
}

impl Default for State {
    fn default() -> Self {
        Self {
            theme: String::new(),
            schema: schema(),
            folders: Vec::new(),
            paused: false,
            start_at_login: false,
        }
    }
}

impl State {
    /// The folder whose output is `output`.
    pub fn folder_mut(&mut self, output: &Path) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| same(&f.output, output))
    }

    /// Adds the folder, or turns it on (keeping its other settings) when it is already there.
    pub fn add_folder(&mut self, output: PathBuf, source: Option<PathBuf>) {
        if let Some(folder) = self.folder_mut(&output) {
            folder.enabled = true;
            if source.is_some() {
                folder.source = source;
            }
        } else {
            self.folders.push(Folder {
                output,
                source,
                auto_update: true,
                enabled: true,
                last_checked: None,
                designs: Vec::new(),
            });
        }
    }

    /// Turns every folder off, as quitting Dutchman Sync does.
    pub fn disable_all(&mut self) {
        for folder in &mut self.folders {
            folder.enabled = false;
        }
    }

    /// The folders Sync is to watch.
    pub fn enabled(&self) -> impl Iterator<Item = &Folder> {
        self.folders.iter().filter(|f| f.enabled)
    }
}

/// The folder the state file lives in: `dutchman` inside the platform's per-user config
/// folder (`%APPDATA%` on Windows, `~/Library/Application Support` on macOS,
/// `$XDG_CONFIG_HOME` or `~/.config` elsewhere). `None` when the platform names none.
pub use dutchman_telemetry::config_dir;

/// The state file's path.
pub fn path() -> Option<PathBuf> {
    std::env::var_os("DUTCHMAN_SYNC_STATE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| config_dir().map(|dir| dir.join(FILE_NAME)))
}

/// Reads the state at `path`. A missing, unreadable or corrupt file, or one with another
/// schema's major version, is the empty state.
pub fn read_from(path: &Path) -> State {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return State::default();
    };
    // Bound settings read from disk, including when the file grows during reading.
    let mut bytes = Vec::new();
    if file
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > 4 * 1024 * 1024
    {
        return State::default();
    }
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return State::default();
    };
    if value.get("schema").and_then(serde_json::Value::as_str) != Some(SCHEMA) {
        return State::default();
    }
    // Preserve the app's tolerance: one unreadable folder does not hide all others.
    let folders = value
        .get_mut("folders")
        .and_then(serde_json::Value::as_array_mut)
        .map(|items| {
            std::mem::take(items)
                .into_iter()
                .filter_map(|item| serde_json::from_value::<Folder>(item).ok())
                .filter(|folder| !folder.output.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default();
    match serde_json::from_value::<State>(value) {
        Ok(mut state) => {
            state.folders = folders;
            state
        }
        Err(_) => State::default(),
    }
}

/// Writes `state` to `path` atomically: a temporary file in the same folder, renamed over the
/// old one, so a reader never sees half a file.
pub fn write_to(path: &Path, state: &State) -> Result<(), String> {
    let dir = path.parent().ok_or("the state file has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut json = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    json.push(b'\n');
    let mut temp = tempfile::Builder::new()
        .prefix(".sync-state-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|e| format!("cannot write in {}: {e}", dir.display()))?;
    std::io::Write::write_all(&mut temp, &json)
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|e| format!("cannot write the state: {e}"))?;
    // `std::fs::rename` replaces the file even while a reader holds it open (POSIX semantics on
    // current Windows), unlike a plain move. It can still fail for a moment while another
    // program holds the old file (a virus scanner, the indexer); try again briefly.
    let temp = temp.into_temp_path();
    let mut attempt = 0;
    loop {
        match std::fs::rename(&temp, path) {
            Ok(()) => {
                // Already moved into place: nothing left to delete.
                let _kept = temp.keep();
                return Ok(());
            }
            Err(_) if attempt < REPLACE_RETRIES => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(25 * attempt));
            }
            Err(error) => {
                return Err(format!("cannot replace {}: {error}", path.display()));
            }
        }
    }
}

/// How often a failed replace of the state file is tried again (about 1.4 s in all).
const REPLACE_RETRIES: u64 = 10;

/// Reads the shared state file.
pub fn read() -> State {
    path().map_or_else(State::default, |path| read_from(&path))
}

/// Held while this process reads, edits and writes the state back, so two of its threads never
/// lose each other's change.
static UPDATING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Reads the state at `path`, lets `change` edit it, and writes it back.
pub fn update_at(path: &Path, change: impl FnOnce(&mut State)) -> Result<(), String> {
    let _guard = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = read_from(path);
    change(&mut state);
    write_to(path, &state)
}

/// Logs a failed save of the shared state, so a lost change is never silent.
pub fn log_if_failed(result: Result<(), String>, what: &str) {
    if let Err(error) = result {
        eprintln!("Dutchman Sync could not save {what}: {error}");
    }
}

/// Reads the shared state file, lets `change` edit it, and writes it back.
pub fn update(change: impl FnOnce(&mut State)) -> Result<(), String> {
    let path = path().ok_or("cannot find the per-user config folder")?;
    update_at(&path, change)
}

impl Folder {
    /// A folder switched on with automatic conversion.
    pub fn new(output: PathBuf) -> Self {
        Self {
            output,
            auto_update: true,
            enabled: true,
            ..Self::default()
        }
    }
    /// Records the current check time.
    pub fn checked_now(&mut self) {
        self.last_checked = Some(crate::link::rfc3339(std::time::SystemTime::now()));
    }
}

impl State {
    /// Finds a folder by output path.
    pub fn folder(&self, output: &Path) -> Option<&Folder> {
        self.folders.iter().find(|f| same(&f.output, output))
    }
    /// Whether the app's folder switch is on.
    pub fn is_enabled(&self, output: &Path) -> bool {
        self.folder(output).is_some_and(|f| f.enabled)
    }
    /// Changes a folder switch, retaining helper settings.
    pub fn set_enabled(&mut self, output: &Path, enabled: bool) {
        self.add_folder(output.to_path_buf(), None);
        if let Some(folder) = self.folder_mut(output) {
            folder.enabled = enabled;
        }
    }
}

/// The one spelling of a folder that the app and Sync compare: the path with
/// symbolic links resolved (`/tmp/x` and `/private/tmp/x` on macOS are the same folder). A
/// folder that cannot be resolved, such as one that does not exist yet, keeps the path as
/// given, made absolute when possible. On Windows the `\\?\` prefix that resolving adds is
/// removed when the plain path means the same thing.
pub fn canonical_folder(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(resolved) => plain(resolved),
        Err(_) => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

#[cfg(windows)]
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        // Only a drive path (`C:\...`) is safe to shorten.
        Some(rest) if rest.as_bytes().get(1..3) == Some(b":\\".as_slice()) => PathBuf::from(rest),
        _ => path,
    }
}

#[cfg(not(windows))]
fn plain(path: PathBuf) -> PathBuf {
    path
}

/// Whether two spellings name the same folder.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || canonical_folder(a)
            .components()
            .eq(canonical_folder(b).components())
}

fn same(a: &Path, b: &Path) -> bool {
    same_folder(a, b)
}

/// App-compatible explicit state path.
pub fn default_path() -> Result<PathBuf, String> {
    path().ok_or_else(|| "cannot find the per-user config folder".to_owned())
}
/// Reads an explicit state file.
pub fn load(path: &Path) -> State {
    read_from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hundreds of saves while another thread keeps reading the file, as the app and a virus
    /// scanner do. Run on demand on real Windows: `cargo test -p dutchman --lib -- --ignored stress`.
    #[test]
    #[ignore = "stress test, run on demand"]
    fn stress_saves_survive_a_busy_reader() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sync.json");
        write_to(&file, &State::default()).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (file, stop) = (file.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Ok(held) = std::fs::File::open(&file) {
                        std::thread::sleep(std::time::Duration::from_millis(3));
                        drop(held);
                    }
                }
            })
        };
        for round in 0..200 {
            update_at(&file, |state| state.paused = round % 2 == 0)
                .unwrap_or_else(|error| panic!("save {round} failed: {error}"));
            assert_eq!(
                read_from(&file).paused,
                round % 2 == 0,
                "save {round} was lost"
            );
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        reader.join().unwrap();
    }

    #[test]
    fn a_state_file_held_open_by_a_reader_is_still_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sync.json");
        write_to(&file, &State::default()).unwrap();
        // Another program (or the app) reading the state while Sync saves a change.
        let reader = std::fs::File::open(&file).unwrap();
        update_at(&file, |state| state.paused = true).unwrap();
        drop(reader);
        assert!(read_from(&file).paused);
    }

    #[test]
    fn round_trips_every_field() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested").join(FILE_NAME);
        let state = State {
            theme: "light".to_owned(),
            schema: SCHEMA.to_owned(),
            folders: vec![Folder {
                output: PathBuf::from("/out"),
                source: Some(PathBuf::from("/src")),
                auto_update: false,
                enabled: true,
                last_checked: Some("2026-11-22T09:30:00Z".to_owned()),
                designs: Vec::new(),
            }],
            paused: true,
            start_at_login: true,
        };
        write_to(&file, &state).unwrap();
        assert_eq!(read_from(&file), state);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"schema\": \"dutchman.sync-state/1\""));
        // No temporary file is left beside it.
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn missing_or_corrupt_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        assert_eq!(read_from(&file), State::default());
        std::fs::write(&file, b"{ not json").unwrap();
        assert_eq!(read_from(&file), State::default());
        std::fs::write(
            &file,
            b"{\"schema\":\"dutchman.sync-state/2\",\"paused\":true}",
        )
        .unwrap();
        assert_eq!(read_from(&file), State::default());
        // A corrupt file is replaced by the next write.
        write_to(&file, &State::default()).unwrap();
        assert_eq!(read_from(&file), State::default());
    }

    #[test]
    fn app_switch_preserves_helper_status_and_manual_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut state = State::default();
        state.add_folder("/out".into(), Some("/cad".into()));
        state
            .folder_mut(Path::new("/out"))
            .unwrap()
            .designs
            .push(DesignStatus {
                design: "/out/part.sc".into(),
                program: "Fusion".into(),
                status: "failed".into(),
                percent: 40,
                report: Some("/private/sync-reports/report.json".into()),
                update_requested: true,
            });
        write_to(&path, &state).unwrap();
        update_at(&path, |state| state.set_enabled(Path::new("/out"), false)).unwrap();
        let loaded = read_from(&path);
        let folder = loaded.folder(Path::new("/out")).unwrap();
        assert!(!folder.enabled);
        assert_eq!(folder.designs, state.folders.first().unwrap().designs);
        assert_eq!(folder.source, Some("/cad".into()));
    }

    #[test]
    fn absent_fields_take_their_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        std::fs::write(
            &file,
            br#"{"schema":"dutchman.sync-state/1","folders":[{"output":"/o"}]}"#,
        )
        .unwrap();
        let state = read_from(&file);
        assert!(!state.paused && !state.start_at_login);
        let folder = state.folders.first().unwrap();
        assert!(folder.auto_update && !folder.enabled);
        assert_eq!(folder.source, None);
    }

    #[test]
    fn adding_a_known_folder_turns_it_on_and_quitting_turns_all_off() {
        let mut state = State::default();
        state.add_folder("/o".into(), Some("/s".into()));
        state.folder_mut(Path::new("/o")).unwrap().auto_update = false;
        state.disable_all();
        assert_eq!(state.enabled().count(), 0);
        state.add_folder("/o".into(), None);
        assert_eq!(state.folders.len(), 1);
        let folder = state.enabled().next().unwrap();
        assert!(!folder.auto_update);
        assert_eq!(folder.source.as_deref(), Some(Path::new("/s")));
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;

    #[test]
    fn oversized_and_future_schema_settings_are_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, vec![b' '; 1_048_577]).unwrap();
        assert_eq!(read_from(&path), State::default());
        std::fs::write(
            &path,
            br#"{"schema":"dutchman.sync-state/10","paused":true}"#,
        )
        .unwrap();
        assert_eq!(read_from(&path), State::default());
        std::fs::write(&path, br#"{"schema":"dutchman.sync-state/1","paused":true,"folders":[{"output":5},{"output":"/ok","enabled":true}]}"#).unwrap();
        let state = read_from(&path);
        assert!(state.paused);
        assert!(state.is_enabled(Path::new("/ok")));
        assert_eq!(state.folders.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_spelling_of_a_folder_is_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("private").join("Converted");
        std::fs::create_dir_all(&real).unwrap();
        let link = dir.path().join("tmp");
        std::os::unix::fs::symlink(dir.path().join("private"), &link).unwrap();
        let stored = link.join("Converted");
        let chosen = std::fs::canonicalize(&real).unwrap();
        assert_ne!(stored, chosen);
        let path = dir.path().join(FILE_NAME);
        update_at(&path, |state| state.add_folder(stored.clone(), None)).unwrap();
        let state = read_from(&path);
        assert!(state.is_enabled(&chosen) && state.is_enabled(&stored));
        update_at(&path, |state| state.set_enabled(&chosen, false)).unwrap();
        let state = read_from(&path);
        assert_eq!(state.folders.len(), 1);
        assert!(!state.is_enabled(&stored));
        // A file written by an older version, with the link spelling, still matches.
        let old = State {
            folders: vec![Folder::new(stored.clone())],
            ..State::default()
        };
        assert!(old.is_enabled(&chosen));
        // A folder that does not exist keeps its given spelling.
        let missing = dir.path().join("nope");
        assert_eq!(canonical_folder(&missing), missing);
    }

    #[test]
    fn app_switch_preserves_helper_settings_and_observes_quit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let output = dir.path().join("out");
        update_at(&path, |state| {
            state.paused = true;
            state.start_at_login = true;
            state.add_folder(output.clone(), Some(dir.path().join("source")));
            state.folder_mut(&output).unwrap().auto_update = false;
        })
        .unwrap();
        update_at(&path, |state| state.set_enabled(&output, false)).unwrap();
        update_at(&path, |state| state.set_enabled(&output, true)).unwrap();
        let state = read_from(&path);
        assert!(state.paused && state.start_at_login && state.is_enabled(&output));
        assert!(!state.folder(&output).unwrap().auto_update);
        assert!(state.folder(&output).unwrap().source.is_some());
        update_at(&path, State::disable_all).unwrap();
        assert!(!read_from(&path).is_enabled(&output));
    }
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;

    #[test]
    fn concurrent_updates_keep_every_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::thread::scope(|scope| {
            for i in 0..16 {
                let path = &path;
                scope.spawn(move || {
                    update_at(path, |state| {
                        state.add_folder(PathBuf::from(format!("/output-{i}")), None);
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(read_from(&path).folders.len(), 16);
    }
}
