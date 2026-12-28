//! Every display on the desktop: what it runs at, the fastest it could at the same resolution, and
//! which graphics adapter it is plugged into.
//!
//! "The fastest it could" is the highest rate among the modes Windows offers for it, the list
//! Settings shows. A rate the monitor is sold at but Windows does not list is a cable or port that
//! cannot carry it, which the page explains in words rather than with an invented number.

use nostos_checks::system_check::system_facts::DisplayFacts;
use nostos_sys::from_wide;
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, DM_INTERLACED,
    ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplayDevicesW, EnumDisplaySettingsW,
};
use windows::core::PCWSTR;

pub fn read() -> Vec<DisplayFacts> {
    let mut displays = Vec::new();
    for index in 0..32 {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
            break;
        }
        if !device.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) {
            continue;
        }
        let Some(current) = current(&device.DeviceName) else { continue };
        let text = |buffer: &[u16]| from_wide(buffer).trim().to_string();
        displays.push(DisplayFacts {
            name: text(&device.DeviceName),
            adapter_name: text(&device.DeviceString),
            adapter_device_id: text(&device.DeviceID),
            is_primary: device.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE),
            width: current.width,
            height: current.height,
            current_hz: current.hertz,
            max_hz: current.hertz.max(fastest(&device.DeviceName, current.width, current.height)),
        });
    }
    displays
}

struct Mode {
    width: i32,
    height: i32,
    hertz: i32,
    interlaced: bool,
}

fn mode(device: &[u16; 32], index: ENUM_DISPLAY_SETTINGS_MODE) -> Option<Mode> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), index, &mut mode) }.as_bool().then_some(Mode {
        width: mode.dmPelsWidth as i32,
        height: mode.dmPelsHeight as i32,
        hertz: mode.dmDisplayFrequency as i32,
        interlaced: unsafe { mode.Anonymous2.dmDisplayFlags } & DM_INTERLACED.0 != 0,
    })
}

/// 0 or 1 hertz is how Windows says "whatever the hardware does".
fn current(device: &[u16; 32]) -> Option<Mode> {
    mode(device, ENUM_CURRENT_SETTINGS).filter(|m| (2..1000).contains(&m.hertz) && m.width > 0)
}

/// The highest rate offered at this resolution, drawing whole pictures.
fn fastest(device: &[u16; 32], width: i32, height: i32) -> i32 {
    (0..4096)
        .map_while(|index| mode(device, ENUM_DISPLAY_SETTINGS_MODE(index)))
        .filter(|m| m.width == width && m.height == height && !m.interlaced && m.hertz < 1000)
        .map(|m| m.hertz)
        .max()
        .unwrap_or(0)
}
