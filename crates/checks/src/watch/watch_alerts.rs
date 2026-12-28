//! When the watcher interrupts somebody, and with what.
//!
//! An alert has to be worth it: only problems that are still there after a while and after the
//! watcher's own fixes, and only those the user can do something about. Everything else is
//! listed on the Watcher tab.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use nostos_core::Timestamp;
use nostos_core::localization::{Language, code_of, format, get};

use super::problems::{Problem, problem_kinds::*};
use super::watch_fixes::WatchFix;
use crate::number::tenths;

/// How serious an alert is, which decides its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertTone {
    /// Something is broken now and needs the user: the internet is down.
    Problem,
    /// Not broken, but it will hurt if left: a slow line, a drive filling up.
    Warning,
    /// Nothing wrong: the example on the Watcher tab.
    Info,
}

/// One alert, worded and ready to show.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchAlert {
    pub kind: String,
    pub title: String,
    pub text: String,
    pub tone: AlertTone,
    /// A glyph from Windows' icon font (Segoe Fluent Icons / Segoe MDL2 Assets).
    pub icon: char,
}

/// What the watcher has already said, so nothing is said twice: each problem once, and each kind
/// no more often than its rule allows.
#[derive(Default)]
pub struct AlertMemory {
    said: HashSet<(String, Timestamp)>,
    last_of_kind: HashMap<String, Timestamp>,
}

/// What a click on an alert starts Nostos with, when it is not open: the Watcher tab.
pub const OPEN_ARGUMENT: &str = "--open-watcher";

/// Below this much free space, a full drive is worth an alert. The tab already warns at 20 GB.
const DISK_ALERT_GB: f64 = 10.0;

/// Space the weekly checkup must find before it interrupts anyone.
const CHECKUP_ALERT_GB: f64 = 20.0;

/// The small line above every alert's title.
pub fn caption() -> &'static str {
    get("alert.caption")
}

/// The line at the bottom of every alert.
pub fn action() -> &'static str {
    get("alert.action")
}

/// For a problem worth an alert: how long it must have lasted, and how long before the same kind
/// may alert again.
fn rule(p: &Problem) -> Option<(Duration, Duration)> {
    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(86_400);
    let figure = |index: usize| p.arg(index).parse::<f64>().ok();
    match p.kind.as_str() {
        // Down, at a layer the user can act on. "adapter" is a cable out or Wi-Fi off: they know.
        NET_OUTAGE if matches!(p.arg(0), "address" | "router" | "internet") => Some((2 * MINUTE, HOUR)),
        NET_DNS => Some((3 * MINUTE, HOUR)),
        // A bad line, for long enough that it is not a passing moment.
        NET_LOSS | NET_LAG => Some((15 * MINUTE, DAY)),
        DISK_LOW if figure(1).is_some_and(|free| free < DISK_ALERT_GB) => Some((Duration::ZERO, DAY)),
        // A drive reporting new damage: the one warning that saves files when it is heard early.
        DRIVE_WORSE => Some((Duration::ZERO, DAY)),
        // A lot to clean up: worth saying once a week, never more.
        SPACE_FOUND if figure(0).is_some_and(|gb| gb >= CHECKUP_ALERT_GB) => Some((Duration::ZERO, 7 * DAY)),
        // Memory filling up during a game is normal, and passes. The tab lists it.
        _ => None,
    }
}

/// The alerts due now: open problems that have lasted long enough, were not fixed, have not been
/// announced, and whose kind is not in its quiet period. Marks them as said.
pub fn due(problems: &[Problem], fixes: &[WatchFix], now_utc: Timestamp, memory: &mut AlertMemory) -> Vec<WatchAlert> {
    let mut due = Vec::new();
    for p in problems.iter().filter(|p| p.is_open()) {
        let Some((lasted, quiet)) = rule(p) else { continue };
        let key = (p.kind.clone(), p.start_utc);
        if now_utc < p.start_utc + lasted
            || memory.said.contains(&key)
            || memory.last_of_kind.get(&p.kind).is_some_and(|&last| now_utc < last + quiet)
        {
            continue;
        }
        memory.said.insert(key);
        memory.last_of_kind.insert(p.kind.clone(), now_utc);
        due.push(for_problem(p, fixes.iter().filter(|f| f.problem == p.kind && f.utc >= p.start_utc)));
    }
    due
}

/// The alert for one problem, in the current language: what is wrong, and what to do.
fn for_problem<'a>(p: &Problem, tried: impl Iterator<Item = &'a WatchFix>) -> WatchAlert {
    let kind = p.kind.as_str();
    let key = match kind {
        NET_OUTAGE => format!("alert.{kind}.{}", p.arg(0)),
        DRIVE_WORSE => format!("alert.{kind}.{}", p.arg(1)),
        _ => format!("alert.{kind}"),
    };
    let title = match kind {
        DISK_LOW | DRIVE_WORSE | SPACE_FOUND => format(&key, &[p.arg(0).into()]),
        _ => get(&key).to_string(),
    };

    let text = format!("{key}.text");
    let mut text = match kind {
        DISK_LOW => {
            let free = p.arg(1).parse().map_or_else(|_| p.arg(1).to_string(), tenths);
            format(&text, &[free.into()])
        }
        NET_LOSS => format(&text, &[p.arg(0).into()]),
        NET_LAG => format(&text, &[p.arg(0).into(), p.arg(1).into()]),
        DRIVE_WORSE => format(&text, &[p.arg(2).into()]),
        _ => get(&text).to_string(),
    };

    let mut steps: Vec<String> = Vec::new();
    for fix in tried {
        let step = get(&format!("problem.step.{}", fix.step)).to_string();
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    if !steps.is_empty() {
        text = format!("{text} {}", format("alert.tried", &[steps.join(", ").into()]));
    }

    let broken =
        matches!(kind, NET_OUTAGE | NET_DNS) || (kind == DRIVE_WORSE && matches!(p.arg(1), "failing" | "damage"));
    let icon = match kind {
        NET_OUTAGE if p.arg(1).to_ascii_lowercase().contains("wi") => '\u{E701}',
        NET_OUTAGE => '\u{E839}',
        NET_DNS => '\u{E774}',
        DISK_LOW | DRIVE_WORSE | SPACE_FOUND => '\u{EDA2}',
        _ => '\u{E7BA}',
    };
    WatchAlert {
        kind: p.kind.clone(),
        title,
        text,
        tone: if broken { AlertTone::Problem } else { AlertTone::Warning },
        icon,
    }
}

/// The example on the Watcher tab.
pub fn example() -> WatchAlert {
    WatchAlert {
        kind: "example".to_string(),
        title: get("alert.test.title").to_string(),
        text: get("alert.test.text").to_string(),
        tone: AlertTone::Info,
        icon: '\u{E7E7}',
    }
}

/// The language a code names ("en", "de"), or `None` for one this build does not have.
pub fn language_of(code: Option<&str>) -> Option<Language> {
    Language::ALL.into_iter().find(|&l| Some(code_of(l)) == code)
}

#[cfg(test)]
mod tests;
