//! Tries the fixes the user allowed (see `fix_plan`) on each problem, once, as soon as it is
//! seen: mildest first, checking after each step whether it helped and stopping when it did.
//! Whatever is left is for the user, and the Watcher tab says what.
//!
//! The steps that need administrator rights go to the background service, over the same pipe and
//! with the same commands as the window's Fix my connection. Without the service they are
//! recorded as not possible, never attempted some other way.

use std::collections::HashSet;
use std::thread;
use std::time::Duration;

use nostos_apps::cleanup::cleanup_targets::{CleanupGroup, CleanupTarget};
use nostos_checks::system_check::network_checks::dns_tweak;
use nostos_checks::watch::problems::{Problem, WatchRules};
use nostos_checks::watch::watch_fixes::{FixLevel, WatchFix, fix_plan, fix_steps};
use nostos_core::engine::Outcome;
use nostos_core::ipc::{ChangeRequest, NetworkRepairRequest, OptimizerClient};
use nostos_core::{ErrorKind, Result, Timestamp};
use nostos_net::network::dns_probe;
use nostos_net::network::network_repair::{self, RepairStep};
use nostos_net::watch::watch_probe;

use crate::{checkup, quiet};

/// Each problem gets one round of fixes, not one a minute.
#[derive(Default)]
pub struct Fixer {
    tried: HashSet<(String, Timestamp)>,
}

impl Fixer {
    /// Runs the fixes for every open problem that has lasted long enough and was not tried yet.
    /// Returns what was done.
    pub fn run(&mut self, problems: &[Problem], level: FixLevel, switch_dns: bool, now: Timestamp) -> Vec<WatchFix> {
        self.run_with(problems, level, switch_dns, now, attempt)
    }

    fn run_with(
        &mut self,
        problems: &[Problem],
        level: FixLevel,
        switch_dns: bool,
        now: Timestamp,
        attempt: impl Fn(&Problem, &str) -> WatchFix,
    ) -> Vec<WatchFix> {
        let mut fixes = Vec::new();
        for problem in problems.iter().filter(|p| p.is_open() && fix_plan::ready(p, now)) {
            if !self.tried.insert((problem.kind.clone(), problem.start_utc)) {
                continue;
            }
            for step in fix_plan::for_problem(problem, level, switch_dns) {
                fixes.push(attempt(problem, step));
                if fixes.last().is_some_and(|f| f.helped) {
                    break;
                }
            }
        }
        fixes
    }
}

fn attempt(problem: &Problem, step: &str) -> WatchFix {
    let mut fix =
        WatchFix { utc: Timestamp::now(), problem: problem.kind.clone(), step: step.into(), ..Default::default() };
    if fix_steps::is_cleaning(step) {
        fix.freed_gb = quiet::in_background(|| checkup::empty(|t| cleans(step, t)));
        fix.ok = true;
        let (_, free, total) = watch_probe::system_drive();
        fix.helped = total > 0.0 && free >= WatchRules::DISK_LOW_GB;
        return fix;
    }

    let done = match step {
        fix_steps::FLUSH_DNS => Ok(network_repair::run(RepairStep::FlushDns, None).0),
        fix_steps::SWITCH_DNS => switch_dns(),
        _ => repair(step, fix_plan::adapter(problem)),
    };
    fix.needs_service = done.as_ref().is_err_and(|e| e.kind == ErrorKind::Unavailable);
    fix.ok = done.unwrap_or(false);
    fix.helped = fix.ok && connection_works();
    fix
}

/// Half a minute for the connection to come back, as Fix my connection allows.
fn connection_works() -> bool {
    (0..6).any(|_| {
        thread::sleep(Duration::from_secs(5));
        watch_probe::network(Timestamp::now()).down.is_none()
    })
}

fn service() -> Result<OptimizerClient> {
    OptimizerClient::connect(Duration::from_secs(2))
}

fn repair(step: &str, adapter: Option<&str>) -> Result<bool> {
    let request = NetworkRepairRequest { step: step.into(), adapter: adapter.map(Into::into) };
    Ok(service()?.network_repair(&request)?.ok)
}

/// The public DNS server that answers fastest right now, switched to as the tweak it is, so
/// History lists it and can undo it.
fn switch_dns() -> Result<bool> {
    let timings = dns_probe::benchmark(&[], Duration::from_secs(1));
    let answers = timings.iter().filter(|t| t.answered * 2 >= t.asked);
    let known = answers.filter_map(|t| Some((t.median_ms?, dns_tweak(&t.provider)?)));
    let Some((_, tweak)) = known.min_by(|a, b| a.0.total_cmp(&b.0)) else { return Ok(false) };

    let request = ChangeRequest { tweak_ids: vec![tweak.into()], origin: "watcher".into(), ..Default::default() };
    let results = service()?.apply(&request)?;
    Ok(results.iter().all(|r| matches!(r.outcome, Outcome::Applied | Outcome::AlreadyApplied)))
}

