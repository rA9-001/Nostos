//! A PC that is only made up, for tests of the window.

use std::sync::{Arc, Mutex, MutexGuard};

use nostos_apps::apps::app_removal::{RemovalProgress, RemovalReport, RemovalStage};
use nostos_apps::cleanup::cleanup::{CleanupFinding, CleanupResult};
use nostos_core::categories;
use nostos_core::engine::{BatchProgress, Outcome};
use nostos_core::ipc::{
    ChangeResult, JournalLine, NetworkRepairResult, ProfileSummary, SelfUpdateResult, StartupSetResult,
    TweakStatusSummary, TweakSummary, WindowsUpdateInstallResult,
};
use nostos_core::settings::AppSettings;
use nostos_core::tweak::{Options, TweakChoice};
use nostos_core::{Cancel, Error, Result};

use crate::app::App;
use crate::backends::{Backend, OnRemoval};
use crate::kit::Cx;

/// What the fake answers with, and what it was asked for.
#[derive(Default)]
pub struct Made {
    pub statuses: Vec<TweakStatusSummary>,
    /// Answers for one option: "tweak:option".
    pub by_option: Vec<(String, TweakStatusSummary)>,
    pub profiles: Vec<ProfileSummary>,
    pub journal: Vec<JournalLine>,
    /// What applying a tweak or a profile answers. Anything not listed simply works.
    pub results: Vec<ChangeResult>,
    /// What the service answers when it is to replace itself. It starts to, unless told otherwise.
    pub release: Option<SelfUpdateResult>,
    /// What installing a Windows update answers. Anything not listed simply works.
    pub installs: Vec<WindowsUpdateInstallResult>,
    /// What removing a program, its entry or one thing it left answers.
    pub removal: RemovalReport,
    pub cleanup: Vec<CleanupFinding>,
    /// What emptying a place answers. Anything not listed simply works.
    pub cleaned: Vec<CleanupResult>,
    /// Set to make everything fail with these words.
    pub failure: Option<String>,
    pub machine_scope: bool,
    /// Everything that was asked for, one line each: "apply a level=deep", "revert all".
    pub calls: Vec<String>,
}

#[derive(Clone, Default)]
pub struct FakeBackend(Arc<Mutex<Made>>);

impl FakeBackend {
    pub fn made(&self) -> MutexGuard<'_, Made> {
        self.0.lock().unwrap()
    }

    fn called(&self, what: impl Into<String>) -> Result<MutexGuard<'_, Made>> {
        let mut made = self.made();
        made.calls.push(what.into());
        match &made.failure {
            Some(why) => Err(Error::other(why.clone())),
            None => Ok(made),
        }
    }
}

/// A safe performance tweak that is off. Change what the test is about.
pub fn tweak(id: &str) -> TweakStatusSummary {
    TweakStatusSummary {
        tweak: TweakSummary {
            id: id.into(),
            title: format!("Title of {id}"),
            summary: "Summary".into(),
            category: categories::PERFORMANCE.into(),
            requires_elevation: true,
            ..Default::default()
        },
        is_applicable: true,
        state_description: format!("{id} state"),
        ..Default::default()
    }
}

pub fn choice(id: &str, options: &[&str]) -> TweakChoice {
    let option = |id: &&str| nostos_core::tweak::TweakChoiceOption {
        id: id.to_string(),
        title: id.to_string(),
        ..Default::default()
    };
    TweakChoice {
        id: id.into(),
        title: id.into(),
        default_option: options[0].into(),
        options: options.iter().map(option).collect(),
        ..Default::default()
    }
}

fn worked(made: &Made, id: &str, outcome: Outcome) -> ChangeResult {
    let listed = made.results.iter().find(|r| r.tweak_id == id);
    listed.cloned().unwrap_or_else(|| ChangeResult::new(id, outcome, "ok"))
}

impl Backend for FakeBackend {
    fn description(&self) -> String {
        "fake".into()
    }

    fn is_service(&self) -> bool {
        false
    }

    fn can_apply_machine_scope(&self) -> bool {
        self.made().machine_scope
    }

    fn status(&self) -> Result<Vec<TweakStatusSummary>> {
        Ok(self.called("status")?.statuses.clone())
    }

