//! What the tests share: the example folders, folders of their own, and small documents.

#![allow(dead_code)] // Each test file uses some of it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{json, Value};

/// `docs/examples/module-history`.
pub fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/module-history")
}

/// Every file with this name under the example folders.
pub fn example_files(name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![examples()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|found| found == name) {
                found.push(path);
            }
        }
    }
    assert!(!found.is_empty(), "no {name} in the examples");
    found.sort();
    found
}

/// A folder of one test, removed when the test ends.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("dutchman-module-test-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn put(&self, name: &str, document: &Value) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, document.to_string()).unwrap();
    }

    /// A folder with a small design in it.
    pub fn with(history: &Value) -> Self {
        let folder = Self::new();
        folder.put("manifest.json", &manifest());
        folder.put("history.json", history);
        folder
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn manifest() -> Value {
    json!({
        "schema": "dutchman.handover/1", "name": "part", "source": {"format": "made_up"},
        "units": {"length": "mm", "angle": "rad"}, "history": "history.json", "shape": null,
        "shape_missing": "the design has no body", "steps": {"total": 0, "unread": 0}
    })
}

pub fn history(steps: Value) -> Value {
    json!({
        "schema": "dutchman.history/1", "source": {"format": "made_up", "name": "part"},
        "units": {"length": "mm", "angle": "rad"}, "state": "read", "parameters": [],
        "sketches": [], "steps": steps, "bodies": [], "notes": []
    })
}

pub fn step(id: &str, operation: Value) -> Value {
    json!({"id": id, "name": id, "suppressed": null, "rolled_back": false, "operation": operation})
}

pub fn assembly(parts: Value, instances: Value) -> Value {
    json!({
        "schema": "dutchman.assembly/1", "name": "frame", "source": {"format": "made_up"},
        "units": {"length": "mm", "angle": "rad"}, "parts": parts, "own_part": null,
        "instances": instances, "held": [], "joints": "not_described", "joints_in_source": 0
    })
}

/// Puts the three documents of an assembly in the folder `name` of `folder`.
pub fn put_assembly(folder: &Folder, name: &str, document: &Value) {
    let mut manifest = manifest();
    manifest["kind"] = json!("assembly");
    manifest["assembly"] = json!("assembly.json");
    folder.put(&format!("{name}/manifest.json"), &manifest);
    folder.put(&format!("{name}/history.json"), &history(json!([])));
    folder.put(&format!("{name}/assembly.json"), document);
}

pub fn part(id: &str, kind: &str) -> Value {
    json!({
        "id": id, "name": id, "kind": kind, "state": "handed_over",
        "folder": format!("parts/{id}"), "steps": {"total": 0, "unread": 0},
        "history_withheld": null
    })
}

pub fn at(id: &str, part: &str, origin: [f64; 3]) -> Value {
    json!({
        "id": id, "name": null, "part": part, "visible": true, "state": "placed",
        "placement": {"origin": origin, "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
                      "z_axis": [0, 0, 1]}
    })
}
