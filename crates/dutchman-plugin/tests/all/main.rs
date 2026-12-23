#[cfg(feature = "host-tests")]
mod component;
mod routing;
#[cfg(feature = "host-tests")]
mod solidcraft_host;

// Included production modules refer to these names at the crate root.
#[cfg(feature = "host-tests")]
use component::{notice, preflight, report, MAX_REPORT_BYTES};
