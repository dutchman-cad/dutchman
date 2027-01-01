//! Running a module program with its time, output and files bounded.
//!
//! The electronics module ([`crate::module`]) and the modules that write ([`crate::module_host`])
//! share this runner. [`run`] is the plain form the electronics module has always used.
//! [`run_with`] adds what a general module needs: its folder watched while it runs, a reply that
//! may not be cut short, and an environment without secrets.

use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::time::Instant;

use crate::module_tree::{Start, Tree};

/// The most a module may write into its output folder.
pub(crate) const MAX_OUTPUT_BYTES: u64 = 4 << 30;
/// The most files a module may write into its output folder.
pub(crate) const MAX_OUTPUT_FILES: u64 = 100_000;
/// How deep the folders in its output folder may be nested. Below some depth a path gets too long
/// for the system, and what lies there could not be counted.
const MAX_OUTPUT_DEPTH: u32 = 100;
/// The most of a module's output on stdout or stderr Dutchman keeps.
pub(crate) const MAX_STDOUT_BYTES: u64 = 16 << 20;
pub(crate) const MAX_STDERR_BYTES: u64 = 64 << 10;
/// The longest part of a module's own message shown in an error.
const MAX_MESSAGE_CHARS: usize = 2000;
/// How often a watched folder is measured while a module runs.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// A folder to measure while the program runs.
pub(crate) struct Watch<'a> {
    pub dir: &'a Path,
    /// The most bytes of files it may hold. More than [`MAX_OUTPUT_FILES`] files also stops the run.
    pub bytes: u64,
}

/// What a run needs beyond [`run`]'s plain form.
pub(crate) struct Options<'a> {
    /// The most of stdout kept.
    pub stdout_cap: u64,
    /// More stdout than `stdout_cap` stops the program and sets [`Run::flooded`], where the plain
    /// form keeps the first part and drops the rest.
    pub strict_stdout: bool,
    /// Environment variables that look like secrets are not passed on.
    pub scrub_env: bool,
    /// The program's working folder, instead of ours.
    pub cwd: Option<&'a Path>,
    /// A folder whose size stops the program when it grows past its limit.
    pub watch: Option<Watch<'a>>,
    /// The program was written a moment ago: a start that finds the file still open for writing
    /// ("text file busy") is tried again within the same time limit.
    pub just_written: bool,
    /// Whether the program gets a process group (on Windows, a job) of its own, so that a stop
    /// reaches the programs it started too.
    pub apart: bool,
    /// Set by the caller to stop the program: it is killed with the programs it
    /// started, and [`Run::canceled`] is set.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl<'a> Options<'a> {
    /// What the electronics module is run with: nothing beyond a bounded time and output.
    pub(crate) const fn plain() -> Options<'a> {
        Options {
            stdout_cap: MAX_STDOUT_BYTES,
            strict_stdout: false,
            scrub_env: false,
            cwd: None,
            watch: None,
            just_written: false,
            apart: false,
            cancel: None,
        }
    }
}

/// How a run ended.
pub(crate) struct Run {
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    /// The program wrote more to stdout than was allowed and was stopped (strict runs only).
    pub flooded: bool,
    /// The watched folder grew past its limit and the program was stopped.
    pub overfull: bool,
    /// The caller asked to stop and the program was stopped.
    pub canceled: bool,
}

/// Whether an environment variable's name says it holds a secret. These are not passed on to a
/// module that is not the electronics module; the rest (PATH, HOME, TEMP, SystemRoot, ...) is.
/// docs/modules.md, "Limits and safety", lists what is taken out: keep the two alike.
pub(crate) fn secret_like(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    // PWD is where a shell is, but MYSQL_PWD is a password.
    if matches!(name.as_str(), "PWD" | "OLDPWD") {
        return false;
    }
    // Long enough to mean the same wherever they stand in a name.
    let anywhere = [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "CREDENTIAL",
        "API_KEY",
        "APIKEY",
        "ACCESS_KEY",
        "ACCESSKEY",
        "PRIVATE_KEY",
        "PRIVATEKEY",
        "CONNECTION_STRING",
        "CONNECTIONSTRING",
        "WEBHOOK",
    ];
    // The sessions of two password managers. Other names with SESSION in them hold no secret.
    if name == "BW_SESSION" || name.starts_with("OP_SESSION") {
        return true;
    }
    // Short ones count as a whole word only, so PATH, KEYBOARD, and GIT_AUTHOR_NAME stay. A
    // number after the word changes nothing: OPENAI_KEY2 is a key as well.
    let words = [
        "KEY", "KEYS", "PAT", "PASS", "PWD", "SSHPASS", "AUTH", "CRED", "CREDS", "JWT", "BEARER",
        "COOKIE", "COOKIES", "DSN",
    ];
    anywhere.iter().any(|part| name.contains(part))
        || name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit()))
            .any(|word| words.contains(&word))
}

