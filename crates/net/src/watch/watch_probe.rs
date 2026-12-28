//! The watcher's measurements, each as small as it can be.
//!
//! A look at the network is three pings of 32 bytes and, when they answer, one DNS question: well
//! under a kilobyte a minute. Only when the pings fail does it look further, to say where the
//! connection broke.

use std::net::{SocketAddrV4, TcpStream};
use std::time::Duration;

use nostos_checks::watch::problems::{NetLayer, NetSample};
use nostos_core::Timestamp;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::PCWSTR;

use super::processes;
use crate::network::network_interface::NetworkInterface;
use crate::network::network_probe::{INTERNET, INTERNET_TARGET, wifi};
use crate::network::ping::Ping;
use crate::network::{dns_probe, dns_servers};

pub const TARGET: &str = INTERNET_TARGET;

/// The name asked of the DNS server: Microsoft's own connectivity test, which Windows asks too.
pub const DNS_NAME: &str = "www.msftconnecttest.com";

pub fn network(utc: Timestamp) -> NetSample {
    let mut physical = dns_servers::physical_up();
    if physical.is_empty() {
        return NetSample { utc, down: Some(NetLayer::Adapter), ..Default::default() };
    }
    let link = physical.swap_remove(physical.iter().position(|n| n.gateway.is_some()).unwrap_or(0));
    let sample = look(utc, &link);
    // At the moment of the look, so a problem can say later whether it came with a weak signal or
    // a crowded band.
    let (wifi_signal, wifi_channel) = wifi(&link);
    NetSample { adapter: link.name, wifi_signal, wifi_channel, ..sample }
}

fn look(utc: Timestamp, link: &NetworkInterface) -> NetSample {
    let sample = NetSample { utc, ..Default::default() };
    let Some(gateway) = link.gateway.filter(|_| link.has_address()) else {
        return NetSample { down: Some(NetLayer::Address), ..sample };
    };

    let mut ping = Ping::new();
    let mut times = Vec::with_capacity(3);
    for i in 0..3 {
        times.extend(ping.as_mut().and_then(|p| p.send(INTERNET, 1000)));
        if i < 2 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        return NetSample {
            down: dns_layer(link),
            sent: 3,
            received: times.len() as i32,
            median_ms: Some(times[times.len() / 2]),
            ..sample
        };
    }

    // Some networks drop pings to the internet and nothing else. A connection to the same address
    // on the HTTPS port says whether the internet is there at all.
    if TcpStream::connect_timeout(&SocketAddrV4::new(INTERNET, 443).into(), Duration::from_secs(2)).is_ok() {
        return NetSample { down: dns_layer(link), ..sample };
    }
    let router = (0..2).any(|_| ping.as_mut().is_some_and(|p| p.send(gateway, 1000).is_some()));
    NetSample { down: Some(if router { NetLayer::Internet } else { NetLayer::Router }), sent: 3, ..sample }
}

/// Whether the connection's own DNS server answers, asked twice before it counts as down.
fn dns_layer(link: &NetworkInterface) -> Option<NetLayer> {
    let server = SocketAddrV4::new(*link.dns.first()?, 53);
    let answers = (0..2).any(|_| dns_probe::query(server, DNS_NAME, Duration::from_secs(2)).is_some());
    (!answers).then_some(NetLayer::Dns)
}

/// The drive Windows is on ("C:"), its free and its total space in GB.
pub fn system_drive() -> (String, f64, f64) {
    let system = nostos_sys::paths::system32();
    let drive: String = system.to_string_lossy().chars().take(2).collect();
    let root = nostos_sys::wide(format!("{drive}\\"));
    let (mut free, mut total) = (0u64, 0u64);
    // Zero of zero when it cannot be read.
    let _ = unsafe { GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), Some(&mut free), Some(&mut total), None) };
    (drive, free as f64 / 1e9, total as f64 / 1e9)
}

/// How full memory is, in percent, as Task Manager shows it.
pub fn memory_load() -> i32 {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.map_or(0, |()| status.dwMemoryLoad as i32)
}

/// The program holding the most memory, by its name. Asked only when memory is full.
pub fn biggest_program() -> String {
    let (mut name, mut most) = (String::new(), 0);
    processes::for_each(|p| {
        // Up to 4 is the kernel.
        if p.id <= 4 || p.working_set <= most {
            return;
        }
        let this = String::from_utf16_lossy(p.image_name);
        let this = match this.len().checked_sub(4).and_then(|at| this.split_at_checked(at)) {
            Some((stem, extension)) if extension.eq_ignore_ascii_case(".exe") => stem,
            _ => &this,
        };
        if this != "Memory Compression" && this != "Registry" {
            (name, most) = (this.to_string(), p.working_set);
        }
    });
    name
}

/// True on a laptop running on its battery: the watcher then looks less often.
pub fn on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
}

/// Processor time spent idle and in all, across every core, since Windows started (100 ns units).
pub fn processor_times() -> (u64, u64) {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
        return (0, 0);
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Kernel time includes idle time, so kernel + user is the whole.
    (ticks(idle), ticks(kernel) + ticks(user))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_can_be_measured() {
        let (drive, free, total) = system_drive();
        assert!(drive.ends_with(':') && free > 0.0 && total >= free);
        assert!((1..=100).contains(&memory_load()));
        assert!(!biggest_program().is_empty());
        let (idle, all) = processor_times();
        assert!(all > 0 && idle <= all);
    }
}
