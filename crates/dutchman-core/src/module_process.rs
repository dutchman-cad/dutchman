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
use std::time::Duration;

use crate::time::Instant;

use crate::module_tree::Tree;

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
    let deadline = Instant::now() + timeout;
    let retry_until = options.just_written.then_some(deadline);
    let mut tree = Tree::spawn(&mut command, purpose, options.apart, retry_until)?;
    let cut = Arc::new(AtomicBool::new(false));
    let stdout = tree.process.stdout.take().map(|p| {
        drain(
            p,
            options.stdout_cap,
            options.strict_stdout.then(|| Arc::clone(&cut)),
        )
    });
    let stderr = tree
        .process
        .stderr
        .take()
        .map(|p| drain(p, MAX_STDERR_BYTES, None));
    let mut next_watch = Instant::now() + WATCH_EVERY;
    let (mut timed_out, mut flooded, mut overfull, mut canceled) = (false, false, false, false);
    let asked_to_stop = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let ended = loop {
        if tree.ended()? {
            break true;
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
        } else if asked_to_stop() {
            canceled = true;
        } else if cut.load(Ordering::Relaxed) {
            flooded = true;
        } else if let Some(watch) = &options.watch {
            if now >= next_watch {
                next_watch = now + WATCH_EVERY;
                overfull = over_limit(watch.dir, watch.bytes);
            }
        }
        if timed_out || flooded || overfull || canceled {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // A module that ended can leave a child behind that still holds its output open. Waiting for
    // that child is part of the time the module has.
    if options.strict_stdout && ended {
        let open = |handle: &Option<std::thread::JoinHandle<Vec<u8>>>| {
            handle.as_ref().is_some_and(|handle| !handle.is_finished())
        };
        while open(&stdout) || open(&stderr) {
            if Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            if asked_to_stop() {
                canceled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let stopped = timed_out || flooded || overfull || canceled;
    let after_stop = stopped.then(|| tree.stop());
    // After a stop a program that left the module's group may still hold the pipes: leave the
    // readers behind.
    let collect = |handle: Option<std::thread::JoinHandle<Vec<u8>>>| {
        if stopped {
            return Vec::new();
        }
        handle.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    let stdout = collect(stdout);
    let stderr = collect(stderr);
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
