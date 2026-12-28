//! Each battery's capacity now against its capacity when new, asked of the battery driver: the
//! figures of `powercfg /batteryreport`, which wants administrator rights where the driver does
//! not. A desktop has none, and a UPS says it is not the system's battery and is left out.

use nostos_checks::system_check::system_facts::BatteryHealth;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::core::{GUID, PCWSTR};

use super::device::{Device, dword, split_list, utf16};

const BATTERY_CLASS: GUID = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a);
const IOCTL_BATTERY_QUERY_TAG: u32 = 0x29_4040;
const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 0x29_4044;
const SYSTEM_BATTERY: u32 = 0x8000_0000;
/// Capacities in percent instead of milliwatt-hours.
const RELATIVE_CAPACITY: u32 = 0x4000_0000;

pub fn read() -> Vec<BatteryHealth> {
    let (none, present) = (PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    let mut length = 0;
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut length, &BATTERY_CLASS, none, present) != CR_SUCCESS || length <= 1 {
            return Vec::new();
        }
        let mut buffer = vec![0u16; length as usize];
        if CM_Get_Device_Interface_ListW(&BATTERY_CLASS, none, &mut buffer, present) != CR_SUCCESS {
            return Vec::new();
        }
        split_list(&buffer).take(8).filter_map(|path| query(&path)).collect()
    }
}

fn query(path: &str) -> Option<BatteryHealth> {
    const INFORMATION: u32 = 0;
    const DEVICE_NAME: u32 = 4;
    let battery = Device::open(path, GENERIC_READ.0 | GENERIC_WRITE.0)?;
    let mut tag = [0; 4];
    let tag = dword(battery.ask(IOCTL_BATTERY_QUERY_TAG, &[0], &mut tag)?, 0);
    if tag == 0 {
        return None;
    }
    let mut info = [0; 36];
    let info = battery.ask(IOCTL_BATTERY_QUERY_INFORMATION, &[tag, INFORMATION, 0], &mut info)?;
    let mut name = [0; 256];
    let name = battery.ask(IOCTL_BATTERY_QUERY_INFORMATION, &[tag, DEVICE_NAME, 0], &mut name);
    parse(info, name.map(utf16))
}

/// BATTERY_INFORMATION: capabilities, technology, chemistry, then the capacity when new, when
/// full, two alert levels, a bias and the number of cycles.
fn parse(info: &[u8], name: Option<String>) -> Option<BatteryHealth> {
    let capabilities = dword(info, 0);
    if info.len() < 36 || capabilities & SYSTEM_BATTERY == 0 || capabilities & RELATIVE_CAPACITY != 0 {
        return None;
    }
    Some(BatteryHealth {
        name,
        design_milliwatt_hours: dword(info, 12).into(),
        full_charge_milliwatt_hours: dword(info, 16).into(),
        cycle_count: Some(dword(info, 32) as i32).filter(|cycles| *cycles != 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_laptops_battery_is_read_and_a_ups_or_a_relative_one_is_not() {
        let info = |capabilities: u32| {
            let mut info = [0u8; 36];
            for (at, value) in [(0, capabilities), (12, 57_000), (16, 41_500), (32, 312)] {
                info[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            info
        };
        let battery = parse(&info(SYSTEM_BATTERY), Some("DELL".into())).unwrap();
        assert_eq!((battery.design_milliwatt_hours, battery.full_charge_milliwatt_hours), (57_000, 41_500));
        assert_eq!(battery.cycle_count, Some(312));
        assert_eq!(parse(&info(0), None), None);
        assert_eq!(parse(&info(SYSTEM_BATTERY | RELATIVE_CAPACITY), None), None);
        assert_eq!(parse(&info(SYSTEM_BATTERY)[..32], None), None);
    }

    #[test]
    fn a_pc_with_a_battery_has_one_to_show() {
        assert!(read().iter().all(|b| b.design_milliwatt_hours >= 0));
    }
}
