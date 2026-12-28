//! The background watcher: a small program with no window that runs from sign-in and writes down
//! what goes wrong, for the app to show the next time it is opened.
//!
//! It looks once a minute (every five on battery), and soon after Windows reports that the
//! network changed. Between looks it waits, and uses no processor time.
//!
//! When it sees a problem it tries the fixes the user allowed on the Watcher tab (quick ones by
//! default, see `fix_plan`), and, if the user turned them on, says so in an alert. Both choices
//! are read from a small file beside its log on every look.

#![windows_subsystem = "windows"]

mod checkup;
mod fixer;
mod quiet;
mod startup_meter;

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use nostos_checks::date::DateOnly;
use nostos_checks::system_check::health_history::{DriveSample, HealthHistory};
use nostos_checks::watch::problems::{NetSample, WatchLog, WatchNow, WatchRules};
use nostos_checks::watch::watch_alerts::{self, AlertMemory, WatchAlert};
use nostos_checks::watch::watch_fixes::{WatchDay, WatchSettings};
use nostos_core::{Timestamp, localization};
use nostos_machine::system_check::{battery_probe, drive_health_probe};
use nostos_net::watch::watch_probe;
use nostos_sys::Handle;
use nostos_system::notifications::{notification_state, popup_alert};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{PCWSTR, w};

use fixer::Fixer;

const MINUTE: Duration = Duration::from_secs(60);
const INTERVAL: Duration = MINUTE;
const BATTERY_INTERVAL: Duration = Duration::from_secs(5 * 60);
const DISK_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// How often each drive's own health report is read: a handful of reads that change nothing.
const HEALTH_INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// At sign-in the network is often still coming up; the first look waits for it.
const FIRST_WAIT: Duration = Duration::from_secs(90);

/// A failure counts only when it is still there this much later.
const SECOND_LOOK: Duration = Duration::from_secs(10);

/// The watcher's log, in the folder it shares with the app.
const LOG_NAME: &str = "watch.json";

fn main() {
    // One watcher per account. A second start, from the app or from sign-in, leaves quietly.
    let Some(_only) = first_of(w!(r"Local\NostosWatch")) else { return };

    // The app installs this into a "watch" folder beside the log, so the log is one folder up
    // from here, whether the app is installed or portable.
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(folder) = exe.parent().and_then(Path::parent) else { return };
    let Ok(waiter) = quiet::Waiter::new() else { return };

    nostos_sys::time::init();
    quiet::no_hurry();
    // How long this start took to settle, when the watcher was started by signing in.
    startup_meter::start(folder.join(HealthHistory::FILE_NAME));

    let mut watcher = Watcher::new(folder, Timestamp::now());
    watcher.save(Timestamp::now());
    quiet::give_memory_back();
    waiter.wait(FIRST_WAIT);
    loop {
        let interval = if watch_probe::on_battery() { BATTERY_INTERVAL } else { INTERVAL };
        if waiter.wait(interval) {
            waiter.settle();
        }
        watcher.look(interval);
        quiet::give_memory_back();
    }
}

/// Holds the name for as long as the program runs, or `None` when another one does.
fn first_of(name: PCWSTR) -> Option<Handle> {
    let mutex = Handle(unsafe { CreateMutexW(None, false, name) }.ok()?);
    (unsafe { GetLastError() } != ERROR_ALREADY_EXISTS).then_some(mutex)
}

struct Watcher {
    folder: PathBuf,
    rules: WatchRules,
    /// What is on disk, but for the problems, which are the rules' own.
    log: WatchLog,
    fixer: Fixer,
    said: AlertMemory,
    started: Timestamp,
    last_look: Timestamp,
    last_disk: Option<Timestamp>,
    last_health: Option<Timestamp>,
    /// The drive Windows is on, its free and its total GB.
    drive: (String, f64, f64),
}

impl Watcher {
    fn new(folder: &Path, now: Timestamp) -> Self {
        let mut log = WatchLog::read(&folder.join(LOG_NAME));
        // The figures of the last run are not this one's.
        log.now = None;
        Self {
            folder: folder.to_owned(),
            rules: WatchRules::new(std::mem::take(&mut log.problems), now),
            log,
            fixer: Fixer::default(),
            said: AlertMemory::default(),
            started: now,
            last_look: now,
            last_disk: None,
            last_health: None,
            drive: Default::default(),
        }
    }

    /// Rewritten on every look, so the Watcher tab's figures are at most a minute old. A few
    /// kilobytes, through a temporary file.
    fn save(&mut self, now: Timestamp) {
        let log = WatchLog {
            last_sample_utc: Some(now),
            problems: self.rules.problems().to_vec(),
            ..std::mem::take(&mut self.log)
        };
        self.log = log.trimmed(now);
        self.log.write(&self.folder.join(LOG_NAME));
    }