/// Whether an environment variable's value holds a secret, whatever its name is: an address with
/// a password in it, such as `postgres://user:password@host/`, a list of settings with a password
/// in it, such as `Server=host;Password=word`, or a private key.
pub(crate) fn secret_value(value: &str) -> bool {
    if value.contains("PRIVATE KEY-----") || value.contains("PRIVATE KEY BLOCK-----") {
        return true;
    }
    let setting = |part: &str| {
        part.split_once('=').is_some_and(|(name, word)| {
            let name = name.trim();
            !word.trim().is_empty()
                && ["password", "pwd", "accountkey", "sharedaccesskey"]
                    .iter()
                    .any(|secret| name.eq_ignore_ascii_case(secret))
        })
    };
    if value.split(';').any(setting) {
        return true;
    }
    // A value can hold several addresses, so each `://` is looked at.
    value.split("://").skip(1).any(|rest| {
        let host = rest
            .split(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .next()
            .unwrap_or_default();
        host.rsplit_once('@')
            .and_then(|(user, _)| user.split_once(':'))
            .is_some_and(|(_, password)| !password.is_empty())
    })
}

/// Whether the folder holds more than `limit` bytes, too many files, or folders nested too deep.
///
/// A link counts as itself: what it points to is never followed or counted. A file or folder that
/// goes away while we look is left out. A folder without read rights gets them back first, because
/// it is the module's own and its files would not be counted otherwise. When that fails, the
/// folder counts as one file.
pub(crate) fn over_limit(dir: &Path, limit: u64) -> bool {
    let (mut bytes, mut files) = (0u64, 0u64);
    // Each folder is kept as its parent and its name: 100,000 whole paths could be long.
    let mut pending: Vec<(Rc<PathBuf>, OsString, u32)> = Vec::new();
    let mut next = Some((Rc::new(dir.to_path_buf()), 0u32));
    while let Some((folder, depth)) = next {
        match entries_of(&folder) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    // Counted before anything can fail, so this always comes to an end.
                    files += 1;
                    if files > MAX_OUTPUT_FILES {
                        return true;
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    if meta.is_dir() {
                        if depth >= MAX_OUTPUT_DEPTH {
                            return true;
                        }
                        pending.push((Rc::clone(&folder), entry.file_name(), depth + 1));
                    } else {
                        bytes = bytes.saturating_add(length_of(&entry, &meta));
                        if bytes > limit {
                            return true;
                        }
                    }
                }
            }
            // Its path is too long for the system: that is too deep as well.
            Err(err) if err.kind() == ErrorKind::InvalidFilename => return true,
            Err(_) => {}
        }
        next = pending
            .pop()
            .map(|(parent, name, depth)| (Rc::new(parent.join(name)), depth));
    }
    false
}

/// How long a file is now. On Windows its folder has the length the file had some time ago when a
/// program still writes to it, so the file itself is asked.
fn length_of(entry: &std::fs::DirEntry, meta: &std::fs::Metadata) -> u64 {
    #[cfg(windows)]
    if let Ok(now) = std::fs::symlink_metadata(entry.path()) {
        return now.len();
    }
    #[cfg(not(windows))]
    let _ = entry;
    meta.len()
}

/// The entries of a folder a module wrote, also when the module took away the right to read it.
fn entries_of(folder: &Path) -> std::io::Result<std::fs::ReadDir> {
    let entries = std::fs::read_dir(folder);
    #[cfg(unix)]
    if entries
        .as_ref()
        .is_err_and(|err| err.kind() == ErrorKind::PermissionDenied)
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::symlink_metadata(folder)?;
        if meta.is_dir() {
            // With this it can also be removed later.
            let mode = meta.permissions().mode() | 0o700;
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode))?;
            return std::fs::read_dir(folder);
        }
    }
    entries
}

