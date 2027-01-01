//! A module program together with the programs it starts, so that stopping the module stops them
//! all.
//!
//! On Unix the module leads a process group of its own. A Ctrl+C in the terminal goes to
//! Dutchman's group only, so the Ctrl+C handler calls [`stop_modules`]. On Windows the module is
//! in a job object, which ends its programs when Dutchman stops the module or ends itself.
//!
//! The electronics module is not kept apart: it stays in Dutchman's process group, so what a
//! terminal sends to the group (Ctrl+Z, Ctrl+\) reaches it, and only its own process is stopped.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::activity::Process;
use crate::time::Instant;

/// The modules running now, by process id.
struct Running {
    /// Dutchman is about to end: no module starts any more.
    closing: bool,
    modules: BTreeSet<u32>,
}

static RUNNING: Mutex<Running> = Mutex::new(Running {
    closing: false,
    modules: BTreeSet::new(),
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

/// A running module. On Linux and macOS its process is collected only by [`Tree::stop`] or
/// [`Tree::leave`], after the module is off the list: until then no other program can get its
/// id, so a stop never signals a group that is not the module's. Dropping it stops the module and
/// what it started, unless [`Tree::leave`] was called.
pub(crate) struct Tree {
    pub process: Process,
    done: bool,
    /// Whether it has a process group (on Windows, a job) of its own.
    apart: bool,
    #[cfg(windows)]
    job: Option<dutchman_launcher::job::Job>,
}

impl Tree {
    /// Starts `command` to do `purpose`. With `apart`, a stop reaches the programs it starts too.
    /// With `retry_until`, a start that finds the program file still open for writing is tried
    /// again, at most until then.
    pub(crate) fn spawn(
        command: &mut Command,
        purpose: &str,
        apart: bool,
        retry_until: Option<Instant>,
    ) -> std::io::Result<Self> {
        #[cfg(unix)]
        if apart {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut start = || {
            if !apart {
                return command.spawn();
            }
            // Held over the start, so `stop_modules` misses no module, but not between two
            // tries, so that it never waits for them.
            let mut running = running();
            if running.closing {
                return Err(std::io::Error::other("Dutchman is stopping"));
            }
            let child = command.spawn()?;
            running.modules.insert(child.id());
            Ok(child)
        };
        let started = match retry_until {
            Some(_) => crate::program_start::retry_busy(start, retry_until),
            None => start(),
        };
        let program = Path::new(command.get_program());
        let process = Process::from_spawn(started, program, purpose)?;
        Ok(Self {
            #[cfg(windows)]
            job: apart
                .then(|| dutchman_launcher::job::Job::holding(&process).ok())
                .flatten(),
            process,
            done: false,
            apart,
        })
    }

    /// Whether the module's own process has ended. The programs it started may run on.
    pub(crate) fn ended(&mut self) -> std::io::Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            let pid = Pid::from_child(&self.process);
            Ok(waitid(WaitId::Pid(pid), options)?.is_some())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Ok(self.process.try_wait()?.is_some())
        }
    }

    /// Stops the module and, when it is kept apart, every program it started, also when the module
    /// itself has ended.
    /// Returns how the module's process ended.
    pub(crate) fn stop(&mut self) -> Option<ExitStatus> {
        self.done = true;
        let ended = matches!(self.ended(), Ok(true));
        if self.apart {
            let mut running = running();
            stop_group(self.process.id());
            running.modules.remove(&self.process.id());
        }
        #[cfg(windows)]
        match self.job.take() {
            Some(job) => drop(job),
            // No job could be made: end what Windows still lists under the module.
            None if self.apart => {
                let _ = crate::background_command("taskkill")
                    .args(["/PID", &self.process.id().to_string(), "/T", "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
            None => {}
        }
        if !ended {
            let _ = self.process.kill();
        }
        self.process.wait().ok()
    }

    /// The module ended by itself: a program it left behind goes on. Returns how it ended.
    pub(crate) fn leave(mut self) -> std::io::Result<ExitStatus> {
        self.done = true;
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
    use super::{running, Tree};

    #[test]
    fn an_ended_module_keeps_its_id_until_it_is_let_go() {
        let mut command = crate::background_command("/bin/sh");
        command.args(["-c", "exit 3"]);
        let mut tree = Tree::spawn(&mut command, "test", true).unwrap();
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
    fn only_a_module_kept_apart_leaves_our_process_group() {
        let group = |pid: u32| {
            let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap());
            rustix::process::getpgid(pid).unwrap()
        };
        let ours = group(std::process::id());
        for apart in [false, true] {
            let mut command = crate::background_command("sleep");
            command.arg("600");
            let mut tree = Tree::spawn(&mut command, "test", apart).unwrap();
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
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::Tree;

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
        let mut command = crate::background_command("powershell.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command", PARENT])
            .env("GRANDCHILD_ID", &file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut tree = Tree::spawn(&mut command, "test", true).unwrap();
        // Without a job, `stop` would fall back to taskkill and this would test that instead.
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
