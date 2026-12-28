//! The rules behind the Network page.
//!
//! Measured first, judged second, and changed only where the measurement says so: where a delay
//! actually comes from, and which settings old tuning tools left behind that now cost speed.

use super::system_checks::{CheckAction, CheckActionKind, CheckResult, CheckStatus, args};
use super::system_facts::SystemFacts;
use crate::date::DateOnly;
use crate::number::tenths;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkKind {
    Wired,
    WiFi,
    #[default]
    Other,
}

/// The physical connection to the router: the cable or the Wi-Fi, not a VPN tunnel on top.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkConnection {
    /// The adapter's name in Windows, "Ethernet".
    pub name: String,
    /// The hardware, "Realtek PCIe GbE Family Controller".
    pub description: String,
    pub kind: LinkKind,
    /// What the link negotiated, in megabits; 0 when unknown.
    pub link_mbps: i64,
    /// The largest packet Windows sends on the route to the internet.
    pub mtu: i32,
    /// The VPN carrying the traffic, when one is.
    pub vpn: Option<String>,
    /// The router's address.
    pub gateway: Option<String>,
    /// The DNS servers this connection asks, in order.
    pub dns_servers: Vec<String>,
    /// Wi-Fi signal quality, 0 to 100; `None` when not readable.
    pub wifi_signal_percent: Option<i32>,
    /// Wi-Fi channel; 1 to 14 is the 2.4 GHz band.
    pub wifi_channel: Option<i32>,
    /// The adapter's speed is set by hand instead of negotiated.
    pub speed_duplex_forced: bool,
    /// Energy Efficient Ethernet or Green Ethernet is on; `None` when the card has neither.
    pub power_saving_on: Option<bool>,
}

/// A run of pings to one address.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PingStats {
    pub target: String,
    pub sent: i32,
    pub received: i32,
    pub median_ms: Option<f64>,
    /// The average difference between one reply and the next.
    pub jitter_ms: Option<f64>,
    pub worst_ms: Option<f64>,
}

/// How fast one DNS server answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DnsTiming {
    /// "cloudflare", "google", "quad9", or "current" for one that is none of those.
    pub provider: String,
    pub address: String,
    /// This connection asks this server now.
    pub is_current: bool,
    /// The median answer time; `None` when it answered nothing.
    pub median_ms: Option<f64>,
    pub answered: i32,
    pub asked: i32,
}

/// Windows' TCP settings, as netsh reports them. `None` where it could not be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TcpStackFacts {
    /// The receive window auto-tuning level: normal, restricted, highlyrestricted, disabled, experimental.
    pub auto_tuning: Option<String>,
    /// The Internet template's congestion control: cubic, ctcp, newreno, dctcp, bbr2, default.
    pub congestion_provider: Option<String>,
    pub rss: Option<bool>,
    /// Old registry values left by tuning tools, by name.
    pub legacy_values: Vec<String>,
}

/// A speed test with the ping measured during it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpeedTestResult {
    pub down_mbps: f64,
    pub up_mbps: f64,
    /// Ping before the test, with the line quiet.
    pub idle_ms: f64,
    /// Ping while downloading flat out.
    pub loaded_down_ms: f64,
    /// Ping while uploading flat out.
    pub loaded_up_ms: f64,
}

/// What the Network page judges. `None` always means "not measured".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkFacts {
    pub connection: Option<NetworkConnection>,
    pub router: Option<PingStats>,
    pub internet: Option<PingStats>,
    pub dns: Option<Vec<DnsTiming>>,
    /// The largest packet that reached the internet without being split.
    pub path_mtu: Option<i32>,
    pub tcp: Option<TcpStackFacts>,
    pub speed: Option<SpeedTestResult>,
}

impl PingStats {
    pub fn loss_percent(&self) -> f64 {
        if self.sent == 0 { 0.0 } else { f64::from(self.sent - self.received) * 100.0 / f64::from(self.sent) }
    }
}

