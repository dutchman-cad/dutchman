//! Opens a saved design: a zip holding `document.json`, or a bare JSON design. Every size a
//! file states is capped before anything is read.

use std::io::{Cursor, Read, Write};

use dutchman_core::Error;
use serde_json::Value;

use super::unreadable;

/// The largest design file read.
pub(super) const MAX_FILE: usize = 256 << 20;
/// The largest `document.json` read.
pub(super) const MAX_DOCUMENT: u64 = 64 << 20;
const MAX_MEMBERS: usize = 10_000;
/// A document over this size may not be packed tighter than [`MAX_RATIO`].
const RATIO_FLOOR: u64 = 1 << 20;
const MAX_RATIO: u64 = 200;

pub(super) fn document(bytes: &[u8]) -> Result<Value, Error> {
    if bytes.len() > MAX_FILE {
        return Err(unreadable("designs over 256 MiB are not supported yet"));
    }
    if !bytes.starts_with(b"PK") {
        if bytes.len() as u64 > MAX_DOCUMENT {
            return Err(unreadable(
                "designs over 64 MiB of JSON are not supported yet",
            ));
        }
        return parse(bytes);
    }
    let failure = |err: zip::result::ZipError| {
        unreadable(format!(
            "this SolidCraft container could not be opened: {err}"
        ))
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(failure)?;
    if archive.len() > MAX_MEMBERS {
        return Err(unreadable(
            "containers with more than 10000 members are not supported yet",
        ));
    }
    let member = archive.by_name("document.json").map_err(|_| {
        unreadable("this file has no document.json, so it is not a SolidCraft design")
    })?;
    let size = member.size();
    if size > MAX_DOCUMENT {
        return Err(unreadable(
            "designs over 64 MiB of JSON are not supported yet",
        ));
    }
    if size > RATIO_FLOOR && size / member.compressed_size().max(1) > MAX_RATIO {
        return Err(unreadable(
            "document.json is packed more tightly than a design would be, so it was not unpacked",
        ));
    }
    let mut text = Vec::new();
    member
        .take(MAX_DOCUMENT + 1)
        .read_to_end(&mut text)
        .map_err(|err| unreadable(format!("document.json could not be read: {err}")))?;
    if text.len() as u64 > MAX_DOCUMENT {
        return Err(unreadable(
            "designs over 64 MiB of JSON are not supported yet",
        ));
    }
    parse(&text)
}

/// The design `bytes` with `document` as its `document.json`, and every other member as it is.
pub(super) fn with_document(bytes: &[u8], document: &Value) -> Result<Vec<u8>, Error> {
    let failure = |err: &dyn std::fmt::Display| {
        unreadable(format!(
            "this SolidCraft design could not be changed: {err}"
        ))
    };
    let text = serde_json::to_vec(document).map_err(|err| failure(&err))?;
    if !bytes.starts_with(b"PK") {
        return Ok(text);
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|err| failure(&err))?;
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let member = archive.by_index_raw(index).map_err(|err| failure(&err))?;
        let replaced = member.name().map_err(|err| failure(&err))? == "document.json";
        if replaced {
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            out.start_file("document.json", options)
                .map_err(|err| failure(&err))?;
            out.write_all(&text).map_err(|err| failure(&err))?;
        } else {
            out.raw_copy_file(member).map_err(|err| failure(&err))?;
        }
    }
    Ok(out.finish().map_err(|err| failure(&err))?.into_inner())
}

/// serde_json refuses nesting past 128 levels, which bounds every later walk.
fn parse(bytes: &[u8]) -> Result<Value, Error> {
    serde_json::from_slice(bytes)
        .map_err(|err| unreadable(format!("this SolidCraft design could not be read: {err}")))
}
