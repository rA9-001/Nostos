//! What went wrong on this PC, the file the watcher keeps it in, and the rules that turn
//! measurements into problems.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use nostos_core::Timestamp;
use nostos_core::json::null_default;
use nostos_core::time::zulu;
use serde::{Deserialize, Serialize};

use super::watch_fixes::{WatchDay, WatchFix};
use crate::file;
use crate::number::{tenths, whole};
use crate::system_check::health_history::{DriveSample, worse};

/// Something that went wrong, found by the background watcher or in Windows' own event log.
///
/// Carries a kind and arguments rather than sentences, so it is written by a process with no
/// string table and read in any language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Problem {
    /// See [`problem_kinds`].
    pub kind: String,
    #[serde(with = "zulu")]
    pub start_utc: Timestamp,
    /// When it stopped; `None` while it is still going on.
    #[serde(with = "zulu::option", skip_serializing_if = "Option::is_none")]
    pub end_utc: Option<Timestamp>,
    /// Fills the sentence for the kind: names, figures, already formatted.
    #[serde(deserialize_with = "null_default")]
    pub args: Vec<String>,
    /// How many times it happened, for kinds that are grouped (crashes per app per day).
    pub count: i32,
}

impl Default for Problem {
    fn default() -> Self {
        Self { kind: String::new(), start_utc: Timestamp::default(), end_utc: None, args: Vec::new(), count: 1 }
    }
}

impl Problem {
    pub fn new<A: Into<String>>(
        kind: impl Into<String>,
        start_utc: Timestamp,
        end_utc: Option<Timestamp>,
        args: impl IntoIterator<Item = A>,
    ) -> Self {
        Self { kind: kind.into(), start_utc, end_utc, args: args.into_iter().map(Into::into).collect(), count: 1 }
    }

    /// The argument at `index`, or "".
    pub fn arg(&self, index: usize) -> &str {
        self.args.get(index).map_or("", String::as_str)
    }

    pub fn is_open(&self) -> bool {
        self.end_utc.is_none()
    }
}

pub mod problem_kinds {
    // Recorded by the watcher: nothing in Windows keeps these.
    pub const NET_OUTAGE: &str = "net.outage";
    pub const NET_LOSS: &str = "net.loss";
    pub const NET_LAG: &str = "net.lag";
    pub const NET_DNS: &str = "net.dns";
    pub const DISK_LOW: &str = "disk.low";
    pub const MEMORY_HIGH: &str = "memory.high";
    /// A drive's own health report got worse since its last reading: failing, new unreadable
    /// sectors, spares running out.
    pub const DRIVE_WORSE: &str = "drive.worse";
    /// The weekly checkup found this much space to free. Replaced by the next checkup.
    pub const SPACE_FOUND: &str = "space.found";

    // Read from Windows' event log when the app opens: Windows keeps these itself.
    pub const APP_CRASH: &str = "app.crash";
    pub const BLUE_SCREEN: &str = "system.bluescreen";
    pub const SHUTDOWN: &str = "system.shutdown";
    pub const GPU_RESET: &str = "gpu.reset";
    pub const DISK_ERRORS: &str = "disk.errors";
    pub const UPDATE_FAILED: &str = "update.failed";

    pub fn is_network(kind: &str) -> bool {
        kind.starts_with("net.")
    }
}

/// Where along the way to the internet the connection broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NetLayer {
    /// No network adapter is connected: the cable or the Wi-Fi.
    Adapter,
    /// Connected, but the router gave no address.
    Address,
    /// An address, but the router does not answer.
    Router,
    /// The router answers, the internet does not.
    Internet,
    /// The internet answers, names do not resolve.
    Dns,
}

impl NetLayer {
    /// "router": as problems, the watcher's file and the string table spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Adapter => "adapter",
            Self::Address => "address",
            Self::Router => "router",
            Self::Internet => "internet",
            Self::Dns => "dns",
        }
    }
}

