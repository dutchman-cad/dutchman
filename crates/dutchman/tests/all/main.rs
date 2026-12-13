mod appearance_losses;
mod background_commands;
mod batch_report;
mod cli;
mod counts;
mod diagnostics;
mod doctor;
mod drawings;
mod from_solidcraft;
mod link_record;
mod mcp;
mod module;
mod onshape;
mod onshape_bearer;
mod preflight;
mod progress;
mod readme;
mod share_links;
mod sync;
mod sync_state;
#[path = "../support/phase.rs"]
mod test_phase;
mod tool_library;
mod watch;

use test_phase::{exclusive_test, parallel_test};
