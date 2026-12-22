//! Synthetic inputs exercise user-facing failures through the real executable.
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d")
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dutchman"));
    command
        .env("DUTCHMAN_SOLIDCRAFT_SEARCH", "none")
        .env("DUTCHMAN_NO_TRASH", "1");
    command
}

fn check(output: Output, code: i32, happened: &str, next: &str) {
    let text = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{text}");
    assert!(text.contains(happened), "{text}");
    assert!(text.contains(next), "{text}");
    for internal in [
        "Error: Os {",
        "Os { code:",
        "Io {",
        "UnknownFormat",
        "PermissionDenied",
        "NotFound",
        "ParseIntError",
        "ParseFloatError",
        "ErrorKind",
    ] {
        assert!(!text.contains(internal), "{internal}: {text}");
    }
}

#[test]
fn missing_file_explains_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.solidcraft");
    check(
        command()
            .arg("convert")
            .arg(dir.path().join("missing.f3d"))
            .arg(&output)
            .output()
            .unwrap(),
        1,
        "missing.f3d",
        "Check the file path",
    );
    assert!(!output.exists());
}

#[test]
fn unsupported_format_explains_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("synthetic.unknown-format");
    std::fs::write(&input, b"synthetic unsupported input").unwrap();
    check(
        command()
            .arg("convert")
            .arg(input)
            .arg(dir.path().join("out.solidcraft"))
            .output()
            .unwrap(),
        1,
        "does not convert this kind of file",
        "Export a supported format",
    );
}

#[test]
fn bad_option_value_explains_recovery() {
    check(
        command()
            .args(["convert", "--preset", "not-a-preset", "part.f3d"])
            .output()
            .unwrap(),
        2,
        "invalid value",
        "possible values",
    );
}

#[cfg(unix)]
fn permission_command() -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = command();
    // Root can read mode-000 files and write mode-555 folders. Only the child
    // drops privileges; synthetic inputs are placed in a traversable directory.
    if rustix::process::geteuid().as_raw() == 0 {
        command.gid(65534).uid(65534);
    }
    command
}

#[cfg(unix)]
#[test]
fn unreadable_file_explains_recovery() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let input = dir.path().join("unreadable.f3d");
    std::fs::copy(fixture(), &input).unwrap();
    std::fs::set_permissions(&input, std::fs::Permissions::from_mode(0o000)).unwrap();
    check(
        permission_command()
            .arg("convert")
            .arg(input)
            .arg(dir.path().join("out.solidcraft"))
            .output()
            .unwrap(),
        1,
        "unreadable.f3d",
        "Check file and folder permissions",
    );
}

#[cfg(unix)]
#[test]
fn unwritable_output_folder_explains_recovery() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let input = dir.path().join("cube.f3d");
    std::fs::copy(fixture(), &input).unwrap();
    std::fs::set_permissions(&input, std::fs::Permissions::from_mode(0o644)).unwrap();
    let folder = dir.path().join("read-only");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let output = folder.join("out.solidcraft");
    let result = permission_command()
        .args(["convert", "--no-verify"])
        .arg(input)
        .arg(&output)
        .output()
        .unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    check(
        result,
        1,
        "cannot write to output folder",
        "choose a writable output folder",
    );
    assert!(!output.exists());
}
