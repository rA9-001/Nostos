//! Once a week: how much the Cleanup page would free (caches and temporary files this account may
//! empty) and how much the Storage page's "worth a look" lists. When the user allowed it, it
//! first empties the caches; the user's own files are never touched here, only counted.

use std::time::Duration;

use nostos_apps::cleanup::cleanup;
use nostos_apps::cleanup::cleanup_targets::{self, CleanupGroup, CleanupTarget};
use nostos_checks::watch::problems::{WatchRules, problem_kinds};
use nostos_checks::watch::watch_fixes::{WatchFix, fix_steps};
use nostos_core::ipc::OptimizerClient;
use nostos_core::{Cancel, Timestamp};
use nostos_games::worth_a_look_probe;

pub const INTERVAL: Duration = Duration::from_secs(7 * 86_400);

/// Not in the first minutes after sign-in, when the PC has better things to do.
pub const AFTER_START: Duration = Duration::from_secs(15 * 60);

/// What the weekly clean empties: scratch space and caches that rebuild themselves without anyone
/// noticing. Not shader caches: a game rebuilds those while it is being played, which is stutter,
/// and doing that every week to free a few hundred megabytes is a bad trade.
fn cleans(target: &CleanupTarget) -> bool {
    !target.needs_elevation
        && (matches!(target.id, "temp.user" | "diagnostics.wer-user" | "windows.thumbnails")
            || target.group == CleanupGroup::Launchers)
}

/// Returns what it cleaned, when it was allowed to, as a fix for the Watcher tab's list.
pub fn run(rules: &mut WatchRules, clean: bool, now: Timestamp) -> Option<WatchFix> {
    let cleaned = clean.then(|| WatchFix {
        utc: now,
        problem: problem_kinds::SPACE_FOUND.into(),
        step: fix_steps::CLEAN_CACHES.into(),
        ok: true,
        helped: true,
        freed_gb: empty(cleans),
        ..Default::default()
    });

    let own = cleanup_targets::all().iter().filter(|t| !t.needs_elevation);
    let safe: i64 = own.map(|t| cleanup::measure(t, false).bytes).sum();
    let leftovers: i64 = worth_a_look_probe::read(now, &runs()).iter().map(|l| l.bytes).sum();
    rules.observe_checkup(now, safe as f64 / 1e9, leftovers as f64 / 1e9);
    cleaned
}

/// Empties the caches that are `wanted`, and says how many GB that freed.
pub fn empty(wanted: impl Fn(&CleanupTarget) -> bool) -> f64 {
    let targets = cleanup_targets::all().iter().filter(|t| wanted(t));
    let freed = targets.filter_map(|t| cleanup::clean(t, false, None, &Cancel::new()).ok()).map(|r| r.bytes_freed);
    (freed.sum::<i64>() as f64 / 1e8).round_ties_even() / 10.0
}

/// When each program last ran, which only the service may read. Without it, nothing is known.
fn runs() -> Vec<(String, Timestamp)> {
    let runs = OptimizerClient::connect(Duration::from_millis(1500)).and_then(|client| client.program_runs());
    runs.unwrap_or_default().into_iter().map(|r| (r.exe, r.last_run_utc)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_weekly_clean_leaves_shaders_and_everything_that_needs_rights_alone() {
        let cleaned: Vec<_> = cleanup_targets::all().iter().filter(|t| cleans(t)).collect();
        for id in ["temp.user", "diagnostics.wer-user", "windows.thumbnails"] {
            assert!(cleaned.iter().any(|t| t.id == id), "{id}");
        }
        assert!(cleaned.iter().any(|t| t.group == CleanupGroup::Launchers));
        assert!(cleaned.iter().all(|t| !t.needs_elevation && t.group != CleanupGroup::Shaders));
    }

    #[test]
    fn emptying_nothing_frees_nothing() {
        assert_eq!(empty(|_| false), 0.0);
    }
}
