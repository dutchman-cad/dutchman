//! A module program together with the programs it starts, so that stopping the module stops them
//! all.
//!
//! A module that writes or reads for Dutchman is kept apart, below a holder: see
//! [`crate::module_hold`]. A program that never called `module_hold::answer`, such as a test, has
//! no holder. It starts the module itself, in a process group (on Windows, a job) of its own.
//!
//! The electronics module is not kept apart: it stays in Dutchman's process group, so what a
//! terminal sends to the group (Ctrl+Z, Ctrl+\) reaches it, and only its own process is stopped.
//!
//! # What ends what
//!
//! For a module kept apart, with a holder. "All" is the module and every program below it.
//!
//! | The run ends because | Windows | Linux | macOS |
//! |---|---|---|---|
//! | The module finished or failed | The holder ends with its exit code. The job is released, so a program left behind goes on. | The holder reports the status and is told to leave. A program left behind goes on. | As on Linux. |
//! | Time, output, or size limit, or canceled | The job closes: Windows ends all. We wait until the job is empty. | The holder is told to stop: it ends all, and ends once it has no child left. | As on Linux, but see below. |
//! | Dutchman closes, or gets Ctrl+C, a hangup, or a request to end | The job closes with Dutchman: Windows ends all. | [`stop_modules`] tells every holder to stop, and waits. | As on Linux. |
//! | Dutchman crashes or is killed | The same: the job closes with its last handle, and only Dutchman has one. | The holder's socket closes, which it takes as a stop. | As on Linux. |
//! | Dutchman ends while it starts a module | The holder's input closes before the line that lets it start the module. | The holder's socket closes. | As on Linux. |
//! | Something else ends the holder | Its exit code counts as the module's. The module and its programs go on, as after a normal end, and a limit or a cancel ends them while they hold the output open. | While the module runs, we end its process group and say that how it ended is not known. | As on Linux. |
//! | A batch stops the worker that runs the module | `taskkill` ends the worker, and its job closes: Windows ends all. | The batch ends the worker and leaves the holder to do its work, as after a crash. A holder that takes too long is ended with all below it. | As on Linux. |
//!
//! The module's folder is removed after each of these ends, also when the module took rights away
//! (see `module_folder`): by Dutchman when it goes on, otherwise by the holder. It stays in the
//! system's temporary folder on Windows when Dutchman itself ends while the module runs, because
//! the holder ends with it, and elsewhere when something ends both.
//!
//! What still gets away: on Windows, a program that another program starts for the module, such as
//! a service or the task scheduler. On Linux, a program that runs as another user. On macOS, a
//! program that left the module's process group and whose parent ended.
//!
//! Without a holder, a module on Linux or macOS is ended with its process group only, and it
//! outlives a Dutchman that is killed. On Windows, what a module starts in the moment before it
//! is in the job isn't ended.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard, PoisonError};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::time::Duration;

use crate::activity::Process;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::module_hold::unix::{order_close, Link};
use crate::time::Instant;

/// How long a holder may take to end what it holds, a little more than it gives itself.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const HOLDER_WAIT: Duration = Duration::from_secs(7);

/// The modules running now, by process id.
struct Running {
    /// Dutchman is about to end: no module starts any more.
    closing: bool,
    /// The modules Dutchman started itself.
    modules: BTreeSet<u32>,
    /// The holders, each with the socket it takes its orders from.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    held: std::collections::BTreeMap<u32, std::os::unix::net::UnixStream>,
}

