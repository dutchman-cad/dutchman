//! Resolve a design received from SolidCraft without trusting paths embedded in it.
use crate::{link, mark, sync};
use std::path::{Path, PathBuf};

/// Find a neighbouring record first, then match the provenance mark in known output folders.
/// Ambiguous matches are refused rather than updating an arbitrary design.
pub fn lookup(design: &Path, folders: &[PathBuf]) -> Option<sync::Entry> {
    if !design
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("sc"))
    {
        return None;
    }
    let absolute = std::path::absolute(design).ok()?;
    let design = absolute.as_path();
    let beside = link::path_for(design);
    if beside.is_file() {
        let entry = sync::read_entry(&beside).ok()?;
        return (entry.output == design).then_some(entry);
    }
    let mark = mark::read(design)?;
    let mut candidates = std::collections::BTreeSet::new();
    for folder in folders {
        candidates.extend(sync::find_records(folder));
    }
    let mut matches = candidates.into_iter().take(10000).filter(|path| {
        use std::io::Read;
        let Ok(file) = std::fs::File::open(path) else {
            return false;
        };
        let mut bytes = Vec::new();
        if file.take((1 << 20) + 1).read_to_end(&mut bytes).is_err() || bytes.len() > 1 << 20 {
            return false;
        }
        let Ok(record) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        if record.get("schema").and_then(serde_json::Value::as_str) != Some(link::SCHEMA) {
            return false;
        }
        let Some(source) = record
            .pointer("/source/path")
            .and_then(serde_json::Value::as_str)
        else {
            return false;
        };
        let Some(folder) = path.parent() else {
            return false;
        };
        let source = folder.join(source);
        record
            .pointer("/source/sha256")
            .and_then(serde_json::Value::as_str)
            == Some(mark.source_sha256.as_str())
            && mark::path_digest(&source) == mark.source_path_sha256
    });
    let found = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    sync::read_entry(&found).ok()
}

/// Remember a record's location without storing the source path inside a shared design.
/// Separate files allow simultaneous conversions to publish locations independently.
pub(crate) fn remember(path: &Path) {
    let Some(config) = crate::sync_state::config_dir() else {
        return;
    };
    let Ok(path) = std::path::absolute(path) else {
        return;
    };
    let directory = config.join("link-locations");
    let Ok(bytes) = serde_json::to_vec(&path) else {
        return;
    };
    if std::fs::create_dir_all(&directory).is_ok() {
        let _ = crate::watch::atomic_write(
            &directory.join(format!("{}.json", mark::path_digest(&path))),
            &bytes,
        );
    }
}

/// Output folders remembered when Dutchman wrote a link record.
pub fn remembered_folders() -> Vec<PathBuf> {
    use std::io::Read;
    let Some(directory) = crate::sync_state::config_dir().map(|p| p.join("link-locations")) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut folders = std::collections::BTreeSet::new();
    for entry in entries.flatten().take(10000) {
        let Ok(file) = std::fs::File::open(entry.path()) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file.take(16384).read_to_end(&mut bytes).is_err() {
            continue;
        }
        if let Ok(path) = serde_json::from_slice::<PathBuf>(&bytes) {
            if path.is_file() {
                if let Some(folder) = path.parent() {
                    folders.insert(folder.to_path_buf());
                }
            }
        }
    }
    folders.into_iter().collect()
}