/// The watcher's file: what it has seen, and when it last looked. Written by the watcher alone,
/// whole and atomically; the app only reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchLog {
    /// The last time the watcher measured anything: how the app knows it is alive.
    #[serde(with = "zulu::option", skip_serializing_if = "Option::is_none")]
    pub last_sample_utc: Option<Timestamp>,
    #[serde(deserialize_with = "null_default")]
    pub problems: Vec<Problem>,
    /// The latest readings, rewritten on every look, for the Watcher tab's figures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<WatchNow>,
    /// What the watcher did on its own, and whether it helped.
    #[serde(deserialize_with = "null_default")]
    pub fixes: Vec<WatchFix>,
    /// The connection, day by day, for the weekly summary.
    #[serde(deserialize_with = "null_default")]
    pub days: Vec<WatchDay>,
    /// When the weekly checkup last ran.
    #[serde(with = "zulu::option", skip_serializing_if = "Option::is_none")]
    pub last_checkup_utc: Option<Timestamp>,
}

impl WatchLog {
    /// How long problems are kept: long enough to notice a pattern, short enough to stay small.
    pub const KEEP: Duration = Duration::from_secs(30 * 86_400);
    pub const MAX_PROBLEMS: usize = 300;
    pub const MAX_FIXES: usize = 100;

    /// Empty when the file is missing, torn or unreadable.
    pub fn read(path: &Path) -> Self {
        file::read(path)
    }

    pub fn write(&self, path: &Path) -> bool {
        file::write(path, self, false)
    }

    /// Old problems dropped, the newest kept.
    pub fn trimmed(mut self, now_utc: Timestamp) -> Self {
        let oldest = now_utc - Self::KEEP;
        self.problems.retain(|p| p.end_utc.is_none_or(|end| end >= oldest));
        self.fixes.retain(|f| f.utc >= oldest);
        keep_last(&mut self.problems, Self::MAX_PROBLEMS);
        keep_last(&mut self.fixes, Self::MAX_FIXES);
        self
    }
}

pub(crate) fn keep_last<T>(list: &mut Vec<T>, count: usize) {
    list.drain(..list.len().saturating_sub(count));
}

/// What the watcher measured on its last look: the figures the Watcher tab shows while it runs.
/// Numbers only, so the app words them in its own language.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchNow {
    /// When the look was taken.
    #[serde(with = "zulu")]
    pub utc: Timestamp,
    /// The layer that failed ([`NetLayer::name`]), or `None` when the internet answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<String>,
    /// The median answer from the internet, or `None` when nothing answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ping_ms: Option<f64>,
    /// What is normal for this line, once the watcher has learned it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_ms: Option<f64>,
    /// Pings lost over the last ten looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loss_percent: Option<f64>,
    /// How full memory is.
    pub memory_percent: i32,
    /// The drive Windows is on, "C:".
    pub drive: String,
    pub free_gb: f64,
    pub total_gb: f64,
    /// The last hour, one entry a look, oldest first; `None` where nothing answered.
    #[serde(deserialize_with = "null_default")]
    pub pings: Vec<Option<f64>>,
}

impl WatchNow {
    /// How many looks the ping history keeps: an hour, at one a minute.
    pub const HISTORY: usize = 60;
}

/// One look at the network, as the watcher takes it once a minute.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetSample {
    pub utc: Timestamp,
    /// The first layer that failed, or `None` when the internet answered.
    pub down: Option<NetLayer>,
    /// Pings sent to the internet in this look.
    pub sent: i32,
    /// Of those, answered.
    pub received: i32,
    /// The median of the answers.
    pub median_ms: Option<f64>,
    /// The connection's name, "Ethernet" or "Wi-Fi".
    pub adapter: String,
    /// On Wi-Fi: the signal, 0 to 100 as Windows shows it. `None` on a cable.
    pub wifi_signal: Option<i32>,
    /// On Wi-Fi: the channel, which says the band (1 to 14 is 2.4 GHz).
    pub wifi_channel: Option<i32>,
}

