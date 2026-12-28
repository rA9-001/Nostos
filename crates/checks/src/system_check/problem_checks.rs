//! The rules behind the Watcher tab's list: each thing that went wrong becomes a row, newest
//! first, with what it means and the one action that helps.
//!
//! Two sources feed it: the watcher, for what Windows keeps no record of, and Windows' own event
//! log for what it does record.

use std::cmp::Reverse;
use std::time::Duration;

use nostos_core::Timestamp;
use nostos_core::localization::Arg;

use super::system_checks::{CheckAction, CheckActionKind, CheckResult, CheckStatus, args};
use super::system_facts::SystemFacts;
use crate::date::DateOnly;
use crate::number::tenths;
use crate::watch::crash_causes;
use crate::watch::problems::{NetLayer, Problem, WatchNow, problem_kinds::*};
use crate::watch::watch_fixes::{WatchDay, WatchFix, fix_steps};

/// Whether the background watcher is looking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WatchStatus {
    /// Installed: running, and set to start with Windows.
    On,
    /// Not installed. Nothing runs in the background until the user installs it.
    #[default]
    Off,
    /// Installed, but not running right now.
    Stopped,
    /// This build has no watcher (the one-file download).
    Unavailable,
}

/// What the last connection repair found and did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairReport {
    /// The layer that was broken when it started; `None` when the connection worked.
    pub found: Option<NetLayer>,
    /// The steps taken, by name, in order, each with whether it worked.
    pub steps: Vec<(String, bool)>,
    /// The connection works now.
    pub fixed: bool,
    /// A step was refused for want of administrator rights.
    pub needs_administrator: bool,
}

/// What the Watcher tab shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProblemFacts {
    pub problems: Vec<Problem>,
    pub watch: WatchStatus,
    /// The watcher's last look.
    pub watching_since_utc: Option<Timestamp>,
    pub last_repair: Option<RepairReport>,
    /// The watcher's latest readings, for the figures above the list.
    pub now: Option<WatchNow>,
    /// What the watcher fixed, or tried to, on its own.
    pub fixes: Vec<WatchFix>,
    /// The connection day by day, for the weekly summary.
    pub days: Vec<WatchDay>,
}

/// How many days back the page reaches.
const WINDOW_DAYS: i32 = 14;

/// How many of the watcher's own fixes the list shows; the rest are in its log.
const MAX_FIX_ROWS: usize = 5;

/// The pages a problem can send the reader to. The window maps them to tabs.
pub mod pages {
    pub const CLEANUP: &str = "cleanup";
    pub const CHECK: &str = "check";
    pub const STARTUP: &str = "startup";
    pub const UPDATES: &str = "updates";
    pub const NETWORK: &str = "network";
}

/// The list under the watcher's panel. Whether the watcher is installed is the panel's business;
/// here it only changes what "nothing found" means.
pub fn evaluate(facts: &SystemFacts, today: DateOnly) -> Vec<CheckResult> {
    let Some(p) = &facts.problems else { return vec![CheckResult::unknown("problem.none")] };

    let since = today.add_days(1 - WINDOW_DAYS).start_local();
    let mut recent: Vec<_> = p.problems.iter().filter(|x| x.end_utc.is_none_or(|end| end >= since)).collect();
    recent.sort_by_key(|x| Reverse(x.start_utc));

    let mut rows = Vec::new();
    rows.extend(p.last_repair.as_ref().map(repair));

    // What the watcher did on its own, newest first, above the problems it was about.
    let mut fixes: Vec<_> = p.fixes.iter().filter(|f| f.utc >= since).collect();
    fixes.sort_by_key(|f| Reverse(f.utc));
    rows.extend(fixes.into_iter().take(MAX_FIX_ROWS).map(fix));

    // A cause several crashes or dropouts share, above the crashes and dropouts themselves.
    rows.extend(crashes(&recent));
    rows.extend(wifi(&recent));

    // The repair button goes on the newest network problem only: one connection, one repair.
    let newest_network = recent.iter().position(|p| is_network(&p.kind));
    rows.extend(recent.iter().enumerate().map(|(i, p)| row(p, Some(i) == newest_network)));

    // Without the watcher, only what Windows records was looked at, and the sentence says so.
    if recent.is_empty() {
        let outcome = if p.watch == WatchStatus::On { "ok" } else { "windows" };
        rows.push(CheckResult::new("problem.none", CheckStatus::Good, outcome, args![WINDOW_DAYS]));
    }
    rows
}

