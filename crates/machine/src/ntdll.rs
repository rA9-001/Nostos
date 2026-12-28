//! The two kernel questions the `windows` crate does not carry.

use std::ffi::c_void;

use windows::Win32::Foundation::NTSTATUS;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn NtQuerySystemInformation(class: u32, information: *mut c_void, length: u32, returned: *mut u32) -> NTSTATUS;
    pub fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> NTSTATUS;
}
