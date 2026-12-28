//! The DNS servers of the PC's real network adapters, read from where Windows keeps them and set
//! through SetInterfaceDnsSettings, the call Settings itself makes: live at once, kept over a
//! restart, and an empty list hands the adapter back to its router.

use nostos_core::{Error, Result};
use nostos_sys::registry::{self, HKLM};
use nostos_sys::wide;
use windows::Win32::NetworkManagement::IpHelper::{
    DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_IPV6, DNS_SETTING_NAMESERVER,
};
use windows::core::{BOOL, GUID, PWSTR, s, w};

use super::network_interface::{self, InterfaceKind, NetworkInterface};

const V4: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const V6: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces";

/// Ethernet and Wi-Fi adapters that are connected, leaving out virtual switches, VPN tunnels and
/// the like: their DNS belongs to whatever made them.
pub fn physical_up() -> Vec<NetworkInterface> {
    network_interface::all().into_iter().filter(is_physical_up).collect()
}

pub(super) fn is_physical_up(n: &NetworkInterface) -> bool {
    n.is_up && n.kind != InterfaceKind::Other && !is_virtual(&n.description)
}

pub fn is_virtual(description: &str) -> bool {
    const WORDS: [&str; 15] = [
        "hyper-v",
        "virtual",
        "vpn",
        "tap-",
        "wireguard",
        "wintun",
        "vmware",
        "virtualbox",
        "loopback",
        "npcap",
        "bluetooth",
        "tunnel",
        "zerotier",
        "tailscale",
        "openvpn",
    ];
    let description = description.to_lowercase();
    WORDS.iter().any(|w| description.contains(w))
}

/// The servers set by hand on an adapter, comma-separated; empty when it takes the router's.
pub fn read_static(interface_id: &str, ipv6: bool) -> String {
    let key = format!(r"{}\{interface_id}", if ipv6 { V6 } else { V4 });
    let servers = registry::read_string(HKLM, &key, "NameServer").unwrap_or_default();
    servers.replace(' ', ",").trim_matches(',').to_string()
}

/// Sets an adapter's servers; an empty list means "from the router" again.
pub fn set(interface_id: &str, ipv6: bool, servers: &str) -> Result<()> {
    type SetInterfaceDnsSettings = unsafe extern "system" fn(GUID, *const DNS_INTERFACE_SETTINGS) -> u32;

    let id = GUID::try_from(interface_id.trim_matches(['{', '}']))
        .map_err(|_| Error::invalid(format!("'{interface_id}' is not a network adapter")))?;
    // Windows 10 2004 and later.
    let call = super::optional_function(w!("iphlpapi.dll"), s!("SetInterfaceDnsSettings"))
        .ok_or_else(|| Error::other("this version of Windows cannot set an adapter's DNS servers"))?;

    let mut servers = wide(servers);
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: u64::from(DNS_SETTING_NAMESERVER | if ipv6 { DNS_SETTING_IPV6 } else { 0 }),
        NameServer: PWSTR(servers.as_mut_ptr()),
        ..Default::default()
    };
    let code = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, SetInterfaceDnsSettings>(call)(id, &settings)
    };
    if code == 0 { Ok(()) } else { Err(nostos_sys::win32_error(code)) }
}

/// So the next lookup asks the new server instead of answering from memory.
pub fn flush_cache() {
    #[link(name = "dnsapi", kind = "raw-dylib")]
    unsafe extern "system" {
        fn DnsFlushResolverCache() -> BOOL;
    }
    let _ = unsafe { DnsFlushResolverCache() };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_that_software_made_are_left_alone() {
        for name in ["TAP-Windows Adapter V9", "Hyper-V Virtual Ethernet Adapter", "wireguard tunnel", "NordLynx VPN"] {
            assert!(is_virtual(name), "{name}");
        }
        for name in ["Realtek PCIe GbE Family Controller", "Intel(R) Wi-Fi 6 AX200 160MHz"] {
            assert!(!is_virtual(name), "{name}");
        }
    }

    #[test]
    fn a_name_that_is_no_adapter_is_refused_before_windows_is_asked() {
        assert_eq!(set("Ethernet", false, "1.1.1.1").unwrap_err().kind, nostos_core::ErrorKind::Invalid);
        assert_eq!(read_static("{no-such-adapter}", false), "");
    }
}