static RUNNING: Mutex<Running> = Mutex::new(Running {
    closing: false,
    modules: BTreeSet::new(),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    held: std::collections::BTreeMap::new(),
});

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stops every running module with the programs it started, and starts no more. For a program
/// that is about to end, such as after Ctrl+C.
pub fn stop_modules() {
    let mut running = running();
    running.closing = true;
    for module in &running.modules {
        stop_group(*module);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        for orders in running.held.values() {
            order_close(orders);
        }
        // The holders would finish without us, but then a caller that ends every program below
        // it could end a holder before its work is done. The list is locked, so no holder is
        // collected meanwhile and every id is still the holder's.
        let deadline = Instant::now() + HOLDER_WAIT;
        while running.held.keys().any(|holder| holder_runs(*holder)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Whether this child of ours still runs. One that ended and was not collected does not.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn holder_runs(holder: u32) -> bool {
    use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    i32::try_from(holder)
        .ok()
        .and_then(Pid::from_raw)
        .is_some_and(|pid| {
            matches!(
                waitid(WaitId::Pid(pid), options),
                Ok(None) | Err(rustix::io::Errno::INTR)
            )
        })
}

/// Ends every program in the process group that `leader` started. Windows needs nothing here:
/// the job objects close with this process.
fn stop_group(leader: u32) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(leader)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        // It fails when the whole group has already ended.
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = leader;
}

/// A module about to start.
pub(crate) struct Start {
    command: Command,
    program: PathBuf,
    apart: bool,
    /// `command` starts a holder, and the module's program is its argument.
    held: bool,
}

impl Start {
    /// A start of `program`. With `apart`, a stop reaches the programs it starts too.
    pub(crate) fn new(program: &Path, apart: bool) -> Self {
        let holder = crate::module_hold::holder().filter(|_| apart);
        let command = match holder {
            Some(holder) => {
                let mut command = crate::background_command(holder);
                command.arg(crate::module_hold::HOLD_ARG).arg(program);
                command
            }
            None => crate::background_command(program),
        };
        Self {
            command,
            program: program.to_path_buf(),
            apart,
            held: holder.is_some(),
        }
    }

    /// The command to give the module's arguments, environment, working folder, and outputs to.
    /// A holder hands them on. The input stays empty, whatever is set here.
    pub(crate) fn command(&mut self) -> &mut Command {
        &mut self.command
    }
}

/// A running module. On Linux and macOS its process, or its holder's, is collected only by
/// [`Tree::stop`] or [`Tree::leave`], after it is off the list: until then no other program can
/// get its id, so a stop never signals a group that is not the module's. Dropping it stops the
/// module and what it started, unless [`Tree::leave`] was called.
pub(crate) struct Tree {
    /// The module, or its holder.
    pub process: Process,
    done: bool,
    /// Whether it has a process group (on Windows, a job) of its own.
    apart: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    link: Option<Link>,
    /// How the module below a holder ended. The inner None is an end nobody could report.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    ended: Option<Option<ExitStatus>>,
    #[cfg(windows)]
    job: Option<dutchman_launcher::job::Job>,
    /// The word in front of the holder's own message.
    #[cfg(windows)]
    word: Option<String>,
}

/// The module had started, and its holder ended before it could say how the module ended.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug)]
struct EndUnknown;

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl std::fmt::Display for EndUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("something ended the part of Dutchman that runs it, so how it ended is not known. Run it again")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl std::error::Error for EndUnknown {}

/// Whether the module had started and only its end is not known, where every other error means
/// that it never ran.
pub(crate) fn end_unknown(error: &std::io::Error) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        error
            .get_ref()
            .is_some_and(|inner| inner.is::<EndUnknown>())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = error;
        false
    }
}

fn stopping() -> std::io::Error {
    std::io::Error::other("Dutchman is stopping")
}

impl Tree {
    /// Starts the module to do `purpose`.
    pub(crate) fn spawn(start: Start, purpose: &str) -> std::io::Result<Self> {
        let program = start.program.clone();
        Self::start(start, purpose).inspect_err(|err| Process::start_failed(&program, purpose, err))
    }

