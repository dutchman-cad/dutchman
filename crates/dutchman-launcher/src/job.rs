//! A Windows job object that holds a program and everything the program starts, so all of it can
//! be ended at once.
//!
//! Windows ends the held programs when the last handle to the job closes. We keep the only
//! handle, so they also end when Dutchman itself ends, in whatever way.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use win32job::ExtendedLimitInfo;

/// A job. Dropping it ends every program in it.
#[derive(Debug)]
pub struct Job(win32job::Job);

impl Job {
    /// Puts `child` in a new job. What `child` starts from then on is in the job too.
    pub fn holding(child: &Child) -> io::Result<Self> {
        let mut limits = ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        // Made with default security, so programs we start do not inherit the handle.
        let job = win32job::Job::create_with_limit_info(&limits)?;
        job.assign_process(child.as_raw_handle() as isize)?;
        Ok(Self(job))
    }

    /// Lets go of the programs still in the job, so they go on by themselves.
    pub fn release(self) -> io::Result<()> {
        self.0.set_extended_limit_info(&ExtendedLimitInfo::new())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Job;
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};

    /// Runs far longer than any test waits.
    fn waiting_program() -> Child {
        crate::background_command("ping")
            .args(["-n", "600", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn end(mut child: Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn closing_a_job_ends_its_program_and_no_other() {
        let mut held = waiting_program();
        let mut unrelated = waiting_program();
        drop(Job::holding(&held).unwrap());
        let deadline = Instant::now() + Duration::from_secs(120);
        while held.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let ended = held.try_wait().unwrap().is_some();
        let running = unrelated.try_wait().unwrap().is_none();
        end(held);
        end(unrelated);
        assert!(ended);
        assert!(running);
    }

    #[test]
    fn a_released_program_goes_on() {
        let mut child = waiting_program();
        Job::holding(&child).unwrap().release().unwrap();
        let running = child.try_wait().unwrap().is_none();
        end(child);
        assert!(running);
    }
}
