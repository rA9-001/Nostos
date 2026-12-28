//! This PC's network adapters, all read in one call.

use std::net::Ipv4Addr;

use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_FASTETHER, IF_TYPE_GIGABITETHERNET, IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN, SOCKET_ADDRESS};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InterfaceKind {
    Ethernet,
    Wifi,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkInterface {
    /// `{GUID}`, which is also its registry key.
    pub id: String,
    /// "Ethernet", "Wi-Fi", or whatever it was renamed to.
    pub name: String,
    /// The hardware.
    pub description: String,
    pub kind: InterfaceKind,
    pub is_up: bool,
    /// Bits a second; 0 when unknown.
    pub speed: u64,
    /// 0 with IPv4 switched off, like the MTU.
    pub index: u32,
    pub mtu: i32,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub addresses: Vec<Ipv4Addr>,
}

impl NetworkInterface {
    /// A real address, not the 169.254 one Windows gives itself when the router gave none.
    pub fn has_address(&self) -> bool {
        self.addresses.iter().any(|a| !a.is_link_local())
    }
}

/// Every adapter, or none when Windows will not say.
pub fn all() -> Vec<NetworkInterface> {
    let mut size = 16 * 1024u32;
    // The list can grow between two calls.
    for _ in 0..4 {
        let mut buffer = vec![0u64; size.div_ceil(8) as usize];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let code = unsafe { GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(first), &mut size) };
        if code == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if code != ERROR_SUCCESS.0 {
            break;
        }
        // Everything Windows points at is inside the buffer.
        return chain(first, |a| a.Next).map(|a| unsafe { read(a) }).collect();
    }
    Vec::new()
}

fn chain<'a, T: 'a>(first: *mut T, next: impl Fn(&T) -> *mut T) -> impl Iterator<Item = &'a T> {
    let mut at = first;
    std::iter::from_fn(move || {
        let item = unsafe { at.as_ref() }?;
        at = next(item);
        Some(item)
    })
}

unsafe fn read(a: &IP_ADAPTER_ADDRESSES_LH) -> NetworkInterface {
    const IPV4_ENABLED: u32 = 0x80;
    unsafe {
        let ipv4 = a.Anonymous2.Flags & IPV4_ENABLED != 0;
        NetworkInterface {
            id: a.AdapterName.to_string().unwrap_or_default(),
            name: nostos_sys::from_pwstr(a.FriendlyName),
            description: nostos_sys::from_pwstr(a.Description),
            kind: match a.IfType {
                IF_TYPE_ETHERNET_CSMACD | IF_TYPE_FASTETHER | IF_TYPE_GIGABITETHERNET => InterfaceKind::Ethernet,
                IF_TYPE_IEEE80211 => InterfaceKind::Wifi,
                _ => InterfaceKind::Other,
            },
            is_up: a.OperStatus == IfOperStatusUp,
            // All ones when the driver does not know.
            speed: if a.ReceiveLinkSpeed == u64::MAX { 0 } else { a.ReceiveLinkSpeed },
            index: if ipv4 { a.Anonymous1.Anonymous.IfIndex } else { 0 },
            mtu: if ipv4 { a.Mtu as i32 } else { 0 },
            gateway: chain(a.FirstGatewayAddress, |g| g.Next)
                .filter_map(|g| address(&g.Address))
                .find(|g| !g.is_unspecified()),
            dns: chain(a.FirstDnsServerAddress, |d| d.Next).filter_map(|d| address(&d.Address)).collect(),
            addresses: chain(a.FirstUnicastAddress, |u| u.Next).filter_map(|u| address(&u.Address)).collect(),
        }
    }
}

/// The IPv4 address, when it is one.
unsafe fn address(a: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    unsafe {
        let family = a.lpSockaddr.as_ref()?.sa_family;
        (family == AF_INET).then(|| {
            let v4 = a.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
            Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loopback_is_always_there_and_a_link_local_address_is_none() {
        let loopback = all().into_iter().find(|n| n.addresses.contains(&Ipv4Addr::LOCALHOST)).unwrap();
        assert!(loopback.id.starts_with('{') && !loopback.name.is_empty() && loopback.is_up);
        assert_eq!((loopback.kind, loopback.gateway), (InterfaceKind::Other, None));

        let with = |addresses: &[[u8; 4]]| NetworkInterface {
            addresses: addresses.iter().map(|&a| a.into()).collect(),
            ..Default::default()
        };
        assert!(!with(&[]).has_address());
        assert!(!with(&[[169, 254, 3, 4]]).has_address());
        assert!(with(&[[169, 254, 3, 4], [192, 168, 2, 5]]).has_address());
    }
}
