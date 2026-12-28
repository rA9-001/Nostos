//! How long the PC takes to be ready after sign-in: from the sign-in Windows records until the
//! processor has been mostly idle for a few seconds. That stretch is what the programs that start
//! with Windows cost, and nothing else measures it without administrator rights.
//!
//! Runs once, when the watcher itself was started at sign-in, on a thread of its own at low
//! priority that ends with it, reading two numbers a second. Written to the health history
//! beside the log.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use nostos_checks::system_check::health_history::HealthHistory;
use nostos_checks::system_check::startup_trend::PLAUSIBLE_SECONDS;
use nostos_core::Timestamp;
use nostos_machine::services::boot_times::{self, BootKind};
use nostos_net::watch::watch_probe;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

/// Busy below this share of the processor counts as settled.
const QUIET_SHARE: f64 = 0.15;

/// Seconds in a row it must stay settled.
const QUIET_SECONDS: u32 = 5;

const SECOND: Duration = Duration::from_secs(1);

/// Started this long after sign-in, the watcher was started by hand, not by sign-in.
const AT_SIGN_IN: Duration = Duration::from_secs(3 * 60);

pub fn start(history: PathBuf) {
    // A start not measured is a gap in the chart, nothing more.
    let _ = thread::Builder::new().spawn(move || {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        measure(&history);
    });
}

fn measure(history: &Path) -> Option<()> {
    let timeline = boot_times::read(1);
    let boot = timeline.last()?;
    let sign_in = boot.sign_in_utc?;
    if boot.kind == BootKind::Resume || Timestamp::now().since(sign_in) > AT_SIGN_IN {
        return None;
    }

    let settled = settled_after(sign_in)?;
    let mut sample = boot_times::samples(&timeline, Some(boot_times::startup_programs())).into_iter().next()?;
    sample.ready_seconds = Some(settled.since(sign_in).as_secs_f64());
    HealthHistory::update(history, |h| h.with_boots([sample]));
    Some(())
}

/// When the quiet stretch began, or `None` if it never came within the plausible time.
fn settled_after(sign_in: Timestamp) -> Option<Timestamp> {
    let mut settling = Settling::new(watch_probe::processor_times());
    while Timestamp::now().since(sign_in).as_secs_f64() < PLAUSIBLE_SECONDS {
        thread::sleep(SECOND);
        if let Some(since) = settling.settled(watch_probe::processor_times(), Timestamp::now()) {
            return Some(since);
        }
    }
    None
}

/// Finds the first quiet stretch in a row of readings, one a second.
struct Settling {
    /// Idle and total processor time at the last reading.
    last: (u64, u64),
    quiet: u32,
    since: Timestamp,
}

impl Settling {
    fn new(first: (u64, u64)) -> Self {
        Self { last: first, quiet: 0, since: Timestamp::default() }
    }

    fn settled(&mut self, times: (u64, u64), now: Timestamp) -> Option<Timestamp> {
        let (idle, spent) = (times.0.saturating_sub(self.last.0), times.1.saturating_sub(self.last.1));
        self.last = times;
        let busy = if spent == 0 { 0.0 } else { 1.0 - idle as f64 / spent as f64 };
        if busy >= QUIET_SHARE {
            self.quiet = 0;
            return None;
        }
        if self.quiet == 0 {
            self.since = now - SECOND;
        }
        self.quiet += 1;
        (self.quiet >= QUIET_SECONDS).then_some(self.since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The second at which a row of readings, each the share the processor was busy, counts as
    /// settled, and since when.
    fn settles(busy: &[f64]) -> Option<(usize, i64)> {
        let start = Timestamp::from_unix_seconds(1_000);
        let mut times = (0, 0);
        let mut settling = Settling::new(times);
        busy.iter().enumerate().find_map(|(i, share)| {
            times = (times.0 + (1000.0 * (1.0 - share)) as u64, times.1 + 1000);
            let now = start + SECOND * (i as u32 + 1);
            Some((i + 1, settling.settled(times, now)?.unix_seconds() - 1_000))
        })
    }

    #[test]
    fn ready_is_the_start_of_the_first_quiet_stretch() {
        assert_eq!(settles(&[0.9, 0.8, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1]), Some((7, 2)));
        assert_eq!(settles(&[0.0; 5]), Some((5, 0)));
    }

    #[test]
    fn a_burst_starts_the_count_again() {
        assert_eq!(settles(&[0.1, 0.1, 0.1, 0.1, 0.5, 0.1, 0.1, 0.1, 0.1]), None);
        assert_eq!(settles(&[0.1, 0.1, 0.1, 0.1, 0.15, 0.1, 0.1, 0.1, 0.1, 0.1]), Some((10, 5)));
    }

    #[test]
    fn readings_that_stand_still_or_go_back_do_no_harm() {
        let mut settling = Settling::new((500, 900));
        let now = Timestamp::from_unix_seconds(1_000);
        assert_eq!(settling.settled((500, 900), now), None);
        assert_eq!(settling.settled((0, 0), now), None);
    }
}
