//! Select a program before initializing any desktop or server resources.
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

/// The program selected by the executable name or a hidden command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Cli,
    Gui,
    Sync,
    Mcp,
    Web,
}

/// Preserve every argument except a recognized hidden command immediately after argv[0].
/// `sync` remains the existing CLI command; pilot and fixtures remain external tools.
pub fn dispatch(mut args: Vec<OsString>) -> (Program, Vec<OsString>) {
    // Native workers need the CLI's large stack, including when launched through a GUI alias.
    if args.get(1).is_some_and(|arg| {
        arg == dutchman::worker::WORKER_ARG || arg == dutchman::diagnose::WORKER_ARG
    }) {
        return (Program::Cli, args);
    }
    let name = args
        .first()
        .and_then(|arg| Path::new(arg).file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let bundle_program = match name {
        "Dutchman" => Some(Program::Gui),
        "DutchmanSync" => Some(Program::Sync),
        _ => None,
    };
    if let Some(program) = bundle_program {
        return (program, args);
    }
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let program = match name {
        "dutchman-gui" => Program::Gui,
        "dutchman-sync" => Program::Sync,
        "dutchman-mcp" => Program::Mcp,
        "dutchman-web" => Program::Web,
        _ => Program::Cli,
    };
    if program != Program::Cli {
        return (program, args);
    }
    let command = match args.get(1).and_then(|arg| arg.to_str()) {
        Some("gui") => Some(Program::Gui),
        Some("mcp") => Some(Program::Mcp),
        Some("web") => Some(Program::Web),
        _ => None,
    };
    if let Some(program) = command {
        args.remove(1);
        return (program, args);
    }
    (Program::Cli, args)
}

/// Run a selected program with argv[0] followed by its arguments.
pub fn run(program: Program, args: Vec<OsString>) -> ExitCode {
    #[cfg(windows)]
    if matches!(program, Program::Gui | Program::Sync) {
        detach_private_console();
    }
    match program {
        Program::Cli => dutchman::cli::run(args),
        Program::Mcp => dutchman::mcp_entry::run(args),
        #[cfg(feature = "multicall")]
        Program::Gui => dutchman_gui::gui_entry::run(args),
        #[cfg(feature = "multicall")]
        Program::Sync => dutchman_gui::sync_entry::run_multicall(args),
        #[cfg(feature = "multicall")]
        Program::Web => dutchman_web::entry::run(args),
        #[cfg(not(feature = "multicall"))]
        _ => {
            eprintln!("This build does not include desktop or web programs. Build with the multicall feature to use them.");
            ExitCode::from(2)
        }
    }
}

// Keep the platform FFI exception confined to console ownership and detachment.
#[cfg(windows)]
#[allow(unsafe_code)]
fn detach_private_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

    let mut process = 0u32;
    // SAFETY: the buffer is writable for one process ID, matching the supplied length.
    // FreeConsole takes no pointers and is called only when this is the sole console process.
    unsafe {
        if GetConsoleProcessList(&mut process, 1) == 1 {
            FreeConsole();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatcher_routes_workers_to_the_cli_stack() {
        for name in [
            "dutchman",
            "dutchman-gui",
            "dutchman-sync",
            "dutchman-mcp",
            "dutchman-web",
            "unknown",
        ] {
            for flag in [dutchman::worker::WORKER_ARG, dutchman::diagnose::WORKER_ARG] {
                let args = vec![name.into(), flag.into(), "argument with spaces".into()];
                assert_eq!(dispatch(args.clone()), (Program::Cli, args));
            }
        }
    }

    #[test]
    fn dispatcher_recognizes_exact_bundle_names() {
        for (name, program) in [
            ("Dutchman", Program::Gui),
            (
                "/Applications/Dutchman.app/Contents/MacOS/Dutchman",
                Program::Gui,
            ),
            ("DutchmanSync", Program::Sync),
            (
                "/Applications/DutchmanSync.app/Contents/MacOS/DutchmanSync",
                Program::Sync,
            ),
            ("dutchman", Program::Cli),
            ("dutchmansync", Program::Cli),
            ("DUTCHMAN", Program::Cli),
            ("DUTCHMANSYNC", Program::Cli),
            ("DutchmanOther", Program::Cli),
        ] {
            let args = vec![name.into(), "--help".into()];
            assert_eq!(dispatch(args.clone()), (program, args));
        }
    }

    #[test]
    fn dispatcher() {
        for (name, program) in [
            ("gui", Program::Gui),
            ("sync", Program::Sync),
            ("mcp", Program::Mcp),
            ("web", Program::Web),
        ] {
            for executable in [
                format!("dutchman-{name}"),
                format!("dutchman-{name}.exe"),
                format!("/bin/DUTCHMAN-{}", name.to_uppercase()),
                format!("/bin/DUTCHMAN-{}.EXE", name.to_uppercase()),
            ] {
                let args = vec![executable.into(), "--help".into()];
                assert_eq!(dispatch(args.clone()), (program, args));
            }
            let args = vec!["dutchman".into(), name.into(), "--help".into()];
            let (selected, forwarded) = dispatch(args.clone());
            if name == "sync" {
                assert_eq!((selected, forwarded), (Program::Cli, args));
            } else {
                assert_eq!(selected, program);
                assert_eq!(forwarded, vec![OsString::from("dutchman"), "--help".into()]);
            }
        }
        for name in ["unknown", "pilot", "fixtures", "convert", "--help"] {
            let args = vec!["unknown".into(), name.into()];
            assert_eq!(dispatch(args.clone()), (Program::Cli, args));
        }
    }
}