impl SpeedTestResult {
    /// How much the line's own queue adds when it is busy: bufferbloat.
    pub fn added_ms(&self) -> f64 {
        (self.loaded_down_ms.max(self.loaded_up_ms) - self.idle_ms).max(0.0)
    }
}

const ALWAYS: [&str; 10] = [
    "network.link",
    "network.router",
    "network.internet",
    "network.load",
    "network.dns",
    "network.mtu",
    "network.autotuning",
    "network.congestion",
    "network.rss",
    "network.legacy",
];

/// The DNS providers Nostos can switch to, with the tweak that does it.
pub const DNS_TWEAKS: [(&str, &str); 3] =
    [("cloudflare", "network.dns-cloudflare"), ("google", "network.dns-google"), ("quad9", "network.dns-quad9")];

/// Their primary addresses: how a current server is recognised as one of them.
pub const DNS_ADDRESSES: [(&str, [&str; 2]); 3] = [
    ("cloudflare", ["1.1.1.1", "1.0.0.1"]),
    ("google", ["8.8.8.8", "8.8.4.4"]),
    ("quad9", ["9.9.9.9", "149.112.112.112"]),
];

/// The tweak that switches to a provider; `None` for one Nostos has no tweak for.
pub fn dns_tweak(provider: &str) -> Option<&'static str> {
    DNS_TWEAKS.iter().find(|(p, _)| *p == provider).map(|(_, tweak)| *tweak)
}

/// Which provider a DNS address belongs to, by key; `None` for any other server.
pub fn provider_of(address: &str) -> Option<&'static str> {
    DNS_ADDRESSES.iter().find(|(_, addresses)| addresses.contains(&address)).map(|(p, _)| *p)
}

/// A provider's name as people know it. Names, so the same in every language.
fn display(provider: &str) -> &str {
    match provider {
        "cloudflare" => "Cloudflare",
        "google" => "Google",
        "quad9" => "Quad9",
        other => other,
    }
}

/// A DNS server this much faster, and a third faster, is worth switching to. Less is noise.
const DNS_WORTH_MS: f64 = 15.0;

const fn fix(tweak: &'static str) -> CheckAction {
    CheckAction::tweak(tweak, "check.action.fix")
}

fn ms(value: Option<f64>) -> String {
    match value {
        None => "–".to_string(),
        Some(v) if v < 1.0 => "<1".to_string(),
        Some(v) if v < 10.0 => format!("{:.1}", (v * 10.0).round() / 10.0),
        Some(v) => v.round().to_string(),
    }
}

fn speed(mbps: i64) -> String {
    match mbps {
        ..=0 => "–".to_string(),
        1000.. => format!("{} Gbit/s", tenths(mbps as f64 / 1000.0)),
        _ => format!("{mbps} Mbit/s"),
    }
}

pub fn evaluate(facts: &SystemFacts, _today: DateOnly) -> Vec<CheckResult> {
    // Not measured is not "no connection": every line says it could not tell.
    let Some(n) = &facts.network else { return ALWAYS.map(CheckResult::unknown).into() };
    let (connection, tcp) = (n.connection.as_ref(), n.tcp.as_ref());

    let mut results = vec![link(connection)];
    if let Some(vpn) = connection.and_then(|c| c.vpn.as_ref()) {
        results.push(CheckResult::new("network.vpn", CheckStatus::Good, "on", args![vpn]));
    }
    results.push(router(connection, n.router.as_ref()));
    results.push(internet(n.internet.as_ref()));
    results.push(load(n.speed.as_ref()));
    results.push(dns(connection, n.dns.as_deref().unwrap_or_default()));
    results.push(mtu(connection, n.path_mtu));
    results.push(auto_tuning(tcp));
    results.push(congestion(tcp));
    results.push(rss(tcp));
    results.push(legacy(tcp));

    if let Some(c) = connection.filter(|c| c.kind == LinkKind::Wired)
        && let Some(saving) = c.power_saving_on
    {
        const ID: &str = "network.adapterpower";
        results.push(if saving {
            CheckResult::new(ID, CheckStatus::Consider, "on", args![&c.description])
                .with(fix("network.energy-efficient-ethernet-off"))
        } else {
            CheckResult::new(ID, CheckStatus::Good, "off", args![&c.description])
        });
    }

    // The speed test that has not run goes straight after what needs doing, not to the bottom with
    // the lines that could not be read: it is the one measurement waiting on a click.
    results.sort_by_key(|r| if r.outcome == "notrun" { (CheckStatus::Consider, true) } else { (r.status, false) });
    results
}

