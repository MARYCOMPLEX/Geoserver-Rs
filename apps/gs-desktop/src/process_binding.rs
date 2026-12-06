//! OS-level parent-child process lifecycle binding and process status inspection
//! (`DSK-25`, `DSK-26`, `DSK-27`).
//!
//! - **Windows**: Creates a Win32 Job Object configured with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so that even if the desktop shell is
//!   forcefully killed (`TerminateProcess` / Task Manager), the Windows kernel
//!   immediately terminates the `gs-server` sidecar process tree. Calling
//!   [`ChildLifecycleGuard::detach`] clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
//!   before closing the handle so detached background engines survive shell exit.
//! - **Linux**: Configures `PR_SET_PDEATHSIG(SIGTERM)` via `pre_exec` when attached.
//! - **macOS / other Unix**: Uses POSIX signal probing (`kill(pid, 0)`) and clean
//!   termination on drop when attached (complementing `gs-server`'s stdin-EOF parent monitor).
//!
//! This is the ONLY module in `gs-desktop` permitted to invoke minimal, audited OS FFI.

#![allow(unsafe_code)]

use gs_kernel::{GsError, GsResult};
use std::fmt;

/// RAII handle binding a supervised sidecar child process to the lifetime of the desktop shell.
///
/// Dropping a bound guard ensures the child process is terminated (on Windows via kernel
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, plus fallback termination). Calling [`Self::detach`]
/// disarms the kill-on-close behavior for "keep running on close" mode (`DSK-26`).
pub struct ChildLifecycleGuard {
    pid: u32,
    detached: bool,
    #[cfg(windows)]
    job: Option<windows_impl::WinJobObject>,
}

impl fmt::Debug for ChildLifecycleGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChildLifecycleGuard")
            .field("pid", &self.pid)
            .field("detached", &self.detached)
            .finish()
    }
}

impl ChildLifecycleGuard {
    /// Bind an already-spawned child process (`pid`) to the current process lifetime.
    ///
    /// When `kill_on_close` is `true`, closing or dropping the guard — or abrupt termination
    /// of the parent process — causes the OS kernel to terminate the child (`DSK-25`).
    pub fn attach(pid: u32, kill_on_close: bool) -> GsResult<Self> {
        #[cfg(windows)]
        {
            if kill_on_close {
                let job = windows_impl::WinJobObject::create_kill_on_close()?;
                job.assign_pid(pid)?;
                return Ok(Self {
                    pid,
                    detached: false,
                    job: Some(job),
                });
            }
            Ok(Self {
                pid,
                detached: true,
                job: None,
            })
        }

        #[cfg(not(windows))]
        {
            Ok(Self {
                pid,
                detached: !kill_on_close,
            })
        }
    }

    /// Return the OS process ID managed by this guard.
    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    /// Return `true` if this child has been detached for keep-running-on-close mode (`DSK-26`).
    #[must_use]
    pub const fn is_detached(&self) -> bool {
        self.detached
    }

    /// Detach the child process so it continues running after the desktop shell exits (`DSK-26`).
    ///
    /// On Windows, this clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` on the Job Object before
    /// closing the handle so the kernel leaves the engine process alive.
    pub fn detach(&mut self) -> GsResult<()> {
        if self.detached {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.clear_kill_on_close_and_close()?;
        }
        self.detached = true;
        Ok(())
    }

    /// Immediately terminate the bound process (no-op if already detached or exited).
    pub fn terminate_now(&mut self) {
        if self.detached {
            return;
        }
        #[cfg(windows)]
        {
            // Dropping the Job Object with KILL_ON_JOB_CLOSE terminates the entire process tree.
            let _ = self.job.take();
        }
        if is_pid_alive(self.pid) {
            let _ = terminate_pid(self.pid);
        }
        self.detached = true;
    }
}

impl Drop for ChildLifecycleGuard {
    fn drop(&mut self) {
        if !self.detached {
            #[cfg(windows)]
            {
                // Closing the Win32 Job handle triggers JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.
                let _ = self.job.take();
            }
            #[cfg(not(windows))]
            {
                if is_pid_alive(self.pid) {
                    let _ = terminate_pid(self.pid);
                }
            }
        }
    }
}

