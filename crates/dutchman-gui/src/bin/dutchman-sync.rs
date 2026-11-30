//! Gated tray entry point; launcher and window integration land separately.
fn main() -> std::process::ExitCode {
    if !dutchman::features::Settings::load().sync {
        println!("Dutchman Sync is not enabled.");
        return std::process::ExitCode::SUCCESS;
    }
    if let Some(code) = dutchman::worker::run_if_worker() {
        return code;
    }
    if let Err(why) = dutchman_gui::sync_helper::app::run_tray(true) {
        eprintln!("dutchman-sync: {why}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
