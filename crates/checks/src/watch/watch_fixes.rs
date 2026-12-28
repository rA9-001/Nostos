//! What the watcher may fix on its own, and what the user chose for it.

use std::path::Path;
use std::time::Duration;

use nostos_core::Timestamp;
use nostos_core::time::zulu;
use serde::{Deserialize, Serialize};

use super::problems::{Problem, keep_last, problem_kinds};
use crate::date::DateOnly;
use crate::file;

/// How far the watcher may go on its own when it sees a problem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FixLevel {
    /// It only writes problems down.
    Off,
    /// Quick fixes that change nothing lasting: clearing the DNS cache, asking the router for a
    /// new address, emptying the temp folder.
    #[default]
    Quick,
    /// The quick fixes, then deeper ones when they did not help: restarting the network card,
    /// switching to the fastest public DNS server (a tweak, which History can undo), clearing
    /// shader and game launcher caches. Only when the user allows it.
    Deeper,
}

/// What the user chose for the watcher on its tab. Written by the app, read by the watcher on
/// every look, so a change takes effect within a minute and without restarting anything.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchSettings {
    /// A Windows notification when something goes wrong. Off unless the user turns it on.
    pub alerts: bool,
    /// How far it may go on its own.
    pub fixes: FixLevel,
    /// The app's language code ("en", "de"), for the notifications' wording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Whether the deeper fixes may switch to a public DNS server. Some people keep the one their
    /// router, school or employer sets on purpose, so it can be left out on its own.
    pub switch_dns: bool,
    /// Where Nostos.exe is, so a click on an alert can open it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
    /// The weekly checkup also empties caches and temporary files. Off unless the user turns it on.
    pub clean_weekly: bool,
}

impl Default for WatchSettings {
    fn default() -> Self {
        Self {
            alerts: false,
            fixes: FixLevel::Quick,
            language: None,
            switch_dns: true,
            app_path: None,
            clean_weekly: false,
        }
    }
}

impl WatchSettings {
    pub const FILE_NAME: &str = "watch-settings.json";

    /// The defaults when the file is missing, torn or unreadable.
    pub fn read(path: &Path) -> Self {
        file::read(path)
    }

    pub fn write(&self, path: &Path) -> bool {
        file::write(path, self, true)
    }
}

/// Something the watcher did about a problem on its own, and whether it helped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchFix {
    #[serde(with = "zulu")]
    pub utc: Timestamp,
    /// The problem's kind.
    pub problem: String,
    /// See [`fix_steps`].
    pub step: String,
    /// The step itself worked.
    pub ok: bool,
    /// The problem was gone afterwards.
    pub helped: bool,
    /// For the cleaning steps: how much room it made.
    pub freed_gb: f64,
    /// The step needs the background service, which did not answer.
    pub needs_service: bool,
}

/// One day of the watcher's looks at the connection, for the weekly summary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchDay {
    /// The local date.
    pub date: DateOnly,
    /// How many looks it took.
    pub looks: i32,
    /// Of those, how many the internet answered.
    pub answered: i32,
    /// The answers' median times, added up, for the day's average.
    pub ping_sum_ms: f64,
}

/// The fixes the watcher knows. The network ones are the same steps as Fix my connection.
pub mod fix_steps {
    pub const FLUSH_DNS: &str = "FlushDns";
    pub const RENEW_ADDRESS: &str = "RenewAddress";
    pub const RESTART_ADAPTER: &str = "RestartAdapter";
    pub const SWITCH_DNS: &str = "SwitchDns";
    pub const CLEAN_TEMP: &str = "CleanTemp";
    pub const CLEAN_CACHES: &str = "CleanCaches";

    /// Beyond the quick fixes: each interrupts something, costs something, or changes a setting.
    pub fn is_deeper(step: &str) -> bool {
        matches!(step, RESTART_ADAPTER | SWITCH_DNS | CLEAN_CACHES)
    }

    /// The steps that need administrator rights, and so the background service.
    pub fn needs_service(step: &str) -> bool {
        matches!(step, RENEW_ADDRESS | RESTART_ADAPTER | SWITCH_DNS)
    }

    pub fn is_cleaning(step: &str) -> bool {
        matches!(step, CLEAN_TEMP | CLEAN_CACHES)
    }
}