/// The cable or the Wi-Fi. Args: adapter name, link speed, Wi-Fi signal %, band. A wired gigabit
/// card that comes up at 100 Mbit/s is nearly always the cable.
fn link(c: Option<&NetworkConnection>) -> CheckResult {
    use CheckStatus::*;
    const ID: &str = "network.link";
    let Some(c) = c else { return CheckResult::new(ID, Problem, "none", args!["", "", "", ""]) };

    let band = match c.wifi_channel {
        None => "",
        Some(..=14) => "2.4 GHz",
        Some(_) => "5 GHz",
    };
    let signal = c.wifi_signal_percent.map_or("–".to_string(), |s| s.to_string());
    let (status, outcome) = match c.kind {
        _ if c.speed_duplex_forced => (Consider, "forced"),
        LinkKind::Wired if (1..=100).contains(&c.link_mbps) => (Consider, "slow"),
        LinkKind::Wired => (Good, "wired"),
        LinkKind::WiFi if c.wifi_signal_percent.is_some_and(|s| s < 50) => (Consider, "weak"),
        LinkKind::WiFi if c.wifi_channel.is_some_and(|ch| ch <= 14) => (Consider, "band24"),
        LinkKind::WiFi if c.wifi_signal_percent.is_none() || c.wifi_channel.is_none() => (Good, "wifi"),
        LinkKind::WiFi => (Good, "wifigood"),
        LinkKind::Other => (Good, "other"),
    };
    CheckResult::new(ID, status, outcome, args![&c.name, speed(c.link_mbps), signal, band])
}

fn ping_args(p: &PingStats) -> [String; 4] {
    [ms(p.median_ms), ms(p.jitter_ms), p.loss_percent().round().to_string(), ms(p.worst_ms)]
}

fn over(value: Option<f64>, limit: f64) -> bool {
    value.is_some_and(|v| v > limit)
}

/// Ping to the router: the part of the trip inside the home. Args: median, jitter, loss %, worst.
/// Wired, anything over a few milliseconds is the home network; Wi-Fi gets more room.
fn router(c: Option<&NetworkConnection>, p: Option<&PingStats>) -> CheckResult {
    use CheckStatus::*;
    const ID: &str = "network.router";
    let Some(p) = p.filter(|p| p.sent != 0) else { return CheckResult::unknown(ID) };

    let wifi = c.is_some_and(|c| c.kind == LinkKind::WiFi);
    let (slow, jittery) = if wifi { (15.0, 10.0) } else { (5.0, 3.0) };
    let (status, outcome) = if p.received == 0 {
        (Unknown, "noreply")
    } else if p.loss_percent() >= 10.0 {
        (Problem, "loss")
    } else if p.loss_percent() > 0.0 {
        (Consider, "someloss")
    } else if over(p.median_ms, slow) || over(p.jitter_ms, jittery) {
        (Consider, if wifi { "slowwifi" } else { "slow" })
    } else {
        (Good, "ok")
    };
    CheckResult::new(ID, status, outcome, ping_args(p).map(Into::into).into())
}

