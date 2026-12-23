//! Running a module program with its time, output and files bounded.
//!
//! The electronics module ([`crate::module`]) and the modules that write ([`crate::module_host`])
//! share this runner. [`run`] is the plain form the electronics module has always used.
//! [`run_with`] adds what a general module needs: its folder watched while it runs, a reply that
//! may not be cut short, and an environment without secrets.

use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most a module may write into its output folder.
pub(crate) const MAX_OUTPUT_BYTES: u64 = 4 << 30;
/// The most files a module may write into its output folder.
pub(crate) const MAX_OUTPUT_FILES: u64 = 100_000;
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
    /// Set by the caller to stop the program: it is killed and [`Run::cancelled`] is set.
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
    pub cancelled: bool,
}

/// Whether an environment variable's name says it holds a secret. These are not passed on to a
/// module that is not the electronics module; the rest (PATH, HOME, TEMP, SystemRoot, ...) is.
pub(crate) fn secret_like(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "API_KEY",
        "ACCESS_KEY",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// Whether the folder holds more than `limit` bytes or too many files.
pub(crate) fn over_limit(dir: &Path, limit: u64) -> bool {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            files += 1;
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                bytes = bytes.saturating_add(meta.len());
            }
            if bytes > limit || files > MAX_OUTPUT_FILES {
                return true;
            }
        }
    }
    false
}

/// Fails when the folder holds more than `limit` bytes or too many files. `label` names the
/// module in the message ("electronics module").
pub(crate) fn measure(dir: &Path, limit: u64, label: &str) -> Result<(), String> {
    if over_limit(dir, limit) {
        return Err(format!(
            "the {label} wrote more than Dutchman accepts ({} GiB or {MAX_OUTPUT_FILES} files), so the file was not read",
            limit >> 30
        ));
    }
    Ok(())
}

/// Reads up to `keep` bytes, then the rest into nowhere so the program never blocks on a full
/// pipe. With `cut`, it is set when there was more than `keep`.
fn drain(
    mut pipe: impl Read + Send + 'static,
    keep: u64,
    cut: Option<Arc<AtomicBool>>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = (&mut pipe).take(keep).read_to_end(&mut kept);
        if let Some(cut) = &cut {
            let mut probe = [0u8; 1];
            if matches!(pipe.read(&mut probe), Ok(count) if count > 0) {
                cut.store(true, Ordering::Relaxed);
            }
        }
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        kept
    })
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
    let mut command = crate::background_command(&program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = options.cwd {
        command.current_dir(cwd);
    }
    if options.scrub_env {
        for (name, _) in std::env::vars_os() {
            if secret_like(&name.to_string_lossy()) {
                command.env_remove(&name);
            }
        }
    }
    let mut child = crate::activity::spawn(&mut command, purpose)?;
    let cut = Arc::new(AtomicBool::new(false));
    let stdout = child.stdout.take().map(|p| {
        drain(
            p,
            options.stdout_cap,
            options.strict_stdout.then(|| Arc::clone(&cut)),
        )
    });
    let stderr = child
        .stderr
        .take()
        .map(|p| drain(p, MAX_STDERR_BYTES, None));
    let deadline = Instant::now() + timeout;
    let mut next_watch = Instant::now() + WATCH_EVERY;
    let (mut timed_out, mut flooded, mut overfull, mut cancelled) = (false, false, false, false);
    let asked_to_stop = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
        } else if asked_to_stop() {
            cancelled = true;
        } else if cut.load(Ordering::Relaxed) {
            flooded = true;
        } else if let Some(watch) = &options.watch {
            if now >= next_watch {
                next_watch = now + WATCH_EVERY;
                overfull = over_limit(watch.dir, watch.bytes);
            }
        }
        if timed_out || flooded || overfull || cancelled {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // A module that ended can leave a child behind that still holds its output open. Waiting for
    // that child is part of the time the module has.
    if options.strict_stdout && status.is_some() {
        let open = |handle: &Option<std::thread::JoinHandle<Vec<u8>>>| {
            handle.as_ref().is_some_and(|handle| !handle.is_finished())
        };
        while open(&stdout) || open(&stderr) {
            if Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            if asked_to_stop() {
                cancelled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // After a stop a child of the module may still hold the pipes: leave the readers behind.
    let stopped = timed_out || flooded || overfull || cancelled;
    let collect = |handle: Option<std::thread::JoinHandle<Vec<u8>>>| {
        if stopped {
            return Vec::new();
        }
        handle.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    let stdout = collect(stdout);
    let stderr = collect(stderr);
    // The program may have ended before the reader noticed that its reply was too long.
    let flooded = flooded || cut.load(Ordering::Relaxed);
    Ok(Run {
        status,
        stdout,
        stderr,
        timed_out,
        flooded,
        overfull,
        cancelled,
    })
}

/// "the <label> at <program> could not be started: <why>".
pub(crate) fn cannot_start(program: &Path, err: &std::io::Error, label: &str) -> String {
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
        ] {
            assert!(secret_like(name), "{name}");
        }
        for name in ["PATH", "HOME", "TEMP", "SystemRoot", "LANG", "KEYBOARD"] {
            assert!(!secret_like(name), "{name}");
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
}
