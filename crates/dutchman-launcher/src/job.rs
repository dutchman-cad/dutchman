//! A Windows job object that holds a program and everything the program starts, so all of it can
//! be ended at once.
//!
//! Windows ends the held programs when the last handle to the job closes. We keep the only
//! handle, so they also end when Dutchman itself ends, in whatever way.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::time::{Duration, Instant};

use win32job::ExtendedLimitInfo;

/// How long [`Job::end`] waits for the programs in the job to be gone.
const END_WAIT: Duration = Duration::from_secs(5);

/// A job. Dropping it ends every program in it.
#[derive(Debug)]
pub struct Job {
    /// Windows ends what is in this job when we close it.
    ends: win32job::Job,
    /// Holds the same programs and ends nothing. It stays open after the other one closed, so
    /// it can still say when they are gone.
    counts: win32job::Job,
}

impl Job {
    /// Puts `child` in a new job. What `child` starts from then on is in the job too, and a
    /// program can't take what it starts out of the job.
    pub fn holding(child: &Child) -> io::Result<Self> {
        let mut limits = ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        // Made with default security, so programs we start do not inherit the handle.
        let ends = win32job::Job::create_with_limit_info(&limits)?;
        let counts = win32job::Job::create()?;
        // In this order: a program can join an empty job as a part of the job it is in.
        counts.assign_process(child.as_raw_handle() as isize)?;
        ends.assign_process(child.as_raw_handle() as isize)?;
        Ok(Self { ends, counts })
    }

    /// Ends every program in the job and waits until they are gone, for a few seconds at most.
    /// Until a program is gone, Windows keeps its working folder and its open files.
    pub fn end(self) {
        let Self { ends, counts } = self;
        drop(ends);
        let deadline = Instant::now() + END_WAIT;
        while counts
            .query_basic_and_io_accounting_info()
            .is_ok_and(|info| info.active_processes > 0)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Lets go of the programs still in the job, so they go on by themselves.
    pub fn release(self) -> io::Result<()> {
        self.ends
            .set_extended_limit_info(&ExtendedLimitInfo::new())?;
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
    fn a_job_that_ended_has_nothing_left() {
        let mut child = waiting_program();
        Job::holding(&child).unwrap().end();
        // The count is down a moment before the program's own handle says so.
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let ended = child.try_wait().unwrap().is_some();
        end(child);
        assert!(ended);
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
