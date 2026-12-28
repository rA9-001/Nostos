//! Reads and measures the network for the Network page: which connection carries the traffic, ping
//! to the router and to the internet, DNS servers raced against each other, the largest packet
//! that gets through whole, and Windows' TCP settings. The measurements run side by side and take
//! about two seconds, and none sends more than a few kilobytes; see `speed_test` for the one that
//! does.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use nostos_checks::system_check::network_checks::{
    LinkKind, NetworkConnection, NetworkFacts, PingStats, SpeedTestResult,
};
use nostos_sys::registry::{HKLM, Key};
use windows::Win32::NetworkManagement::IpHelper::GetBestInterface;
use windows::core::GUID;

use super::network_interface::{self, InterfaceKind, NetworkInterface};
use super::ping::Ping;
use super::{dns_probe, dns_servers, tcp_stack, wifi_info};

/// Cloudflare's resolver: answers ping from everywhere, and is near nearly everyone.
pub const INTERNET_TARGET: &str = "1.1.1.1";
pub(crate) const INTERNET: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

pub fn read(last_speed: Option<SpeedTestResult>) -> NetworkFacts {
    let (connection, best) = connection();
    let gateway = connection.as_ref().and_then(|c| c.gateway.as_deref());
    let mtu = connection.as_ref().map(|c| c.mtu);

    let (router, internet, dns, path_mtu, tcp) = std::thread::scope(|s| {
        let router = s.spawn(|| gateway.map(|g| pings(g, 20)));
        let internet = s.spawn(|| pings(INTERNET_TARGET, 20));
        let dns = s.spawn(|| best.as_ref().map(|b| dns_probe::benchmark(&dns_of(b), Duration::from_secs(1))));
        let path_mtu = s.spawn(|| path_mtu(INTERNET_TARGET, mtu?));
        let tcp = tcp_stack::read();
        (
            router.join().ok().flatten(),
            internet.join().ok(),
            dns.join().ok().flatten(),
            path_mtu.join().ok().flatten(),
            Some(tcp),
        )
    });
    NetworkFacts { connection, router, internet, dns, path_mtu, tcp, speed: last_speed }
}

/// The connection the internet goes out over, and the interface that route starts on: a VPN's,
/// when there is one.
pub fn connection() -> (Option<NetworkConnection>, Option<NetworkInterface>) {
    let all = network_interface::all();
    let mut index = 0;
    let target = u32::from_ne_bytes(INTERNET.octets());
    let routed = unsafe { GetBestInterface(target, &mut index) } == 0 && index != 0;
    let best = all.iter().find(|n| routed && n.index == index);

    let physical = || all.iter().filter(|n| dns_servers::is_physical_up(n));
    let link = best
        .filter(|b| dns_servers::is_physical_up(b))
        .or_else(|| physical().find(|p| p.gateway.is_some()))
        .or_else(|| physical().next());
    let Some(link) = link else { return (None, best.cloned()) };

    let route = best.unwrap_or(link);
    let (wifi_signal_percent, wifi_channel) = wifi(link);
    let (speed_duplex_forced, power_saving_on) = adapter_settings(&link.id);
    let connection = NetworkConnection {
        name: link.name.clone(),
        description: link.description.clone(),
        kind: if link.kind == InterfaceKind::Wifi { LinkKind::WiFi } else { LinkKind::Wired },
        link_mbps: (link.speed / 1_000_000) as i64,
        mtu: route.mtu,
        vpn: (route.id != link.id).then(|| route.name.clone()),
        gateway: link.gateway.map(|g| g.to_string()),
        dns_servers: dns_of(route),
        wifi_signal_percent,
        wifi_channel,
        speed_duplex_forced,
        power_saving_on,
    };
    (Some(connection), best.cloned())
}

/// Signal and channel, for a Wi-Fi adapter.
pub(crate) fn wifi(n: &NetworkInterface) -> (Option<i32>, Option<i32>) {
    match GUID::try_from(n.id.trim_matches(['{', '}'])) {
        Ok(id) if n.kind == InterfaceKind::Wifi => wifi_info::read(id),
        _ => (None, None),
    }
}

fn dns_of(n: &NetworkInterface) -> Vec<String> {
    n.dns.iter().map(Ipv4Addr::to_string).collect()
}

