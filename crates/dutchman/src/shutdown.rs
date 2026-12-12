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

/// The graceful-stop flag, when a running command asked for one.
pub fn graceful_flag() -> Option<Arc<AtomicBool>> {
    GRACEFUL_STOP.get().cloned()
}
