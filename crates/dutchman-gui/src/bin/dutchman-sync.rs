#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() -> std::process::ExitCode {
    dutchman_gui::sync_entry::run(std::env::args_os().collect())
}