impl NetSample {
    /// The Wi-Fi signal and band ("2.4" or "5", for 5 or 6 GHz), appended to a network problem's
    /// details so a pattern can be seen later. Nothing on a cable.
    fn wifi(&self) -> Vec<String> {
        let Some(signal) = self.wifi_signal else { return Vec::new() };
        let band = self.wifi_channel.map_or("", |c| if c <= 14 { "2.4" } else { "5" });
        vec![signal.to_string(), band.to_string()]
    }
}

/// Turns what the watcher measures into problems: when one starts, when it ends, how bad it got.
///
/// The thresholds are set so that a healthy line produces nothing: a single lost ping is not a
/// problem, a lag spike of one minute is not a problem, and nothing is reported in the first
/// minutes after the watcher starts, while it learns what normal is for this line.
pub struct WatchRules {
    problems: Vec<Problem>,
    /// Pings sent and received in the last looks.
    loss: VecDeque<(i32, i32)>,
    /// The answer times of the last calm looks.
    baseline: VecDeque<f64>,
    lag_streak: i32,
    memory_streak: i32,
}

/// The worst value stays: a problem's row says how bad it got.
fn is_worse(p: &Problem, index: usize, than: impl Fn(f64) -> bool) -> bool {
    !p.arg(index).parse().is_ok_and(than)
}

impl WatchRules {
    /// Packet loss over the last ten looks (thirty pings) that counts.
    pub const LOSS_OPEN_PERCENT: f64 = 10.0;
    pub const LOSS_CLOSE_PERCENT: f64 = 3.0;
    const LOSS_WINDOW: usize = 10;

    /// Lag and memory: this many looks in a row.
    const STREAK: i32 = 3;
    const BASELINE_MIN: usize = 10;
    const BASELINE_MAX: usize = 60;

    /// Under this much free on the system drive: the same line the System check draws, so the two
    /// pages never disagree. A size rather than a share, because Windows needs the same room for
    /// updates whether the drive is 250 GB or 4 TB.
    pub const DISK_LOW_GB: f64 = 20.0;

    /// Below this Windows copes without stutter.
    pub const MEMORY_HIGH_PERCENT: i32 = 95;
    pub const MEMORY_CLEAR_PERCENT: i32 = 88;

    /// Space to free that is worth a row on the Watcher tab.
    const CHECKUP_GB: f64 = 10.0;

    /// How long a drive's report of new damage stays open: long enough for the alert to find a
    /// quiet moment.
    const DRIVE_WORSE_OPEN: Duration = Duration::from_secs(3 * 86_400);

