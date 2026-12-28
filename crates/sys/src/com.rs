//! COM on the current thread, for as long as the guard lives.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{GUID, Interface};

use crate::WinResult;

pub struct ComGuard(bool);

impl ComGuard {
    pub fn mta() -> Self {
        Self::init(COINIT_MULTITHREADED)
    }

    /// For shell calls, which expect a single-threaded apartment.
    pub fn sta() -> Self {
        Self::init(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
    }

    fn init(mode: COINIT) -> Self {
        // A thread that already chose the other mode still has COM; only our count must not drop.
        Self(unsafe { CoInitializeEx(None, mode) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn create<T: Interface>(class: &GUID) -> nostos_core::Result<T> {
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) }.win()
}
