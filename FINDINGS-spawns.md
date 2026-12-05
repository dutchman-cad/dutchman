# Windows background process audit

The constructor lives in dutchman-launcher, the dependency below dutchman-core, and is re-exported by core. Telemetry uses launcher directly to avoid a dependency cycle. Every raw constructor in crate sources is either the shared implementation or has an explicit visibility/platform comment; test modules follow the same rule.

Worker cancellation adds CREATE_NEW_PROCESS_GROUP through background_command_with_flags. Detached updater commands add DETACHED_PROCESS through the same helper. Both retain CREATE_NO_WINDOW. Redundant per-call flags were removed. The public SolidCraft hide_console compatibility function still sets CREATE_NO_WINDOW, but internal commands now use the shared constructor, independently of terminal detection.

The guard scans all crate source trees (including test modules), reports file:line, and exempts only the shared helper function in its actual file. Its own regression cases check both short and qualified raw constructors, comments and blank lines. Adding an unmarked constructor produces a failure at that line.

| File:line | Program / expression | Classification | Reason |
| --- | --- | --- | --- |
| crates/dutchman/src/diagnose/narrow.rs:1090 | `&self.program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/diagnose.rs:609 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/diagnostics/location.rs:451 | `std::env::current_exe(` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/diagnostics.rs:674 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/diagnostics.rs:713 | `"getconf"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/investigate/compare.rs:447 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/lib.rs:773 | `"powershell"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/lib.rs:782 | `"gio"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/main.rs:538 | `program` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman/src/onshape/auth.rs:420 | `"mkfifo"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/share_scratch/tests.rs:110 | `std::env::current_exe(` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman/src/share_scratch/tests.rs:154 | `"kill"` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman/src/stop.rs:83 | `"/usr/sbin/sysctl"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/sync.rs:623 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:61 | `"kill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:68 | `"taskkill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:800 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1394 | `"kill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1403 | `"taskkill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1551 | `"ps"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1565 | `"tasklist"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1594 | `"bash"` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman/src/worker.rs:1926 | `&program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman/src/worker.rs:1934 | `` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman-core/src/module.rs:1046 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-core/src/module.rs:2127 | `"rustc"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-core/src/package.rs:2681 | `cli` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-freecad/src/run.rs:32 | `&self.program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-freecad/src/run.rs:375 | `"kill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-freecad/src/run.rs:384 | `"taskkill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/app.rs:64 | `program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/fusion_export/agent.rs:102 | `"tasklist"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/fusion_export/agent.rs:105 | `"kill"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/onshape/lifeboat.rs:524 | `"open"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/onshape/lifeboat.rs:545 | `exe` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/onshape/lifeboat.rs:551 | `"lifeboat"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:124 | `Command::new(program` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:131 | `app` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:167 | `Command::new("open"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:172 | `Command::new("xdg-open"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:191 | `if macos { "open" } else { "xdg-open" }` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:234 | `"explorer"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:500 | `"explorer"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/platform.rs:509 | `"cmd.exe"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/send_to_app.rs:264 | `"powershell.exe"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/send_to_app.rs:270 | `"date"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/send_to_app.rs:285 | `"date"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/sync_helper/app.rs:71 | `&self.exe` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/sync_helper/app.rs:81 | `app` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/sync_helper/app.rs:84 | `"open"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/sync_helper/app.rs:174 | `"sleep"` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman-gui/src/sync_helper/engine.rs:134 | `&self.settings.program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/sync_helper/login.rs:205 | `"reg"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/sync_helper/window.rs:285 | `app` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/update/package/windows/tests.rs:262 | `installed.join("dutchman-gui.exe"` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman-gui/src/update/package/windows/tests.rs:286 | `installed.join("dutchman.exe"` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman-gui/src/update/package.rs:339 | `&self.program` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/updates/lifeboat_install.rs:58 | `program` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/updates/lifeboat_install.rs:68 | `Command::new("msiexec"` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/updates/lifeboat_install.rs:74 | `Command::new(&path` | visible | Open the app, file, folder or installer requested by the user. |
| crates/dutchman-gui/src/updates/sources/lifeboat.rs:236 | `"powershell.exe"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-gui/src/updates/sources/lifeboat.rs:270 | `"dpkg-query"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-launcher/src/lib.rs:357 | `path` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-launcher/src/lib.rs:408 | `path` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-launcher/src/lib.rs:555 | `}` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-launcher/src/lib.rs:563 | `program` | helper implementation | The sole raw background constructor; ORs CREATE_NO_WINDOW with extra flags on Windows. |
| crates/dutchman-plugin-measure/src/main.rs:11 | `"bash"` | not windows | Unix build measurement script. |
| crates/dutchman-solidcraft/src/verify.rs:856 | `reg` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-solidcraft/src/verify.rs:1121 | `"/usr/bin/xattr"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-solidcraft/src/verify.rs:2818 | `cli` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-telemetry/src/lib.rs:1215 | `std::env::current_exe(` | helper | Synthetic test child; use the same hidden constructor. |
| crates/dutchman-telemetry/src/lib.rs:1297 | `"whoami"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |
| crates/dutchman-telemetry/src/lib.rs:1308 | `"icacls"` | helper | Background conversion, detection, process control or file maintenance; suppress a Windows console. |

## Validation

- `git diff --check`: passed.
- `python3 scripts/changelog.py check`: passed (exit 0).
- Formatting applied with rustfmt; buildq formatting invocation returned exit 0.
- Full requested checks are in `.lane/background-job.sh`, printing separate EXIT_FMT, EXIT_CLIPPY, EXIT_GUARD, EXIT_FUSION_EXPORT, EXIT_CHANGELOG and conditional EXIT_WINDOWS_CHECK codes.
- The first remote job failed before checks because its snapshot omitted the ignored script. The replacement explicitly supplies the script with --needs; job `1796434552.151463-707a0150` is queued. Results stream to `.lane/background-job-retry.log`. No duplicate validation job is queued.
- Still required: formatting check, workspace clippy, background_commands integration tests, Fusion export library tests, and Windows workspace check if the worker has the GNU Windows target installed. Runtime confirmation of console suppression requires Windows.
