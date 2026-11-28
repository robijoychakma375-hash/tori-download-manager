//! Windows Job Object Process Supervision & Lifecycle Management (Gate 38.6 Phase 3).
//!
//! Enforces fail-closed process containment using native Win32 Job Objects with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Prevents orphaned FFmpeg child processes,
//! guarantees tree termination on drop/cancellation/panic, and provides bounded execution.

use tokio::process::Child;
use tracing::{debug, warn};

use crate::v2::error::V2Error;

#[cfg(windows)]
#[allow(non_snake_case, non_upper_case_globals)]
mod win32 {
    use std::ffi::c_void;

    pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x00002000;
    pub const JobObjectExtendedLimitInformation: u32 = 9;

    #[repr(C)]
    #[derive(Default)]
    pub struct IO_COUNTERS {
        pub ReadOperationCount: u64,
        pub WriteOperationCount: u64,
        pub OtherOperationCount: u64,
        pub ReadTransferCount: u64,
        pub WriteTransferCount: u64,
        pub OtherTransferCount: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        pub PerProcessUserTimeLimit: i64,
        pub PerJobUserTimeLimit: i64,
        pub LimitFlags: u32,
        pub MinimumWorkingSetSize: usize,
        pub MaximumWorkingSetSize: usize,
        pub ActiveProcessLimit: u32,
        pub Affinity: usize,
        pub PriorityClass: u32,
        pub SchedulingClass: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        pub BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION,
        pub IoInfo: IO_COUNTERS,
        pub ProcessMemoryLimit: usize,
        pub JobMemoryLimit: usize,
        pub PeakProcessMemoryLimit: usize,
        pub PeakJobMemoryLimit: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateJobObjectW(lpJobAttributes: *const c_void, lpName: *const u16) -> isize;
        pub fn SetInformationJobObject(
            hJob: isize,
            JobObjectInformationClass: u32,
            lpJobObjectInformation: *const c_void,
            cbJobObjectInformationLength: u32,
        ) -> i32;
        pub fn AssignProcessToJobObject(hJob: isize, hProcess: isize) -> i32;
        pub fn TerminateJobObject(hJob: isize, uExitCode: u32) -> i32;
        pub fn CloseHandle(hObject: isize) -> i32;
    }
}

/// Windows Job Object wrapper ensuring process tree destruction when dropped or terminated.
#[derive(Debug)]
pub struct WinJobObject {
    #[cfg(windows)]
    handle: isize,
}

impl WinJobObject {
    /// Creates a new Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    pub fn new() -> Result<Self, V2Error> {
        #[cfg(windows)]
        {
            let handle = unsafe { win32::CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle == 0 || handle == -1 {
                return Err(V2Error::ProcessingError(format!(
                    "Failed to create Windows Job Object: {}",
                    std::io::Error::last_os_error()
                )));
            }

            let mut info = win32::JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = win32::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let ok = unsafe {
                win32::SetInformationJobObject(
                    handle,
                    win32::JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<win32::JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };

            if ok == 0 {
                let err = std::io::Error::last_os_error();
                unsafe { win32::CloseHandle(handle) };
                return Err(V2Error::ProcessingError(format!(
                    "Failed to configure Job Object limit flags: {}",
                    err
                )));
            }

            Ok(Self { handle })
        }
        #[cfg(not(windows))]
        {
            Ok(Self {})
        }
    }

    /// Assigns a running child process to this Job Object.
    pub fn assign_child(&self, child: &Child) -> Result<(), V2Error> {
        #[cfg(windows)]
        {
            if let Some(raw_handle) = child.raw_handle() {
                let ok =
                    unsafe { win32::AssignProcessToJobObject(self.handle, raw_handle as isize) };
                if ok == 0 {
                    let err = std::io::Error::last_os_error();
                    return Err(V2Error::ProcessingError(format!(
                        "Failed to assign child process to Windows Job Object: {}",
                        err
                    )));
                }
                debug!("Assigned process handle {:?} to Job Object", raw_handle);
            } else {
                warn!("Could not obtain raw handle for child process to assign to Job Object");
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            Ok(())
        }
    }

    /// Explicitly terminates all processes assigned to this Job Object.
    pub fn terminate(&self, exit_code: u32) -> Result<(), V2Error> {
        #[cfg(windows)]
        {
            if self.handle != 0 && self.handle != -1 {
                let ok = unsafe { win32::TerminateJobObject(self.handle, exit_code) };
                if ok == 0 {
                    let err = std::io::Error::last_os_error();
                    return Err(V2Error::ProcessingError(format!(
                        "TerminateJobObject failed: {}",
                        err
                    )));
                }
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = exit_code;
            Ok(())
        }
    }
}

impl Drop for WinJobObject {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if self.handle != 0 && self.handle != -1 {
                unsafe {
                    win32::CloseHandle(self.handle);
                }
            }
        }
    }
}

/// Process supervisor providing bounded, cancellable execution with guaranteed tree termination.
pub struct ProcessSupervisor {
    job_object: WinJobObject,
}

impl ProcessSupervisor {
    pub fn new() -> Result<Self, V2Error> {
        let job_object = WinJobObject::new()?;
        Ok(Self { job_object })
    }

    /// Spawns a command under Job Object supervision.
    pub fn spawn(&self, cmd: &mut tokio::process::Command) -> Result<Child, V2Error> {
        cmd.kill_on_drop(true);

        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW = 0x08000000
            cmd.creation_flags(0x08000000);
        }

        let mut child = cmd.spawn().map_err(|e| {
            V2Error::ProcessingError(format!("Failed to spawn supervised process: {}", e))
        })?;

        // Architectural Note on Win32 Process Containment:
        // Win32 supports atomic job assignment before execution only via `STARTUPINFOEXW` with
        // `PROC_THREAD_ATTRIBUTE_JOB_LIST`, which is not exposed by Rust's std::process or Tokio.
        // To provide the strongest fail-closed containment:
        // 1. `cmd.kill_on_drop(true)` ensures Tokio kills the process if dropped.
        // 2. `CREATE_NO_WINDOW` isolates execution.
        // 3. Immediately assign the handle to the Job Object.
        // 4. If assignment fails, explicitly terminate the child before returning the error.
        if let Err(e) = self.job_object.assign_child(&child) {
            let _ = child.start_kill();
            return Err(e);
        }

        Ok(child)
    }

    /// Terminates the supervised process tree immediately.
    pub fn terminate_tree(&self) -> Result<(), V2Error> {
        self.job_object.terminate(1)
    }
}
