//! Programs that cannot outlive the attempt that started them.

use std::{
    io,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, ExitStatus},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        },
    },
};

/// A program and everything it starts. Dropping it ends them all.
pub struct Contained {
    pub child: Child,
    job: Option<Job>,
}

impl Contained {
    /// It is created suspended, because an installer's first act is to start
    /// another process, which would otherwise escape.
    pub fn start(command: &mut Command) -> io::Result<Self> {
        let child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        let job = Job::holding(&child);
        let started = Self { child, job };
        resume(started.child.id())?;
        Ok(started)
    }

    pub fn ended(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }
}

impl Drop for Contained {
    fn drop(&mut self) {
        self.job = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Job(HANDLE);

impl Job {
    fn holding(child: &Child) -> Option<Self> {
        // SAFETY: the handles are owned by `Self` and `child`; the struct is
        // plain data with its own size.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let job = Self(handle);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let limited = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            (limited != 0 && AssignProcessToJobObject(handle, child.as_raw_handle()) != 0)
                .then_some(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: created in `holding` and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn resume(process: u32) -> io::Result<()> {
    // SAFETY: every handle is checked and closed; `entry` carries its own size.
    unsafe {
        let threads = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if threads == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut resumed = false;
        let mut more = Thread32First(threads, &mut entry);
        while more != 0 {
            if entry.th32OwnerProcessID == process {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    resumed |= ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
            }
            more = Thread32Next(threads, &mut entry);
        }
        CloseHandle(threads);
        resumed
            .then_some(())
            .ok_or_else(|| io::Error::other("the program could not be resumed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    #[test]
    fn dropping_a_program_ends_its_children_too() {
        let dir = tempfile::tempdir().unwrap();
        // Like the real installer, the first process only starts a second one.
        fs::write(
            dir.path().join("setup.cmd"),
            "@cmd /d /c \"%~dp0unpack.cmd\"\r\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("unpack.cmd"),
            "@echo off\r\n:next\r\necho x>>\"%~dp0progress\"\r\nping -n 2 127.0.0.1 >nul\r\nif exist \"%~dp0setup.cmd\" goto next\r\n",
        )
        .unwrap();
        let progress = dir.path().join("progress");
        let setup = Contained::start(
            Command::new("cmd")
                .args(["/d", "/c"])
                .arg(dir.path().join("setup.cmd")),
        )
        .unwrap();
        let started = Instant::now();
        while !progress.exists() {
            assert!(started.elapsed() < Duration::from_secs(10), "never started");
            thread::sleep(Duration::from_millis(20));
        }
        drop(setup);
        thread::sleep(Duration::from_millis(300));
        let size = fs::metadata(&progress).unwrap().len();
        thread::sleep(Duration::from_millis(1700));
        assert_eq!(fs::metadata(&progress).unwrap().len(), size);
    }
}
