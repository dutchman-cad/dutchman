//! What the desktop app's Electronics updater and `dutchman module install` both need to turn a
//! downloaded module into one program: the platform ids a module's files are named by, and a
//! bounded reader that takes exactly one program out of a `.zip` or `.tar.gz` without ever
//! unpacking paths or links onto disk.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// The platform ids module downloads are named by.
pub const PLATFORMS: [&str; 4] = [
    "x86_64-pc-windows-msvc",
    "macos-universal",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];

/// The most bytes of one module's program.
pub const MAX_PROGRAM: u64 = 256 << 20;

/// The most entries an archive may hold.
const MAX_ENTRIES: usize = 1024;

/// The platform id for an operating system, architecture, and C environment, if there is a build.
pub fn target(os: &str, arch: &str, env: &str) -> Option<&'static str> {
    match (os, arch, env) {
        ("windows", "x86_64", "msvc") => Some("x86_64-pc-windows-msvc"),
        ("macos", "x86_64" | "aarch64", _) => Some("macos-universal"),
        ("linux", "x86_64", "gnu") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64", "gnu") => Some("aarch64-unknown-linux-gnu"),
        _ => None,
    }
}

/// The platform id of this computer, if there is a build for it.
pub fn platform() -> Option<&'static str> {
    let env = if cfg!(target_env = "gnu") {
        "gnu"
    } else if cfg!(target_env = "msvc") {
        "msvc"
    } else {
        ""
    };
    target(std::env::consts::OS, std::env::consts::ARCH, env)
}

/// Why a program could not be taken out of an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    /// More entries than the limit allows.
    TooManyEntries,
    /// The archive would unpack to more than the limit.
    TooLarge,
    /// A tar header could not be read.
    HeaderUnreadable,
    /// The archive could not be read; carries the reader's own words.
    Unreadable(String),
    /// The program is not in the archive.
    ProgramMissing,
    /// The program is larger than the limit.
    ProgramTooLarge,
    /// The program is not a regular file (a link, a folder).
    NotRegular,
    /// The archive ended before the program did.
    EndedEarly,
    /// The archive holds something besides the program (only when exactly one entry is allowed).
    ExtraEntries,
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyEntries => f.write_str("the archive has too many entries"),
            Self::TooLarge => f.write_str("the archive is too large"),
            Self::HeaderUnreadable => f.write_str("the archive could not be read"),
            Self::Unreadable(why) => f.write_str(why),
            Self::ProgramMissing => f.write_str("the program is missing from the archive"),
            Self::ProgramTooLarge => f.write_str("the program is too large"),
            Self::NotRegular => f.write_str("the program in the archive is not a regular file"),
            Self::EndedEarly => f.write_str("the archive ended early"),
            Self::ExtraEntries => f.write_str("the archive holds more than the program"),
        }
    }
}

fn unreadable(error: impl ToString) -> ArchiveError {
    ArchiveError::Unreadable(error.to_string())
}

/// Reads the entry named exactly `expected` out of the archive at `archive` (a zip when `zip`,
/// else a gzipped tar), up to `limit` bytes, and returns its contents. With `only`, the program
/// must be the archive's single entry: anything else is refused. Never writes to disk.
pub fn extract(
    archive: &Path,
    expected: &str,
    zip: bool,
    only: bool,
    limit: u64,
) -> Result<Vec<u8>, ArchiveError> {
    let file = std::fs::File::open(archive).map_err(unreadable)?;
    if zip {
        extract_zip(file, expected, only, limit)
    } else {
        extract_tar(file, expected, only, limit)
    }
}

fn extract_zip(
    file: std::fs::File,
    expected: &str,
    only: bool,
    limit: u64,
) -> Result<Vec<u8>, ArchiveError> {
    let mut zip = zip::ZipArchive::new(file).map_err(unreadable)?;
    if zip.len() > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries);
    }
    if only && zip.len() != 1 {
        return Err(ArchiveError::ExtraEntries);
    }
    let entry = zip.by_name(expected).map_err(|error| {
        if only {
            ArchiveError::ProgramMissing
        } else {
            unreadable(error)
        }
    })?;
    if !entry.is_file() {
        return Err(ArchiveError::ProgramMissing);
    }
    let mut bytes = Vec::new();
    entry
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(ArchiveError::ProgramTooLarge);
    }
    Ok(bytes)
}