/// One fix the watcher made, or tried. Args: when, the step in the reader's words, the problem's
/// title, the room it made (cleaning only).
fn fix(f: &WatchFix) -> CheckResult {
    let (status, outcome) = match (fix_steps::is_cleaning(&f.step), f.helped) {
        _ if f.needs_service => (CheckStatus::Consider, "service"),
        _ if !f.ok => (CheckStatus::Consider, "failed"),
        (true, true) => (CheckStatus::Good, "cleaned"),
        (true, false) => (CheckStatus::Consider, "cleaned.notenough"),
        (false, true) => (CheckStatus::Good, "fixed"),
        (false, false) => (CheckStatus::Consider, "tried"),
    };
    let (step, title) = (format!("@problem.step.{}", f.step), format!("@check.problem.{}.title", f.problem));
    CheckResult::new("problem.autofix", status, outcome, args![f.utc, step, title, tenths(f.freed_gb)])
}

/// "2 h 5 min", "4 min", "40 s": how long it lasted, in units every language here shares.
pub fn duration(span: Duration) -> String {
    let seconds = span.as_secs();
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{} s", seconds.max(1)),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

const fn page(page: &'static str, label: &'static str) -> CheckAction {
    CheckAction::new(CheckActionKind::OpenPage, page, label)
}

/// One problem. Args: when it started, how long it lasted ("" when it is a moment or still going
/// on), then the kind's own details.
fn row(p: &Problem, offer_repair: bool) -> CheckResult {
    use CheckStatus::{Consider, Problem as Bad};
    let lasted = p.end_utc.filter(|&end| end > p.start_utc).map(|end| duration(end.since(p.start_utc)));
    let row = |status, outcome: &str, details: Vec<Arg>, action: Option<CheckAction>| {
        let mut args = args![p.start_utc, lasted.clone().unwrap_or_default()];
        args.extend(details);
        CheckResult::new(&format!("problem.{}", p.kind), status, outcome, args).with(action)
    };
    let (a, b, c) = (p.arg(0), p.arg(1), p.arg(2));
    let open = p.is_open();
    let when = if open { "now" } else { "past" };
    let while_open = if open { Bad } else { Consider };
    let repair = offer_repair.then_some(CheckAction::new(CheckActionKind::RunTest, "repair", "check.action.repair"));

    match p.kind.as_str() {
        NET_OUTAGE => row(while_open, &if open { format!("now.{a}") } else { a.to_string() }, args![b], repair),
        NET_LOSS => row(Consider, when, args![a], repair),
        NET_LAG => row(Consider, when, args![a, b], repair),
        NET_DNS => row(while_open, when, args![a], repair),
        DISK_LOW => row(while_open, when, args![a, b], open.then_some(page(pages::CLEANUP, "check.action.freespace"))),
        MEMORY_HIGH => row(Consider, when, args![a, b], Some(page(pages::STARTUP, "check.action.startup"))),
        DRIVE_WORSE => {
            let status = if matches!(b, "failing" | "damage") { Bad } else { Consider };
            row(status, b, args![a, c], Some(page(pages::CHECK, "check.action.checkdrives")))
        }
        SPACE_FOUND => row(Consider, "found", args![a, b, c], Some(page(pages::CLEANUP, "check.action.freespace"))),
        APP_CRASH => match crash_causes::for_app(a, b, c) {
            Some(cause) => {
                let place = if b.is_empty() { format!("0x{c}") } else { b.to_string() };
                let (cause, advice) = (format!("@crash.app.{cause}"), format!("@crash.app.{cause}.fix"));
                let outcome = if p.count > 1 { "explained.many" } else { "explained" };
                row(Consider, outcome, args![a, p.count, cause, advice, place], None)
            }
            None => row(Consider, if p.count > 1 { "many" } else { "once" }, args![a, p.count], None),
        },
        BLUE_SCREEN => {
            let action = Some(page(pages::CHECK, "check.action.checkpc"));
            match crash_causes::for_stop_code(a) {
                Some((name, cause)) => {
                    let (cause, advice) = (format!("@crash.stop.{cause}"), format!("@crash.stop.{cause}.fix"));
                    row(Bad, "explained", args![a, name, cause, advice], action)
                }
                None => row(Bad, if a.is_empty() { "nocode" } else { "code" }, args![a], action),
            }
        }
        SHUTDOWN => row(Consider, if a == "button" { "button" } else { "lost" }, args![], None),
        GPU_RESET => row(Consider, "reset", args![a], Some(page(pages::CHECK, "check.action.checkdriver"))),
        DISK_ERRORS => row(Bad, "errors", args![p.count], Some(page(pages::CHECK, "check.action.checkdrives"))),
        UPDATE_FAILED => row(Consider, "failed", args![a, b], Some(page(pages::UPDATES, "check.action.updates"))),
        other => {
            let args = args![p.start_utc, lasted.unwrap_or_default(), other];
            CheckResult::new("problem.unknown", CheckStatus::Unknown, "unknown", args)
        }
    }
}

/// Signal below this is weak: Windows shows one or two bars.
const WEAK_SIGNAL: i32 = 40;

/// Dropouts, loss and lag on Wi-Fi with something in common: mostly at a weak signal (too far
/// from the router, walls in between), or at a good signal on the 2.4 GHz band (crowded by the
/// neighbours' networks). Args: how many, the days looked at, the typical signal, "wifi".
fn wifi(recent: &[&Problem]) -> Option<CheckResult> {
    // Where the signal and band sit in each network problem's details.
    let signal = |p: &&&Problem| {
        let at = match (p.kind.as_str(), p.arg(0)) {
            (NET_OUTAGE, "address" | "router" | "internet") | (NET_LAG, _) => 2,
            (NET_LOSS, _) => 1,
            _ => return None,
        };
        Some((p.arg(at).parse::<i32>().ok()?, p.arg(at + 1) == "2.4"))
    };
    let mut on_wifi: Vec<_> = recent.iter().filter_map(|p| signal(&p)).collect();
    if on_wifi.len() < 3 {
        return None;
    }
    on_wifi.sort();

    let most = |matching: usize| matching * 3 >= on_wifi.len() * 2;
    let outcome = if most(on_wifi.iter().filter(|(signal, _)| *signal < WEAK_SIGNAL).count()) {
        "wifi.weak"
    } else if most(on_wifi.iter().filter(|(signal, crowded)| *signal >= 60 && *crowded).count()) {
        "wifi.crowded"
    } else {
        return None;
    };
    let args = args![on_wifi.len(), WINDOW_DAYS, on_wifi[on_wifi.len() / 2].0, "wifi"];
    Some(
        CheckResult::new("problem.pattern", CheckStatus::Problem, outcome, args)
            .with(page(pages::NETWORK, "check.action.network")),
    )
}

/// One cause behind crashes of different kinds, which no single row can see: the graphics driver
/// under several programs and blue screens, or memory and processor stops that recur. Args: how
/// many, the days looked at, what was involved (joined).
fn crashes(recent: &[&Problem]) -> Option<CheckResult> {
    let stop_cause = |p: &Problem| crash_causes::for_stop_code(p.arg(0)).map(|(_, cause)| cause);
    let (mut programs, mut resets, mut screens) = (Vec::<&str>::new(), false, false);
    let (mut graphics, mut hardware) = (0, 0);
    for p in recent {
        match p.kind.as_str() {
            APP_CRASH if crash_causes::for_app(p.arg(0), p.arg(1), p.arg(2)).is_some_and(crash_causes::is_graphics) => {
                let app = p.arg(0);
                if !programs.iter().any(|known| known.eq_ignore_ascii_case(app)) {
                    programs.push(app);
                }
            }
            GPU_RESET => resets = true,
            BLUE_SCREEN => match stop_cause(p) {
                Some("graphics") => screens = true,
                Some("memory" | "hardware") => {
                    hardware += 1;
                    continue;
                }
                _ => continue,
            },
            _ => continue,
        }
        graphics += p.count;
    }

    let row = |outcome, args| CheckResult::new("problem.pattern", CheckStatus::Problem, outcome, args);
    if programs.len() + usize::from(resets) + usize::from(screens) >= 2 && graphics >= 3 {
        let outcome = if programs.is_empty() { "graphics.driver" } else { "graphics" };
        let args = args![graphics, WINDOW_DAYS, programs.join(", "), "graphics"];
        Some(row(outcome, args).with(page(pages::CHECK, "check.action.checkdriver")))
    } else if hardware >= 2 {
        Some(row("hardware", args![hardware, WINDOW_DAYS, "", "hardware"]))
    } else {
        None
    }
}

/// What the last repair found and did. Args: the steps, in the reader's words, joined.
fn repair(r: &RepairReport) -> CheckResult {
    const ID: &str = "problem.repair";
    let steps: Vec<_> = r.steps.iter().map(|(step, _)| format!("@problem.step.{step}")).collect();
    let steps = steps.join(" → ");
    let Some(found) = r.found.map(NetLayer::name) else {
        return CheckResult::new(ID, CheckStatus::Good, "working", args![steps]);
    };
    let args = args![steps, format!("@problem.layer.{found}")];
    if r.fixed {
        CheckResult::new(ID, CheckStatus::Good, "fixed", args)
    } else if r.needs_administrator {
        CheckResult::new(ID, CheckStatus::Problem, "admin", args)
    } else {
        CheckResult::new(ID, CheckStatus::Problem, &format!("failed.{found}"), args).with(CheckAction::new(
            CheckActionKind::RunTest,
            "repair",
            "check.action.repairagain",
        ))
    }
}

#[cfg(test)]
mod tests;
