//! A Windows job object that holds a program and everything the program starts, so all of it can
//! be ended at once.
//!
//! Windows ends the held programs when the last handle to the job closes. We keep the only
//! handle, so they also end when Dutchman itself ends, in whatever way.

// The job calls have no safe form in the standard library. The two functions that make them are
// the only exceptions to `unsafe_code` in this crate.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_BASIC_LIMIT_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

/// A job. Dropping it ends every program in it.
#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    /// Puts `child` in a new job. What `child` starts from then on is in the job too.
    #[allow(unsafe_code)]
    pub fn holding(child: &Child) -> io::Result<Self> {
        // SAFETY: both pointers may be null: default security (the handle is not inherited by
        // programs we start) and no name.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the handle was just created, is valid, and has no other owner.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        job.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        // SAFETY: `job` and `child` own their handles and outlive the call.
        let held =
            unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) };
        if held == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Lets go of the programs still in the job, so they go on by themselves.
    pub fn release(self) -> io::Result<()> {
        self.limit(0)
    }

    #[allow(unsafe_code)]
    fn limit(&self, flags: u32) -> io::Result<()> {
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: flags,
                ..Default::default()
            },
            ..Default::default()
        };
        let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(io::Error::other)?;
        // SAFETY: the pointer is to a live structure of the type this information class takes,
        // and `size` is its size. The call only reads it.
        let set = unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Job;
    use std::process::Stdio;
    use std::time::Duration;

    fn waiting_program() -> std::process::Child {
        crate::background_command("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn closing_a_job_ends_its_program() {
        let mut child = waiting_program();
        let started = std::time::Instant::now();
        drop(Job::holding(&child).unwrap());
        child.wait().unwrap();
        assert!(started.elapsed() < Duration::from_secs(40));
    }

    #[test]
    fn a_released_program_goes_on() {
        let mut child = waiting_program();
        Job::holding(&child).unwrap().release().unwrap();
        let running = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(running);
    }
}
