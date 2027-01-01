//! How a module is started and stopped below a holder, which is the `dutchman` program itself
//! (see `dutchman_core::module_hold`). The modules here are small scripts made by the test.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::process::{Command, Stdio};

const DUTCHMAN: &str = env!("CARGO_BIN_EXE_dutchman");
const HOLD_ARG: &str = dutchman_core::module_hold::HOLD_ARG;

#[test]
fn a_person_can_not_start_a_holder() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(DUTCHMAN)
        .args([HOLD_ARG, DUTCHMAN, "--version"])
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(said.contains("dutchman module write"), "{said}");
}

#[cfg(unix)]
mod unix {
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use dutchman_core::module_host::{Attempt, WriteLimits, WriteStop};

    use super::DUTCHMAN;

    /// A module whose every command runs `body`. `$DIR` is the folder it is in.
    fn module(dir: &Path, body: &str) -> PathBuf {
        let program = dir.join("dutchman-scripted");
        let text = format!("#!/bin/sh\nDIR='{}'\n{body}\n", dir.display());
        std::fs::write(&program, text).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    /// Runs the module's `write` below a holder.
    fn write(program: &Path, limits: &WriteLimits) -> Result<Attempt, String> {
        dutchman_core::module_hold::offer(PathBuf::from(DUTCHMAN));
        let handover = program.with_file_name("handover");
        let mut ran = Attempt::run(
            program,
            "scripted",
            &handover,
            OsStr::new("a b.txt"),
            limits,
        );
        for _ in 0..30 {
            // A program written a moment ago can be "busy" while another test starts a process.
            if !ran.as_ref().is_err_and(|err| err.contains("busy")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            ran = Attempt::run(
                program,
                "scripted",
                &handover,
                OsStr::new("a b.txt"),
                limits,
            );
        }
        ran
    }

    fn limits(seconds: u64) -> WriteLimits {
        WriteLimits {
            timeout: Duration::from_secs(seconds),
            ..WriteLimits::default()
        }
    }

    /// Whether the program is still there. One that ended and was not collected yet is not.
    fn runs(pid: &str) -> bool {
        let listed = Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&listed.stdout).trim().to_owned();
        !state.is_empty() && !state.starts_with('Z')
    }

    fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_gone(file: &Path) {
        let pids = std::fs::read_to_string(file).unwrap();
        assert!(!pids.trim().is_empty());
        for pid in pids.split_whitespace() {
            wait_until(&format!("{pid} runs on"), || !runs(pid));
        }
    }

    /// Cancels the run as soon as `file` is there.
    fn cancel_when(program: &Path, file: &Path) -> Attempt {
        let flag = Arc::new(AtomicBool::new(false));
        let limits = WriteLimits {
            cancel: Some(Arc::clone(&flag)),
            ..limits(60)
        };
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !file.exists() && !over.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                flag.store(true, Ordering::Relaxed);
            });
            let ran = write(program, &limits);
            over.store(true, Ordering::Relaxed);
            ran.unwrap()
        })
    }

    #[test]
    fn a_held_module_gets_what_it_would_get_without_a_holder() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(
            dir.path(),
            "printf '%s\\n' \"$@\" > \"$DIR/args\"\npwd > \"$DIR/cwd\"\ncat > \"$DIR/input\"\n\
             echo '{\"said\": \"on standard output\"}'\necho 'on standard error' >&2\nexit 3",
        );
        let ran = write(&program, &limits(60)).unwrap();
        assert!(ran.stopped().is_none());
        assert_eq!(ran.status_words(), "exit status 3");
        assert_eq!(ran.reply().unwrap()["said"], "on standard output");
        assert_eq!(ran.message(), "on standard error");
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        let args = read("args");
        let args: Vec<&str> = args.lines().collect();
        let handover = dir.path().join("handover");
        assert_eq!(
            args,
            [
                "write",
                handover.to_str().unwrap(),
                "--out",
                ran.staged().to_str().unwrap(),
                "--json"
            ]
        );
        let cwd = std::fs::canonicalize(ran.out_dir().parent().unwrap()).unwrap();
        let seen = std::fs::canonicalize(read("cwd").trim()).unwrap();
        assert_eq!(seen, cwd);
        assert_eq!(read("input"), "");
    }

    #[test]
    fn a_module_that_a_signal_ended_is_reported_as_that() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(dir.path(), "kill -9 $$");
        let ran = write(&program, &limits(60)).unwrap();
        assert_eq!(ran.status_words(), "stopped by a signal");
    }

    #[test]
    fn a_module_that_can_not_start_says_why_at_once() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(dir.path(), "");
        std::fs::write(&program, "#!/nowhere/at-all\n").unwrap();
        let started = Instant::now();
        let err = write(&program, &limits(60)).err().unwrap();
        assert!(err.contains("could not be started"), "{err}");
        assert!(err.contains("No such file"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// Linux refuses to start a program that somebody has open for writing. The holder hands us
    /// that error, and a module we have just written is tried again until the file is closed.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_just_written_module_that_is_still_open_is_started_once_it_is_closed() {
        let _integration_test = crate::parallel_test();
        dutchman_core::module_hold::offer(PathBuf::from(DUTCHMAN));
        let dir = tempfile::tempdir().unwrap();
        let program = module(
            dir.path(),
            r#"echo '{"schema":"dutchman.module-info/1","name":"scripted","version":"1.0.0","interface":1,"reads":[],"writes":["txt"]}'"#,
        );
        let open = std::fs::OpenOptions::new()
            .append(true)
            .open(&program)
            .unwrap();
        let closed = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let closing = Instant::now();
            drop(open);
            closing
        });
        let info = dutchman_core::module_host::info_just_written(&program, "scripted");
        let answered = Instant::now();
        assert!(closed.join().unwrap() <= answered);
        assert_eq!(info.unwrap().writes, ["txt"]);
    }

    #[test]
    fn a_module_that_signals_its_group_does_not_end_the_holder() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(dir.path(), "trap '' TERM\nkill -TERM 0\necho '{}'");
        let ran = write(&program, &limits(60)).unwrap();
        assert!(ran.succeeded(), "{}", ran.status_words());
    }

    #[test]
    fn a_cancel_ends_the_module_and_its_programs() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pids");
        let program = module(
            dir.path(),
            "sleep 120 &\necho $$ $! > \"$DIR/new\"\nmv \"$DIR/new\" \"$DIR/pids\"\nwait",
        );
        let ran = cancel_when(&program, &file);
        assert!(matches!(ran.stopped(), Some((WriteStop::Canceled, _))));
        assert_gone(&file);
    }

    /// Only Linux lets the holder adopt a program whose parent ended.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_in_a_session_of_its_own_whose_parent_ended_is_ended_too() {
        let _integration_test = crate::parallel_test();
        if Command::new("setsid").arg("--version").output().is_err() {
            eprintln!("skipped: there is no setsid here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pids");
        let program = module(
            dir.path(),
            "setsid sh -c 'sleep 120 >/dev/null 2>&1 & echo $! > \"$1/new\"; mv \"$1/new\" \"$1/pids\"' x \"$DIR\"\n\
             sleep 120",
        );
        let ran = cancel_when(&program, &file);
        assert!(matches!(ran.stopped(), Some((WriteStop::Canceled, _))));
        assert_gone(&file);
    }

    #[test]
    fn a_folder_without_rights_does_not_stay_after_a_cancel() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(
            dir.path(),
            "pwd > \"$DIR/cwd\"\nmkdir -p hidden/below\necho x > hidden/below/file\n\
             chmod 500 hidden/below\nchmod 0 hidden\necho > \"$DIR/ready\"\nsleep 120",
        );
        let ran = cancel_when(&program, &dir.path().join("ready"));
        assert!(matches!(ran.stopped(), Some((WriteStop::Canceled, _))));
        let cwd = std::fs::read_to_string(dir.path().join("cwd")).unwrap();
        let cwd = PathBuf::from(cwd.trim());
        assert!(cwd.is_dir());
        drop(ran);
        assert!(!cwd.exists());
    }

    #[test]
    fn what_a_held_module_leaves_behind_goes_on() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(
            dir.path(),
            "sleep 120 >/dev/null 2>&1 &\necho $! > \"$DIR/pid\"\necho '{}'",
        );
        let ran = write(&program, &limits(60)).unwrap();
        assert!(ran.succeeded(), "{}", ran.status_words());
        let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
        let left = runs(pid.trim());
        let _ = Command::new("kill").arg(pid.trim()).status();
        assert!(left);
    }

    #[test]
    fn a_module_does_not_outlive_its_holder() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let program = module(
            dir.path(),
            "echo $$ > \"$DIR/pid\"\nsleep 1\nkill -9 $PPID\nsleep 120",
        );
        let started = Instant::now();
        let err = write(&program, &limits(60)).err().unwrap();
        assert!(err.contains("how it ended is not known"), "{err}");
        assert!(!err.contains("could not be started"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(30));
        assert_gone(&dir.path().join("pid"));
    }

    #[test]
    fn a_module_does_not_outlive_a_dutchman_that_was_killed() {
        let _integration_test = crate::parallel_test();
        // SIGKILL leaves Dutchman no time to do anything.
        ends_with_dutchman("-KILL");
    }

    #[test]
    fn a_module_does_not_outlive_a_dutchman_that_was_asked_to_end() {
        let _integration_test = crate::parallel_test();
        ends_with_dutchman("-TERM");
    }

    /// Sends `signal` to a Dutchman that runs a module. The module, what it started, its holder,
    /// and its folder must be gone afterwards.
    fn ends_with_dutchman(signal: &str) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pids");
        let program = module(
            dir.path(),
            "pwd > \"$DIR/cwd\"\necho $PPID > \"$DIR/holder\"\nsleep 120 &\n\
             echo $$ $! $PPID > \"$DIR/new\"\nmv \"$DIR/new\" \"$DIR/pids\"\nwait",
        );
        let start = || {
            Command::new(DUTCHMAN)
                .args(["module", "check", program.to_str().unwrap()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut dutchman = start();
        wait_until("the module did not start", || {
            if !file.exists() && dutchman.try_wait().unwrap().is_some() {
                // The program was busy.
                dutchman = start();
            }
            file.exists()
        });
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        let cwd = PathBuf::from(read("cwd").trim());
        assert!(cwd.is_dir());
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let holder = read("holder").trim().parse().unwrap();
            assert!(dutchman_core::module_hold::is_holder(holder));
            assert!(!dutchman_core::module_hold::is_holder(dutchman.id()));
        }
        let sent = Command::new("kill")
            .args([signal, &dutchman.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        dutchman.wait().unwrap();
        assert_gone(&file);
        wait_until("the module's folder is still there", || !cwd.exists());
    }
}

#[cfg(windows)]
mod windows {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use dutchman_launcher::job::Job;

    use super::{DUTCHMAN, HOLD_ARG};

    fn hold(args: &[&str]) -> Child {
        Command::new(DUTCHMAN)
            .arg(HOLD_ARG)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn go(holder: &mut Child) {
        let mut input = holder.stdin.take().unwrap();
        input.write_all(b"go word\n").unwrap();
    }

    fn listed(pid: u32) -> bool {
        let listed = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .unwrap();
        assert!(listed.status.success());
        String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
    }

    #[test]
    fn the_exit_code_and_the_output_are_the_modules_own() {
        let _integration_test = crate::parallel_test();
        for code in [0, 3, 300, -1_073_741_819] {
            let mut holder = hold(&["cmd.exe", "/C", &format!("echo said& exit {code}")]);
            go(&mut holder);
            let out = holder.wait_with_output().unwrap();
            assert_eq!(out.status.code(), Some(code), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "said");
            assert!(out.stderr.is_empty(), "{out:?}");
        }
    }

    #[test]
    fn arguments_with_spaces_and_quotes_arrive_whole() {
        let _integration_test = crate::parallel_test();
        // Dutchman repeats an argument it doesn't know, so it can be compared with a plain start.
        let args = [
            "module",
            "write",
            "a \"b\" c\\",
            "--with",
            "",
            "--no such\\\" option",
        ];
        let plain = Command::new(DUTCHMAN)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let mut all = vec![DUTCHMAN];
        all.extend(args);
        let mut holder = hold(&all);
        go(&mut holder);
        let held = holder.wait_with_output().unwrap();
        assert_eq!(held.status.code(), plain.status.code());
        assert_eq!(held.stdout, plain.stdout);
        assert_eq!(held.stderr, plain.stderr);
        assert!(!plain.stderr.is_empty());
    }

    #[test]
    fn nothing_starts_when_dutchman_ends_before_the_word() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("started");
        let mut holder = hold(&["cmd.exe", "/C", "mkdir", marker.to_str().unwrap()]);
        std::thread::sleep(Duration::from_millis(300));
        assert!(holder.try_wait().unwrap().is_none(), "it did not wait");
        drop(holder.stdin.take());
        assert_eq!(holder.wait().unwrap().code(), Some(2));
        assert!(!marker.exists());
    }

    #[test]
    fn a_program_that_is_not_there_is_told_with_the_word() {
        let _integration_test = crate::parallel_test();
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.exe");
        let mut holder = hold(&[missing.to_str().unwrap()]);
        go(&mut holder);
        let out = holder.wait_with_output().unwrap();
        assert!(!out.status.success());
        assert!(out.stderr.starts_with(b"word "), "{out:?}");
    }

    #[test]
    fn what_a_module_starts_at_once_is_in_the_job() {
        let _integration_test = crate::parallel_test();
        // It starts a program first of all, and says that program's id.
        let script = "$p = Start-Process -FilePath ping.exe -ArgumentList '-n 600 127.0.0.1' \
                      -WindowStyle Hidden -PassThru; Write-Output $p.Id; Wait-Process -Id $p.Id";
        let mut holder = hold(&[
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ]);
        let job = Job::holding(&holder).unwrap();
        go(&mut holder);
        let mut line = String::new();
        BufReader::new(holder.stdout.take().unwrap())
            .take(100)
            .read_line(&mut line)
            .unwrap();
        let pid: u32 = line.trim().parse().unwrap();
        assert!(listed(pid));
        job.end();
        let deadline = Instant::now() + Duration::from_secs(30);
        while listed(pid) {
            assert!(Instant::now() < deadline, "{pid} runs on");
            std::thread::sleep(Duration::from_millis(50));
        }
        holder.wait().unwrap();
    }
}