/// The quick clean is scratch space; the deeper one adds caches that cost a rebuild.
fn cleans(step: &str, target: &CleanupTarget) -> bool {
    !target.needs_elevation
        && if step == fix_steps::CLEAN_TEMP {
            matches!(target.id, "temp.user" | "diagnostics.wer-user")
        } else {
            matches!(target.group, CleanupGroup::Shaders | CleanupGroup::Launchers) || target.id == "windows.thumbnails"
        }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use nostos_apps::cleanup::cleanup_targets;
    use nostos_checks::watch::problems::problem_kinds::*;

    use super::*;

    fn at(minutes: u32) -> Timestamp {
        Timestamp::from_unix_seconds(1_800_000_000) + Duration::from_secs(60) * minutes
    }

    /// The steps one round tries when only `works` helps.
    fn round(fixer: &mut Fixer, problem: &Problem, level: FixLevel, now: Timestamp, works: &str) -> Vec<String> {
        let tried = RefCell::new(Vec::new());
        let fixes = fixer.run_with(std::slice::from_ref(problem), level, true, now, |p, step| {
            tried.borrow_mut().push(step.to_string());
            WatchFix { problem: p.kind.clone(), step: step.into(), helped: step == works, ..Default::default() }
        });
        assert_eq!(fixes.iter().map(|f| f.step.clone()).collect::<Vec<_>>(), *tried.borrow());
        tried.into_inner()
    }

    #[test]
    fn every_problem_gets_one_round_and_the_first_step_that_helps_ends_it() {
        let mut fixer = Fixer::default();
        let dns = Problem::new(NET_DNS, at(0), None, ["Ethernet"]);
        assert_eq!(round(&mut fixer, &dns, FixLevel::Deeper, at(2), "FlushDns"), ["FlushDns"]);
        assert!(round(&mut fixer, &dns, FixLevel::Deeper, at(3), "").is_empty());

        // The next outage is another problem.
        let again = Problem::new(NET_DNS, at(9), None, ["Ethernet"]);
        assert_eq!(round(&mut fixer, &again, FixLevel::Deeper, at(11), ""), ["FlushDns", "SwitchDns"]);
        let quick = Problem::new(NET_DNS, at(20), None, ["Ethernet"]);
        assert_eq!(round(&mut fixer, &quick, FixLevel::Quick, at(22), ""), ["FlushDns"]);
    }

    #[test]
    fn a_dropout_gets_a_minute_to_end_by_itself_and_is_tried_after_it() {
        let mut fixer = Fixer::default();
        let outage = Problem::new(NET_OUTAGE, at(0), None, ["router", "Ethernet"]);
        assert!(round(&mut fixer, &outage, FixLevel::Deeper, at(0), "").is_empty());
        assert_eq!(round(&mut fixer, &outage, FixLevel::Deeper, at(1), ""), ["RestartAdapter"]);

        let over = Problem::new(NET_OUTAGE, at(5), Some(at(6)), ["router", "Ethernet"]);
        assert!(round(&mut fixer, &over, FixLevel::Deeper, at(9), "").is_empty());
    }

    #[test]
    fn switched_off_it_tries_nothing() {
        let full = Problem::new(DISK_LOW, at(0), None, ["C:", "12"]);
        assert!(round(&mut Fixer::default(), &full, FixLevel::Off, at(5), "").is_empty());
    }

    #[test]
    fn the_quick_clean_is_scratch_space_only() {
        let ids = |step| -> Vec<_> {
            cleanup_targets::all().iter().filter(|t| cleans(step, t)).map(|t| (t.id, t.group)).collect()
        };
        let quick = ids(fix_steps::CLEAN_TEMP);
        assert_eq!(quick.iter().map(|t| t.0).collect::<Vec<_>>(), ["temp.user", "diagnostics.wer-user"]);
        let deeper = ids(fix_steps::CLEAN_CACHES);
        assert!(deeper.iter().any(|t| t.1 == CleanupGroup::Shaders));
        assert!(deeper.iter().any(|t| t.0 == "windows.thumbnails"));
        assert!(!deeper.iter().any(|t| t.1 == CleanupGroup::Temp));
    }
}
