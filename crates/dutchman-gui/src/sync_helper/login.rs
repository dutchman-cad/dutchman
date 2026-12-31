//! Start at login: the entry that makes the system start Dutchman Sync when the user logs in.
//!
//! Windows: a value in the per-user Run key. macOS: a LaunchAgent plist in
//! `~/Library/LaunchAgents`. Linux: a `.desktop` file in `~/.config/autostart`. What each entry
//! holds and where it goes is worked out by [`entry`], which touches nothing; [`set`] applies it.

use std::path::{Path, PathBuf};

use super::say;
use crate::i18n::Text;

/// The program's name as the system lists it (the Run key's value name, the entry's name).
pub const NAME: &str = "Dutchman Sync";
/// The LaunchAgent's label, and its file's name without `.plist`.
pub const MAC_LABEL: &str = "io.github.dutchman-cad.dutchman-sync";
/// The autostart file's name on Linux.
pub const LINUX_FILE: &str = "dutchman-sync.desktop";
/// The Run key, under HKEY_CURRENT_USER.
pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Given to the program when the system starts it: no window, unless there is nothing to run.
pub const BACKGROUND_ARG: &str = "--background";

/// The systems that have a login entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    /// The system this was built for.
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// What a login entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A file with these contents at this path.
    File { path: PathBuf, contents: String },
    /// A string value in the Run key.
    Registry { name: String, command: String },
}

/// The command that starts Dutchman Sync: its program, then its arguments. Inside an AppImage
/// that is the AppImage file with `--run dutchman-sync`, as the mounted copy goes away.
pub fn command(exe: &Path, appimage: Option<&Path>) -> Vec<String> {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    match appimage {
        Some(image) => vec![
            text(image),
            "--run".to_owned(),
            "dutchman-sync".to_owned(),
            BACKGROUND_ARG.to_owned(),
        ],
        None => vec![text(exe), BACKGROUND_ARG.to_owned()],
    }
}

/// The login entry for `command` on `os`. `home` is the user's home folder, and `config_home`
/// the folder `~/.config` stands for (`$XDG_CONFIG_HOME`).
pub fn entry(os: Os, command: &[String], home: &Path, config_home: &Path) -> Entry {
    match os {
        Os::Windows => Entry::Registry {
            name: NAME.to_owned(),
            command: command
                .iter()
                .map(|part| windows_quote(part))
                .collect::<Vec<_>>()
                .join(" "),
        },
        Os::MacOs => Entry::File {
            path: home
                .join("Library")
                .join("LaunchAgents")
                .join(format!("{MAC_LABEL}.plist")),
            contents: launch_agent(command),
        },
        Os::Linux => Entry::File {
            path: config_home.join("autostart").join(LINUX_FILE),
            contents: autostart_desktop(command),
        },
    }
}