fn extract_tar(
    file: std::fs::File,
    expected: &str,
    only: bool,
    limit: u64,
) -> Result<Vec<u8>, ArchiveError> {
    // Read bounded tar records, never unpack paths or links onto disk.
    let mut tar = flate2::read::GzDecoder::new(file).take(limit.saturating_add(1));
    let mut total = 0u64;
    for _ in 0..MAX_ENTRIES {
        let mut header = [0u8; 512];
        tar.read_exact(&mut header).map_err(unreadable)?;
        total = total
            .checked_add(512)
            .filter(|n| *n <= limit)
            .ok_or(ArchiveError::TooLarge)?;
        if header.iter().all(|b| *b == 0) {
            return Err(ArchiveError::ProgramMissing);
        }
        let field = |start, end| header.get(start..end).ok_or(ArchiveError::HeaderUnreadable);
        let name = std::str::from_utf8(field(0, 100)?)
            .map_err(unreadable)?
            .trim_end_matches('\0');
        let size = u64::from_str_radix(
            std::str::from_utf8(field(124, 136)?)
                .map_err(unreadable)?
                .trim_matches(['\0', ' ']),
            8,
        )
        .map_err(unreadable)?;
        let padded = size
            .checked_add(511)
            .map(|n| n / 512 * 512)
            .ok_or(ArchiveError::TooLarge)?;
        total = total
            .checked_add(padded)
            .filter(|n| *n <= limit)
            .ok_or(ArchiveError::TooLarge)?;
        if name == expected {
            if !matches!(header.get(156), Some(0 | b'0')) {
                return Err(ArchiveError::NotRegular);
            }
            let mut bytes = Vec::new();
            tar.by_ref()
                .take(size)
                .read_to_end(&mut bytes)
                .map_err(unreadable)?;
            if bytes.len() as u64 != size {
                return Err(ArchiveError::EndedEarly);
            }
            if only {
                finish_tar(&mut tar, padded.saturating_sub(size))?;
            }
            return Ok(bytes);
        }
        if only {
            return Err(ArchiveError::ExtraEntries);
        }
        std::io::copy(&mut tar.by_ref().take(padded), &mut std::io::sink()).map_err(unreadable)?;
    }
    Err(ArchiveError::TooManyEntries)
}

/// After the program's data: skips its padding and requires the archive to end there.
fn finish_tar(tar: &mut impl Read, padding: u64) -> Result<(), ArchiveError> {
    std::io::copy(&mut tar.by_ref().take(padding), &mut std::io::sink()).map_err(unreadable)?;
    let mut next = [0u8; 512];
    match tar.read_exact(&mut next) {
        Ok(()) if next.iter().all(|b| *b == 0) => Ok(()),
        Ok(()) => Err(ArchiveError::ExtraEntries),
        // Some writers leave out the closing blocks.
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(()),
        Err(error) => Err(unreadable(error)),
    }
}