    fn look(&mut self, interval: Duration) {
        let now = Timestamp::now();
        if self.was_asleep(now, interval) {
            return;
        }

        let mut sample = watch_probe::network(now);
        if sample.down.is_some() {
            thread::sleep(SECOND_LOOK);
            sample = watch_probe::network(now);
        }
        self.rules.observe(&sample);
        let memory = watch_probe::memory_load();
        self.rules.observe_memory(now, memory, watch_probe::biggest_program);

        if is_due(&mut self.last_disk, DISK_INTERVAL, now) {
            self.drive = watch_probe::system_drive();
            let (drive, free, total) = &self.drive;
            self.rules.observe_disk(now, drive, *free, *total);
        }
        if is_due(&mut self.last_health, HEALTH_INTERVAL, now) {
            self.read_health(now);
        }

        let settings = WatchSettings::read(&self.folder.join(WatchSettings::FILE_NAME));
        if now >= self.started + checkup::AFTER_START && is_due(&mut self.log.last_checkup_utc, checkup::INTERVAL, now)
        {
            let cleaned = quiet::in_background(|| checkup::run(&mut self.rules, settings.clean_weekly, now));
            self.log.fixes.extend(cleaned);
        }
        let fixes = self.fixer.run(self.rules.problems(), settings.fixes, settings.switch_dns, now);
        self.log.fixes.extend(fixes);

        // Not during a full-screen game or while the PC is locked: nothing is marked as said, so
        // the alert comes at the first look afterwards, if the problem is still there.
        if settings.alerts && notification_state::accepts_now() {
            if let Some(language) = watch_alerts::language_of(settings.language.as_deref()) {
                localization::set_language(language);
            }
            show(
                watch_alerts::due(self.rules.problems(), &self.log.fixes, now, &mut self.said),
                settings.app_path.map(PathBuf::from),
            );
        }

        self.note(&sample, memory, now);
        self.save(now);
    }

    /// Waking from sleep: the clock jumped and the network is reconnecting. Not an outage, so
    /// that look is skipped.
    fn was_asleep(&mut self, now: Timestamp, interval: Duration) -> bool {
        let since = now.since(std::mem::replace(&mut self.last_look, now));
        since > interval * 3 + Duration::from_secs(30)
    }

    /// The figures for the Watcher tab, and the day's count.
    fn note(&mut self, sample: &NetSample, memory_percent: i32, now: Timestamp) {
        let ping_ms = sample.median_ms.filter(|_| sample.down.is_none());
        self.log.days = WatchDay::record(std::mem::take(&mut self.log.days), now.local().into(), ping_ms);

        let mut pings = self.log.now.take().map(|n| n.pings).unwrap_or_default();
        if pings.len() >= WatchNow::HISTORY {
            pings.remove(0);
        }
        pings.push(ping_ms);
        let (drive, free_gb, total_gb) = self.drive.clone();
        self.log.now = Some(WatchNow {
            utc: now,
            down: sample.down.map(|layer| layer.name().into()),
            ping_ms,
            normal_ms: self.rules.normal_ms(),
            loss_percent: self.rules.loss_percent(),
            memory_percent,
            drive,
            free_gb,
            total_gb,
            pings,
        });
    }

    /// Each drive's and battery's report, kept in the history; a drive whose report got worse
    /// since its last kept reading opens a problem, which may become an alert.
    fn read_health(&mut self, now: Timestamp) {
        let drives = drive_health_probe::read();
        let batteries = battery_probe::read();
        let day: DateOnly = now.local().into();
        let path = self.folder.join(HealthHistory::FILE_NAME);

        let mut kept = HealthHistory::read(&path).drives;
        let readings: Vec<_> = drives
            .iter()
            .filter(|d| d.readable)
            .map(|d| DriveSample::of(d, day))
            .filter_map(|s| Some((kept.remove(kept.iter().rposition(|k| k.drive == s.drive)?), s)))
            .collect();
        self.rules.observe_drives(now, &readings);

        HealthHistory::update(&path, |h| h.with_drives(day, &drives).with_batteries(day, &batteries));
    }
}

/// Whether something done every `interval` is to be done now, which is then noted.
fn is_due(last: &mut Option<Timestamp>, interval: Duration, now: Timestamp) -> bool {
    let due = last.is_none_or(|last| now >= last + interval);
    if due {
        *last = Some(now);
    }
    due
}

/// One after another, on a thread of their own, since each stays on screen for a few seconds. A
/// click opens Nostos on the Watcher tab, or brings it forward when it is open.
fn show(due: Vec<WatchAlert>, app: Option<PathBuf>) {
    if due.is_empty() {
        return;
    }
    let (caption, action) = (watch_alerts::caption(), watch_alerts::action());
    // Without a thread there is no alert, but the problem is still in the log.
    let _ = thread::Builder::new().spawn(move || {
        if due.iter().any(|alert| popup_alert::show(alert, caption, action)) {
            popup_alert::open_app(app.as_deref(), watch_alerts::OPEN_ARGUMENT);
        }
    });
}