/// From the driver settings the "Advanced" tab of the adapter's properties shows: is the speed set
/// by hand, and is link power saving on (`None` when the card has none).
fn adapter_settings(interface_id: &str) -> (bool, Option<bool>) {
    const ADAPTERS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
    /// Energy Efficient Ethernet in its vendors' spellings; the same list as the tweak that turns
    /// it off.
    const POWER_SAVING: [&str; 6] =
        ["*EEE", "EnableGreenEthernet", "AdvancedEEE", "EEELinkAdvertisement", "EnableSavePowerNow", "PowerSavingMode"];

    let Some(adapters) = Key::open(HKLM, ADAPTERS) else { return (false, None) };
    let adapter = adapters
        .subkeys()
        .iter()
        .filter(|name| name.len() == 4 && name.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|name| adapters.subkey(name))
        .find(|a| a.string("NetCfgInstanceId").is_some_and(|id| id.eq_ignore_ascii_case(interface_id)));
    let Some(adapter) = adapter else { return (false, None) };

    let on = |name: &str| adapter.string(name).map(|v| v.trim() != "0");
    (on("*SpeedDuplex").unwrap_or(false), POWER_SAVING.iter().filter_map(|name| on(name)).reduce(|a, b| a || b))
}

/// A run of pings a tenth of a second apart.
pub fn pings(target: &str, count: i32) -> PingStats {
    let mut times = Vec::with_capacity(count as usize);
    if let (Ok(address), Some(mut ping)) = (target.parse(), Ping::new()) {
        for i in 0..count {
            let started = Instant::now();
            times.extend(ping.send(address, 1000));
            if i < count - 1 {
                std::thread::sleep(Duration::from_millis(100).saturating_sub(started.elapsed()));
            }
        }
    }
    stats(target, count, &times)
}

pub fn stats(target: &str, sent: i32, times: &[f64]) -> PingStats {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let steps = times.len().saturating_sub(1).max(1) as f64;
    PingStats {
        target: target.into(),
        sent,
        received: times.len() as i32,
        median_ms: sorted.get(sorted.len() / 2).copied(),
        jitter_ms: (!times.is_empty()).then(|| times.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<f64>() / steps),
        worst_ms: sorted.last().copied(),
    }
}

/// The largest packet that reaches the target whole: pings marked "do not fragment", halved toward
/// the size that just gets through. `None` when even a small one gets no answer.
pub fn path_mtu(target: &str, interface_mtu: i32) -> Option<i32> {
    let target = target.parse().ok()?;
    let mut ping = Ping::new()?;
    // Twice before giving up on a size: one lost ping is not a packet that is too big.
    largest(interface_mtu, |mtu| (0..2).any(|_| ping.fits(target, 800, mtu as usize)))
}

fn largest(interface_mtu: i32, mut fits: impl FnMut(i32) -> bool) -> Option<i32> {
    let interface_mtu = if (577..=9000).contains(&interface_mtu) { interface_mtu } else { 1500 };
    if fits(interface_mtu) {
        return Some(interface_mtu);
    }
    if !fits(576) {
        return None;
    }
    let (mut low, mut high) = (576, interface_mtu);
    while high - low > 1 {
        let middle = (low + high) / 2;
        if fits(middle) { low = middle } else { high = middle }
    }
    Some(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_figures_are_the_median_the_average_step_and_the_worst() {
        let s = stats("x", 5, &[10.0, 14.0, 12.0, 30.0]);
        assert_eq!((s.sent, s.received, s.median_ms, s.worst_ms), (5, 4, Some(14.0), Some(30.0)));
        assert_eq!(s.jitter_ms, Some(8.0));
        assert_eq!(stats("x", 1, &[7.0]).jitter_ms, Some(0.0));
        assert_eq!(stats("x", 3, &[]), PingStats { target: "x".into(), sent: 3, ..Default::default() });
    }

    #[test]
    fn the_largest_packet_is_found_by_halving() {
        for (interface, path, found) in [
            (1500, 1500, Some(1500)),
            (1500, 1492, Some(1492)),
            (1500, 577, Some(577)),
            (1500, 100, None),
            // An MTU that makes no sense is taken for the usual one.
            (-1, 1500, Some(1500)),
            (65_535, 1420, Some(1420)),
        ] {
            assert_eq!(largest(interface, |mtu| mtu <= path), found, "{interface} {path}");
        }
    }

    #[test]
    fn this_pc_answers_its_own_ping() {
        let s = pings("127.0.0.1", 2);
        assert_eq!((s.received, s.median_ms), (2, Some(0.5)));
        assert_eq!(pings("not an address", 2).received, 0);
    }
}
