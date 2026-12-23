//! Watch and sync stop gracefully on Ctrl+C: while one of them runs, the CLI's
//! handler sets this flag instead of exiting, so they finish the current file and
//! save their state first.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

static GRACEFUL_STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// Asks for a graceful stop on Ctrl+C and returns the flag to poll. The CLI installs
/// its Ctrl+C handler at startup; this only registers the flag that handler sets.
pub fn graceful_shutdown() -> Result<Arc<AtomicBool>, String> {
    Ok(Arc::clone(
        GRACEFUL_STOP.get_or_init(|| Arc::new(AtomicBool::new(false))),
    ))
}

/// Ends this program on Ctrl+C, a hangup, or a request to end, and stops the modules it runs
/// first: they are in process groups of their own, which the signal does not reach. The CLI does
/// this at startup; the other programs that run modules call this. Windows ends the modules with
/// the program, so nothing is needed there. A program started with one of these signals ignored
/// keeps ignoring it, and gets no handler.
pub fn stop_modules_on_signal() {
    #[cfg(unix)]
    if let Err(error) = crate::share_scratch::install_handler_unless_ignored() {
        eprintln!("{error}");
    }
}

/// The graceful-stop flag, when a running command asked for one.
pub fn graceful_flag() -> Option<Arc<AtomicBool>> {
    GRACEFUL_STOP.get().cloned()
}
