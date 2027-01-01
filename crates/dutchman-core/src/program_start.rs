//! Starting programs we have just written, whose write handles may briefly outlive the write.

use std::io;
use std::process::{Child, Command};
use std::time::Duration;

use crate::time::Instant;

/// Starts `command`, retrying only when the program file is still open for writing
/// ("text file busy"). Use this for programs we write ourselves, not installed tools.
///
/// There are nine attempts, with doubling waits from 10 ms (2.55 s in all). `deadline`
/// is the caller's existing time limit: waits use that budget, and the caller must keep
/// the same deadline when waiting for the child. All errors are returned unchanged.
pub fn spawn_retrying(command: &mut Command, deadline: Option<Instant>) -> io::Result<Child> {
    retry_busy(|| command.spawn(), deadline)
}

/// [`spawn_retrying`] for a caller that does more than start the program in each try.
pub(crate) fn retry_busy<T>(
    spawn: impl FnMut() -> io::Result<T>,
    deadline: Option<Instant>,
) -> io::Result<T> {
    retry(spawn, std::thread::sleep, || {
        deadline.map(|end| end.saturating_duration_since(Instant::now()))
    })
}

fn retry<T>(
    mut spawn: impl FnMut() -> io::Result<T>,
    mut sleep: impl FnMut(Duration),
    mut remaining: impl FnMut() -> Option<Duration>,
) -> io::Result<T> {
    const TRIES: u32 = 9;
    for attempt in 1..TRIES {
        match spawn() {
            Err(err) if is_text_file_busy(&err) => {
                let wait = Duration::from_millis(10 << (attempt - 1));
                let wait = remaining().map_or(wait, |left| wait.min(left));
                if wait.is_zero() {
                    return Err(err);
                }
                sleep(wait);
                if remaining().is_some_and(|left| left.is_zero()) {
                    return Err(err);
                }
            }
            other => return other,
        }
    }
    spawn()
}

fn is_text_file_busy(err: &io::Error) -> bool {
    #[cfg(unix)]
    {
        // ETXTBSY is 26 on Linux and macOS alike.
        err.raw_os_error() == Some(26)
    }
    #[cfg(not(unix))]
    {
        let _ = err;
        false
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::cell::Cell;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn script(path: &Path, mode: u32) -> std::fs::File {
        let mut writer = std::fs::File::create(path).unwrap();
        writer.write_all(b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        writer
    }

    // Only Linux refuses to start a script that is still open for writing. macOS starts it.
    #[cfg(target_os = "linux")]
    #[test]
    fn program_start_releases_writer_after_busy_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("busy-program");
        let mut writer = Some(script(&program, 0o755));
        let mut command = crate::background_command(&program);
        let mut waits = Vec::new();
        let mut child = retry(
            || command.spawn(),
            |wait| {
                // The real spawn has already returned ETXTBSY. Release only then,
                // so scheduling cannot let the first attempt succeed by accident.
                waits.push(wait);
                drop(writer.take());
                std::thread::sleep(wait);
            },
            || None,
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(waits.first(), Some(&Duration::from_millis(10)));
        assert!(writer.is_none());
    }

    #[test]
    fn program_start_missing_and_permission_errors_fail_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("program");
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied] {
            if kind == io::ErrorKind::PermissionDenied {
                drop(script(&program, 0o644));
            }
            let mut command = crate::background_command(&program);
            let original = command.spawn().unwrap_err();
            let mut attempts = 0;
            let error = retry(
                || {
                    attempts += 1;
                    command.spawn()
                },
                |_| panic!("only text file busy may wait"),
                || None,
            )
            .unwrap_err();
            assert_eq!(attempts, 1);
            assert_eq!(error.kind(), kind);
            assert_eq!(error.raw_os_error(), original.raw_os_error());
            assert_eq!(error.to_string(), original.to_string());
        }
    }

    #[test]
    fn program_start_keeps_nine_attempts_and_the_original_error() {
        let mut attempts = 0;
        let mut waits = Vec::new();
        let error = retry::<()>(
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(26))
            },
            |wait| waits.push(wait.as_millis()),
            || None,
        )
        .unwrap_err();
        assert_eq!(attempts, 9);
        assert_eq!(waits, [10, 20, 40, 80, 160, 320, 640, 1280]);
        assert_eq!(error.raw_os_error(), Some(26));
    }

    #[test]
    fn program_start_returns_a_different_error_without_another_wait() {
        let mut attempts = 0;
        let mut waits = 0;
        let error = retry::<()>(
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(if attempts == 1 {
                    26
                } else {
                    13
                }))
            },
            |_| waits += 1,
            || None,
        )
        .unwrap_err();
        assert_eq!(attempts, 2);
        assert_eq!(waits, 1);
        assert_eq!(error.raw_os_error(), Some(13));
    }

    #[test]
    fn program_start_waits_use_the_existing_deadline() {
        for budget in [Duration::ZERO, Duration::from_millis(25)] {
            let left = Cell::new(budget);
            let mut attempts = 0;
            let mut waits = Vec::new();
            let error = retry::<()>(
                || {
                    attempts += 1;
                    Err(io::Error::from_raw_os_error(26))
                },
                |wait| {
                    waits.push(wait.as_millis());
                    left.set(left.get().saturating_sub(wait));
                },
                || Some(left.get()),
            )
            .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(26));
            if budget.is_zero() {
                assert_eq!(attempts, 1);
                assert!(waits.is_empty());
            } else {
                assert_eq!(attempts, 2);
                assert_eq!(waits, [10, 15]);
            }
        }
    }
}