/// Configure platform-specific pre-spawn hooks on a [`tokio::process::Command`].
///
/// - On Linux (when `kill_on_parent_death` is true), registers `PR_SET_PDEATHSIG(SIGTERM)`
///   in the child process right before `exec` (`DSK-25`).
/// - On Windows (when `detached` is true), sets `CREATE_NEW_PROCESS_GROUP` so console
///   signals sent to the shell do not prematurely kill a detached sidecar.
pub fn configure_command_lifecycle(cmd: &mut tokio::process::Command, detached: bool) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        let flags = if detached {
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
        } else {
            CREATE_NO_WINDOW
        };
        cmd.creation_flags(flags);
    }

    #[cfg(target_os = "linux")]
    {
        if !detached {
            // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0)` is async-signal-safe
            // and only modifies the newly forked child's death signal before `exec`.
            unsafe {
                cmd.pre_exec(|| {
                    unix_impl::set_linux_pdeathsig()?;
                    Ok(())
                });
            }
        }
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = (cmd, detached);
    }
}

/// Check whether an OS process with the given `pid` is currently alive (`DSK-12`, `DSK-27`).
#[must_use]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        windows_impl::is_pid_alive(pid)
    }
    #[cfg(unix)]
    {
        unix_impl::is_pid_alive(pid)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        false
    }
}

/// Bring an already-running desktop shell window matching `title` to the foreground (Windows).
#[must_use]
pub fn focus_existing_window_by_title(title: &str) -> bool {
    #[cfg(windows)]
    {
        windows_impl::focus_existing_window_by_title(title)
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        false
    }
}

/// Request termination of an OS process by PID.
pub fn terminate_pid(pid: u32) -> GsResult<()> {
    if pid == 0 {
        return Ok(());
    }
    #[cfg(windows)]
    {
        windows_impl::terminate_pid(pid)
    }
    #[cfg(unix)]
    {
        unix_impl::terminate_pid(pid)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        Err(GsError::UnsupportedOperation {
            operation: "terminate_pid".to_owned(),
            message: "unsupported OS platform".to_owned(),
        })
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null_mut;

    type Handle = *mut c_void;
    type Bool = i32;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> Handle;
        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> Bool;
        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> Bool;
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: Bool,
            dw_process_id: u32,
        ) -> Handle;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut u32) -> Bool;
        fn TerminateProcess(h_process: Handle, u_exit_code: u32) -> Bool;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn GetLastError() -> u32;
    }

    /// Safe RAII wrapper around a Win32 Job Object handle.
    pub struct WinJobObject {
        handle: Handle,
    }

    // SAFETY: Win32 kernel HANDLEs are process-wide descriptors and may be sent or dropped
    // on any thread in the owning process.
    unsafe impl Send for WinJobObject {}
    unsafe impl Sync for WinJobObject {}

    impl WinJobObject {
        pub fn create_kill_on_close() -> GsResult<Self> {
            // SAFETY: Passing NULL security attributes and NULL name creates an anonymous
            // private Job Object owned by this process.
            let handle = unsafe { CreateJobObjectW(null_mut(), std::ptr::null()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(GsError::internal(format!(
                    "CreateJobObjectW failed with Win32 error {err}"
                )));
            }
            let job = Self { handle };
            job.set_limit_flags(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
            Ok(job)
        }

        fn set_limit_flags(&self, flags: u32) -> GsResult<()> {
            let info = JobObjectExtendedLimitInformation {
                basic_limit_information: JobObjectBasicLimitInformation {
                    limit_flags: flags,
                    ..JobObjectBasicLimitInformation::default()
                },
                ..JobObjectExtendedLimitInformation::default()
            };
            let len =
                u32::try_from(size_of::<JobObjectExtendedLimitInformation>()).map_err(|_| {
                    GsError::internal("JobObjectExtendedLimitInformation size overflow")
                })?;
            // SAFETY: `self.handle` is a valid Job Object handle and `info` has exact C ABI layout.
            let ok = unsafe {
                SetInformationJobObject(
                    self.handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&raw const info).cast::<c_void>(),
                    len,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(GsError::internal(format!(
                    "SetInformationJobObject(flags=0x{flags:x}) failed with Win32 error {err}"
                )));
            }
            Ok(())
        }

        pub fn assign_pid(&self, pid: u32) -> GsResult<()> {
            // SAFETY: Opening process handle with quota + terminate rights required by AssignProcessToJobObject.
            let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            if proc_handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(GsError::internal(format!(
                    "OpenProcess(pid={pid}) failed with Win32 error {err}"
                )));
            }
            // SAFETY: Both `self.handle` and `proc_handle` are valid kernel handles.
            let assigned = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
            let assign_err = if assigned == 0 {
                unsafe { GetLastError() }
            } else {
                0
            };
            // SAFETY: Always close temporary process handle immediately.
            unsafe {
                CloseHandle(proc_handle);
            }
            if assigned == 0 {
                return Err(GsError::internal(format!(
                    "AssignProcessToJobObject(pid={pid}) failed with Win32 error {assign_err}"
                )));
            }
            Ok(())
        }

        /// Clear `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` before closing so assigned processes keep running.
        pub fn clear_kill_on_close_and_close(self) -> GsResult<()> {
            self.set_limit_flags(0)?;
            // Dropping `self` now closes the handle cleanly without killing member processes.
            Ok(())
        }
    }

    impl Drop for WinJobObject {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: Handle is owned exclusively by `self` and closed once.
                unsafe {
                    CloseHandle(self.handle);
                }
                self.handle = null_mut();
            }
        }
    }

    pub fn is_pid_alive(pid: u32) -> bool {
        // SAFETY: Query-limited handle only inspects exit code and is closed immediately.
        let proc_handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc_handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        // SAFETY: Valid process handle and stack-allocated `u32` output pointer.
        let ok = unsafe { GetExitCodeProcess(proc_handle, &raw mut exit_code) };
        // SAFETY: Close temporary handle.
        unsafe {
            CloseHandle(proc_handle);
        }
        ok != 0 && exit_code == STILL_ACTIVE
    }

    pub fn terminate_pid(pid: u32) -> GsResult<()> {
        // SAFETY: Opening process handle for explicit termination requested by supervisor.
        let proc_handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if proc_handle.is_null() {
            // Process may already have exited.
            return Ok(());
        }
        // SAFETY: Terminate with exit code 1 and close handle immediately.
        let ok = unsafe { TerminateProcess(proc_handle, 1) };
        let err = if ok == 0 {
            unsafe { GetLastError() }
        } else {
            0
        };
        unsafe {
            CloseHandle(proc_handle);
        }
        if ok == 0 && is_pid_alive(pid) {
            return Err(GsError::internal(format!(
                "TerminateProcess(pid={pid}) failed with Win32 error {err}"
            )));
        }
        Ok(())
    }

    pub fn focus_existing_window_by_title(title: &str) -> bool {
        #[link(name = "user32")]
        extern "system" {
            fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> Handle;
            fn ShowWindow(hwnd: Handle, n_cmd_show: i32) -> i32;
            fn SetForegroundWindow(hwnd: Handle) -> i32;
        }
        const SW_RESTORE: i32 = 9;
        const SW_SHOW: i32 = 5;
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 valid for the duration of `FindWindowW`.
        let hwnd = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: `hwnd` is a non-null top-level window returned by `FindWindowW`.
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        true
    }
}

