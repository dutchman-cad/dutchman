//! Bounded fingerprints for whole ODB++ job folders. No native contents are decoded here.

use std::fs::Metadata;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use sha2::{Digest, Sha256};

const CHANGED: &str = "The ODB++ job changed while it was being read. Wait for the save to finish and try sync again.";

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub digest: String,
    pub tree: Tree,
}

#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub stamp: String,
    pub size: u64,
    pub modified: SystemTime,
    files: Vec<(String, PathBuf, Metadata)>,
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn text(hash: &mut Sha256, value: &str) {
    hash.update((value.len() as u64).to_le_bytes());
    hash.update(value.as_bytes());
}

fn metadata(hash: &mut Sha256, meta: &Metadata) -> Result<SystemTime, String> {
    hash.update([u8::from(meta.is_dir())]);
    hash.update(meta.len().to_le_bytes());
    let modified = meta.modified().map_err(|e| e.to_string())?;
    // Full precision for the quick comparison, including files replaced under the same name.
    text(hash, &format!("{modified:?}/{:?}", meta.created().ok()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(meta.dev().to_le_bytes());
        hash.update(meta.ino().to_le_bytes());
        hash.update(meta.ctime().to_le_bytes());
        hash.update(meta.ctime_nsec().to_le_bytes());
    }
    Ok(modified)
}

// Open each component without following links; nonblocking mode also prevents a raced
// replacement with a FIFO from leaving a scan waiting for a writer.
#[cfg(unix)]
fn open(root: &Path, path: &Path) -> std::io::Result<std::fs::File> {
    use rustix::fs::{openat, Mode, OFlags, CWD};
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut fd = openat(CWD, root, flags | OFlags::DIRECTORY, Mode::empty())?;
    let relative = path.strip_prefix(root).map_err(std::io::Error::other)?;
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let extra = if parts.peek().is_some() {
            OFlags::DIRECTORY
        } else {
            OFlags::empty()
        };
        fd = openat(&fd, part.as_os_str(), flags | extra, Mode::empty())?;
    }
    Ok(fd.into())
}

#[cfg(not(unix))]
fn open(_root: &Path, path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    options.open(path)
}

impl Tree {
    /// Metadata only: directories count too, so a nested save starts the settle period.
    pub fn read(root: &Path) -> Result<Self, String> {
        let entries = dutchman_core::module::odb_job_entries(root).map_err(|e| e.to_string())?;
        let mut sorted = Vec::with_capacity(entries.len());
        for (path, meta) in entries {
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let name = relative.components().map(|c| {
                c.as_os_str().to_str().ok_or_else(|| "An ODB++ job path cannot be read as UTF-8. Rename that entry and try sync again.".to_owned())
            }).collect::<Result<Vec<_>, _>>()?.join("/");
            sorted.push((name, path, meta));
        }
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut hash = Sha256::new();
        let mut size = 0u64;
        let mut modified = SystemTime::UNIX_EPOCH;
        let mut files = Vec::new();
        for (name, path, meta) in sorted {
            text(&mut hash, &name);
            modified = modified.max(metadata(&mut hash, &meta)?);
            if meta.is_file() {
                size = size
                    .checked_add(meta.len())
                    .ok_or("The ODB++ job exceeds the input size limit; choose a smaller job")?;
                files.push((name, path, meta));
            }
        }
        Ok(Self {
            stamp: hex(hash.finalize()),
            size,
            modified,
            files,
        })
    }

    pub fn unchanged(&self, record: &Value) -> bool {
        let safe = self.modified.checked_add(Duration::from_secs(2));
        record
            .pointer("/source/odb_job/stamp")
            .and_then(Value::as_str)
            == Some(self.stamp.as_str())
            && safe.is_some_and(|time| {
                record
                    .pointer("/source/read_at")
                    .and_then(Value::as_str)
                    .is_some_and(|read| crate::link::rfc3339(time).as_str() <= read)
            })
    }

    pub fn fingerprint(self, root: &Path) -> Result<Snapshot, String> {
        self.fingerprint_with(root, || {})
    }

