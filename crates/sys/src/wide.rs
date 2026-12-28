//! UTF-16 in and out.

use windows::core::PWSTR;

/// NUL-terminated UTF-16. Keep the vector alive for as long as Windows reads it.
pub fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Text up to the first NUL, or all of it.
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// # Safety
/// `text` must be null or point at NUL-terminated UTF-16.
pub unsafe fn from_pwstr(text: PWSTR) -> String {
    if text.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { text.as_wide() }) }
}