    fn status_of(&self, id: &str, options: &Options) -> Result<Option<TweakStatusSummary>> {
        let made = self.called(format!("status {id}{}", words(options)))?;
        let special = options.values().find_map(|v| {
            let key = format!("{id}:{v}");
            made.by_option.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone())
        });
        Ok(special.or_else(|| made.statuses.iter().find(|s| s.tweak.id == id).cloned()))
    }

    fn apply(&self, id: &str, options: &Options, dry_run: bool) -> Result<Vec<ChangeResult>> {
        let what = if dry_run { "try" } else { "apply" };
        let made = self.called(format!("{what} {id}{}", words(options)))?;
        Ok(vec![worked(&made, id, if dry_run { Outcome::Skipped } else { Outcome::Applied })])
    }

    fn revert(&self, id: &str) -> Result<Vec<ChangeResult>> {
        let made = self.called(format!("revert {id}"))?;
        Ok(vec![worked(&made, id, Outcome::Reverted)])
    }

    fn revert_all(&self) -> Result<Vec<ChangeResult>> {
        self.called("revert all").map(|made| made.results.clone())
    }

    fn journal(&self, _tail: usize) -> Result<Vec<JournalLine>> {
        Ok(self.made().journal.clone())
    }

    fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        Ok(self.made().profiles.clone())
    }

    fn apply_profile(&self, name: &str, progress: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>> {
        let made = self.called(format!("profile {name}"))?;
        let ids = made.profiles.iter().find(|p| p.name == name).and_then(|p| p.tweak_ids.clone()).unwrap_or_default();
        let total = ids.len();
        let results: Vec<_> = ids.iter().map(|id| worked(&made, id, Outcome::Applied)).collect();
        drop(made);
        for (i, result) in results.iter().enumerate() {
            let step = |outcome| BatchProgress { index: i + 1, total, tweak_id: result.tweak_id.clone(), outcome };
            progress(step(None));
            progress(step(Some(result.outcome)));
        }
        Ok(results)
    }

    fn set_startup_enabled(&self, id: &str, enabled: bool) -> Result<StartupSetResult> {
        drop(self.called(format!("startup {id} {enabled}"))?);
        Ok(StartupSetResult { id: id.into(), ok: true, message: String::new() })
    }

    fn repair_network(&self, step: &str, _adapter: Option<&str>) -> Result<NetworkRepairResult> {
        drop(self.called(format!("repair {step}"))?);
        Ok(NetworkRepairResult { step: step.into(), ok: true, message: "done".into(), ..Default::default() })
    }

    fn install_windows_update(&self, id: &str) -> Result<WindowsUpdateInstallResult> {
        let made = self.called(format!("windows update {id}"))?;
        let listed = made.installs.iter().find(|r| r.update_id == id).cloned();
        Ok(listed.unwrap_or_else(|| WindowsUpdateInstallResult {
            update_id: id.into(),
            succeeded: true,
            ..Default::default()
        }))
    }

    fn install_release(&self, version: &str) -> Result<SelfUpdateResult> {
        let made = self.called(format!("release {version}"))?;
        Ok(made.release.clone().unwrap_or(SelfUpdateResult { started: true, ..Default::default() }))
    }

    fn remove_app(&self, id: &str, progress: OnRemoval) -> Result<RemovalReport> {
        let report = self.called(format!("remove {id}"))?.removal.clone();
        for stage in [RemovalStage::Uninstalling, RemovalStage::Scanning, RemovalStage::Finished] {
            progress(RemovalProgress { stage, detail: String::new() });
        }
        Ok(report)
    }

    fn forget_app(&self, id: &str, _progress: OnRemoval) -> Result<RemovalReport> {
        Ok(self.called(format!("forget {id}"))?.removal.clone())
    }

    fn remove_item(&self, id: &str, path: &str) -> Result<RemovalReport> {
        Ok(self.called(format!("remove {path} of {id}"))?.removal.clone())
    }

    fn scan_cleanup(&self) -> Result<Vec<CleanupFinding>> {
        Ok(self.called("scan")?.cleanup.clone())
    }

    fn clean(&self, id: &str, progress: &(dyn Fn(&str) + Sync), _cancel: &Cancel) -> Result<CleanupResult> {
        let listed = self.called(format!("clean {id}"))?.cleaned.iter().find(|r| r.id == id).cloned();
        progress("a file");
        Ok(listed.unwrap_or_else(|| CleanupResult { id: id.into(), ..Default::default() }))
    }
}

fn words(options: &Options) -> String {
    options.iter().map(|(k, v)| format!(" {k}={v}")).collect()
}

impl App {
    /// Knows nothing and reads nothing.
    pub fn for_test() -> Self {
        let mut app = Self::new(AppSettings::default());
        app.live = false;
        app.service_ready = true;
        app
    }

    /// Connected to a made-up PC with these tweaks, all of it read.
    pub fn with_tweaks(statuses: Vec<TweakStatusSummary>) -> (Self, Cx, FakeBackend) {
        let fake = FakeBackend::default();
        *fake.made() = Made { statuses, machine_scope: true, ..Default::default() };
        let mut app = Self::for_test();
        app.backend = Some(Arc::new(fake.clone()));
        let mut cx = Cx::default();
        app.reload(&mut cx, true, |_, _, result| result.unwrap());
        cx.settle(&mut app);
        fake.made().calls.clear();
        (app, cx, fake)
    }
}
