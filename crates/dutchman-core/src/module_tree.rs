//! A module program together with the programs it starts, so that stopping the module stops them
//! all.
//!
//! On Unix the module leads a process group of its own. A Ctrl+C in the terminal goes to
//! Dutchman's group only, so the Ctrl+C handler calls [`stop_modules`]. On Windows the module is
//! in a job object, which ends its programs when Dutchman stops the module or ends itself.

use std::collections::BTreeSet;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::activity::Process;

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

/// A running module. Dropping it stops the module and what it started, unless
/// [`Tree::leave`] was called.
pub(crate) struct Tree {
    pub process: Process,
    done: bool,
    #[cfg(windows)]
    job: Option<dutchman_launcher::job::Job>,
}

impl Tree {
    /// Starts `command` to do `purpose`.
    pub(crate) fn spawn(command: &mut Command, purpose: &str) -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        // Held over the start, so `stop_modules` misses no module.
        let mut running = running();
        if running.closing {
            return Err(std::io::Error::other("Dutchman is stopping"));
        }
        let process = crate::activity::spawn(command, purpose)?;
        running.modules.insert(process.id());
        Ok(Self {
            #[cfg(windows)]
            job: dutchman_launcher::job::Job::holding(&process).ok(),
            process,
            done: false,
        })
    }

    /// Stops the module and every program it started, also when the module itself has ended.
    pub(crate) fn stop(&mut self) {
        self.done = true;
        stop_group(self.process.id());
        #[cfg(windows)]
        match self.job.take() {
            Some(job) => drop(job),
            // No job could be made: end what Windows still lists under the module.
            None => {
                let _ = crate::background_command("taskkill")
                    .args(["/PID", &self.process.id().to_string(), "/T", "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    /// The module ended by itself: a program it left behind goes on.
    pub(crate) fn leave(mut self) {
        self.done = true;
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            let _ = job.release();
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if !self.done {
            self.stop();
        }
        running().modules.remove(&self.process.id());
    }
}