/// Ping to the internet. Args: median, jitter, loss %, worst, the address.
fn internet(p: Option<&PingStats>) -> CheckResult {
    use CheckStatus::*;
    const ID: &str = "network.internet";
    let Some(p) = p.filter(|p| p.sent != 0) else { return CheckResult::unknown(ID) };

    let (status, outcome) = if p.received == 0 {
        (Problem, "noreply")
    // One ping in twenty can go missing on a healthy line; two is a pattern.
    } else if p.loss_percent() >= 10.0 {
        (Problem, "loss")
    } else if p.loss_percent() > 0.0 {
        (Consider, "someloss")
    } else if over(p.jitter_ms, 10.0) {
        (Consider, "jitter")
    } else if over(p.median_ms, 60.0) {
        (Consider, "far")
    } else {
        (Good, "ok")
    };
    let [median, jitter, loss, worst] = ping_args(p);
    CheckResult::new(ID, status, outcome, args![median, jitter, loss, worst, &p.target])
}

/// The grade on the same scale as the common bufferbloat tests, from the ping the line adds when
/// it is full.
fn grade(added_ms: f64) -> &'static str {
    match added_ms {
        ..5.0 => "A+",
        ..30.0 => "A",
        ..60.0 => "B",
        ..200.0 => "C",
        ..400.0 => "D",
        _ => "F",
    }
}

/// Speed, and how much the ping rises while the line is full. Args: down, up, idle ping, ping
/// added, grade. The rise is the one network delay a home can usually fix, and no setting in
/// Windows fixes it: it is the router's queue.
fn load(s: Option<&SpeedTestResult>) -> CheckResult {
    const ID: &str = "network.load";
    const fn run(label: &'static str) -> CheckAction {
        CheckAction::new(CheckActionKind::RunTest, "speed", label)
    }
    let Some(s) = s else {
        return CheckResult::new(ID, CheckStatus::Unknown, "notrun", args!["", "", "", "", ""])
            .with(run("check.action.runtest"));
    };

    let added = s.added_ms();
    let (status, outcome) = match added {
        ..30.0 => (CheckStatus::Good, "ok"),
        ..100.0 => (CheckStatus::Consider, "bloat"),
        _ => (CheckStatus::Problem, "badbloat"),
    };
    let (down, up) = (s.down_mbps.round().to_string(), s.up_mbps.round().to_string());
    CheckResult::new(ID, status, outcome, args![down, up, ms(Some(s.idle_ms)), ms(Some(added)), grade(added)])
        .with(run("check.action.runagain"))
}

fn is_private(address: &str) -> bool {
    let address = address.to_ascii_lowercase();
    let second =
        |rest: &str| rest.split('.').next().and_then(|b| b.parse().ok()).is_some_and(|b: u8| (16..=31).contains(&b));
    ["10.", "192.168.", "fd", "fe80"].iter().any(|prefix| address.starts_with(prefix))
        || address.strip_prefix("172.").is_some_and(second)
}

/// The current DNS server against the three big public ones. Args: current (provider key or
/// address), its time, the fastest's provider key, its time.
///
/// A DNS server on the local network that is not the router is somebody's own (a Pi-hole, a
/// company's) and is never second-guessed. Behind a VPN the VPN owns DNS.
fn dns(c: Option<&NetworkConnection>, timings: &[DnsTiming]) -> CheckResult {
    const ID: &str = "network.dns";
    let (Some(c), Some(current)) = (c, timings.iter().find(|t| t.is_current)) else { return CheckResult::unknown(ID) };

    let own = current.provider == "current";
    let is_router = c.gateway.as_ref() == Some(&current.address);
    let name = match () {
        () if !own => display(&current.provider),
        () if is_router => "@network.dns.router",
        () => &current.address,
    };
    let best = timings
        .iter()
        .filter(|t| t.provider != "current" && t.answered * 2 >= t.asked)
        .filter_map(|t| Some((t, t.median_ms?)))
        .min_by(|a, b| a.1.total_cmp(&b.1));

    let args = args![
        name,
        ms(current.median_ms),
        best.map_or("", |(t, _)| display(&t.provider)),
        ms(best.map(|(_, median)| median)),
    ];
    let switch = best.and_then(|(t, _)| dns_tweak(&t.provider)).map(fix);

    if c.vpn.is_some() {
        return CheckResult::new(ID, CheckStatus::Good, "vpn", args);
    }
    if own && !is_router && is_private(&current.address) {
        return CheckResult::new(ID, CheckStatus::Good, "custom", args);
    }
    let Some(now) = current.median_ms.filter(|_| current.answered * 2 >= current.asked) else {
        return CheckResult::new(ID, CheckStatus::Problem, "failing", args).with(switch);
    };
    match best {
        Some((t, median)) if t.provider != current.provider => {
            if now - median >= DNS_WORTH_MS && median < now * 0.67 {
                CheckResult::new(ID, CheckStatus::Consider, "slower", args).with(switch)
            } else {
                CheckResult::new(ID, CheckStatus::Good, "fast", args)
            }
        }
        _ => CheckResult::new(ID, CheckStatus::Good, "best", args),
    }
}