/// A command-line word as Windows parses it: quoted when it has a space, quotes escaped.
fn windows_quote(word: &str) -> String {
    if !word.is_empty() && !word.contains([' ', '\t', '"']) {
        return word.to_owned();
    }
    format!("\"{}\"", word.replace('"', "\\\""))
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn launch_agent(command: &[String]) -> String {
    let arguments: String = command
        .iter()
        .map(|part| format!("    <string>{}</string>\n", xml_escape(part)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n  <string>{MAC_LABEL}</string>\n\
  <key>ProgramArguments</key>\n  <array>\n{arguments}  </array>\n\
  <key>RunAtLoad</key>\n  <true/>\n\
  <key>ProcessType</key>\n  <string>Interactive</string>\n\
</dict>\n\
</plist>\n"
    )
}

/// A word of an `Exec=` line, quoted as the Desktop Entry specification asks: in double quotes
/// when it has anything but plain characters, with `"`, `` ` ``, `$` and `\` escaped, and `%`
/// doubled (in the file, each backslash is doubled again).
fn desktop_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:+=@,".contains(c));
    if plain {
        return word.to_owned();
    }
    let mut quoted = String::from("\"");
    for c in word.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn autostart_desktop(command: &[String]) -> String {
    let exec = command
        .iter()
        .map(|part| desktop_quote(part))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name={NAME}\n\
Comment=Keeps converted designs up to date with their source files\n\
Exec={exec}\n\
Icon=dutchman-sync\n\
Terminal=false\n\
X-GNOME-Autostart-enabled=true\n"
    )
}

/// The `reg` arguments that add (or remove) the Run value.
pub fn registry_args(add: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    match add {
        Some(command) => {
            args.extend([
                "add", RUN_KEY, "/v", NAME, "/t", "REG_SZ", "/d", command, "/f",
            ]);
        }
        None => args.extend(["delete", RUN_KEY, "/v", NAME, "/f"]),
    }
    args.into_iter().map(str::to_owned).collect()
}

/// Writes (`on`) or removes (`!on`) the entry. A missing entry is already removed.
pub fn apply(entry: &Entry, on: bool) -> Result<(), String> {
    match entry {
        Entry::File { path, contents } => {
            if on {
                let dir = path
                    .parent()
                    .ok_or_else(|| say(Text::SyncLoginNoFolder, &[]))?;
                std::fs::create_dir_all(dir)
                    .map_err(|e| file_error(Text::SyncLoginCannotCreate, dir, &e))?;
                std::fs::write(path, contents)
                    .map_err(|e| file_error(Text::SyncLoginCannotWrite, path, &e))
            } else {
                match std::fs::remove_file(path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        Err(file_error(Text::SyncLoginCannotRemove, path, &e))
                    }
                    _ => Ok(()),
                }
            }
        }
        Entry::Registry { command, .. } => {
            let args = registry_args(on.then_some(command.as_str()));
            let mut reg = dutchman_core::background_command("reg");
            reg.args(&args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            match dutchman_core::activity::status(&mut reg, "turn Start at login on or off") {
                Ok(status) if status.success() || !on => Ok(()),
                Ok(status) => Err(say(
                    Text::SyncLoginRegFailed,
                    &[("status", &status.to_string())],
                )),
                Err(e) => Err(say(
                    Text::SyncLoginCannotRunReg,
                    &[("reason", &e.to_string())],
                )),
            }
        }
    }
}

/// A file the login entry could not create, write or remove, and why.
fn file_error(text: Text, path: &Path, error: &std::io::Error) -> String {
    say(
        text,
        &[
            ("path", &path.display().to_string()),
            ("reason", &error.to_string()),
        ],
    )
}

/// Mounted images and AppTranslocation paths disappear after the app closes or moves.
/// This check is platform independent so migration and Start at login share the same rule.
pub fn temporary_macos_path(exe: &Path) -> bool {
    exe.starts_with("/Volumes")
        || exe
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation")
}

fn enclosed_sync(app: &Path) -> Option<PathBuf> {
    let macos = app
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "MacOS"))?;
    let contents = macos
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "Contents"))?;
    Some(contents.join("Library/LoginItems/Dutchman Sync.app/Contents/MacOS/DutchmanSync"))
}

/// Decide a login migration using only the installed desktop path and existing XML text.
/// Preserve all other settings and refuse files whose ownership cannot be established.
pub fn migrated_launch_agent(app: &Path, text: &str) -> Option<String> {
    if temporary_macos_path(app) || text.len() > 65536 {
        return None;
    }
    let sync = enclosed_sync(app)?;
    let document = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 1024,
            ..Default::default()
        },
    )
    .ok()?;
    let dict = document
        .root_element()
        .children()
        .find(|n| n.has_tag_name("dict"))?;
    let mut label = None;
    let mut arguments = None;
    let mut elements = dict.children().filter(roxmltree::Node::is_element);
    while let Some(key) = elements.next() {
        if !key.has_tag_name("key") {
            return None;
        }
        let value = elements.next()?;
        match key.text()? {
            "Label" if label.is_none() && value.has_tag_name("string") => label = value.text(),
            "ProgramArguments" if arguments.is_none() && value.has_tag_name("array") => {
                arguments = Some(value)
            }
            "Label" | "ProgramArguments" | "Program" => return None,
            _ => {}
        }
    }
    if label != Some(MAC_LABEL) {
        return None;
    }
    let first = arguments?.children().find(roxmltree::Node::is_element)?;
    if !first.has_tag_name("string") {
        return None;
    }
    let old = Path::new(first.text()?);
    let outer_app = app.parent()?.parent()?.parent()?;
    if !old.to_string_lossy().starts_with('/')
        || !old.ends_with("Dutchman Sync.app/Contents/MacOS/DutchmanSync")
        || old.starts_with(outer_app)
    {
        return None;
    }
    let sync_text = sync.to_string_lossy();
    // Mac paths in this pure decision use slash separators even in Windows tests.
    #[cfg(windows)]
    let sync_text = sync_text.replace('\\', "/");
    let mut updated = text.to_owned();
    updated.replace_range(
        first.range(),
        &format!("<string>{}</string>", xml_escape(&sync_text)),
    );
    Some(updated)
}