/// Which fixes the watcher tries for a problem, mildest first. It stops at the first that helps;
/// whatever is left is for the user, and the problem's row says what.
///
/// Nothing is tried for what a PC cannot fix by itself (a cable, the provider's line), or what
/// only the user can decide (which program to close when memory is full, a slow connection).
pub mod fix_plan {
    use super::*;
    use fix_steps::*;

    pub fn for_problem(problem: &Problem, level: FixLevel, switch_dns: bool) -> Vec<&'static str> {
        if level == FixLevel::Off || !problem.is_open() {
            return Vec::new();
        }
        let steps: &[_] = match (problem.kind.as_str(), problem.arg(0)) {
            (problem_kinds::NET_DNS, _) => &[FLUSH_DNS, SWITCH_DNS],
            (problem_kinds::NET_OUTAGE, "address") => &[RENEW_ADDRESS, RESTART_ADAPTER],
            (problem_kinds::NET_OUTAGE, "router") => &[RESTART_ADAPTER],
            (problem_kinds::DISK_LOW, _) => &[CLEAN_TEMP, CLEAN_CACHES],
            _ => &[],
        };
        let allowed = |s: &&str| (level == FixLevel::Deeper || !is_deeper(s)) && (switch_dns || *s != SWITCH_DNS);
        steps.iter().copied().filter(allowed).collect()
    }

    /// How long a network problem must last before anything is tried. Most dropouts fix
    /// themselves within a minute, and acting on one that would have gone by itself only gets in
    /// the way.
    const NETWORK_PATIENCE: Duration = Duration::from_secs(60);

    /// Whether the problem has lasted long enough to try fixing it.
    pub fn ready(problem: &Problem, now_utc: Timestamp) -> bool {
        !problem_kinds::is_network(&problem.kind) || now_utc >= problem.start_utc + NETWORK_PATIENCE
    }

    /// The adapter the problem was seen on, for the network steps.
    pub fn adapter(problem: &Problem) -> Option<&str> {
        match problem.kind.as_str() {
            problem_kinds::NET_OUTAGE => Some(problem.arg(1)),
            problem_kinds::NET_DNS => Some(problem.arg(0)),
            _ => None,
        }
    }
}

impl WatchDay {
    /// How many days are kept: two weeks to compare, and some to spare.
    const KEEP: usize = 21;

    pub fn average_ping_ms(&self) -> Option<f64> {
        (self.answered != 0).then(|| self.ping_sum_ms / f64::from(self.answered))
    }

    /// The days with one more look added to `today`.
    pub fn record(mut days: Vec<WatchDay>, today: DateOnly, ping_ms: Option<f64>) -> Vec<WatchDay> {
        let at = days.iter().position(|d| d.date == today).unwrap_or_else(|| {
            days.push(WatchDay { date: today, ..Default::default() });
            days.len() - 1
        });
        let day = &mut days[at];
        day.looks += 1;
        day.answered += i32::from(ping_ms.is_some());
        day.ping_sum_ms += ping_ms.unwrap_or(0.0);
        days.sort_by_key(|d| d.date);
        keep_last(&mut days, Self::KEEP);
        days
    }
}

#[cfg(test)]
mod tests {
    use super::fix_steps::*;
    use super::problem_kinds::*;
    use super::*;
    use crate::test::*;

    fn now() -> Timestamp {
        at("2026-12-17T12:00:00Z")
    }

    fn open(kind: &str, args: &[&str]) -> Problem {
        Problem::new(kind, now() - 5 * MINUTE, None, args.iter().copied())
    }

