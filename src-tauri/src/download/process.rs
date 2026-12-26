//! Runs bundled tools. Each one gets its own Windows job object, so cancelling it, or
//! closing Hush, also stops any processes it started.

use std::io::{self, BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::error::{Error, Result};

struct JobObject(HANDLE);

// SAFETY: job object handles can be used from any thread.
unsafe impl Send for JobObject {}
unsafe impl Sync for JobObject {}

impl JobObject {
    fn new() -> io::Result<Self> {
        // SAFETY: both arguments may be null. The handle is checked and closed in `drop`.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and size both describe `limits`.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn add(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open.
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn kill(&self) {
        // SAFETY: the handle is open. This does nothing if every process has already stopped.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        // SAFETY: this type owns the handle and closes it only once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Cancels a download, including the tool it is running.
#[derive(Default)]
pub struct CancelToken {
    cancelled: AtomicBool,
    running: Mutex<Option<Arc<JobObject>>>,
}

impl CancelToken {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(job) = running.as_ref() {
            job.kill();
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::SeqCst) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    fn set_running(&self, job: Option<Arc<JobObject>>) {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = job;
    }
}

/// Runs a tool until it exits and passes each line of its output to `on_line`. Returns whether
/// it succeeded, or `Error::Cancelled` if it was cancelled.
pub fn run(command: &mut Command, cancel: &CancelToken, on_line: impl FnMut(&str)) -> Result<bool> {
    run_with_input(command, Stdio::null(), cancel, on_line)
}

/// Like `run`, but the tool reads `input`.
pub fn run_with_input(
    command: &mut Command,
    input: Stdio,
    cancel: &CancelToken,
    mut on_line: impl FnMut(&str),
) -> Result<bool> {
    cancel.check()?;
    let job = Arc::new(JobObject::new()?);
    let mut child = command
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    if let Err(error) = job.add(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.into());
    }
    cancel.set_running(Some(job.clone()));
    // Catches a cancellation that arrived while the tool was starting.
    if cancel.check().is_err() {
        job.kill();
    }

    // Both streams are read at the same time so that neither one fills up and blocks the tool.
    let (sender, lines) = mpsc::channel();
    let readers = [
        child.stdout.take().map(|s| read_lines(s, sender.clone())),
        child.stderr.take().map(|s| read_lines(s, sender)),
    ];
    for line in lines {
        on_line(&line);
    }
    for reader in readers.into_iter().flatten() {
        let _ = reader.join();
    }
    let status = child.wait();
    cancel.set_running(None);
    cancel.check()?;
    Ok(status?.success())
}

fn read_lines(
    stream: impl Read + Send + 'static,
    sender: mpsc::Sender<String>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut bytes = Vec::new();
        // Reads bytes because a tool's output might not be valid UTF-8.
        while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
            let line = String::from_utf8_lossy(&bytes).trim_end().to_string();
            bytes.clear();
            if sender.send(line).is_err() {
                break;
            }
        }
    })
}

/// Runs a quick tool and returns its output, or an error containing that output if it failed.
pub fn output(command: &mut Command, cancel: &CancelToken) -> Result<String> {
    let mut text = String::new();
    let ok = run(command, cancel, |line| {
        text.push_str(line);
        text.push('\n');
    })?;
    if ok {
        Ok(text)
    } else {
        let end: String = text.trim().chars().take(300).collect();
        Err(Error::msg(format!("A Hush tool failed: {end}")))
    }
}
