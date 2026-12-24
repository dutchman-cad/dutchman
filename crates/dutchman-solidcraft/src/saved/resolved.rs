//! The geometry SolidCraft worked out and saved with a design: where every sketch lies and where
//! every construction axis runs. `document.json` says how each was made, and may still hold a
//! sketch on a face where the face was before a parameter changed; this is where it is now.

use std::collections::HashMap;
use std::io::{Cursor, Read};
#[cfg(not(target_family = "wasm"))]
use std::{path::Path, process::Stdio, time::Duration};

#[cfg(not(target_family = "wasm"))]
use dutchman_core::time::Instant;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::container::{MAX_DOCUMENT, MAX_FILE};
#[cfg(not(target_family = "wasm"))]
use crate::verify;

const MEMBER: &str = "cache/model.json";
/// SolidCraft keys the cache to the document it was worked out from by the SHA-256 of these
/// bytes, and does not use a cache whose key differs.
const DOCUMENT: &str = "document.json";
const FORMAT: &str = "solidcraft-model-cache/";

/// What a saved design says about its own geometry. Empty when it holds none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// By sketch id: `plane` (`origin`, `x_dir`, `y_dir`) and the solved `sketch`.
    pub sketches: HashMap<u64, Value>,
    /// By construction axis id: the origin and direction.
    pub axes: HashMap<u64, ([f64; 3], [f64; 3])>,
    pub kept: Kept,
}

/// What the file holds of its geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kept {
    #[default]
    Nothing,
    /// The geometry of its own document, which is what was read.
    Current,
    /// Geometry, but not of its document: another program changed one of them. None is read.
    Stale,
}

/// The resolved geometry of a `.sc` container. Anything missing, unreadable, or not keyed to the
/// file's own document leaves it empty, and the steps that need it are then refused by name.
pub fn resolved(bytes: &[u8]) -> Resolved {
    if bytes.len() > MAX_FILE || !bytes.starts_with(b"PK") {
        return Resolved::default();
    }
    let Some(cache) =
        member(bytes, MEMBER).and_then(|text| serde_json::from_slice::<Value>(&text).ok())
    else {
        return Resolved::default();
    };
    if belongs(&cache, member(bytes, DOCUMENT).as_deref()) {
        read(&cache)
    } else {
        Resolved {
            kept: Kept::Stale,
            ..Resolved::default()
        }
    }
}

/// The geometry the file holds or, when it holds none for its document, what the SolidCraft CLI
/// at `cli` works out by opening the design and saving a copy in a scratch folder.
#[cfg(not(target_family = "wasm"))]
pub fn resolved_with(cli: &Path, design: &[u8], timeout: Duration) -> Resolved {
    let held = resolved(design);
    if held.kept == Kept::Current || design.len() > MAX_FILE {
        return held;
    }
    saved_again(cli, design, timeout).map_or(held, |copy| resolved(&copy))
}

#[cfg(not(target_family = "wasm"))]
fn saved_again(cli: &Path, design: &[u8], timeout: Duration) -> Option<Vec<u8>> {
    let dir = verify::scratch_folder(cli).ok()?;
    let input = dir
        .path()
        .join(format!("design.{}", verify::evaluator_extension(design)));
    let output = dir.path().join("saved-again.sc");
    std::fs::write(&input, design).ok()?;
    let mut child = verify::spawn(cli, "save a copy of the design", |command| {
        command
            .arg("run")
            .arg("--in")
            .arg(&input)
            .arg("--save")
            .arg(&output)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    })
    .ok()?;
    let status = verify::wait(&mut child, cli, Instant::now().checked_add(timeout)).ok()?;
    if !status.success() {
        return None;
    }
    let mut copy = Vec::new();
    std::fs::File::open(&output)
        .ok()?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut copy)
        .ok()?;
    (copy.len() <= MAX_FILE).then_some(copy)
}

fn member(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let member = archive.by_name(name).ok()?;
    if member.size() > MAX_DOCUMENT {
        return None;
    }
    let mut text = Vec::new();
    member.take(MAX_DOCUMENT + 1).read_to_end(&mut text).ok()?;
    (text.len() as u64 <= MAX_DOCUMENT).then_some(text)
}

fn belongs(cache: &Value, document: Option<&[u8]>) -> bool {
    let format = cache.get("format").and_then(Value::as_str);
    let key = cache.get("document").and_then(Value::as_str);
    format.is_some_and(|format| format.starts_with(FORMAT))
        && document
            .zip(key)
            .is_some_and(|(document, key)| crate::container::hex(&Sha256::digest(document)) == key)
}

fn list<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn vector(value: Option<&Value>) -> Option<[f64; 3]> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

fn read(cache: &Value) -> Resolved {
    let sketches = list(cache, "/model/sketches")
        .iter()
        .filter_map(|sketch| Some((sketch.get("feature")?.as_u64()?, sketch.clone())))
        .collect();
    // The last state holds every construction of the whole history.
    let axes = list(cache, "/model/states")
        .last()
        .map_or(&[] as &[Value], |state| list(state, "/construct"))
        .iter()
        .filter_map(|made| {
            let axis = made.pointer("/geom/Axis")?;
            let line = (vector(axis.get("origin"))?, vector(axis.get("dir"))?);
            Some((made.get("feature")?.as_u64()?, line))
        })
        .collect();
    Resolved {
        sketches,
        axes,
        kept: Kept::Current,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use serde_json::json;

    use super::*;

    fn design(document: &[u8], cache: &Value) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(DOCUMENT, options).unwrap();
        zip.write_all(document).unwrap();
        zip.start_file(MEMBER, options).unwrap();
        zip.write_all(&serde_json::to_vec(cache).unwrap()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn sketch_planes_and_axes_are_read_from_the_cache_of_the_same_document() {
        let cache = json!({
            "format": "solidcraft-model-cache/10",
            "document": crate::container::hex(&Sha256::digest(b"{}")),
            "model": {
                "sketches": [{"feature": 2, "plane": {"origin": [0, 0, 25]}}],
                "states": [{"construct": []}, {"construct": [
                    {"feature": 3, "geom": {"Axis": {"origin": [1, 2, 3], "dir": [0, 0, 1]}}},
                    {"feature": 4, "geom": {"Plane": {}}}]}]}});
        let found = resolved(&design(b"{}", &cache));
        assert_eq!(found.sketches.keys().collect::<Vec<_>>(), [&2]);
        assert_eq!(
            found.axes,
            HashMap::from([(3, ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]))])
        );
        let edited = resolved(&design(b"{\"params\":[]}", &cache));
        assert_eq!(edited.kept, Kept::Stale);
        assert!(edited.sketches.is_empty() && edited.axes.is_empty());
        assert_eq!(resolved(b"{}"), Resolved::default());
    }
}