/// Rewrite an existing owned LaunchAgent only. This never removes a separate Sync app,
/// starts a process, creates a login entry, or stops the currently running Sync.
pub fn migrate(app: &Path, home: &Path) -> Result<(), String> {
    use std::io::{Read, Write};
    if temporary_macos_path(app) || !enclosed_sync(app).is_some_and(|p| p.is_file()) {
        return Ok(());
    }
    let planned = entry(Os::MacOs, &[], home, &home.join(".config"));
    let Entry::File { path, .. } = planned else {
        return Ok(());
    };
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(file_error(Text::SyncLoginCannotWrite, &path, &e)),
    };
    let mut text = String::new();
    if file.take(65537).read_to_string(&mut text).is_err() {
        return Ok(());
    }
    if let Some(contents) = migrated_launch_agent(app, &text) {
        // No create flag: if the entry disappeared after reading, leave it absent.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(|e| file_error(Text::SyncLoginCannotWrite, &path, &e))?;
        file.write_all(contents.as_bytes())
            .map_err(|e| file_error(Text::SyncLoginCannotWrite, &path, &e))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn migrate_installed() -> Result<(), String> {
    let app = std::env::current_exe()
        .map_err(|e| say(Text::SyncStartupNoProgram, &[("reason", &e.to_string())]))?;
    let home = home_folder()?;
    migrate(&app, &home)
}

fn home_folder() -> Result<PathBuf, String> {
    dutchman_telemetry::isolated_dir("home")
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
        })
        .ok_or_else(|| say(Text::SyncLoginNoHome, &[]))
}

