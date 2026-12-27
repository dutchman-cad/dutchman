mod appearance_losses;
mod background_commands;
mod batch_report;
mod cli;
mod counts;
mod diagnostics;
mod doctor;
mod drawings;
#[cfg(feature = "freecad")]
mod freecad_missing;
mod from_solidcraft;
mod link_record;
mod mcp;
mod module;
mod module_export;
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

mod exit_codes_docs;

mod help_links;

mod json_docs;

mod onshape_live;

mod skills;

mod text_report;

mod windows_paths;

/// Makes `path` a file of `size` bytes that takes no room on the disk. Windows reserves the
/// whole size of a file that isn't marked sparse, and a runner's disk may not have it.
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
fn sparse_file(path: &std::path::Path, size: u64) {
    let file = std::fs::File::create(path).unwrap();
    #[cfg(windows)]
    {
        let marked = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(path)
            .output()
            .unwrap();
        assert!(marked.status.success(), "{marked:?}");
    }
    file.set_len(size).unwrap();
}
