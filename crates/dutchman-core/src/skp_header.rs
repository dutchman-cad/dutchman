//! The first bytes of a SketchUp file, which hold its name for itself.
//!
//! That is a text of UTF-16 units, after the bytes FF FE FF and one byte for the number of units.
//! Our own fixture `sketchup_box_group.skp` starts this way, with "SketchUp Model". Files are
//! recognized here in every build, also in one that can't read them.

use std::path::Path;

/// What starts the text: its mark, and the number of its units.
const START: &[u8] = &[0xFF, 0xFE, 0xFF, 0x0E];
/// The first text of a SketchUp file.
const NAME: &str = "SketchUp Model";
/// How long both are in the file.
const BYTES: u64 = 32;

/// Whether these are the first bytes of a SketchUp file. More may follow.
fn is_start(bytes: &[u8]) -> bool {
    let name = NAME.encode_utf16().flat_map(u16::to_le_bytes);
    let whole: Vec<u8> = START.iter().copied().chain(name).collect();
    bytes.starts_with(&whole)
}

/// Whether the file at `path` starts as a SketchUp file does. Only a regular file is opened.
pub(crate) fn begins(path: &Path) -> bool {
    use std::io::Read;

    if !std::fs::metadata(path).is_ok_and(|found| found.is_file()) {
        return false;
    }
    let mut start = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(BYTES).read_to_end(&mut start))
        .is_ok_and(|_| is_start(&start))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const BOX: &[u8] = include_bytes!("../tests/fixtures/sketchup_box_group.skp");

    #[test]
    fn a_sketchup_file_is_told_by_its_first_bytes() {
        assert!(is_start(BOX));
        assert!(is_start(&BOX[..BYTES as usize]));
        for other in [
            b"".as_slice(),
            b"PK\x03\x04",
            START,
            &BOX[..BYTES as usize - 1],
            // The same letters, as plain text.
            b"\xff\xfe\xff\x0eSketchUp ModelSketchUp Model",
        ] {
            assert!(!is_start(other), "{other:?}");
        }
    }
}
