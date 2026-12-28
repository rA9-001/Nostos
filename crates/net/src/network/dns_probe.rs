//! Times DNS servers by asking them directly: one plain query over UDP, the way Windows' own
//! resolver asks, timed from send to answer. Windows' cache is not involved, so what is measured
//! is the server and not this PC remembering the answer.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use nostos_checks::system_check::network_checks::{DNS_ADDRESSES, DnsTiming, provider_of};

/// Well-known sites: a public resolver and a router that has been on for a while both have them
/// cached, which is fair, because it is what browsing feels like.
pub const NAMES: [&str; 10] = [
    "www.google.com",
    "www.youtube.com",
    "www.wikipedia.org",
    "www.amazon.com",
    "www.reddit.com",
    "store.steampowered.com",
    "www.microsoft.com",
    "discord.com",
    "www.twitch.tv",
    "www.netflix.com",
];

/// The connection's own server and the public ones, all at once: the run takes as long as the
/// slowest.
pub fn benchmark(current_servers: &[String], timeout: Duration) -> Vec<DnsTiming> {
    let first = current_servers.iter().find(|s| s.parse::<Ipv4Addr>().is_ok());
    let known = first.and_then(|f| provider_of(f));

    let own = first.filter(|_| known.is_none()).map(|f| ("current", f.as_str(), true));
    let public = DNS_ADDRESSES.iter().map(|(name, addresses)| (*name, addresses[0], known == Some(*name)));
    let servers: Vec<_> = own.into_iter().chain(public).collect();

    std::thread::scope(|s| {
        let runs: Vec<_> = servers
            .iter()
            .map(|&(provider, address, current)| s.spawn(move || time(provider, address, current, timeout)))
            .collect();
        runs.into_iter().filter_map(|run| run.join().ok()).collect()
    })
}

fn time(provider: &str, address: &str, is_current: bool, timeout: Duration) -> DnsTiming {
    let mut times = Vec::with_capacity(NAMES.len() * 2);
    let mut asked = 0;
    if let Ok(ip) = address.parse() {
        // Twice through: the first round may fill the server's cache, the median sees both.
        for name in NAMES.iter().chain(&NAMES) {
            // A server that answered none of the first three is not going to: a VPN, or a network
            // blocking outside DNS. Waiting out the rest would only stall the page.
            if asked >= 3 && times.is_empty() {
                break;
            }
            asked += 1;
            times.extend(query(SocketAddrV4::new(ip, 53), name, timeout));
        }
    }
    times.sort_by(f64::total_cmp);
    DnsTiming {
        provider: provider.into(),
        address: address.into(),
        is_current,
        median_ms: times.get(times.len() / 2).copied(),
        answered: times.len() as i32,
        asked,
    }
}

/// One A query; the milliseconds to a matching answer, or `None`: a timeout, or a network that
/// refuses DNS to anything but its own server.
pub fn query(server: SocketAddrV4, name: &str, timeout: Duration) -> Option<f64> {
    // Each hasher is seeded at random.
    let id = RandomState::new().build_hasher().finish() as u16;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(server).ok()?;

    let start = Instant::now();
    socket.send(&build(id, name)).ok()?;
    let mut buffer = [0u8; 1500];
    loop {
        let left = timeout.checked_sub(start.elapsed()).filter(|d| !d.is_zero())?;
        socket.set_read_timeout(Some(left)).ok()?;
        let read = socket.recv(&mut buffer).ok()?;
        if read >= 12 && buffer[..2] == id.to_be_bytes() && buffer[2] & 0x80 != 0 {
            return Some(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// A standard query, recursion wanted, one question: name, type A, class IN.
pub fn build(id: u16, name: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(18 + name.len());
    bytes.extend(id.to_be_bytes());
    bytes.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        bytes.push(label.len() as u8);
        bytes.extend(label.as_bytes());
    }
    bytes.extend([0, 0, 1, 0, 1]);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dns_query_is_a_standard_recursive_question_for_one_a_record() {
        let packet = build(0x1234, "discord.com");
        assert_eq!(packet[..12], [0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(packet[12..14], [7, b'd']);
        assert_eq!(packet[packet.len() - 5..], [0, 0, 1, 0, 1]);
    }

    /// Against a server of its own on this PC, so nothing leaves it.
    #[test]
    fn only_an_answer_to_the_question_asked_counts() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let std::net::SocketAddr::V4(address) = server.local_addr().unwrap() else { panic!() };
        let answering = std::thread::spawn(move || {
            let mut buffer = [0u8; 512];
            for right_id in [true, false] {
                let (n, from) = server.recv_from(&mut buffer).unwrap();
                buffer[2] |= 0x80;
                if !right_id {
                    buffer[0] ^= 0xFF;
                }
                server.send_to(&buffer[..n], from).unwrap();
            }
        });
        assert!(query(address, "example.com", Duration::from_secs(5)).is_some());
        assert_eq!(query(address, "example.com", Duration::from_millis(50)), None);
        answering.join().unwrap();
    }
}