#[cfg(test)]
mod tests {
    use nostos_checks::watch::problems::{NetLayer, Problem, problem_kinds::*};
    use nostos_checks::watch::watch_fixes::WatchFix;

    use super::*;

    struct TestFolder(PathBuf);

    fn test_folder(name: &str) -> TestFolder {
        let path = std::env::temp_dir().join("nostos-tests").join(format!("watch {name} {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TestFolder(path)
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(minutes: u32) -> Timestamp {
        Timestamp::from_unix_seconds(1_800_000_000) + MINUTE * minutes
    }

    fn answered(ms: f64) -> NetSample {
        NetSample { sent: 3, received: 3, median_ms: Some(ms), ..Default::default() }
    }

    #[test]
    fn a_start_goes_on_from_the_log_and_closes_what_was_open() {
        let folder = test_folder("start");
        let path = folder.0.join(LOG_NAME);
        let outage = |from| Problem::new(NET_OUTAGE, from, None, ["router", "Ethernet"]);
        let before = WatchLog {
            last_sample_utc: Some(at(5)),
            problems: vec![outage(at(4)), Problem::new(DRIVE_WORSE, at(3), None, ["Disk", "damage", "2"])],
            now: Some(WatchNow { pings: vec![Some(9.0)], ..Default::default() }),
            fixes: vec![WatchFix { utc: at(4), problem: NET_OUTAGE.into(), ..Default::default() }],
            last_checkup_utc: Some(at(1)),
            ..Default::default()
        };
        assert!(before.write(&path));

        Watcher::new(&folder.0, at(60)).save(at(60));
        let log = WatchLog::read(&path);
        assert_eq!(log.last_sample_utc, Some(at(60)));
        assert_eq!(log.problems[0].end_utc, Some(at(60)));
        assert!(log.problems[1].is_open());
        assert_eq!((log.now, log.fixes, log.last_checkup_utc), (None, before.fixes, Some(at(1))));
    }

    #[test]
    fn the_figures_of_a_look_reach_the_file() {
        let folder = test_folder("figures");
        let mut watcher = Watcher::new(&folder.0, at(0));
        watcher.drive = ("C:".into(), 100.0, 500.0);
        for minute in 0..70 {
            watcher.note(&answered(f64::from(minute)), 40, at(minute));
        }
        let down = NetSample { down: Some(NetLayer::Router), sent: 3, ..Default::default() };
        watcher.note(&down, 41, at(70));
        watcher.save(at(70));

        let now = WatchLog::read(&folder.0.join(LOG_NAME)).now.unwrap();
        assert_eq!((now.utc, now.down.as_deref(), now.ping_ms), (at(70), Some("router"), None));
        assert_eq!((now.memory_percent, now.drive.as_str(), now.free_gb, now.total_gb), (41, "C:", 100.0, 500.0));
        assert_eq!((now.pings.len(), now.pings[0], now.pings[59]), (WatchNow::HISTORY, Some(11.0), None));
        let day = watcher.log.days.iter().fold((0, 0), |sum, d| (sum.0 + d.looks, sum.1 + d.answered));
        assert_eq!(day, (71, 70));
    }

    #[test]
    fn a_look_right_after_sleep_is_skipped_and_the_next_is_not() {
        let folder = test_folder("sleep");
        let mut watcher = Watcher::new(&folder.0, at(0));
        assert!(!watcher.was_asleep(at(3), INTERVAL));
        assert!(watcher.was_asleep(at(7), INTERVAL));
        assert!(!watcher.was_asleep(at(8), INTERVAL));
        assert!(!watcher.was_asleep(at(8 + 15), BATTERY_INTERVAL));
        // A clock set back is no sleep.
        assert!(!watcher.was_asleep(at(1), INTERVAL));
    }

    #[test]
    fn something_due_is_done_once_an_interval() {
        let mut last = None;
        assert!(is_due(&mut last, DISK_INTERVAL, at(0)));
        assert!(!is_due(&mut last, DISK_INTERVAL, at(14)));
        assert!(is_due(&mut last, DISK_INTERVAL, at(15)));
        assert_eq!(last, Some(at(15)));
    }

    #[test]
    fn the_second_watcher_is_told() {
        let name = nostos_sys::wide(format!(r"Local\NostosTests.{}", std::process::id()));
        let name = PCWSTR(name.as_ptr());
        let first = first_of(name);
        assert!(first.is_some() && first_of(name).is_none());
        drop(first);
        assert!(first_of(name).is_some());
    }
}