    /// Starts a module whose program we wrote a moment ago. While its file is still open for
    /// writing, `prepared` is asked for another start, at most until `deadline`. With a holder
    /// the start fails inside it, and the holder hands us the system's own error. No list is
    /// held between two tries, so [`stop_modules`] never waits for them.
    pub(crate) fn spawn_just_written(
        prepared: impl Fn() -> Start,
        purpose: &str,
        deadline: Instant,
    ) -> std::io::Result<Self> {
        let program = prepared().program;
        crate::program_start::retry_busy(|| Self::start(prepared(), purpose), Some(deadline))
            .inspect_err(|err| Process::start_failed(&program, purpose, err))
    }

    /// One try. Its caller records a failure.
    fn start(start: Start, purpose: &str) -> std::io::Result<Self> {
        let Start {
            mut command,
            program,
            apart,
            held,
        } = start;
        command.stdin(std::process::Stdio::null());
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if held {
            return Self::spawn_held(command, &program, purpose);
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let _ = held;
        if !apart {
            let process = Process::started(command.spawn()?, &program, purpose);
            return Ok(Self::plain(process, apart));
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        // Held over the start, so `stop_modules` misses no module.
        let mut running = running();
        if running.closing {
            return Err(stopping());
        }
        let process = Process::started(command.spawn()?, &program, purpose);
        let tree = Self::plain(process, apart);
        #[cfg(windows)]
        let tree = tree.in_a_job()?;
        running.modules.insert(tree.process.id());
        Ok(tree)
    }

    fn plain(process: Process, apart: bool) -> Self {
        Self {
            process,
            done: false,
            apart,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            link: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            ended: None,
            #[cfg(windows)]
            job: None,
            #[cfg(windows)]
            word: None,
        }
    }

    /// Starts the holder and waits until it has started the module.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn spawn_held(mut command: Command, program: &Path, purpose: &str) -> std::io::Result<Self> {
        use std::os::unix::process::CommandExt;
        let (mut link, theirs) = Link::new()?;
        let orders = link.orders()?;
        // A Ctrl+C in the terminal must not end the holder before its module.
        command.stdin(theirs).process_group(0);
        let started = {
            // Held over the start, so `stop_modules` misses no holder. It is not held while we
            // wait for the module: a stop has to get through then.
            let mut running = running();
            if running.closing {
                return Err(stopping());
            }
            let started = command.spawn();
            if let Ok(holder) = &started {
                running.held.insert(holder.id(), orders);
            }
            started
        };
        // The command has a copy of the holder's end, which would keep the socket open.
        drop(command);
        let mut holder = match started {
            Ok(holder) => holder,
            Err(err) => return Err(crate::module_hold::no_holder(&err)),
        };
        if let Err(err) = link.started() {
            running().held.remove(&holder.id());
            link.stop();
            if !ended_in_time(|| holder.try_wait()) {
                let _ = holder.kill();
                let _ = holder.wait();
            }
            return Err(err);
        }
        let mut tree = Self::plain(Process::started(holder, program, purpose), true);
        tree.link = Some(link);
        Ok(tree)
    }

    /// Starts the holder, puts it in a job, and only then lets it start the module.
    #[cfg(windows)]
    fn spawn_held(mut command: Command, program: &Path, purpose: &str) -> std::io::Result<Self> {
        use crate::module_hold::{no_holder, windows};
        let word = windows::new_word();
        command.stdin(std::process::Stdio::piped());
        let mut running = running();
        if running.closing {
            return Err(stopping());
        }
        let mut holder = command.spawn().map_err(|err| no_holder(&err))?;
        let job = dutchman_launcher::job::Job::holding(&holder)
            .map_err(|err| no_job(&err))
            .and_then(|job| {
                windows::go(&mut holder, &word)
                    .map_err(|err| no_holder(&err))
                    .map(|()| job)
            });
        let job = match job {
            Ok(job) => job,
            Err(err) => {
                // It waits for the word it never got, so it has started nothing.
                let _ = holder.kill();
                let _ = holder.wait();
                return Err(err);
            }
        };
        running.modules.insert(holder.id());
        let mut tree = Self::plain(Process::started(holder, program, purpose), true);
        tree.job = Some(job);
        tree.word = Some(word);
        Ok(tree)
    }

    /// Puts a module that has no holder in a job. When that fails, ends it: a module we can't
    /// stop as a whole must not run.
    #[cfg(windows)]
    fn in_a_job(mut self) -> std::io::Result<Self> {
        match dutchman_launcher::job::Job::holding(&self.process) {
            Ok(job) => {
                self.job = Some(job);
                Ok(self)
            }
            Err(err) => {
                self.done = true;
                // What it started in this moment is still listed under it.
                let _ = crate::background_command("taskkill")
                    .args(["/PID", &self.process.id().to_string(), "/T", "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                let _ = self.process.kill();
                let _ = self.process.wait();
                Err(no_job(&err))
            }
        }
    }

    /// Whether the module's own process has ended. The programs it started may run on.
    pub(crate) fn ended(&mut self) -> std::io::Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
            if let Some(link) = &mut self.link {
                if self.ended.is_none() {
                    self.ended = link.ended();
                }
                return Ok(self.ended.is_some());
            }
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            let pid = Pid::from_child(&self.process);
            Ok(waitid(WaitId::Pid(pid), options)?.is_some())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Ok(self.process.try_wait()?.is_some())
        }
    }

    /// Why the module could not be started, when `stderr` is its holder saying so. On Linux and
    /// macOS [`Tree::spawn`] has said it already.
    pub(crate) fn start_error(&self, stderr: &[u8]) -> Option<std::io::Error> {
        #[cfg(windows)]
        {
            crate::module_hold::windows::start_error(self.word.as_deref()?, stderr)
        }
        #[cfg(not(windows))]
        {
            let _ = stderr;
            None
        }
    }

    /// Stops the module and, when it is kept apart, every program it started, also when the module
    /// itself has ended.
    /// Returns how the module's process ended.
    pub(crate) fn stop(&mut self) -> Option<ExitStatus> {
        self.done = true;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(link) = self.link.take() {
            running().held.remove(&self.process.id());
            link.stop();
            // The plain `try_wait`, so the activity log gets the end from what follows.
            let in_time = ended_in_time(|| std::process::Child::try_wait(&mut self.process));
            if !in_time {
                // The holder hangs. It has not collected the module, so the group is still the
                // module's.
                link.end_group();
            }
            if !in_time || self.ended.is_none() {
                let _ = self.process.kill();
            }
            let _ = self.process.wait();
            return self.ended.flatten();
        }
        let ended = matches!(self.ended(), Ok(true));
        if self.apart {
            let mut running = running();
            stop_group(self.process.id());
            running.modules.remove(&self.process.id());
        }
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.end();
        }
        if !ended {
            let _ = self.process.kill();
        }
        self.process.wait().ok()
    }