/// The SHA-256 of `bytes`, as 64 lowercase hex digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The SHA-256 of the file at `path`, as 64 lowercase hex digits, and its length. Refuses a file
/// longer than `limit` without reading past it.
pub fn sha256_file(path: &Path, limit: u64) -> Result<(String, u64), String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut reader = file.take(limit.saturating_add(1));
    let mut digest = Sha256::new();
    let mut length = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if n == 0 {
            break;
        }
        let chunk = buffer.get(..n).ok_or("the file could not be read")?;
        digest.update(chunk);
        length = length.saturating_add(n as u64);
    }
    if length > limit {
        return Err("the file is larger than expected".into());
    }
    let hex = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tar_gz(entries: &[(&str, u8, &[u8])], close: bool) -> Vec<u8> {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        for (name, kind, body) in entries {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            let size = format!("{:011o}\0", body.len());
            header[124..136].copy_from_slice(size.as_bytes());
            header[156] = *kind;
            header[257..263].copy_from_slice(b"ustar\0");
            header[148..156].fill(b' ');
            let sum: u64 = header.iter().map(|b| u64::from(*b)).sum();
            header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            gzip.write_all(&header).unwrap();
            gzip.write_all(body).unwrap();
            let pad = (512 - body.len() % 512) % 512;
            gzip.write_all(&vec![0; pad]).unwrap();
        }
        if close {
            gzip.write_all(&[0; 1024]).unwrap();
        }
        gzip.finish().unwrap()
    }

    fn stored(dir: &Path, bytes: &[u8]) -> std::path::PathBuf {
        let path = dir.join("archive");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn platforms_are_named_the_same_everywhere() {
        for (os, arch, env, want) in [
            ("windows", "x86_64", "msvc", "x86_64-pc-windows-msvc"),
            ("macos", "aarch64", "", "macos-universal"),
            ("linux", "x86_64", "gnu", "x86_64-unknown-linux-gnu"),
            ("linux", "aarch64", "gnu", "aarch64-unknown-linux-gnu"),
        ] {
            assert_eq!(target(os, arch, env), Some(want));
            assert!(PLATFORMS.contains(&want));
        }
        assert_eq!(target("linux", "riscv64", "gnu"), None);
        assert_eq!(target("linux", "x86_64", "musl"), None);
    }

    #[test]
    fn a_tar_gives_up_only_the_named_program() {
        let dir = tempfile::tempdir().unwrap();
        let archive = stored(
            dir.path(),
            &tar_gz(
                &[
                    ("other", b'0', b"x".as_slice()),
                    ("dutchman-a", b'0', b"program".as_slice()),
                ],
                true,
            ),
        );
        assert_eq!(
            extract(&archive, "dutchman-a", false, false, 1 << 20).unwrap(),
            b"program"
        );
        assert_eq!(
            extract(&archive, "dutchman-a", false, true, 1 << 20),
            Err(ArchiveError::ExtraEntries)
        );
        assert_eq!(
            extract(&archive, "missing", false, false, 1 << 20),
            Err(ArchiveError::ProgramMissing)
        );
    }

    #[test]
    fn a_single_program_tar_is_accepted_with_or_without_closing_blocks() {
        let dir = tempfile::tempdir().unwrap();
        for close in [true, false] {
            let archive = stored(
                dir.path(),
                &tar_gz(&[("dutchman-a", b'0', b"program".as_slice())], close),
            );
            assert_eq!(
                extract(&archive, "dutchman-a", false, true, 1 << 20).unwrap(),
                b"program"
            );
        }
    }

    #[test]
    fn a_tar_link_or_a_second_entry_after_the_program_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let link = stored(
            dir.path(),
            &tar_gz(&[("dutchman-a", b'2', b"".as_slice())], true),
        );
        assert_eq!(
            extract(&link, "dutchman-a", false, true, 1 << 20),
            Err(ArchiveError::NotRegular)
        );
        let two = stored(
            dir.path(),
            &tar_gz(
                &[
                    ("dutchman-a", b'0', b"p".as_slice()),
                    ("extra", b'0', b"x".as_slice()),
                ],
                true,
            ),
        );
        assert_eq!(
            extract(&two, "dutchman-a", false, true, 1 << 20),
            Err(ArchiveError::ExtraEntries)
        );
    }

    #[test]
    fn a_program_over_the_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let archive = stored(
            dir.path(),
            &tar_gz(&[("dutchman-a", b'0', [7u8; 4096].as_slice())], true),
        );
        assert_eq!(
            extract(&archive, "dutchman-a", false, true, 2048),
            Err(ArchiveError::TooLarge)
        );
    }

    #[test]
    fn a_zip_must_hold_exactly_the_program_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("module.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("dutchman-a", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"program").unwrap();
        zip.finish().unwrap();
        assert_eq!(
            extract(&path, "dutchman-a", true, true, 1 << 20).unwrap(),
            b"program"
        );
        assert_eq!(
            extract(&path, "other", true, true, 1 << 20),
            Err(ArchiveError::ProgramMissing)
        );
        let two = dir.path().join("two.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&two).unwrap());
        for name in ["dutchman-a", "readme"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();
        assert_eq!(
            extract(&two, "dutchman-a", true, true, 1 << 20),
            Err(ArchiveError::ExtraEntries)
        );
        assert!(extract(&two, "dutchman-a", true, false, 1 << 20).is_ok());
    }

    #[test]
    fn hashes_agree_for_bytes_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = stored(dir.path(), b"abc");
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256_hex(b"abc"), expected);
        assert_eq!(sha256_file(&path, 10).unwrap(), (expected.to_owned(), 3));
        assert!(sha256_file(&path, 2).is_err());
    }
}
