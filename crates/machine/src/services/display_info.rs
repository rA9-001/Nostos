//! What the primary display runs at, for a frame cap a few frames below it.

use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::core::PCWSTR;

/// In hertz, or `None` when Windows will not say. It reports 0 or 1 for "the hardware default",
/// which nobody can cap below.
pub fn primary_refresh_rate() -> Option<i32> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }
        .as_bool()
        .then_some(mode.dmDisplayFrequency as i32)
        .filter(|hertz| (2..1000).contains(hertz))
}