    #[test]
    fn quick_fixes_change_nothing_lasting_and_deeper_ones_only_come_when_allowed() {
        for (problem, quick, deeper, adapter) in [
            (open(NET_DNS, &["Ethernet"]), &[FLUSH_DNS][..], &[FLUSH_DNS, SWITCH_DNS][..], Some("Ethernet")),
            (
                open(NET_OUTAGE, &["address", "Wi-Fi"]),
                &[RENEW_ADDRESS],
                &[RENEW_ADDRESS, RESTART_ADAPTER],
                Some("Wi-Fi"),
            ),
            (open(NET_OUTAGE, &["router", "Wi-Fi"]), &[], &[RESTART_ADAPTER], Some("Wi-Fi")),
            (open(DISK_LOW, &["C:", "12"]), &[CLEAN_TEMP], &[CLEAN_TEMP, CLEAN_CACHES], None),
            // What a PC cannot fix, and what only the user can decide.
            (open(NET_OUTAGE, &["adapter", "Ethernet"]), &[], &[], Some("Ethernet")),
            (open(NET_OUTAGE, &["internet", "Ethernet"]), &[], &[], Some("Ethernet")),
            (open(MEMORY_HIGH, &["95", "game.exe"]), &[], &[], None),
            (open(NET_LAG, &["95"]), &[], &[], None),
            (open(NET_LOSS, &["95"]), &[], &[], None),
            (open(APP_CRASH, &["game.exe"]), &[], &[], None),
        ] {
            assert_eq!(fix_plan::for_problem(&problem, FixLevel::Quick, true), quick);
            assert_eq!(fix_plan::for_problem(&problem, FixLevel::Deeper, true), deeper);
            assert!(fix_plan::for_problem(&problem, FixLevel::Off, true).is_empty());
            assert_eq!(fix_plan::adapter(&problem), adapter);
            // One that is over is not fixed.
            let over = Problem { end_utc: Some(now()), ..problem };
            assert!(fix_plan::for_problem(&over, FixLevel::Deeper, true).is_empty());
        }
    }

    #[test]
    fn switching_dns_can_be_left_out_of_the_deeper_fixes_on_its_own() {
        let steps = |p| fix_plan::for_problem(&p, FixLevel::Deeper, false);
        assert_eq!(steps(open(NET_DNS, &["Ethernet"])), [FLUSH_DNS]);
        assert_eq!(steps(open(NET_OUTAGE, &["address", "Wi-Fi"])), [RENEW_ADDRESS, RESTART_ADAPTER]);
    }

    #[test]
    fn every_step_that_needs_rights_goes_to_the_service_and_the_rest_need_none() {
        let needing =
            [FLUSH_DNS, RENEW_ADDRESS, RESTART_ADAPTER, SWITCH_DNS, CLEAN_TEMP, CLEAN_CACHES].map(needs_service);
        assert_eq!(needing, [false, true, true, true, false, false]);
    }

    #[test]
    fn a_network_problem_is_left_a_minute_to_clear_by_itself_before_anything_is_tried() {
        let dns = Problem::new(NET_DNS, now(), None, ["Ethernet"]);
        assert!(!fix_plan::ready(&dns, now() + MINUTE / 2));
        assert!(fix_plan::ready(&dns, now() + MINUTE));
        assert!(fix_plan::ready(&Problem::new(DISK_LOW, now(), None, ["C:", "12"]), now()));
    }

    #[test]
    fn settings_default_to_quick_fixes_and_no_alerts_and_survive_a_round_trip() {
        let default = WatchSettings::default();
        assert_eq!(
            (default.alerts, default.fixes, default.switch_dns, default.clean_weekly),
            (false, FixLevel::Quick, true, false)
        );

        let dir = TempDir::new();
        let path = dir.file(WatchSettings::FILE_NAME);
        assert_eq!(WatchSettings::read(&path), default);
        let chosen = WatchSettings {
            alerts: true,
            fixes: FixLevel::Deeper,
            language: Some("de".into()),
            switch_dns: false,
            ..default.clone()
        };
        assert!(chosen.write(&path));
        assert_eq!(WatchSettings::read(&path), chosen);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""fixes": "Deeper""#) && !text.contains("appPath"), "{text}");

        for (text, expected) in [
            // From a version that did not have every setting yet.
            (
                r#"{ "alerts": true, "fixes": "Off" }"#,
                WatchSettings { alerts: true, fixes: FixLevel::Off, ..default.clone() },
            ),
            ("{ not json", default),
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(WatchSettings::read(&path), expected);
        }
    }

    #[test]
    fn each_day_adds_its_looks_and_old_days_are_dropped() {
        let today = DateOnly::new(2026, 12, 17);
        let mut days =
            [Some(20.0), Some(30.0), None].into_iter().fold(vec![], |days, ms| WatchDay::record(days, today, ms));
        assert_eq!(days, [WatchDay { date: today, looks: 3, answered: 2, ping_sum_ms: 50.0 }]);
        assert_eq!(days[0].average_ping_ms(), Some(25.0));

        for i in 1..=30 {
            days = WatchDay::record(days, today.add_days(i), Some(10.0));
        }
        assert_eq!((days.len(), days[20].date), (21, today.add_days(30)));
    }
}