    /// Goes on from the problems in the log. Anything left open by a watcher that stopped (the PC
    /// shut down, the watcher was updated) is closed: whether it went on is not known, and
    /// claiming it did would be inventing an outage. A drive's damage is the exception, since it
    /// does not undo itself when the PC restarts.
    pub fn new(mut problems: Vec<Problem>, now_utc: Timestamp) -> Self {
        for p in &mut problems {
            if p.is_open() && !matches!(p.kind.as_str(), problem_kinds::DRIVE_WORSE | problem_kinds::SPACE_FOUND) {
                p.end_utc = Some(now_utc);
            }
        }
        Self { problems, loss: VecDeque::new(), baseline: VecDeque::new(), lag_streak: 0, memory_streak: 0 }
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Pings lost over the last ten looks; `None` before the first.
    pub fn loss_percent(&self) -> Option<f64> {
        let (sent, received) = self.loss.iter().fold((0, 0), |(s, r), l| (s + l.0, r + l.1));
        (sent != 0).then(|| f64::from(sent - received) * 100.0 / f64::from(sent))
    }

    /// The usual answer time for this line, once ten calm looks have taught it.
    pub fn normal_ms(&self) -> Option<f64> {
        if self.baseline.len() < Self::BASELINE_MIN {
            return None;
        }
        let mut sorted: Vec<_> = self.baseline.iter().copied().collect();
        let middle = sorted.len() / 2;
        Some(*sorted.select_nth_unstable_by(middle, f64::total_cmp).1)
    }

    fn find_open(&mut self, kind: &str) -> Option<&mut Problem> {
        self.problems.iter_mut().rfind(|p| p.kind == kind && p.is_open())
    }

    /// Starts a problem of this kind, unless one is going on, whose details then change when it
    /// got `worse`. True when the problem list changed.
    fn open(&mut self, kind: &str, at: Timestamp, args: Vec<String>, worse: impl Fn(&Problem) -> bool) -> bool {
        match self.find_open(kind) {
            None => {
                self.problems.push(Problem::new(kind, at, None, args));
                true
            }
            Some(p) if worse(p) && p.args != args => {
                p.args = args;
                true
            }
            Some(_) => false,
        }
    }

    fn close(&mut self, kind: &str, at: Timestamp) -> bool {
        self.find_open(kind).map(|p| p.end_utc = Some(at)).is_some()
    }

    /// Takes one look at the network. True when the problem list changed.
    pub fn observe(&mut self, s: &NetSample) -> bool {
        use problem_kinds::*;

        // A connection that is down: one outage for as long as it lasts, named by where it broke.
        if let Some(layer) = s.down.filter(|&l| l != NetLayer::Dns) {
            let mut args = vec![layer.name().to_string(), s.adapter.clone()];
            args.extend(s.wifi());
            self.lag_streak = 0;
            return self.open(NET_OUTAGE, s.utc, args, |_| false) | self.close(NET_DNS, s.utc);
        }

        let mut changed = self.close(NET_OUTAGE, s.utc);
        changed |= if s.down.is_some() {
            self.open(NET_DNS, s.utc, vec![s.adapter.clone()], |_| false)
        } else {
            self.close(NET_DNS, s.utc)
        };
        if s.sent > 0 {
            changed |= self.observe_loss(s);
        }
        if let Some(ms) = s.median_ms {
            changed |= self.observe_lag(s, ms);
        }
        changed
    }

    /// Packet loss, over a window, so one lost ping never counts.
    fn observe_loss(&mut self, s: &NetSample) -> bool {
        self.loss.push_back((s.sent, s.received));
        if self.loss.len() > Self::LOSS_WINDOW {
            self.loss.pop_front();
        }
        let sent: i32 = self.loss.iter().map(|l| l.0).sum();
        let percent = self.loss_percent().unwrap_or(0.0);
        if sent >= 15 && percent >= Self::LOSS_OPEN_PERCENT {
            self.open_or_raise(problem_kinds::NET_LOSS, s, vec![whole(percent)], percent)
        } else {
            percent < Self::LOSS_CLOSE_PERCENT && self.close(problem_kinds::NET_LOSS, s.utc)
        }
    }

    /// Lag: well above what is normal for this line, for several minutes.
    fn observe_lag(&mut self, s: &NetSample, ms: f64) -> bool {
        let mut changed = false;
        if let Some(normal) = self.normal_ms() {
            if ms > normal * 2.0 + 30.0 {
                self.lag_streak += 1;
                if self.lag_streak >= Self::STREAK {
                    changed = self.open_or_raise(problem_kinds::NET_LAG, s, vec![whole(ms), whole(normal)], ms);
                }
            } else {
                self.lag_streak = 0;
                changed = ms <= normal * 1.5 + 15.0 && self.close(problem_kinds::NET_LAG, s.utc);
            }
        }

        // Only calm looks teach what normal is, so a long spell of lag does not become normal.
        if self.lag_streak == 0 {
            self.baseline.push_back(ms);
            if self.baseline.len() > Self::BASELINE_MAX {
                self.baseline.pop_front();
            }
        }
        changed
    }

    /// Starts a problem whose first detail is a figure, or raises that figure to the worst it
    /// got; the other details stay as they were when it started.
    fn open_or_raise(&mut self, kind: &str, s: &NetSample, mut args: Vec<String>, figure: f64) -> bool {
        match self.find_open(kind) {
            Some(p) if is_worse(p, 0, |worst| worst >= figure) && p.args[0] != args[0] => {
                p.args[0] = args.swap_remove(0);
                true
            }
            Some(_) => false,
            None => {
                args.extend(s.wifi());
                self.open(kind, s.utc, args, |_| false)
            }
        }
    }

    /// Free space on the system drive. True when the problem list changed.
    pub fn observe_disk(&mut self, at: Timestamp, drive: &str, free_gb: f64, total_gb: f64) -> bool {
        if total_gb <= 0.0 {
            return false;
        }
        if free_gb < Self::DISK_LOW_GB {
            let args = vec![drive.to_string(), tenths(free_gb)];
            return self.open(problem_kinds::DISK_LOW, at, args, |p| is_worse(p, 1, |least| least <= free_gb));
        }
        // A little room above the line, so a drive hovering at it does not open and close all day.
        free_gb > Self::DISK_LOW_GB + 5.0 && self.close(problem_kinds::DISK_LOW, at)
    }

    /// The weekly checkup's finding: caches and temporary files the Cleanup page would empty, and
    /// the Storage page's leftovers. Replaces the last checkup's row; none when it is too little
    /// to be worth anyone's attention.
    pub fn observe_checkup(&mut self, at: Timestamp, safe_gb: f64, leftover_gb: f64) {
        self.problems.retain(|p| p.kind != problem_kinds::SPACE_FOUND);
        let total = safe_gb + leftover_gb;
        if total >= Self::CHECKUP_GB {
            let args = [total, safe_gb, leftover_gb].map(tenths);
            self.problems.push(Problem::new(problem_kinds::SPACE_FOUND, at, None, args));
        }
    }

    /// Each drive's last kept reading and the one now. Anything worse opens a problem of its own
    /// (one per drive and reason); older ones close after three days. True when the problem list
    /// changed.
    pub fn observe_drives(&mut self, at: Timestamp, readings: &[(DriveSample, DriveSample)]) -> bool {
        let mut changed = false;
        for p in &mut self.problems {
            if p.kind == problem_kinds::DRIVE_WORSE && p.is_open() && at >= p.start_utc + Self::DRIVE_WORSE_OPEN {
                p.end_utc = Some(at);
                changed = true;
            }
        }

        for (before, now) in readings {
            let Some(reason) = worse(before, now) else { continue };
            let told = |p: &Problem| {
                p.kind == problem_kinds::DRIVE_WORSE && p.is_open() && p.arg(0) == now.drive && p.arg(1) == reason
            };
            if self.problems.iter().any(told) {
                continue;
            }
            let count = match reason {
                "damage" => now.unreadable() - before.unreadable(),
                "reallocated" => now.reallocated.unwrap_or(0) - before.reallocated.unwrap_or(0),
                _ => 0,
            };
            let args = [now.drive.clone(), reason.to_string(), count.to_string()];
            self.problems.push(Problem::new(problem_kinds::DRIVE_WORSE, at, None, args));
            changed = true;
        }
        changed
    }

    /// How full memory is, and which program holds the most, asked only when it matters. True
    /// when the problem list changed.
    pub fn observe_memory(
        &mut self,
        at: Timestamp,
        load_percent: i32,
        biggest_program: impl FnOnce() -> String,
    ) -> bool {
        if load_percent >= Self::MEMORY_HIGH_PERCENT {
            self.memory_streak += 1;
            if self.memory_streak < Self::STREAK || self.find_open(problem_kinds::MEMORY_HIGH).is_some() {
                return false;
            }
            return self.open(
                problem_kinds::MEMORY_HIGH,
                at,
                vec![load_percent.to_string(), biggest_program()],
                |_| false,
            );
        }
        self.memory_streak = 0;
        load_percent < Self::MEMORY_CLEAR_PERCENT && self.close(problem_kinds::MEMORY_HIGH, at)
    }
}

#[cfg(test)]
mod tests;
