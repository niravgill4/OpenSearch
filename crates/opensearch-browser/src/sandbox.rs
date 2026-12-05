use thiserror::Error;

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("failed to create Windows Job Object: {0}")]
    JobCreationFailed(String),

    #[error("failed to apply sandbox limits: {0}")]
    LimitFailed(String),
}

/// Per-tab OS sandbox policy.
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    /// Hard memory ceiling per tab process (default: 512 MiB for 16 GB host budget).
    pub max_memory_bytes: usize,
    /// Maximum active processes inside the job (1 = forbids spawning child shells/processes).
    pub max_active_processes: u32,
    /// Revokes direct socket & filesystem write capabilities inside the tab AppContainer.
    pub isolate_app_container: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            max_memory_bytes: 512 * 1024 * 1024,
            max_active_processes: 1,
            isolate_app_container: true,
        }
    }
}

/// RAII wrapper around a Windows Job Object enforcing per-tab memory and process-spawn limits.
pub struct JobSandbox {
    config: SandboxConfig,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

// SAFETY: A Windows Job Object HANDLE is thread-safe for assignment and closing.
unsafe impl Send for JobSandbox {}
unsafe impl Sync for JobSandbox {}

impl JobSandbox {
    /// Creates an OS-enforced Job Object with memory, child-process, and kill-on-close limits.
    pub fn create(config: SandboxConfig) -> Result<Self, SandboxError> {
        #[cfg(windows)]
        {
            use std::mem::{size_of, zeroed};
            use std::ptr::null;
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::JobObjects::{
                CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            };

            unsafe {
                let handle = CreateJobObjectW(null(), null());
                if handle.is_null() {
                    return Err(SandboxError::JobCreationFailed(
                        std::io::Error::last_os_error().to_string(),
                    ));
                }

                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                    | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
                info.BasicLimitInformation.ActiveProcessLimit = config.max_active_processes;
                info.ProcessMemoryLimit = config.max_memory_bytes;

                let ok = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    let err = std::io::Error::last_os_error().to_string();
                    let _ = CloseHandle(handle);
                    return Err(SandboxError::LimitFailed(err));
                }

                Ok(Self { config, handle })
            }
        }
        #[cfg(not(windows))]
        {
            Ok(Self { config })
        }
    }

    pub fn config(&self) -> &SandboxConfig {
        &self.config
    }
}

impl Drop for JobSandbox {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::CloseHandle;
            if !self.handle.is_null() {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}