/// Whether full-size packets reach the internet whole. Args: the adapter's MTU, the path's.
/// Information, not a fix: Windows finds a smaller path on its own, and pinning the PC's MTU to
/// one path would shrink every packet on the home network too.
fn mtu(c: Option<&NetworkConnection>, path: Option<i32>) -> CheckResult {
    const ID: &str = "network.mtu";
    let (Some(mtu), Some(path)) = (c.map(|c| c.mtu).filter(|&m| m > 0), path) else { return CheckResult::unknown(ID) };
    CheckResult::new(ID, CheckStatus::Good, if path < mtu { "smaller" } else { "ok" }, args![mtu, path])
}

/// Receive window auto-tuning. Anything below normal caps how fast one download can go.
fn auto_tuning(t: Option<&TcpStackFacts>) -> CheckResult {
    const ID: &str = "network.autotuning";
    const FIX: CheckAction = fix("network.tcp-autotuning-normal");
    let Some(level) = t.and_then(|t| t.auto_tuning.as_ref()).map(|l| l.to_lowercase()) else {
        return CheckResult::unknown(ID);
    };
    match level.as_str() {
        "normal" => CheckResult::new(ID, CheckStatus::Good, "normal", args![level]),
        "experimental" => CheckResult::new(ID, CheckStatus::Consider, "experimental", args![level]).with(FIX),
        _ => CheckResult::new(ID, CheckStatus::Problem, "limited", args![level]).with(FIX),
    }
}

/// How TCP backs off when the line is full. CUBIC is Windows' own choice for a PC.
fn congestion(t: Option<&TcpStackFacts>) -> CheckResult {
    const ID: &str = "network.congestion";
    let Some(provider) = t.and_then(|t| t.congestion_provider.as_ref()).map(|p| p.to_uppercase()) else {
        return CheckResult::unknown(ID);
    };
    let outcome = match provider.as_str() {
        "CUBIC" | "DEFAULT" => return CheckResult::new(ID, CheckStatus::Good, "cubic", args![provider]),
        "BBR2" => "bbr2",
        _ => "old",
    };
    CheckResult::new(ID, CheckStatus::Consider, outcome, args![provider]).with(fix("network.congestion-cubic"))
}

/// Receive-side scaling: incoming traffic spread over several cores instead of one.
fn rss(t: Option<&TcpStackFacts>) -> CheckResult {
    const ID: &str = "network.rss";
    match t.and_then(|t| t.rss) {
        None => CheckResult::unknown(ID),
        Some(true) => CheckResult::new(ID, CheckStatus::Good, "on", args![]),
        Some(false) => CheckResult::new(ID, CheckStatus::Consider, "off", args![]).with(fix("network.rss-on")),
    }
}

/// Registry values old tuning tools wrote. Args: how many, their names.
fn legacy(t: Option<&TcpStackFacts>) -> CheckResult {
    const ID: &str = "network.legacy";
    let Some(TcpStackFacts { legacy_values: names, .. }) = t else { return CheckResult::unknown(ID) };
    if names.is_empty() {
        CheckResult::new(ID, CheckStatus::Good, "none", args![0, ""])
    } else {
        CheckResult::new(ID, CheckStatus::Consider, "found", args![names.len(), names.join(", ")])
            .with(fix("network.legacy-tcp-cleanup"))
    }
}

#[cfg(test)]
mod tests;
