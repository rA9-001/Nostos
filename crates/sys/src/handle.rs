//! A kernel handle that closes itself.

use windows::Win32::Foundation::{CloseHandle, HANDLE};

pub struct Handle(pub HANDLE);

// A handle is a number the kernel looks up; any thread may use it.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    pub fn get(&self) -> HANDLE {
        self.0
    }

    pub fn is_valid(&self) -> bool {
        !self.0.is_invalid() && !self.0.0.is_null()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.is_valid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
