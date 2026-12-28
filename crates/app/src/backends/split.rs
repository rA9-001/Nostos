//! The service for what belongs to the machine, this process for what belongs to the person at
//! the screen. The service runs as SYSTEM: its "current user" is not the one looking at the
//! window, so a setting of theirs that it read or wrote would be somebody else's.

use std::collections::HashMap;

use nostos_apps::apps::app_removal::RemovalReport;
use nostos_apps::cleanup::cleanup::{CleanupFinding, CleanupResult};
use nostos_core::engine::{BatchProgress, Outcome};
use nostos_core::ipc::{
    ChangeResult, JournalLine, NetworkRepairResult, ProfileSummary, SelfUpdateResult, StartupSetResult,
    TweakStatusSummary, WindowsUpdateInstallResult,
};
use nostos_core::tweak::{Options, TweakScope};
use nostos_core::{Cancel, Result};
use nostos_machine::services::startup_wire;
use nostos_tweaks::native::app_made_changes;

use super::{Backend, OnRemoval, OwnProcess};

pub struct SplitBackend {
    service: Box<dyn Backend>,
    local: Box<dyn OwnProcess>,
}

impl SplitBackend {
    pub fn new(service: impl Backend + 'static, local: impl OwnProcess + 'static) -> Self {
        Self { service: Box::new(service), local: Box::new(local) }
    }

    fn for_tweak(&self, tweak_id: &str) -> &dyn Backend {
        let ours = app_made_changes::owns(tweak_id)
            || matches!(self.local.scope_of(tweak_id), Some(TweakScope::User | TweakScope::Process));
        if ours { &*self.local } else { &*self.service }
    }
}

impl Backend for SplitBackend {
    fn description(&self) -> String {
        self.service.description()
    }

    fn is_service(&self) -> bool {
        true
    }

    fn can_apply_machine_scope(&self) -> bool {
        self.service.can_apply_machine_scope()
    }

    fn status(&self) -> Result<Vec<TweakStatusSummary>> {
        let mut all = self.service.status()?;
        let is_users = |s: &TweakStatusSummary| self.local.scope_of(&s.tweak.id) == Some(TweakScope::User);
        let ids: Vec<&str> = all.iter().filter(|s| is_users(s)).map(|s| s.tweak.id.as_str()).collect();
        let mut own: HashMap<String, TweakStatusSummary> =
            self.local.status_of_many(&ids)?.into_iter().map(|s| (s.tweak.id.clone(), s)).collect();
        for status in &mut all {
            if let Some(corrected) = own.remove(&status.tweak.id) {
                *status = corrected;
            }
        }
        Ok(all)
    }

    fn status_of(&self, tweak_id: &str, options: &Options) -> Result<Option<TweakStatusSummary>> {
        self.for_tweak(tweak_id).status_of(tweak_id, options)
    }

    fn apply(&self, tweak_id: &str, options: &Options, dry_run: bool) -> Result<Vec<ChangeResult>> {
        self.for_tweak(tweak_id).apply(tweak_id, options, dry_run)
    }

    fn revert(&self, tweak_id: &str) -> Result<Vec<ChangeResult>> {
        self.for_tweak(tweak_id).revert(tweak_id)
    }

    /// Both go through everything outstanding, and each skips or fails what only the other can
    /// reach. This side first: a service up to 0.8.1 also undoes the user's settings, in SYSTEM's
    /// registry, and after that the journal has nothing left to undo here.
    fn revert_all(&self) -> Result<Vec<ChangeResult>> {
        let mut merged = self.local.revert_all()?;
        for result in self.service.revert_all()? {
            match merged.iter_mut().find(|r| r.tweak_id.eq_ignore_ascii_case(&result.tweak_id)) {
                None => merged.push(result),
                Some(own) if own.outcome != Outcome::Reverted && result.outcome != Outcome::Skipped => *own = result,
                Some(_) => {}
            }
        }
        Ok(merged)
    }

    fn journal(&self, tail: usize) -> Result<Vec<JournalLine>> {
        self.service.journal(tail)
    }

    fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        self.service.profiles()
    }

    /// One at a time, because a profile mixes changes the two sides make. That is also what makes
    /// it possible to show each one as it happens.
    fn apply_profile(&self, name: &str, progress: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>> {
        let selections = self.local.profile_selections(name)?;
        let total = selections.len();
        let mut results = Vec::with_capacity(total);
        for (i, selection) in selections.iter().enumerate() {
            let id = &selection.tweak_id;
            let step = |outcome| BatchProgress { index: i + 1, total, tweak_id: id.clone(), outcome };
            progress(step(None));
            let applied = self.apply(id, &selection.options, false)?;
            progress(step(Some(if let [one] = &applied[..] { one.outcome } else { Outcome::Applied })));
            results.extend(applied);
        }
        Ok(results)
    }

    fn set_startup_enabled(&self, id: &str, enabled: bool) -> Result<StartupSetResult> {
        let machine_wide = startup_wire::find(id).is_some_and(|item| item.is_machine_wide());
        let side: &dyn Backend = if machine_wide { &*self.service } else { &*self.local };
        side.set_startup_enabled(id, enabled)
    }

    fn repair_network(&self, step: &str, adapter: Option<&str>) -> Result<NetworkRepairResult> {
        self.service.repair_network(step, adapter)
    }

    fn install_windows_update(&self, update_id: &str) -> Result<WindowsUpdateInstallResult> {
        self.service.install_windows_update(update_id)
    }

    fn install_release(&self, version: &str) -> Result<SelfUpdateResult> {
        self.service.install_release(version)
    }

    fn remove_app(&self, app_id: &str, progress: OnRemoval) -> Result<RemovalReport> {
        self.local.remove_app(app_id, progress)
    }

    fn forget_app(&self, app_id: &str, progress: OnRemoval) -> Result<RemovalReport> {
        self.local.forget_app(app_id, progress)
    }

    fn remove_item(&self, app_id: &str, path: &str) -> Result<RemovalReport> {
        self.local.remove_item(app_id, path)
    }

    fn scan_cleanup(&self) -> Result<Vec<CleanupFinding>> {
        self.local.scan_cleanup()
    }

    fn clean(&self, target_id: &str, progress: &(dyn Fn(&str) + Sync), cancel: &Cancel) -> Result<CleanupResult> {
        self.local.clean(target_id, progress, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeBackend, tweak};
    use nostos_core::engine::TweakSelection;
    use nostos_tweaks::native::{driver_app_tweak::DriverAppTweak, driver_setting_tweak::DriverSettingTweak};

    impl OwnProcess for FakeBackend {
        fn scope_of(&self, id: &str) -> Option<TweakScope> {
            match id {
                "machine" => Some(TweakScope::Machine),
                "user" => Some(TweakScope::User),
                "process" => Some(TweakScope::Process),
                _ => None,
            }
        }

        fn status_of_many(&self, ids: &[&str]) -> Result<Vec<TweakStatusSummary>> {
            Ok(self.made().statuses.iter().filter(|s| ids.contains(&&*s.tweak.id)).cloned().collect())
        }

        fn profile_selections(&self, _: &str) -> Result<Vec<TweakSelection>> {
            Ok(["machine", "user"].map(|id| TweakSelection::with_options(id, Options::new())).into())
        }
    }

    fn split() -> (FakeBackend, FakeBackend, SplitBackend) {
        let (service, local) = (FakeBackend::default(), FakeBackend::default());
        (service.clone(), local.clone(), SplitBackend::new(service, local))
    }

    /// Asked over the pipe, a setting of the user would be written to SYSTEM's own registry.
    #[test]
    fn each_change_goes_to_the_side_that_can_make_it() {
        let (service, local, split) = split();
        let driver = DriverSettingTweak::id_for("Base Profile", 0x1057EB71);
        let game = DriverAppTweak::id_for("My Game", "mygame.exe");
        // What this build does not know, a newer service may.
        for (id, is_services) in [
            ("machine", true),
            ("unknown", true),
            ("user", false),
            ("process", false),
            (&driver, false),
            (&game, false),
        ] {
            split.apply(id, &Options::new(), false).unwrap();
            split.revert(id).unwrap();
            split.status_of(id, &Options::new()).unwrap();
            let expected = [format!("apply {id}"), format!("revert {id}"), format!("status {id}")];
            let (asked, left_alone) = if is_services { (&service, &local) } else { (&local, &service) };
            assert_eq!(asked.made().calls, expected);
            assert!(left_alone.made().calls.is_empty(), "{id}");
            asked.made().calls.clear();
        }
    }

    #[test]
    fn a_profile_is_applied_by_both_sides_and_told_step_by_step() {
        let (service, local, split) = split();
        let steps = std::cell::RefCell::new(Vec::new());
        let results = split
            .apply_profile("mixed", &|p| {
                steps.borrow_mut().push(format!("{}/{} {} {:?}", p.index, p.total, p.tweak_id, p.outcome))
            })
            .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(service.made().calls, ["apply machine"]);
        assert_eq!(local.made().calls, ["apply user"]);
        let expected = ["1/2 machine None", "1/2 machine Some(Applied)", "2/2 user None", "2/2 user Some(Applied)"];
        assert_eq!(*steps.borrow(), expected);
    }

    #[test]
    fn the_users_settings_are_read_as_the_user() {
        let (service, local, split) = split();
        let applied = |id, is_applied| TweakStatusSummary { is_applied, ..tweak(id) };
        service.made().statuses = vec![applied("machine", true), applied("user", false)];
        local.made().statuses = vec![applied("machine", false), applied("user", true)];
        let all = split.status().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|s| s.is_applied));
    }

    #[test]
    fn undoing_everything_fails_only_where_neither_side_could() {
        use Outcome::{Failed, Reverted, Skipped};
        // What the window says, what the service says, and what became of it. Without
        // administrator rights the window skips what belongs to the machine.
        let cases = [
            (Some(Reverted), Some(Failed), Reverted),
            (Some(Reverted), None, Reverted),
            (Some(Skipped), Some(Reverted), Reverted),
            (Some(Skipped), Some(Failed), Failed),
            (Some(Failed), Some(Reverted), Reverted),
            (Some(Failed), Some(Skipped), Failed),
            (Some(Failed), Some(Failed), Failed),
            (None, Some(Reverted), Reverted),
        ];
        let (service, local, split) = split();
        for (i, (window, over_pipe, _)) in cases.iter().enumerate() {
            let result = |outcome: &Outcome| ChangeResult::new(i.to_string(), *outcome, "");
            local.made().results.extend(window.iter().map(result));
            service.made().results.extend(over_pipe.iter().map(result));
        }
        let mut results = split.revert_all().unwrap();
        results.sort_by_key(|r| r.tweak_id.parse::<usize>().unwrap());
        assert_eq!(results.iter().map(|r| r.outcome).collect::<Vec<_>>(), cases.map(|(_, _, end)| end));
    }

    /// The service of 0.8.1 would undo the user's settings in the wrong registry, if they were
    /// still there to undo.
    #[test]
    fn undoing_everything_begins_with_what_the_window_can_reach() {
        let (service, local, split) = split();
        local.made().failure = Some("the journal cannot be read".into());
        assert!(split.revert_all().is_err());
        assert_eq!(local.made().calls, ["revert all"]);
        assert!(service.made().calls.is_empty());
    }
}