    /// The module ended by itself: a program it left behind goes on. Returns how it ended.
    pub(crate) fn leave(mut self) -> std::io::Result<ExitStatus> {
        self.done = true;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(link) = self.link.take() {
            running().held.remove(&self.process.id());
            link.leave();
            if !ended_in_time(|| self.process.try_wait()) {
                let _ = self.process.kill();
                let _ = self.process.wait();
            }
            return self
                .ended
                .flatten()
                .ok_or_else(|| std::io::Error::other(EndUnknown));
        }
        if self.apart {
            running().modules.remove(&self.process.id());
        }
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            let _ = job.release();
        }
        self.process.wait()
    }
}

/// Waits for a holder that was told to end. False when it takes too long.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn ended_in_time(mut look: impl FnMut() -> std::io::Result<Option<ExitStatus>>) -> bool {
    let deadline = Instant::now() + HOLDER_WAIT;
    loop {
        match look() {
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => return false,
            Ok(Some(_)) | Err(_) => return true,
        }
    }
}

/// Windows would not put the module in a job, so it was not run.
#[cfg(windows)]
fn no_job(error: &std::io::Error) -> std::io::Error {
    std::io::Error::new(
        error.kind(),
        format!("Windows did not let Dutchman keep it in a job object, which is how Dutchman stops a module with everything it started: {error}. If Dutchman runs inside another program, start Dutchman by itself and try again"),
    )
}

