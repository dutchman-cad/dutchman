//! The holder: a copy of Dutchman that starts a module and stays above it.
//!
//! Dutchman starts itself with [`HOLD_ARG`], the module's program, and the module's arguments.
//! That copy, the holder, starts the module and does nothing else. The module gets the holder's
//! arguments after the program, its environment, its working folder, and its two outputs as they
//! are, and an empty input. What the holder is for differs by system:
//!
//! **Windows.** A program joins a job object only after it started, and what it started before
//! that is not in the job. So the holder waits for one line on its input before it starts the
//! module, and Dutchman writes that line only after the holder is in the job. Everything the
//! holder starts from then on is in the job from its first instruction. When Dutchman ends before
//! the line, the input closes and the holder ends without starting anything. When it ends after
//! the line, the job closes and Windows ends everything in it. The holder ends with the module's
//! own exit code.
//!
//! **Linux and macOS.** No job exists there, and nothing ends a module when Dutchman is killed.
//! The holder's input is one end of a socket. It says there when the module started and how it
//! ended, and it takes one of three orders: to stop, to leave, or to stop because Dutchman ends. A
//! closed socket, which is all that is left of a Dutchman that crashed, counts as the last one. On
//! a stop the holder ends the module's process group and every program below the module, also one
//! in another group or session. When Dutchman ends, the holder also removes the module's folder. On
//! Linux the holder adopts programs whose parent ended, so none can get out from under it. On macOS
//! a program whose parent ended belongs to the system, and one that also left the module's group
//! can't be found.
//!
//! The module doesn't lead the holder's group, but one of its own, so a module that signals its
//! whole group does not end the holder.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The first argument of a holder. The module's program and its arguments follow.
#[doc(hidden)]
pub const HOLD_ARG: &str = "--hold-module";

/// The program that can be started as a holder.
static HOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Call this first in a program that runs modules. When the program was started as a holder, this
/// holds the module and ends the program. Otherwise it notes that this program can be a holder,
/// and returns.
pub fn answer() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == HOLD_ARG) {
        let code = match args.next() {
            Some(program) => hold(Path::new(&program), args.collect()),
            None => refuse(),
        };
        std::process::exit(code);
    }
    if let Ok(program) = std::env::current_exe() {
        offer(program);
    }
}

/// Notes that `program` calls [`answer`] first, so it can be a holder. The first one stays.
#[doc(hidden)]
pub fn offer(program: PathBuf) {
    let _ = HOLDER.set(program);
}

/// The program to start as a holder. None in a program that never called [`answer`], such as a
/// test: its modules are started without one.
pub(crate) fn holder() -> Option<&'static Path> {
    if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        HOLDER.get().map(PathBuf::as_path)
    } else {
        None
    }
}

/// Whether `pid` is a holder that runs. One that ended has no arguments any more.
#[doc(hidden)]
#[cfg(target_os = "linux")]
pub fn is_holder(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .is_ok_and(|line| line.split(|byte| *byte == 0).nth(1) == Some(HOLD_ARG.as_bytes()))
}

/// Whether `pid` is a holder that runs. One that ended has no arguments any more.
#[doc(hidden)]
#[cfg(target_os = "macos")]
pub fn is_holder(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    system
        .process(pid)
        .and_then(|process| process.cmd().get(1))
        .is_some_and(|arg| arg == HOLD_ARG)
}

/// Somebody started a holder by hand.
fn refuse() -> i32 {
    // Not `eprintln!`, which panics when nobody reads our output any more.
    let _ = writeln!(
        std::io::stderr(),
        "dutchman: {HOLD_ARG} is how Dutchman starts a module, and only Dutchman can use it. To run a module, use `dutchman module write`."
    );
    2
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn hold(program: &Path, args: Vec<OsString>) -> i32 {
    unix::hold(program, args)
}

#[cfg(windows)]
fn hold(program: &Path, args: Vec<OsString>) -> i32 {
    windows::hold(program, args)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn hold(_program: &Path, _args: Vec<OsString>) -> i32 {
    refuse()
}

/// Why a module could not be started, as one line for Dutchman to read.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn error_words(error: &std::io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("os {code}"),
        None => format!("text {}", error.to_string().replace(['\r', '\n'], " ")),
    }
}

