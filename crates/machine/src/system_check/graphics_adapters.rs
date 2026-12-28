//! Every graphics adapter Device Manager lists as present, with what its Details tab shows: name,
//! PCI Express link, driver version and date. Through the configuration manager, because WMI's
//! Win32_VideoController has nothing about the link.

use nostos_checks::date::DateOnly;
use nostos_checks::system_check::system_facts::GpuFacts;
use nostos_core::Timestamp;
use nostos_sys::wide;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_CLASS, CM_GETIDLIST_FILTER_PRESENT, CM_Get_DevNode_PropertyW, CM_Get_Device_ID_List_SizeW,
    CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::{GUID, PCWSTR, w};

use super::device::{dword, qword, split_list, utf16};

const DISPLAY_CLASS: PCWSTR = w!("{4d36e968-e325-11ce-bfc1-08002be10318}");

/// pciprop.h.
const PCI: GUID = GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62);
/// devpkey.h.
const DEVICE: GUID = GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0);
const DRIVER: GUID = GUID::from_u128(0xa8b865dd_2e3d_4094_ad97_e593a70c75d6);

const CURRENT_LINK_SPEED: DEVPROPKEY = DEVPROPKEY { fmtid: PCI, pid: 9 };
const CURRENT_LINK_WIDTH: DEVPROPKEY = DEVPROPKEY { fmtid: PCI, pid: 10 };
const MAX_LINK_SPEED: DEVPROPKEY = DEVPROPKEY { fmtid: PCI, pid: 11 };
const MAX_LINK_WIDTH: DEVPROPKEY = DEVPROPKEY { fmtid: PCI, pid: 12 };
const DEVICE_DESCRIPTION: DEVPROPKEY = DEVPROPKEY { fmtid: DEVICE, pid: 2 };
const FRIENDLY_NAME: DEVPROPKEY = DEVPROPKEY { fmtid: DEVICE, pid: 14 };
const DRIVER_DATE: DEVPROPKEY = DEVPROPKEY { fmtid: DRIVER, pid: 2 };
const DRIVER_VERSION: DEVPROPKEY = DEVPROPKEY { fmtid: DRIVER, pid: 3 };

pub fn read() -> Option<Vec<GpuFacts>> {
    let filter = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0;
    let mut buffer;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut length, DISPLAY_CLASS, filter) != CR_SUCCESS {
            return None;
        }
        buffer = vec![0u16; length.max(2) as usize];
        if CM_Get_Device_ID_ListW(DISPLAY_CLASS, &mut buffer, filter) != CR_SUCCESS {
            return None;
        }
    }
    Some(split_list(&buffer).filter_map(adapter).collect())
}

fn adapter(instance_id: String) -> Option<GpuFacts> {
    let id = wide(&instance_id);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
        return None;
    }
    let number = |key| property(node, &key).filter(|b| b.len() >= 4).map(|b| dword(&b, 0) as i32);
    let text = |key| property(node, &key).map(|b| utf16(&b)).filter(|t| !t.is_empty());
    Some(GpuFacts {
        name: text(FRIENDLY_NAME).or_else(|| text(DEVICE_DESCRIPTION)).unwrap_or_else(|| instance_id.clone()),
        instance_id,
        link_width: number(CURRENT_LINK_WIDTH),
        max_link_width: number(MAX_LINK_WIDTH),
        link_speed: number(CURRENT_LINK_SPEED),
        max_link_speed: number(MAX_LINK_SPEED),
        driver_date: property(node, &DRIVER_DATE).as_deref().and_then(date),
        driver_version: text(DRIVER_VERSION),
    })
}

/// Driver dates are written as midnight UTC, and read in UTC so that the day does not move.
fn date(filetime: &[u8]) -> Option<DateOnly> {
    let ticks = qword(filetime, 0) as i64;
    // Past the year 9999 it is not a date.
    (1..2_650_467_744_000_000_000).contains(&ticks).then(|| Timestamp::from_filetime(ticks).utc().into())
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; 512];
    loop {
        let mut size = buffer.len() as u32;
        let mut kind = DEVPROPTYPE::default();
        match unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(buffer.as_mut_ptr()), &mut size, 0) } {
            CR_SUCCESS => {
                buffer.truncate(size as usize);
                return Some(buffer);
            }
            CR_BUFFER_SMALL if size as usize > buffer.len() && size <= 64 * 1024 => buffer.resize(size as usize, 0),
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_date_is_a_day_in_utc() {
        let ticks = Timestamp::parse("2026-11-05T00:00:00Z").unwrap().to_filetime();
        assert_eq!(date(&ticks.to_le_bytes()), Some(DateOnly::new(2026, 11, 5)));
        assert_eq!(date(&0i64.to_le_bytes()), None);
        assert_eq!(date(&i64::MAX.to_le_bytes()), None);
        assert_eq!(date(&[1]), None);
    }
}