impl Drop for Tree {
    fn drop(&mut self) {
        if !self.done {
            self.stop();
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::Path;

    use super::{running, Start, Tree};

    #[test]
    fn an_ended_module_keeps_its_id_until_it_is_let_go() {
        let mut start = Start::new(Path::new("/bin/sh"), true);
        start.command().args(["-c", "exit 3"]);
        let mut tree = Tree::spawn(start, "test").unwrap();
        let pid = tree.process.id();
        while !tree.ended().unwrap() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Still listed by the system, as ended and not collected, so the id is not free.
        let listed = crate::background_command("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert!(state.trim().starts_with('Z'), "{state}");
        assert!(running().modules.contains(&pid));
        assert_eq!(tree.leave().unwrap().code(), Some(3));
        assert!(!running().modules.contains(&pid));
    }

    #[test]
    fn an_end_nobody_saw_is_not_a_start_that_failed() {
        let unknown = std::io::Error::other(super::EndUnknown);
        assert!(super::end_unknown(&unknown));
        assert!(!super::end_unknown(&std::io::Error::other("no")));
        assert!(!super::end_unknown(&std::io::Error::from_raw_os_error(2)));
        let said = crate::module_process::cannot_start(Path::new("x"), &unknown, "x module");
        assert!(
            said.starts_with("the x module at x did not finish: "),
            "{said}"
        );
    }

    #[test]
    fn only_a_module_kept_apart_leaves_our_process_group() {
        let group = |pid: u32| {
            let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap());
            rustix::process::getpgid(pid).unwrap()
        };
        let ours = group(std::process::id());
        for apart in [false, true] {
            let mut start = Start::new(Path::new("sleep"), apart);
            start.command().arg("600");
            let mut tree = Tree::spawn(start, "test").unwrap();
            let pid = tree.process.id();
            assert_eq!(group(pid) != ours, apart);
            assert_eq!(running().modules.contains(&pid), apart);
            tree.stop();
            assert!(!running().modules.contains(&pid));
        }
    }
}

#[cfg(all(test, windows))]
#[allow(clippy::unwrap_used)]
mod windows_tests {
    use std::path::Path;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::{Start, Tree};

    /// Starts a program of its own, writes that program's id to a file, and waits for it.
    const PARENT: &str = "$p = Start-Process -FilePath ping.exe \
        -ArgumentList '-n 600 127.0.0.1' -NoNewWindow -PassThru; \
        Set-Content -LiteralPath $env:GRANDCHILD_ID -Value $p.Id; \
        Wait-Process -Id $p.Id";

    fn listed(pid: u32) -> bool {
        let listed = crate::background_command("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .unwrap();
        assert!(listed.status.success());
        String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
    }

    fn wait_for<T>(mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(value) = ready() {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn stopping_a_module_ends_what_its_programs_started() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("grandchild");
        let mut start = Start::new(Path::new("powershell.exe"), true);
        start
            .command()
            .args(["-NoProfile", "-NonInteractive", "-Command", PARENT])
            .env("GRANDCHILD_ID", &file)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut tree = Tree::spawn(start, "test").unwrap();
        assert!(tree.job.is_some());
        let child = tree.process.id();
        let grandchild: u32 = wait_for(|| {
            let text = std::fs::read_to_string(&file).ok()?;
            text.ends_with('\n')
                .then(|| text.trim().parse::<u32>().ok())?
        });
        assert!(listed(child));
        assert!(listed(grandchild));
        tree.stop();
        wait_for(|| (!listed(child) && !listed(grandchild)).then_some(()));
    }
}
