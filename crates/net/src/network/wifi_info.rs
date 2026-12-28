//! Signal and channel of a connected Wi-Fi adapter, from the WLAN API.
//!
//! Since Windows 11 24H2 the connection details need location permission for desktop apps; with it
//! off that query is refused, and this answers `None` instead of guessing. The channel is a query
//! of its own, so a refused signal can still come with a band.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTF_OPCODE, wlan_intf_opcode_channel_number, wlan_intf_opcode_current_connection,
};
use windows::core::{GUID, PCSTR, s, w};

type Function = unsafe extern "system" fn() -> isize;
type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type Query = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut c_void,
) -> u32;
type Free = unsafe extern "system" fn(*const c_void);

/// Windows Server comes without wlanapi.dll. The signatures are wlanapi.h's.
struct Api {
    open: Open,
    close: Close,
    query: Query,
    free: Free,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let find = |name: PCSTR| super::optional_function(w!("wlanapi.dll"), name);
        let (open, close) = (find(s!("WlanOpenHandle"))?, find(s!("WlanCloseHandle"))?);
        let (query, free) = (find(s!("WlanQueryInterface"))?, find(s!("WlanFreeMemory"))?);
        unsafe {
            Some(Api {
                open: std::mem::transmute::<Function, Open>(open),
                close: std::mem::transmute::<Function, Close>(close),
                query: std::mem::transmute::<Function, Query>(query),
                free: std::mem::transmute::<Function, Free>(free),
            })
        }
    })
    .as_ref()
}

/// Signal in percent and channel number.
pub fn read(adapter: GUID) -> (Option<i32>, Option<i32>) {
    let Some(api) = api() else { return (None, None) };
    let (mut version, mut client) = (0, HANDLE::default());
    if unsafe { (api.open)(2, std::ptr::null(), &mut version, &mut client) } != 0 {
        return (None, None);
    }
    let signal = query(api, client, adapter, wlan_intf_opcode_current_connection, |c: &WLAN_CONNECTION_ATTRIBUTES| {
        c.wlanAssociationAttributes.wlanSignalQuality
    });
    let channel = query(api, client, adapter, wlan_intf_opcode_channel_number, |c: &u32| *c);
    unsafe { (api.close)(client, std::ptr::null()) };
    (signal.filter(|s| *s <= 100).map(|s| s as i32), channel.and_then(|c| i32::try_from(c).ok()).filter(|c| *c > 0))
}

fn query<T>(api: &Api, client: HANDLE, adapter: GUID, what: WLAN_INTF_OPCODE, pick: fn(&T) -> u32) -> Option<u32> {
    let (mut size, mut data) = (0u32, std::ptr::null_mut());
    let none = std::ptr::null();
    let code = unsafe { (api.query)(client, &adapter, what, none, &mut size, &mut data, std::ptr::null_mut()) };
    if code != 0 || data.is_null() {
        return None;
    }
    let value = (size as usize >= size_of::<T>()).then(|| pick(unsafe { &*data.cast::<T>() }));
    unsafe { (api.free)(data) };
    value
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_adapter_that_is_not_there_has_no_signal() {
        assert_eq!(super::read(windows::core::GUID::from_u128(1)), (None, None));
    }
}