/// Turns Start at login on or off for this user and this program.
pub fn set(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| say(Text::SyncStartupNoProgram, &[("reason", &e.to_string())]))?;
    let appimage = std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    if on && Os::current() == Os::MacOs && temporary_macos_path(&exe) {
        return Err(say(Text::SyncLoginMoveToApplications, &[]));
    }
    let home = home_folder()?;
    let config_home = dutchman_telemetry::isolated_dir("config").unwrap_or_else(|| {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
    });
    let command = command(crate::sync_entry::reexec_program(&exe), appimage.as_deref());
    apply(&entry(Os::current(), &command, &home, &config_home), on)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(path: &str) -> Vec<String> {
        command(Path::new(path), None)
    }

    #[test]
    fn macos_login_migration_checks_ownership_and_persistent_paths() {
        let app = Path::new("/Applications/Dutchman Convert.app/Contents/MacOS/Dutchman");
        let old = launch_agent(&exe(
            "/Applications/Dutchman Sync.app/Contents/MacOS/DutchmanSync",
        ));
        let updated = migrated_launch_agent(app, &old).unwrap();
        assert!(updated.contains("/Applications/Dutchman Convert.app/Contents/Library/LoginItems/Dutchman Sync.app/Contents/MacOS/DutchmanSync"));
        assert!(updated.contains("<string>--background</string>"));
        assert!(migrated_launch_agent(app, &updated).is_none());
        for text in [
            old.replace(MAC_LABEL, "someone.else"),
            launch_agent(&exe("/Applications/Other.app/Contents/MacOS/DutchmanSync")),
            old.replace("<array>", "<array><string>/bin/other</string>"),
            old.replace(
                "<key>Label</key>",
                "<key>Label</key><string>someone.else</string><key>Label</key>",
            ),
            old.replace(
                "</dict>",
                "<key>Program</key><string>/bin/other</string></dict>",
            ),
            "not XML".to_owned(),
        ] {
            assert!(migrated_launch_agent(app, &text).is_none(), "{text}");
        }
        for path in [
            "/Volumes/Dutchman Convert/Dutchman Convert.app/Contents/MacOS/Dutchman",
            "/private/var/folders/x/AppTranslocation/id/d/Dutchman Convert.app/Contents/MacOS/Dutchman",
        ] {
            assert!(temporary_macos_path(Path::new(path)));
            assert!(migrated_launch_agent(Path::new(path), &old).is_none());
        }
        assert!(!temporary_macos_path(Path::new(
            "/Applications/Dutchman Convert.app"
        )));
        let escaped = Path::new("/Applications/A & B.app/Contents/MacOS/Dutchman");
        assert!(migrated_launch_agent(escaped, &old)
            .unwrap()
            .contains("A &amp; B.app"));
    }

    #[test]
    fn macos_login_migration_changes_only_an_existing_owned_entry() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir
            .path()
            .join("Applications/Dutchman Convert.app/Contents/MacOS/Dutchman");
        let sync = enclosed_sync(&app).unwrap();
        std::fs::create_dir_all(sync.parent().unwrap()).unwrap();
        std::fs::write(sync, b"helper").unwrap();
        let home = dir.path().join("home");
        let old = entry(
            Os::MacOs,
            &exe("/Applications/Dutchman Sync.app/Contents/MacOS/DutchmanSync"),
            &home,
            &home,
        );
        let Entry::File { path, contents } = &old else {
            panic!("file");
        };
        migrate(&app, &home).unwrap();
        assert!(!path.exists());
        apply(&old, true).unwrap();
        migrate(&app, &home).unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            migrated_launch_agent(&app, contents).unwrap()
        );
        std::fs::write(path, contents.replace(MAC_LABEL, "someone.else")).unwrap();
        migrate(&app, &home).unwrap();
        assert!(std::fs::read_to_string(path)
            .unwrap()
            .contains("someone.else"));
    }

    #[test]
    fn linux_entry_is_an_autostart_desktop_file() {
        let Entry::File { path, contents } = entry(
            Os::Linux,
            &exe("/opt/dutchman sync/dutchman-sync"),
            Path::new("/home/a"),
            Path::new("/home/a/.config"),
        ) else {
            panic!("a file");
        };
        assert_eq!(
            path,
            Path::new("/home/a/.config/autostart/dutchman-sync.desktop")
        );
        assert!(contents.starts_with("[Desktop Entry]\nType=Application\nName=Dutchman Sync\n"));
        assert!(contents.contains("Exec=\"/opt/dutchman sync/dutchman-sync\" --background\n"));
        assert!(contents.contains("Terminal=false"));
    }

    #[test]
    fn linux_appimage_starts_through_its_own_file() {
        let words = command(
            Path::new("/tmp/.mount_x/usr/bin/dutchman-sync"),
            Some(Path::new("/h/D.AppImage")),
        );
        let Entry::File { contents, .. } =
            entry(Os::Linux, &words, Path::new("/h"), Path::new("/h/.config"))
        else {
            panic!("a file");
        };
        assert!(contents.contains("Exec=/h/D.AppImage --run dutchman-sync --background\n"));
    }

    #[test]
    fn desktop_exec_escapes_what_the_specification_says() {
        assert_eq!(desktop_quote("plain-1.0/x"), "plain-1.0/x");
        assert_eq!(desktop_quote("a b"), "\"a b\"");
        assert_eq!(desktop_quote("$x"), "\"\\\\$x\"");
        assert_eq!(desktop_quote("100%"), "\"100%%\"");
    }

    #[test]
    fn mac_entry_is_a_launch_agent_that_runs_at_load() {
        let Entry::File { path, contents } = entry(
            Os::MacOs,
            &exe("/Applications/Dutchman Sync.app/Contents/MacOS/DutchmanSync"),
            Path::new("/Users/a"),
            Path::new("/Users/a/.config"),
        ) else {
            panic!("a file");
        };
        assert_eq!(
            path,
            Path::new("/Users/a/Library/LaunchAgents/io.github.dutchman-cad.dutchman-sync.plist")
        );
        assert!(contents.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(contents.contains(
            "<string>/Applications/Dutchman Sync.app/Contents/MacOS/DutchmanSync</string>\n    <string>--background</string>"
        ));
        assert!(contents.contains(&format!("<string>{MAC_LABEL}</string>")));
    }

    #[test]
    fn windows_entry_is_a_run_value_with_the_path_quoted() {
        let Entry::Registry { name, command } = entry(
            Os::Windows,
            &exe(r"C:\Users\A B\AppData\Local\Programs\Dutchman\dutchman-sync.exe"),
            Path::new(r"C:\Users\A B"),
            Path::new(r"C:\Users\A B\.config"),
        ) else {
            panic!("a registry value");
        };
        assert_eq!(name, "Dutchman Sync");
        assert_eq!(
            command,
            r#""C:\Users\A B\AppData\Local\Programs\Dutchman\dutchman-sync.exe" --background"#
        );
        let add = registry_args(Some(&command));
        assert_eq!(add[..3], ["add", RUN_KEY, "/v"]);
        assert_eq!(
            registry_args(None),
            ["delete", RUN_KEY, "/v", "Dutchman Sync", "/f"]
        );
    }

    #[test]
    fn a_file_entry_is_written_and_removed_under_the_given_home() {
        let home = tempfile::tempdir().unwrap();
        let words = exe("/opt/dutchman-sync");
        let planned = entry(Os::Linux, &words, home.path(), &home.path().join(".config"));
        let Entry::File { path, contents } = &planned else {
            panic!("a file");
        };
        apply(&planned, true).unwrap();
        assert_eq!(&std::fs::read_to_string(path).unwrap(), contents);
        apply(&planned, false).unwrap();
        assert!(!path.exists());
        // Removing what is not there is not an error.
        apply(&planned, false).unwrap();
    }
}