/// Fails when the folder holds more than `limit` bytes or too many files. `label` names the
/// module in the message ("electronics module").
pub(crate) fn measure(dir: &Path, limit: u64, label: &str) -> Result<(), String> {
    if over_limit(dir, limit) {
        return Err(format!(
            "the {label} wrote more than Dutchman accepts ({}), so the file was not read",
            limit_words(limit)
        ));
    }
    Ok(())
}

/// The limits [`over_limit`] checks, for a message.
pub(crate) fn limit_words(bytes: u64) -> String {
    format!(
        "{} GiB, {MAX_OUTPUT_FILES} files and folders, or folders nested {MAX_OUTPUT_DEPTH} deep",
        (bytes >> 30).max(1)
    )
}

/// One output of a running program, read on a thread of its own.
struct Reader {
    kept: Arc<Mutex<Vec<u8>>>,
    thread: std::thread::JoinHandle<()>,
}

impl Reader {
    /// Whether nobody holds the output open any more, and all of it was read.
    fn finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// What was kept so far. A thread that still reads is left behind: it keeps nothing more
    /// after its limit, and it ends with the last program that holds the output open.
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Reads up to `keep` bytes, then the rest into nowhere so the program never blocks on a full
/// pipe. With `cut`, it is set when there was more than `keep`.
fn drain(
    mut pipe: impl Read + Send + 'static,
    keep: u64,
    cut: Option<Arc<AtomicBool>>,
) -> std::io::Result<Reader> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let keeps = Arc::clone(&kept);
    let thread = std::thread::Builder::new()
        .name("module-output".to_owned())
        .spawn(move || {
            let mut left = usize::try_from(keep).unwrap_or(usize::MAX);
            let mut chunk = [0u8; 8192];
            loop {
                let count = match pipe.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(count) => count,
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                if count > left {
                    if let Some(cut) = &cut {
                        cut.store(true, Ordering::Relaxed);
                    }
                }
                let wanted = count.min(left);
                left -= wanted;
                if let Some(bytes) = chunk.get(..wanted).filter(|bytes| !bytes.is_empty()) {
                    keeps
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(bytes);
                }
            }
        })?;
    Ok(Reader { kept, thread })
}

/// Runs `program` to do `purpose`, keeping a bounded part of its output, and stops it at
/// `timeout`.
pub(crate) fn run(
    program: &Path,
    args: &[&OsStr],
    timeout: Duration,
    purpose: &str,
) -> std::io::Result<Run> {
    run_with(program, args, timeout, purpose, &Options::plain())
}

