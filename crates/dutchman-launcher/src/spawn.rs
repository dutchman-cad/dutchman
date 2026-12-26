//! Starting a program that may still have a short-lived writer.

use std::io;
use std::process::{Child, Command};
use std::time::Duration;

/// Start `command`, retrying only when its executable is still open for writing.
/// Another thread's fork can briefly inherit a just-written program's write handle.
/// Nine attempts with doubling waits from 10 ms allow 2.55 seconds of waiting in all.
/// Every other error, and the final busy error, is returned unchanged.
pub fn spawn_retrying(command: &mut Command) -> io::Result<Child> {
    retry_busy(|| command.spawn(), std::thread::sleep)
}

fn retry_busy<T>(
    mut start: impl FnMut() -> io::Result<T>,
    mut wait: impl FnMut(Duration),
) -> io::Result<T> {
    const TRIES: u32 = 9;
    for attempt in 1..TRIES {
        match start() {
            Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy => {
                wait(Duration::from_millis(10 << (attempt - 1)));
            }
            other => return other,
        }
    }
    start()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn busy_spawn_retries_have_a_fixed_budget() {
        let mut attempts = 0;
        let mut waited = Duration::ZERO;
        let error = retry_busy::<()>(
            || {
                attempts += 1;
                Err(io::ErrorKind::ExecutableFileBusy.into())
            },
            |delay| waited += delay,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ExecutableFileBusy);
        assert_eq!(attempts, 9);
        assert_eq!(waited, Duration::from_millis(2550));
    }

    #[test]
    fn busy_spawn_stops_retrying_as_soon_as_it_starts() {
        let mut attempts = 0;
        let mut waited = Duration::ZERO;
        let result = retry_busy(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(io::ErrorKind::ExecutableFileBusy.into())
                } else {
                    Ok(7)
                }
            },
            |delay| waited += delay,
        );
        assert_eq!(result.unwrap(), 7);
        assert_eq!(attempts, 3);
        assert_eq!(waited, Duration::from_millis(30));
    }

    #[test]
    fn busy_spawn_returns_other_errors_without_waiting() {
        for kind in [
            io::ErrorKind::NotFound,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::Interrupted,
            io::ErrorKind::Other,
        ] {
            let mut attempts = 0;
            let mut waited = Duration::ZERO;
            let error = retry_busy::<()>(
                || {
                    attempts += 1;
                    Err(io::Error::new(kind, "original error"))
                },
                |delay| waited += delay,
            )
            .unwrap_err();
            assert_eq!(error.kind(), kind);
            assert_eq!(error.to_string(), "original error");
            assert_eq!(attempts, 1);
            assert_eq!(waited, Duration::ZERO);
        }
    }
}