    fn fingerprint_with(self, root: &Path, after_read: impl FnOnce()) -> Result<Snapshot, String> {
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        for (name, path, before) in &self.files {
            let file = open(root, path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    CHANGED.to_owned()
                } else {
                    format!("Cannot read ODB++ job entry {}: {e}. Check its permissions and try sync again.", path.display())
                }
            })?;
            let mut opened = Sha256::new();
            let opened_meta = file.metadata().map_err(|e| e.to_string())?;
            if !opened_meta.is_file() {
                return Err(CHANGED.to_owned());
            }
            metadata(&mut opened, &opened_meta)?;
            let mut expected = Sha256::new();
            metadata(&mut expected, before)?;
            if opened.finalize() != expected.finalize() {
                return Err(CHANGED.to_owned());
            }
            let mut content = Sha256::new();
            let mut bytes = 0u64;
            // One extra byte detects growth without reading beyond the original budget.
            let limit = before.len().checked_add(1).ok_or(CHANGED)?;
            let mut reader = (&file).take(limit);
            loop {
                let n = reader.read(&mut buffer).map_err(|e| format!("Cannot read ODB++ job entry {}: {e}. Try sync again after the save finishes.", path.display()))?;
                if n == 0 {
                    break;
                }
                bytes = bytes.checked_add(n as u64).ok_or(CHANGED)?;
                content.update(buffer.get(..n).ok_or(CHANGED)?);
            }
            let mut closed = Sha256::new();
            let final_meta = file.metadata().map_err(|e| e.to_string())?;
            metadata(&mut closed, &final_meta)?;
            let mut original = Sha256::new();
            metadata(&mut original, before)?;
            if bytes != before.len() || closed.finalize() != original.finalize() {
                return Err(CHANGED.to_owned());
            }
            text(&mut hash, name);
            hash.update(bytes.to_le_bytes());
            hash.update(content.finalize());
        }
        after_read();
        let after = Self::read(root)?;
        if self.stamp != after.stamp {
            return Err(CHANGED.to_owned());
        }
        Ok(Snapshot {
            digest: hex(hash.finalize()),
            tree: self,
        })
    }
}

impl Snapshot {
    pub fn read(root: &Path) -> Result<Self, String> {
        Tree::read(root)?.fingerprint(root)
    }

    /// Before publishing a staged conversion, refuse a job saved during conversion too.
    pub fn verify(&self, root: &Path) -> Result<(), String> {
        if Tree::read(root)?.stamp != self.tree.stamp {
            return Err(CHANGED.to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(root: &Path) -> PathBuf {
        let job = root.join("job");
        std::fs::create_dir_all(job.join("matrix")).unwrap();
        std::fs::create_dir_all(job.join("steps")).unwrap();
        std::fs::write(job.join("matrix/matrix"), "matrix").unwrap();
        job
    }

    #[test]
    fn odb_job_fingerprint_uses_sorted_relative_paths_sizes_and_content_digests() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        std::fs::write(job.join("steps/z"), b"last").unwrap();
        std::fs::write(job.join("steps/a"), b"first").unwrap();
        let snapshot = Snapshot::read(&job).unwrap();
        let mut expected = Sha256::new();
        for (name, bytes) in [
            ("matrix/matrix", b"matrix".as_slice()),
            ("steps/a", b"first"),
            ("steps/z", b"last"),
        ] {
            text(&mut expected, name);
            expected.update((bytes.len() as u64).to_le_bytes());
            expected.update(Sha256::digest(bytes));
        }
        assert_eq!(snapshot.digest, hex(expected.finalize()));
        let moved = dir.path().join("moved");
        std::fs::rename(&job, &moved).unwrap();
        assert_eq!(Snapshot::read(&moved).unwrap().digest, snapshot.digest);
        std::fs::rename(moved.join("steps/z"), moved.join("steps/y")).unwrap();
        assert_ne!(Snapshot::read(&moved).unwrap().digest, snapshot.digest);
    }

    #[test]
    fn odb_job_metadata_shortcut_requires_all_entries_and_a_safe_read_time() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        let tree = Tree::read(&job).unwrap();
        let record = json!({"source": {"odb_job": {"stamp": tree.stamp}, "read_at": crate::link::rfc3339(tree.modified + Duration::from_secs(4))}});
        assert!(tree.unchanged(&record));
        let mut recent = record.clone();
        recent["source"]["read_at"] = json!(crate::link::rfc3339(tree.modified));
        assert!(!tree.unchanged(&recent));
        std::fs::write(job.join("steps/new"), b"").unwrap();
        assert!(!Tree::read(&job).unwrap().unchanged(&record));
    }

    #[test]
    fn odb_job_changes_during_read_are_named_failures() {
        for action in ["edit", "add", "remove", "grow", "deepen"] {
            let dir = tempfile::tempdir().unwrap();
            let job = job(dir.path());
            let path = job.join("steps/data");
            std::fs::write(&path, b"before").unwrap();
            let before = Tree::read(&job).unwrap();
            let result = before.fingerprint_with(&job, || match action {
                "edit" => std::fs::write(&path, b"edited").unwrap(),
                "add" => std::fs::write(job.join("steps/extra"), b"").unwrap(),
                "remove" => std::fs::remove_file(&path).unwrap(),
                "grow" => std::fs::File::create(job.join("big"))
                    .unwrap()
                    .set_len(dutchman_core::MAX_INPUT_BYTES)
                    .unwrap(),
                "deepen" => {
                    std::fs::create_dir_all(job.join("steps").join(vec!["d"; 33].join("/")))
                        .unwrap()
                }
                _ => {}
            });
            let why = result.unwrap_err();
            assert!(
                why.contains(match action {
                    "grow" => "input limit",
                    "deepen" => "32 folder levels",
                    _ => "changed while it was being read",
                }),
                "{why}"
            );
        }
    }

    #[test]
    fn odb_job_changed_between_scan_and_open_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        let tree = Tree::read(&job).unwrap();
        std::fs::write(job.join("matrix/matrix"), b"replacement").unwrap();
        assert!(tree
            .fingerprint(&job)
            .unwrap_err()
            .contains("changed while it was being read"));
    }
}