/// [`run`] with `options`. Stdin is always empty.
pub(crate) fn run_with(
    program: &Path,
    args: &[&OsStr],
    timeout: Duration,
    purpose: &str,
    options: &Options<'_>,
) -> std::io::Result<Run> {
    // A program named relative to our folder is not found from another working folder.
    let program = match options.cwd {
        Some(_) => std::path::absolute(program).unwrap_or_else(|_| program.to_path_buf()),
        None => program.to_path_buf(),
    };
    let prepared = || {
        let mut start = Start::new(&program, options.apart);
        let command = start.command();
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = options.cwd {
            command.current_dir(cwd);
        }
        if options.scrub_env {
            for (name, value) in std::env::vars_os() {
                if secret_like(&name.to_string_lossy()) || secret_value(&value.to_string_lossy()) {
                    command.env_remove(&name);
                }
            }
        }
        start
    };
    let deadline = Instant::now() + timeout;
    let mut tree = if options.just_written {
        Tree::spawn_just_written(prepared, purpose, deadline)?
    } else {
        Tree::spawn(prepared(), purpose)?
    };
    let cut = Arc::new(AtomicBool::new(false));
    let stdout = tree
        .process
        .stdout
        .take()
        .map(|pipe| {
            let cut = options.strict_stdout.then(|| Arc::clone(&cut));
            drain(pipe, options.stdout_cap, cut)
        })
        .transpose()?;
    let stderr = tree
        .process
        .stderr
        .take()
        .map(|pipe| drain(pipe, MAX_STDERR_BYTES, None))
        .transpose()?;
    let mut next_watch = Instant::now() + WATCH_EVERY;
    let (mut timed_out, mut flooded, mut overfull, mut canceled) = (false, false, false, false);
    let asked_to_stop = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    // A module that ended can leave a program behind that still holds its output open. Waiting
    // for that program is part of the time the module has, and every limit still counts.
    let mut ended = false;
    loop {
        ended = ended || tree.ended()?;
        let open = |reader: &Option<Reader>| reader.as_ref().is_some_and(|r| !r.finished());
        if ended && !open(&stdout) && !open(&stderr) {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            // The plain form takes what an ended program has said by now.
            timed_out = !ended || options.strict_stdout;
            break;
        }
        if asked_to_stop() {
            canceled = true;
        } else if cut.load(Ordering::Relaxed) {
            flooded = true;
        } else if let Some(watch) = &options.watch {
            if now >= next_watch {
                overfull = over_limit(watch.dir, watch.bytes);
                // A folder that is slow to measure is measured less often.
                next_watch = Instant::now() + WATCH_EVERY.max(now.elapsed() * 2);
            }
        }
        if flooded || overfull || canceled {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let stopped = timed_out || flooded || overfull || canceled;
    let after_stop = stopped.then(|| tree.stop());
    let collect = |reader: Option<Reader>| match reader {
        Some(reader) if !stopped => reader.take(),
        _ => Vec::new(),
    };
    let stdout = collect(stdout);
    let stderr = collect(stderr);
    if let Some(err) = tree.start_error(&stderr) {
        return Err(err);
    }
    // Collected last: a Ctrl+C while the output is still read reaches what holds it open.
    let status = match after_stop {
        Some(status) => status.filter(|_| ended),
        None => Some(tree.leave()?),
    };
    // The program may have ended before the reader noticed that its reply was too long.
    let flooded = flooded || cut.load(Ordering::Relaxed);
    Ok(Run {
        status,
        stdout,
        stderr,
        timed_out,
        flooded,
        overfull,
        canceled,
    })
}

/// "the <label> at <program> could not be started: <why>", or that it did not finish when it had
/// started and nobody knows how it ended.
pub(crate) fn cannot_start(program: &Path, err: &std::io::Error, label: &str) -> String {
    if crate::module_tree::end_unknown(err) {
        return format!("the {label} at {} did not finish: {err}", program.display());
    }
    format!(
        "the {label} at {} could not be started: {err}",
        program.display()
    )
}

pub(crate) fn status_words(status: Option<ExitStatus>) -> String {
    match status {
        Some(status) => match status.code() {
            Some(code) => format!("exit status {code}"),
            None => "stopped by a signal".to_owned(),
        },
        None => "no exit status".to_owned(),
    }
}

pub(crate) fn detail(run: &Run) -> String {
    let stderr = lossy(&run.stderr);
    let stderr = stderr.trim();
    let how = if run.timed_out {
        "it timed out".to_owned()
    } else {
        status_words(run.status)
    };
    if stderr.is_empty() {
        format!(" ({how})")
    } else {
        format!(" ({how}): {}", clip(stderr))
    }
}

pub(crate) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// At most [`MAX_MESSAGE_CHARS`] characters of a module's own message.
pub(crate) fn clip(text: &str) -> String {
    clip_to(text, MAX_MESSAGE_CHARS)
}

/// `text` without what could steer a terminal or reorder the text around it: control characters
/// other than a line break or tab, and the characters that change the writing direction.
pub(crate) fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            matches!(c, '\n' | '\t')
                || !(c.is_control()
                    || matches!(
                        c,
                        '\u{200e}'
                            | '\u{200f}'
                            | '\u{202a}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}'
                            | '\u{feff}'
                    ))
        })
        .collect()
}

