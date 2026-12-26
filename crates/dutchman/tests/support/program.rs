//! Executable fixtures shared by CLI and desktop tests. Include only in test targets.
// Each test target includes this file but may use only part of its interface.
#![allow(dead_code, clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::Path;

/// Write in a separate process: a sibling test's fork must never inherit the writer.
/// Closing or syncing a writer in this process does not close an inherited descriptor.
pub fn write_program(path: &Path, contents: impl AsRef<[u8]>) {
    #[cfg(unix)]
    publish(path, |sink| {
        std::io::Write::write_all(sink, contents.as_ref())
    });
    #[cfg(not(unix))]
    std::fs::write(path, contents).unwrap();
}

/// Copy a compiled test program with the same protection as a generated script.
pub fn copy_program(source: impl AsRef<Path>, path: &Path) {
    #[cfg(unix)]
    publish(path, |sink| {
        std::io::copy(&mut std::fs::File::open(source)?, sink).map(|_| ())
    });
    #[cfg(not(unix))]
    std::fs::copy(source, path).unwrap();
}

#[cfg(unix)]
fn publish(path: &Path, write: impl FnOnce(&mut std::process::ChildStdin) -> std::io::Result<()>) {
    use std::process::{Command, Stdio};

    // Creating a directory opens no writable program handle in the test runner.
    let stage = tempfile::tempdir_in(path.parent().unwrap()).unwrap();
    let program = stage.path().join("program");
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            "/bin/cat > \"$1\" && /bin/chmod 755 \"$1\"",
            "fixture-writer",
        ])
        .arg(&program)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let written = write(&mut child.stdin.take().unwrap());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    written.unwrap();
    // The writer and any descriptors inherited by its own children are now gone.
    // A fresh inode also allows replacing a fixture still held open by a writer.
    std::fs::rename(program, path).unwrap();
}

/// Isolate a test whose executable is written inside product code we cannot change here.
/// Return true in the parent after checking the child's assertions. Other tests stay parallel.
#[cfg(unix)]
pub fn isolate() -> bool {
    const CHILD: &str = "DUTCHMAN_TEST_PROGRAM_CHILD";
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return false;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, name)
        .status()
        .unwrap();
    assert!(status.success(), "isolated test {name}: {status}");
    true
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn publishing_a_program_replaces_a_busy_inode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("busy program");
        write_program(&path, "#!/bin/sh\nexit 9\n");
        // Deliberately pass a writer to a child, then close the parent's copy. Its stdin
        // pipe keeps that inherited descriptor alive without a scheduling race or sleep.
        let writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let mut holder = Command::new("/bin/sh")
            .args(["-c", "read -r release"])
            .stdin(Stdio::piped())
            .stdout(writer)
            .spawn()
            .unwrap();
        assert_eq!(
            Command::new(&path).spawn().unwrap_err().raw_os_error(),
            Some(26)
        );
        write_program(&path, "#!/bin/sh\nexit 7\n");
        assert_eq!(Command::new(&path).status().unwrap().code(), Some(7));
        use std::io::Write;
        holder
            .stdin
            .take()
            .unwrap()
            .write_all(b"release\n")
            .unwrap();
        assert!(holder.wait().unwrap().success());
    }

    #[test]
    fn published_scripts_keep_their_path_arguments_and_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("program with ' spaces");
        write_program(&path, "#!/bin/sh\nprintf '%s\\n' \"$0\" \"$1\"\ncat\n");
        use std::io::Write;
        let mut child = Command::new(&path)
            .arg("a b")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"input\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stdout,
            format!("{}\na b\ninput\n", path.display()).as_bytes()
        );
        let copy = dir.path().join("copy");
        copy_program(&path, &copy);
        assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(path).unwrap());
    }
}