#[cfg(unix)]
mod unix_impl {
    use super::*;

    const SIGTERM: i32 = 15;
    #[cfg(target_os = "linux")]
    const PR_SET_PDEATHSIG: i32 = 1;

    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
        #[cfg(target_os = "linux")]
        fn prctl(option: i32, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> i32;
    }

    #[cfg(target_os = "linux")]
    pub fn set_linux_pdeathsig() -> std::io::Result<()> {
        // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0)` is a standard Linux syscall.
        let rc = unsafe { prctl(PR_SET_PDEATHSIG, SIGTERM as usize, 0, 0, 0) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn is_pid_alive(pid: u32) -> bool {
        let Ok(raw_pid) = i32::try_from(pid) else {
            return false;
        };
        if raw_pid <= 0 {
            return false;
        }
        // SAFETY: `kill(pid, 0)` probes process existence without sending a signal.
        let rc = unsafe { kill(raw_pid, 0) };
        if rc == 0 {
            return true;
        }
        // EPERM means the process exists even though we cannot signal it.
        std::io::Error::last_os_error().raw_os_error() == Some(1)
    }

    pub fn terminate_pid(pid: u32) -> GsResult<()> {
        let Ok(raw_pid) = i32::try_from(pid) else {
            return Ok(());
        };
        if raw_pid <= 0 {
            return Ok(());
        }
        // SAFETY: Sending SIGTERM to the supervised sidecar process.
        let rc = unsafe { kill(raw_pid, SIGTERM) };
        if rc != 0 && is_pid_alive(pid) {
            return Err(GsError::internal(format!(
                "kill(pid={pid}, SIGTERM) failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }
}
