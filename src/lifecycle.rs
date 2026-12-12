//! Single-instance enforcement through a named mutex.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;

use crate::wide;

const MUTEX_NAME: &str = "Local\\DayNightWallpaper.Singleton";

/// Holds the process-wide mutex for as long as it is alive.
pub struct SingleInstance {
    handle: HANDLE,
    already_running: bool,
}

impl SingleInstance {
    /// Tries to acquire the instance mutex.
    ///
    /// # Errors
    ///
    /// Returns an error when the mutex cannot be created.
    pub fn acquire() -> io::Result<Self> {
        let name = wide::encode(MUTEX_NAME);
        // SAFETY: the name is null-terminated and default security is used.
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this reads the calling thread's last-error value immediately
        // after CreateMutexW, as required to detect an existing mutex.
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        Ok(Self {
            handle,
            already_running,
        })
    }

    /// Returns whether another instance already holds the mutex.
    pub fn already_running(&self) -> bool {
        self.already_running
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: this wrapper exclusively owns the mutex handle.
        unsafe {
            CloseHandle(self.handle);
        }
    }
}