/// At most `max` characters of `text`, with `...` after a cut.
pub(crate) fn clip_to(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept}...")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn secret_names_are_found_in_any_case() {
        for name in [
            "GITHUB_TOKEN",
            "my_secret",
            "DB_PASSWORD",
            "Passwd",
            "AWS_ACCESS_KEY_ID",
            "OPENAI_API_KEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GH_PAT",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "AZURE_STORAGE_KEY",
            "AZURE_STORAGE_CONNECTION_STRING",
            "ConnectionStrings__Default",
            "anthropicApiKey",
            "OPENAI_KEY",
            "SSH_PRIVATE_KEY",
            "SSH_AUTH_SOCK",
            "SSHPASS",
            "GPG_PASSPHRASE",
            "MYSQL_PWD",
            "PGPASSWORD",
            "SMTP_PASS",
            "npm_config__auth",
            "DOCKER_AUTH_CONFIG",
            "SENTRY_DSN",
            "SLACK_WEBHOOK_URL",
            "SESSION_COOKIE",
            "SUPABASE_JWT",
            "OPENAI_KEY2",
            "DB_PASS1",
            "BW_SESSION",
            "OP_SESSION_team",
        ] {
            assert!(secret_like(name), "{name}");
        }
        for name in [
            "PATH",
            "HOME",
            "PWD",
            "OLDPWD",
            "TEMP",
            "SystemRoot",
            "LANG",
            "KEYBOARD",
            "XKB_KEYMAP",
            "PATHEXT",
            "GIT_AUTHOR_NAME",
            "XAUTHORITY",
            "SSH_ASKPASS",
            "COMPASS_HOME",
            "SESSION_MANAGER",
            "XDG_SESSION_ID",
            "DESKTOP_SESSION",
            "KEYMAP2",
            "DBUS_SESSION_BUS_ADDRESS",
            "SSL_CERT_FILE",
            "LD_LIBRARY_PATH",
            "DUTCHMAN_NO_DOWNLOADS",
        ] {
            assert!(!secret_like(name), "{name}");
        }
    }

    #[test]
    fn an_address_with_a_password_is_a_secret_under_any_name() {
        for value in [
            "postgres://me:hunter2@db.example/app",
            "redis://:hunter2@cache.example",
            "http://me:hunter2@proxy.example:8080",
            "first=http://plain.example second=amqp://me:hunter2@queue.example",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----",
            "Server=db.example;User Id=me;Password=hunter2",
            "pwd = hunter2;Database=app",
            "AccountName=me;AccountKey=aGk=;EndpointSuffix=example.com",
        ] {
            assert!(secret_value(value), "{value}");
        }
        for value in [
            "",
            "/usr/bin:/bin",
            "http://proxy.example:8080",
            "https://me@example.com/a:b@c",
            "ssh://git@example.com:22/repo",
            "unix:path=/run/user/1000/bus",
            "C:\\Windows",
            "Server=db.example;Password=;Trusted_Connection=yes",
            "theme=dark;password_prompt=off",
        ] {
            assert!(!secret_value(value), "{value}");
        }
    }

    #[test]
    fn terminal_codes_are_taken_out() {
        assert_eq!(printable("a\u{1b}[31mb\r\n\tc\u{202e}d"), "a[31mb\n\tcd");
    }

    #[test]
    fn clipping_keeps_short_text_and_marks_a_cut() {
        assert_eq!(clip_to("  short  ", 10), "short");
        assert_eq!(clip_to("abcdef", 3), "abc...");
    }

    #[test]
    fn a_small_folder_is_within_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), [0u8; 10]).unwrap();
        assert!(!over_limit(dir.path(), 10));
        assert!(over_limit(dir.path(), 9));
        assert!(measure(dir.path(), 9, "x module").is_err());
        assert!(measure(dir.path(), 10, "x module").is_ok());
    }

    #[test]
    fn the_limits_are_named_with_the_depth() {
        assert_eq!(
            limit_words(4 << 30),
            "4 GiB, 100000 files and folders, or folders nested 100 deep"
        );
        // Below 1 GiB, only a test's limit.
        assert!(limit_words(10).starts_with("1 GiB"));
    }

    #[test]
    fn a_program_that_never_started_is_said_to_be_that() {
        let missing = std::io::Error::from_raw_os_error(2);
        let said = cannot_start(Path::new("dutchman-x"), &missing, "x module");
        assert!(said.starts_with("the x module at dutchman-x could not be started: "));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_counts_as_itself() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("big"), [0u8; 5000]).unwrap();
        let link = |to: &Path, name: &str| {
            std::os::unix::fs::symlink(to, dir.path().join(name)).unwrap();
        };
        link(elsewhere.path(), "folder");
        link(&elsewhere.path().join("big"), "file");
        link(Path::new("nowhere"), "broken");
        // A link to a folder above it must not go around forever.
        link(dir.path(), "around");
        assert!(!over_limit(dir.path(), 4000));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_read_rights_is_measured_too() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join("hidden");
        std::fs::create_dir(&hidden).unwrap();
        std::fs::write(hidden.join("big"), [0u8; 100]).unwrap();
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0)).unwrap();
        assert!(over_limit(dir.path(), 99));
        assert!(!over_limit(dir.path(), 100));
        // A file without read rights still has a size.
        let file = dir.path().join("file");
        std::fs::write(&file, [0u8; 100]).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0)).unwrap();
        assert!(over_limit(dir.path(), 199));
    }

    #[test]
    fn folders_nested_too_deep_are_over_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let nested = |depth: usize| {
            let mut path = dir.path().join(format!("to-{depth}"));
            path.extend(std::iter::repeat_n("d", depth - 1));
            // On Windows only a whole path may be this long.
            std::fs::create_dir_all(std::path::absolute(path).unwrap()).unwrap();
        };
        let depth = usize::try_from(MAX_OUTPUT_DEPTH).unwrap();
        nested(depth);
        assert!(!over_limit(dir.path(), 10));
        nested(depth + 1);
        assert!(over_limit(dir.path(), 10));
    }

    #[test]
    fn a_folder_that_is_gone_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!over_limit(&dir.path().join("gone"), 0));
    }

    #[test]
    fn folders_that_come_and_go_do_not_stop_the_measuring() {
        let dir = tempfile::tempdir().unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let folder = dir.path().join("a/b/c");
                    let _ = std::fs::create_dir_all(&folder);
                    let _ = std::fs::write(folder.join("file"), [0u8; 10]);
                    let _ = std::fs::remove_dir_all(dir.path().join("a"));
                }
            });
            let over = (0..200).any(|_| over_limit(dir.path(), 1 << 20));
            done.store(true, Ordering::Relaxed);
            assert!(!over);
        });
    }

    #[test]
    fn a_reader_keeps_its_limit_and_says_when_there_was_more() {
        for (length, keep, more) in [(10usize, 10u64, false), (11, 10, true), (100_000, 10, true)] {
            let cut = Arc::new(AtomicBool::new(false));
            let pipe = std::io::Cursor::new(vec![b'x'; length]);
            let reader = drain(pipe, keep, Some(Arc::clone(&cut))).unwrap();
            while !reader.finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(reader.take().len(), 10);
            assert_eq!(cut.load(Ordering::Relaxed), more, "{length}");
        }
    }

    #[test]
    fn half_a_character_is_shown_as_a_sign() {
        assert_eq!(lossy(b"a\xe2\x82"), "a\u{fffd}");
    }

    /// Whether the program is still there. One that ended and was not collected yet is not.
    #[cfg(unix)]
    fn runs(pid: &str) -> bool {
        let listed = crate::background_command("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        let state = lossy(&listed.stdout);
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    }

    /// Runs a shell script whose `$1` is the file it writes its child's process id to. The run
    /// is canceled as soon as that file is there, when `cancel` is set. Fails when the child
    /// outlives the run.
    #[cfg(unix)]
    fn run_with_child(script: &str, cancel: bool, timeout: Duration) -> Option<Run> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let flag = Arc::new(AtomicBool::new(false));
        let options = Options {
            stdout_cap: 10,
            strict_stdout: true,
            apart: true,
            cancel: Some(Arc::clone(&flag)),
            ..Options::plain()
        };
        let ended = AtomicBool::new(false);
        let run = std::thread::scope(|scope| {
            scope.spawn(|| {
                while cancel && !ended.load(Ordering::Relaxed) {
                    if file.exists() {
                        flag.store(true, Ordering::Relaxed);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let args = ["-c", script, "module"].map(OsStr::new);
            let args = [args[0], args[1], args[2], file.as_os_str()];
            let run = run_with(Path::new("/bin/sh"), &args, timeout, "test", &options);
            ended.store(true, Ordering::Relaxed);
            run.unwrap()
        });
        // Without the file, the time was over before the script came to start its child.
        let pid = std::fs::read_to_string(&file).ok()?;
        let pid = pid.trim();
        assert!(!pid.is_empty());
        let deadline = Instant::now() + Duration::from_secs(20);
        while runs(pid) {
            assert!(
                Instant::now() < deadline,
                "the module's child {pid} runs on"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Some(run)
    }

    /// Starts a child and writes its process id in one step, so a reader never sees half of it.
    #[cfg(unix)]
    const START_CHILD: &str = "sleep 120 & echo $! > \"$1.new\"; mv \"$1.new\" \"$1\"";

    #[cfg(unix)]
    const LONG: Duration = Duration::from_secs(60);

    #[cfg(unix)]
    #[test]
    fn a_cancel_stops_what_the_module_started() {
        let run = run_with_child(&format!("{START_CHILD}; wait"), true, LONG).unwrap();
        assert!(run.canceled && !run.timed_out);
        assert!(run.status.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_cancel_stops_what_an_ended_module_left_behind() {
        let run = run_with_child(START_CHILD, true, LONG).unwrap();
        assert!(run.canceled && !run.timed_out);
    }

    #[cfg(unix)]
    #[test]
    fn too_much_output_stops_what_the_module_started() {
        let script = format!("{START_CHILD}; echo more than ten bytes; wait");
        let run = run_with_child(&script, false, LONG).unwrap();
        assert!(run.flooded && !run.timed_out);
    }

    #[cfg(unix)]
    #[test]
    fn the_time_limit_stops_what_the_module_started() {
        // A longer limit follows only when this computer was too busy to start the child in time.
        let run = [1, 5, 25]
            .into_iter()
            .find_map(|limit| {
                let limit = Duration::from_secs(limit);
                run_with_child(&format!("{START_CHILD}; wait"), false, limit)
            })
            .unwrap();
        assert!(run.timed_out);
    }

    #[cfg(unix)]
    #[test]
    fn a_flood_from_what_an_ended_module_left_behind_is_stopped() {
        // Two programs: one that floods and one that only waits, whose id is looked at.
        let script = format!("{START_CHILD}; (while :; do echo flood; done) &");
        let run = run_with_child(&script, false, LONG).unwrap();
        assert!(run.flooded && !run.timed_out);
    }

    #[cfg(unix)]
    #[test]
    fn the_plain_form_does_not_wait_forever_for_an_open_output() {
        let script = "echo done; sleep 30 & echo $! >&2";
        let args = ["-c", script].map(OsStr::new);
        let limit = Duration::from_secs(3);
        let started = Instant::now();
        let run = run(Path::new("/bin/sh"), &args, limit, "test").unwrap();
        let took = started.elapsed();
        let _ = crate::background_command("kill")
            .arg(lossy(&run.stderr).trim())
            .status();
        assert!(took < Duration::from_secs(20), "{took:?}");
        // It ended by itself, and what it said counts.
        assert!(!run.timed_out);
        assert!(run.status.is_some_and(|status| status.success()));
        assert_eq!(lossy(&run.stdout), "done\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_long_error_output_is_cut_and_does_not_stop_the_module() {
        let script = "head -c 300000 /dev/zero | tr '\\0' x >&2; echo done";
        let args = ["-c", script].map(OsStr::new);
        let options = Options {
            strict_stdout: true,
            apart: true,
            ..Options::plain()
        };
        let run = run_with(Path::new("/bin/sh"), &args, LONG, "test", &options).unwrap();
        assert_eq!(lossy(&run.stdout), "done\n");
        assert_eq!(run.stderr.len(), usize::try_from(MAX_STDERR_BYTES).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn what_a_finished_module_leaves_behind_goes_on() {
        let script = "sleep 120 >/dev/null 2>&1 & echo $!";
        let args = ["-c", script].map(OsStr::new);
        let options = Options {
            apart: true,
            ..Options::plain()
        };
        let run = run_with(Path::new("/bin/sh"), &args, LONG, "test", &options).unwrap();
        assert!(run.status.is_some_and(|status| status.success()));
        let pid = lossy(&run.stdout).trim().to_owned();
        let left = runs(&pid);
        let _ = crate::background_command("kill").arg(&pid).status();
        assert!(left);
    }
}