/// The error [`error_words`] wrote down: with a system's code it is the same error again.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn error_from_words(words: &str) -> std::io::Error {
    if let Some(code) = words
        .strip_prefix("os ")
        .and_then(|code| code.trim().parse().ok())
    {
        return std::io::Error::from_raw_os_error(code);
    }
    std::io::Error::other(words.strip_prefix("text ").unwrap_or(words).to_owned())
}

/// The holder itself could not be started or used.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) fn no_holder(error: &std::io::Error) -> std::io::Error {
    std::io::Error::new(
        error.kind(),
        format!("Dutchman could not start the part of itself that runs modules: {error}. If Dutchman was just updated, close it and open it again."),
    )
}

/// What Dutchman and a holder say to each other on Linux and macOS.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod unix {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsString;
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use rustix::process::{
        kill_process, kill_process_group, waitid, Pid, Signal, WaitId, WaitIdOptions, WaitIdStatus,
    };

    /// The order to end the module and everything below it.
    const STOP: u8 = b's';
    /// The same, and to remove the module's folder, because Dutchman ends and won't. A closed
    /// socket means this too.
    const CLOSE: u8 = b'c';
    /// The order to end without touching what the module left running.
    const LEAVE: u8 = b'l';

    /// How often a holder looks whether its module ended.
    const TICK: Duration = Duration::from_millis(10);
    /// How often it looks for orders and ended programs once the module ended.
    const SLOW_TICK: Duration = Duration::from_secs(1);
    /// How long a holder tries to end everything before it gives up on what won't end, such as a
    /// program that runs as another user.
    const END_WAIT: Duration = Duration::from_secs(5);
    /// How long a holder may take to say that the module started.
    const START_WAIT: Duration = Duration::from_secs(30);
    /// The longest line a holder writes.
    const MAX_LINE: usize = 4096;

    /// Dutchman's end of the socket.
    pub(crate) struct Link {
        stream: UnixStream,
        line: Vec<u8>,
        module: Option<Pid>,
    }

    impl Link {
        /// A new link, and the other end of it for the holder's input.
        pub(crate) fn new() -> std::io::Result<(Self, Stdio)> {
            let (ours, theirs) = UnixStream::pair()?;
            let link = Self {
                stream: ours,
                line: Vec::new(),
                module: None,
            };
            Ok((link, Stdio::from(OwnedFd::from(theirs))))
        }

        /// The same link, for [`order_close`] from another thread.
        pub(crate) fn orders(&self) -> std::io::Result<UnixStream> {
            self.stream.try_clone()
        }

        /// Waits until the holder says that the module started, or fails with why it did not.
        pub(crate) fn started(&mut self) -> std::io::Result<()> {
            let deadline = Instant::now() + START_WAIT;
            self.stream.set_read_timeout(Some(TICK))?;
            let line =
                loop {
                    match self.next_line() {
                        Ok(Some(line)) => break line,
                        Ok(None) if Instant::now() < deadline => {}
                        Ok(None) => return Err(std::io::Error::new(
                            ErrorKind::TimedOut,
                            "it did not start in time. Try again when this computer is less busy",
                        )),
                        Err(_) => {
                            return Err(super::no_holder(&std::io::Error::other(
                                "it ended before the module started",
                            )))
                        }
                    }
                };
            if let Some(why) = line.strip_prefix("failed ") {
                return Err(super::error_from_words(why));
            }
            self.module = line
                .strip_prefix("started ")
                .and_then(|pid| pid.parse().ok())
                .and_then(Pid::from_raw);
            if self.module.is_none() {
                return Err(super::no_holder(&std::io::Error::other(
                    "it gave an answer Dutchman does not know",
                )));
            }
            self.stream.set_nonblocking(true)
        }

        /// How the module ended: None while it runs, and `Some(None)` when that isn't known.
        pub(crate) fn ended(&mut self) -> Option<Option<ExitStatus>> {
            match self.next_line() {
                Ok(None) => None,
                Ok(Some(line)) => Some(
                    line.strip_prefix("ended ")
                        .and_then(|raw| raw.parse().ok())
                        .map(ExitStatus::from_raw),
                ),
                Err(_) => {
                    // Something else ended the holder, a moment ago: this is looked at every few
                    // milliseconds while a module runs. Its module has nobody above it any more.
                    self.end_group();
                    Some(None)
                }
            }
        }

        /// Ends the module's process group, when the holder can't.
        pub(crate) fn end_group(&self) {
            if let Some(module) = self.module {
                let _ = kill_process_group(module, Signal::KILL);
            }
        }

        pub(crate) fn stop(&self) {
            order(&self.stream, STOP);
        }

        pub(crate) fn leave(&self) {
            order(&self.stream, LEAVE);
        }

        /// The next whole line, None when there is none yet, or an error when none will come.
        fn next_line(&mut self) -> std::io::Result<Option<String>> {
            let mut byte = [0u8; 1];
            loop {
                match self.stream.read(&mut byte) {
                    Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                    Ok(_) if byte == *b"\n" => {
                        let line = std::mem::take(&mut self.line);
                        return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
                    }
                    Ok(_) if self.line.len() >= MAX_LINE => {
                        return Err(ErrorKind::InvalidData.into())
                    }
                    Ok(_) => self.line.extend_from_slice(&byte),
                    Err(err) if err.kind() == ErrorKind::Interrupted => {}
                    Err(err) if nothing_yet(&err) => return Ok(None),
                    Err(err) => return Err(err),
                }
            }
        }
    }

    /// Tells a holder to stop its module and to remove its folder: Dutchman is about to end.
    pub(crate) fn order_close(stream: &UnixStream) {
        order(stream, CLOSE);
    }

    /// Does nothing when the holder has ended.
    fn order(mut stream: &UnixStream, order: u8) {
        let _ = stream.write_all(&[order]);
    }

    fn nothing_yet(err: &std::io::Error) -> bool {
        matches!(
            err.kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
        )
    }

    /// Holds one module from its start until Dutchman gives an order or ends.
    pub(super) fn hold(program: &Path, args: Vec<OsString>) -> i32 {
        // Only a socket takes a time limit, so an input from anywhere else is refused here.
        let link = std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map(UnixStream::from)
            .and_then(|link| link.set_read_timeout(Some(TICK)).map(|()| link));
        let Ok(mut link) = link else {
            return super::refuse();
        };
        let folder = crate::module_folder::working_folder();
        // Programs below the module whose parent ends come to us instead of to the system.
        #[cfg(target_os = "linux")]
        let _ = rustix::process::set_child_subreaper(Some(rustix::process::getpid()));
        let started = std::fs::File::open("/dev/null").and_then(|nowhere| {
            let child = crate::background_command(program)
                .args(args)
                .stdin(Stdio::null())
                .process_group(0)
                .spawn()?;
            Ok((child, nowhere))
        });
        let (child, nowhere) = match started {
            Ok(started) => started,
            Err(err) => {
                let _ = writeln!(link, "failed {}", super::error_words(&err));
                return 1;
            }
        };
        let module = Pid::from_child(&child);
        // The outputs belong to the module: Dutchman reads them until nobody holds them any more.
        let let_go = rustix::stdio::dup2_stdout(&nowhere)
            .and_then(|()| rustix::stdio::dup2_stderr(&nowhere));
        if let Err(err) = let_go {
            end_all(module);
            let _ = writeln!(link, "failed {}", super::error_words(&err.into()));
            return 1;
        }
        let _ = writeln!(link, "started {}", child.id());
        let mut code = None;
        let mut looked = Instant::now();
        loop {
            if code.is_none() {
                if let Some(status) = ended(module) {
                    let raw = status.and_then(|status| raw_status(&status));
                    let _ = match raw {
                        Some(raw) => writeln!(link, "ended {raw}"),
                        None => writeln!(link, "ended unknown"),
                    };
                    code = Some(raw.map_or(1, shell_code));
                    let _ = link.set_read_timeout(Some(SLOW_TICK));
                }
            }
            let mut byte = [0u8; 1];
            match link.read(&mut byte) {
                Ok(1) if byte == [LEAVE] => return code.unwrap_or(1),
                Err(err) if nothing_yet(&err) => {}
                Ok(1) if byte == [STOP] => {
                    end_all(module);
                    return 137;
                }
                // Dutchman ends, or is gone already.
                _ => {
                    end_all(module);
                    if let Some(folder) = &folder {
                        crate::module_folder::remove(folder);
                    }
                    return 137;
                }
            }
            if looked.elapsed() >= SLOW_TICK {
                looked = Instant::now();
                #[cfg(target_os = "linux")]
                collect_adopted(module);
            }
        }
    }

    /// How the module ended, without collecting it, so no other program gets its id: None while it
    /// runs, and `Some(None)` when the system doesn't say.
    fn ended(module: Pid) -> Option<Option<WaitIdStatus>> {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        match waitid(WaitId::Pid(module), options) {
            Ok(Some(status)) => Some(Some(status)),
            Ok(None) | Err(rustix::io::Errno::INTR) => None,
            Err(_) => Some(None),
        }
    }

    /// The status as `wait` gives it, which is what [`ExitStatus::from_raw`] takes.
    fn raw_status(status: &WaitIdStatus) -> Option<i32> {
        if let Some(code) = status.exit_status() {
            return Some((code & 0xff) << 8);
        }
        let core = if status.dumped() { 0x80 } else { 0 };
        status
            .terminating_signal()
            .map(|signal| (signal & 0x7f) | core)
    }

    /// The exit code a shell gives for that status. The activity log shows it.
    fn shell_code(raw: i32) -> i32 {
        match raw & 0x7f {
            0 => (raw >> 8) & 0xff,
            signal => 128 + signal,
        }
    }

    /// Ends the module, its process group, and every program below this one.
    ///
    /// A program can start another between our look and our signal, so this looks again until
    /// nothing is left. On Linux the system says when that is: every program below us is our
    /// child or becomes it, so having no child means that none is left.
    fn end_all(module: Pid) {
        let deadline = Instant::now() + END_WAIT;
        let own = std::process::id();
        let mut collected = false;
        loop {
            let below = below(own, &listed());
            if !collected {
                // The module isn't collected yet, so this is still its group and no other.
                let _ = kill_process_group(module, Signal::KILL);
            }
            for program in &below {
                let Some(pid) = to_pid(program.pid) else {
                    continue;
                };
                // A group led by one of these holds nothing but these.
                if program.group == Some(program.pid) {
                    let _ = kill_process_group(pid, Signal::KILL);
                }
                let _ = kill_process(pid, Signal::KILL);
            }
            let only_module = below.iter().all(|p| to_pid(p.pid) == Some(module));
            if nothing_left(module, &mut collected) && only_module {
                return;
            }
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Collects every program that ended. True when this program has no child left.
    #[cfg(target_os = "linux")]
    fn nothing_left(module: Pid, collected: &mut bool) -> bool {
        use rustix::process::{wait, WaitOptions};
        loop {
            match wait(WaitOptions::NOHANG) {
                Ok(Some((pid, _))) => *collected |= pid == module,
                Ok(None) => return false,
                Err(rustix::io::Errno::INTR) => {}
                Err(_) => return true,
            }
        }
    }

    /// Whether the module ended and nothing in its group takes a signal any more. The module is
    /// left uncollected, so its group's id stays its own.
    #[cfg(target_os = "macos")]
    fn nothing_left(module: Pid, _collected: &mut bool) -> bool {
        ended(module).is_some() && rustix::process::test_kill_process_group(module).is_err()
    }

    /// Collects the adopted programs that ended, so they don't use up process ids. The module
    /// stays uncollected.
    #[cfg(target_os = "linux")]
    fn collect_adopted(module: Pid) {
        use rustix::process::{waitpid, WaitOptions};
        let own = std::process::id();
        for program in listed() {
            if program.parent != own || !program.over {
                continue;
            }
            if let Some(pid) = to_pid(program.pid).filter(|pid| *pid != module) {
                let _ = waitpid(Some(pid), WaitOptions::NOHANG);
            }
        }
    }

    fn to_pid(pid: u32) -> Option<Pid> {
        i32::try_from(pid).ok().and_then(Pid::from_raw)
    }

    /// One program the system lists.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Listed {
        pid: u32,
        parent: u32,
        group: Option<u32>,
        /// It ended and was not collected yet.
        #[cfg(target_os = "linux")]
        over: bool,
    }

    #[cfg(target_os = "linux")]
    fn listed() -> Vec<Listed> {
        let Ok(folders) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        folders
            .flatten()
            .filter_map(|folder| {
                let pid = folder.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read(folder.path().join("stat")).ok()?;
                from_stat(pid, &String::from_utf8_lossy(&stat))
            })
            .collect()
    }

    /// Reads `/proc/<pid>/stat`: the id, the name in parentheses, the state, the parent, and the
    /// group. A name can hold spaces and parentheses, so the last one counts.
    #[cfg(target_os = "linux")]
    fn from_stat(pid: u32, stat: &str) -> Option<Listed> {
        let (_, rest) = stat.rsplit_once(')')?;
        let mut fields = rest.split_whitespace();
        let state = fields.next()?;
        let parent = fields.next()?.parse().ok()?;
        let group = fields.next()?.parse().ok();
        Some(Listed {
            pid,
            parent,
            group,
            over: matches!(state, "Z" | "X"),
        })
    }

    #[cfg(target_os = "macos")]
    fn listed() -> Vec<Listed> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        system
            .processes()
            .iter()
            .filter_map(|(id, process)| {
                let pid = id.as_u32();
                let group = to_pid(pid)
                    .and_then(|pid| rustix::process::getpgid(Some(pid)).ok())
                    .and_then(|group| u32::try_from(group.as_raw_pid()).ok());
                Some(Listed {
                    pid,
                    parent: process.parent()?.as_u32(),
                    group,
                })
            })
            .collect()
    }

    /// The programs below `root`: its children, their children, and so on.
    fn below(root: u32, all: &[Listed]) -> Vec<Listed> {
        let mut children = BTreeMap::<u32, Vec<Listed>>::new();
        for program in all {
            children.entry(program.parent).or_default().push(*program);
        }
        let mut seen = BTreeSet::from([root]);
        let mut pending = vec![root];
        let mut found = Vec::new();
        while let Some(parent) = pending.pop() {
            for program in children.get(&parent).into_iter().flatten() {
                if seen.insert(program.pid) {
                    pending.push(program.pid);
                    found.push(*program);
                }
            }
        }
        found
    }

    #[cfg(test)]
    #[allow(clippy::unwrap_used)]
    mod tests {
        use super::*;

        fn program(pid: u32, parent: u32) -> Listed {
            Listed {
                pid,
                parent,
                group: Some(pid),
                #[cfg(target_os = "linux")]
                over: false,
            }
        }

        #[test]
        fn everything_below_a_program_is_found_and_nothing_else() {
            let all = [
                program(1, 0),
                program(10, 1),
                program(12, 11),
                program(11, 10),
                program(20, 1),
                // Two that name each other must not go on forever.
                program(30, 31),
                program(31, 30),
            ];
            let mut found: Vec<u32> = below(10, &all).iter().map(|p| p.pid).collect();
            found.sort_unstable();
            assert_eq!(found, [11, 12]);
            assert_eq!(below(30, &all).len(), 1);
            assert!(below(99, &all).is_empty());
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_program_name_with_parentheses_is_read_past() {
            let listed = from_stat(7, "7 (a) Z 9 (b) S 5 6 6 0 -1 4194304").unwrap();
            assert_eq!((listed.parent, listed.group), (5, Some(6)));
            assert!(!listed.over);
            assert!(from_stat(7, "7 (x) Z 5 6").unwrap().over);
            assert!(from_stat(7, "7 (x").is_none());
            assert!(from_stat(7, "").is_none());
        }

        #[test]
        fn a_status_goes_over_the_link_unchanged() {
            for (script, code, signal) in [("exit 3", Some(3), None), ("kill -9 $$", None, Some(9))]
            {
                let mut child = crate::background_command("/bin/sh")
                    .args(["-c", script])
                    .spawn()
                    .unwrap();
                let status = loop {
                    if let Some(status) = ended(Pid::from_child(&child)) {
                        break status.unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                };
                let sent = ExitStatus::from_raw(raw_status(&status).unwrap());
                assert_eq!((sent.code(), sent.signal()), (code, signal));
                assert_eq!(sent, child.wait().unwrap());
            }
            assert_eq!(shell_code(3 << 8), 3);
            assert_eq!(shell_code(9), 137);
            assert_eq!(shell_code(11 | 0x80), 139);
        }

        /// A link and the holder's end of it.
        fn link() -> (Link, UnixStream) {
            let (stream, theirs) = UnixStream::pair().unwrap();
            let link = Link {
                stream,
                line: Vec::new(),
                module: None,
            };
            (link, theirs)
        }

        #[test]
        fn a_start_that_failed_keeps_its_error() {
            let (mut link, mut theirs) = link();
            theirs.write_all(b"failed os 2\n").unwrap();
            let err = link.started().unwrap_err();
            assert_eq!(err.kind(), ErrorKind::NotFound);
            assert_eq!(err.raw_os_error(), Some(2));
        }

        #[test]
        fn a_holder_that_ends_before_the_start_is_an_error() {
            let (mut link, theirs) = link();
            drop(theirs);
            assert!(link.started().unwrap_err().to_string().contains("ended"));
        }

        #[test]
        fn half_a_line_is_not_an_answer_yet() {
            let (mut link, mut theirs) = link();
            link.stream.set_nonblocking(true).unwrap();
            assert!(link.ended().is_none());
            theirs.write_all(b"ended 7").unwrap();
            assert!(link.ended().is_none());
            theirs.write_all(b"68\n").unwrap();
            assert_eq!(link.ended().unwrap().unwrap().code(), Some(3));
            drop(theirs);
            assert_eq!(link.ended(), Some(None));
        }
    }
}

/// How a holder starts its module on Windows.
#[cfg(windows)]
pub(crate) mod windows {
    use std::ffi::OsString;
    use std::hash::{BuildHasher, Hasher};
    use std::io::{BufRead, Read, Write};
    use std::path::Path;
    use std::process::{Child, Stdio};

    /// A word nobody else knows. The holder puts it in front of its own message on the module's
    /// error output, so nothing a module writes there is taken for that message.
    pub(crate) fn new_word() -> String {
        let half = || {
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        };
        format!("{:016x}{:016x}", half(), half())
    }

    /// Lets the holder start its module. Call it only once the holder is in the job.
    pub(crate) fn go(holder: &mut Child, word: &str) -> std::io::Result<()> {
        let mut input = holder
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("it has no input"))?;
        // Dropping the input afterwards closes it.
        input.write_all(format!("go {word}\n").as_bytes())
    }

    /// Why the module could not be started, when `stderr` is the holder saying so.
    pub(crate) fn start_error(word: &str, stderr: &[u8]) -> Option<std::io::Error> {
        let text = String::from_utf8_lossy(stderr);
        let words = text.strip_prefix(word)?.strip_prefix(' ')?;
        Some(super::error_from_words(words.lines().next()?))
    }

    pub(super) fn hold(program: &Path, args: Vec<OsString>) -> i32 {
        let mut line = String::new();
        let read = std::io::stdin().lock().take(256).read_line(&mut line);
        let word = line
            .strip_prefix("go ")
            .and_then(|word| word.strip_suffix('\n'))
            .filter(|_| read.is_ok());
        let Some(word) = word else {
            // Dutchman ended before it could put us in the job: start nothing.
            return super::refuse();
        };
        let ended = crate::background_command(program)
            .args(args)
            .stdin(Stdio::null())
            .status();
        match ended {
            // Windows always gives a code, also for a program that crashed.
            Ok(status) => status.code().unwrap_or(1),
            Err(err) => {
                let _ = writeln!(std::io::stderr(), "{word} {}", super::error_words(&err));
                1
            }
        }
    }

    #[cfg(test)]
    #[allow(clippy::unwrap_used)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_holders_own_message_is_a_start_error() {
            let word = new_word();
            assert_ne!(word, new_word());
            let said = format!("{word} os 2\r\n");
            let err = start_error(&word, said.as_bytes()).unwrap();
            assert_eq!(err.raw_os_error(), Some(2));
            for other in ["", "os 2\n", "boom\n", &format!("x{said}")] {
                assert!(start_error(&word, other.as_bytes()).is_none(), "{other}");
            }
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{error_from_words, error_words};

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_program_that_holds_nothing_is_no_holder() {
        assert!(!super::is_holder(std::process::id()));
        // No system gives out this id.
        assert!(!super::is_holder(u32::MAX));
    }

    #[test]
    fn an_error_is_the_same_after_the_way_to_dutchman() {
        let missing = std::io::Error::from_raw_os_error(2);
        let back = error_from_words(&error_words(&missing));
        assert_eq!(back.kind(), missing.kind());
        assert_eq!(back.to_string(), missing.to_string());
        let own = std::io::Error::other("two\nlines");
        assert_eq!(
            error_from_words(&error_words(&own)).to_string(),
            "two lines"
        );
    }
}
