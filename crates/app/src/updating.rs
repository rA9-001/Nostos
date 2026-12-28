//! Finding a newer Nostos and putting it in place.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nostos_core::log::Log;
use nostos_core::updates::{ReleaseInfo, UpdateStatus, Version, current_version};
use nostos_core::{Cancel, Result, Timestamp};
use nostos_system::service_control::service_installer::{self, ServiceState};
use nostos_system::updates::transport;
use nostos_system::updates::update_installer::{InstallKind, UpdateInstaller, UpdateOutcome};

use crate::activity::Begin;
use crate::app::App;
use crate::backends::Backend;
use crate::kit::{Cx, t, tf};
use crate::startup::{bootstrapper, embedded_service};

/// How long the service gets to replace itself.
const PATIENCE: Duration = Duration::from_secs(180);

/// "0.9.0", or "development build" for one that was never released, and what it could become.
pub fn describe_version(current: Version, available: Option<Version>) -> String {
    let mine =
        if is_development(current) { t("app.version.dev").into() } else { tf!("app.version", current.to_string()) };
    match available {
        Some(available) => tf!("app.version.update", mine, available.to_string()),
        None => mine,
    }
}

/// Builds made on somebody's own PC carry no version.
pub fn is_development(version: Version) -> bool {
    version == Version::default()
}

impl App {
    pub fn can_install_update(&self) -> bool {
        self.update.is_some() && !self.busy && !self.detached
    }

    /// The check at launch, when one is due, and the installation if that is wanted.
    pub fn check_at_launch(&mut self, cx: &mut Cx) {
        if !self.live || !self.settings.is_check_due(Timestamp::now()) {
            return;
        }
        self.check_for_updates(cx, |app, cx, _| {
            if app.settings.auto_install_enabled() && !is_development(current_version()) {
                app.install_update(cx, true);
            }
        });
    }

    /// Asks GitHub, offers what it finds, and hands `then` a sentence about it.
    pub fn check_for_updates(&mut self, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx, String) + 'static) {
        cx.spawn(
            || transport::client().check(),
            |app, cx, status| {
                app.settings.last_checked_utc = Some(Timestamp::now());
                app.save_settings();
                let words = app.take_update(status);
                then(app, cx, words);
            },
        );
    }

    pub fn take_update(&mut self, status: UpdateStatus) -> String {
        let available = status.update_available();
        match status {
            UpdateStatus { problem: Some(problem), .. } => tf!("update.checkfailed", problem),
            UpdateStatus { latest: Some(latest), .. } if available => {
                let words = tf!("update.available.status", latest.version.to_string());
                self.update = Some(latest);
                words
            }
            UpdateStatus { current, .. } => tf!("update.newest", current.to_string()),
        }
    }

    /// Without a click (`automatic`) nothing may ask for administrator rights.
    pub fn install_update(&mut self, cx: &mut Cx, automatic: bool) {
        let Some(release) = self.update.clone().filter(|_| self.can_install_update()) else { return };
        let backend = self.backend.clone();
        let version = release.version.to_string();
        self.busy = true;
        let task = self.begin(cx, tf!("update.downloading", version.as_str()), Begin::default());
        cx.spawn_progress(
            move |progress| install(&ThisCopy, backend, &release, automatic, &|step| progress.send(step)),
            move |app, _, step| {
                let words = match step {
                    Step::Service => t("update.service").into(),
                    Step::Download(percent) => tf!("update.downloading.percent", percent),
                    Step::ServiceInstalls => {
                        app.update = None;
                        let words = tf!("update.installing", version.as_str());
                        app.say(words.as_str());
                        words
                    }
                };
                app.describe(task, words);
            },
            move |app, cx, end| {
                match end {
                    Ok(End::Nothing) => {}
                    Ok(End::Say(words)) => app.say(words),
                    Ok(End::Refused(why)) => app.say_problem(why),
                    Ok(End::Installed(words)) => {
                        app.update = None;
                        app.say(words);
                    }
                    Ok(End::Restarted) => cx.close(),
                    Err(e) => app.say_problem(tf!("update.failed", e.to_string())),
                }
                app.finish(cx, task);
            },
        );
    }
}

enum Step {
    /// The service is brought up to date before this program is.
    Service,
    Download(i64),
    /// The service took it on and replaces this program too.
    ServiceInstalls,
}

#[derive(Debug, PartialEq)]
enum End {
    Nothing,
    Say(String),
    Refused(String),
    Installed(String),
    /// The new version is running beside this one.
    Restarted,
}

/// What an update has to do with the PC.
trait Installation {
    fn kind(&self) -> InstallKind;
    /// A single file that installed its own service replaces that first: once this program is
    /// newer than the service, only an administrator prompt brings the service along.
    fn updates_service_first(&self) -> bool;
    /// Whether the service came back as this version in time.
    fn wait_for_service(&self, version: Version) -> bool;
    /// Downloads the release, verifies it and swaps this program for it.
    fn replace(&self, release: &ReleaseInfo, progress: &dyn Fn(f64)) -> Result<UpdateOutcome>;
    fn relaunch(&self) -> bool;
}

fn install(
    copy: &dyn Installation,
    backend: Option<Arc<dyn Backend>>,
    release: &ReleaseInfo,
    automatic: bool,
    tell: &dyn Fn(Step),
) -> Result<End> {
    let version = release.version.to_string();
    if copy.kind() == InstallKind::Folder {
        // The service can write to the program folder without a prompt, and this process cannot.
        let answer = backend.map(|b| b.install_release(&version)).transpose()?;
        match answer {
            Some(answer) if answer.started => {
                tell(Step::ServiceInstalls);
                let restarted = copy.wait_for_service(release.version) && copy.relaunch();
                return Ok(if restarted { End::Restarted } else { End::Say(tf!("update.restartlater", version)) });
            }
            Some(answer) if !answer.service_too_old => return Ok(End::Refused(tf!("update.failed", answer.message))),
            _ if automatic => return Ok(End::Nothing),
            _ => {}
        }
    } else if let Some(backend) = backend.filter(|_| copy.updates_service_first()) {
        tell(Step::Service);
        // Whatever keeps the service from it, this program goes on: the new one brings its
        // service along when it starts, as the first one did.
        if backend.install_release(&version).is_ok_and(|answer| answer.started) {
            copy.wait_for_service(release.version);
        }
    }

    let shown = std::cell::Cell::new(-1);
    let progress = |fraction: f64| {
        let percent = (fraction * 100.0) as i64;
        if shown.replace(percent) != percent {
            tell(Step::Download(percent));
        }
    };
    let UpdateOutcome { applied, message, needs_relaunch } = copy.replace(release, &progress)?;
    Ok(match applied {
        false => End::Refused(message),
        true if needs_relaunch && copy.relaunch() => End::Restarted,
        true => End::Installed(message),
    })
}

/// The Nostos that is running.
struct ThisCopy;

impl Installation for ThisCopy {
    fn kind(&self) -> InstallKind {
        UpdateInstaller::kind()
    }

    fn updates_service_first(&self) -> bool {
        embedded_service::is_carried() && embedded_service::is_registered_here()
    }

    fn wait_for_service(&self, version: Version) -> bool {
        let beside = || UpdateInstaller::install_directory().join(embedded_service::EXE_NAME);
        let service = bootstrapper::service_executable().unwrap_or_else(beside);
        let until = Instant::now() + PATIENCE;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_secs(1));
            if service_installer::query_state() == ServiceState::Running
                && embedded_service::version_of(&service).is_some_and(|v| v >= version)
            {
                return true;
            }
        }
        false
    }

    fn replace(&self, release: &ReleaseInfo, progress: &dyn Fn(f64)) -> Result<UpdateOutcome> {
        UpdateInstaller::new(Log::default()).apply(&transport::client(), release, progress, &Cancel::new())
    }

    fn relaunch(&self) -> bool {
        // With the same options: a portable copy would otherwise come back using this PC's own data.
        std::process::Command::new(nostos_sys::paths::current_exe()).args(std::env::args_os().skip(1)).spawn().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use nostos_core::ipc::SelfUpdateResult;

    use super::*;
    use crate::testing::FakeBackend;

    fn release(tag: Version) -> ReleaseInfo {
        ReleaseInfo { version: tag, ..Default::default() }
    }

    #[test]
    fn the_chip_names_the_build_and_what_it_could_become() {
        let new = Version(1, 2, 0, 0);
        assert_eq!(describe_version(Version(1, 1, 0, 0), None), tf!("app.version", "1.1.0"));
        let mine = tf!("app.version", "1.1.0");
        assert_eq!(describe_version(Version(1, 1, 0, 0), Some(new)), tf!("app.version.update", mine, "1.2.0"));
        assert_eq!(describe_version(Version::default(), None), t("app.version.dev"));
    }

    #[test]
    fn only_a_newer_release_is_offered() {
        let mut app = App::for_test();
        let current = Version(1, 1, 0, 0);
        let status = |latest| UpdateStatus { current, latest: Some(release(latest)), problem: None };
        assert_eq!(app.take_update(status(current)), tf!("update.newest", "1.1.0"));
        assert_eq!(
            app.take_update(UpdateStatus::failed(current, "no network")),
            tf!("update.checkfailed", "no network")
        );
        assert!(app.update.is_none());
        assert_eq!(app.take_update(status(Version(1, 2, 0, 0))), tf!("update.available.status", "1.2.0"));
        assert!(app.can_install_update());
        app.detach();
        assert!(!app.can_install_update());
    }

    /// An installation that writes down what is done with it.
    struct Copy {
        kind: InstallKind,
        service_first: bool,
        service_comes_back: bool,
        done: RefCell<Vec<&'static str>>,
    }

    impl Copy {
        fn new(kind: InstallKind) -> Self {
            Self { kind, service_first: false, service_comes_back: true, done: RefCell::default() }
        }
    }

    impl Installation for Copy {
        fn kind(&self) -> InstallKind {
            self.kind
        }

        fn updates_service_first(&self) -> bool {
            self.service_first
        }

        fn wait_for_service(&self, version: Version) -> bool {
            assert_eq!(version, Version(1, 2, 0, 0));
            self.done.borrow_mut().push("wait");
            self.service_comes_back
        }

        fn replace(&self, _: &ReleaseInfo, progress: &dyn Fn(f64)) -> Result<UpdateOutcome> {
            progress(0.5);
            self.done.borrow_mut().push("replace");
            Ok(UpdateOutcome { applied: true, message: "done".into(), needs_relaunch: true })
        }

        fn relaunch(&self) -> bool {
            self.done.borrow_mut().push("relaunch");
            true
        }
    }

    /// How it ends, and what was done on the way.
    fn run(copy: &Copy, service: &FakeBackend, automatic: bool) -> (End, Vec<&'static str>) {
        let end = install(copy, Some(Arc::new(service.clone())), &release(Version(1, 2, 0, 0)), automatic, &|_| {});
        (end.unwrap(), copy.done.take())
    }

    fn refusal(service_too_old: bool) -> Option<SelfUpdateResult> {
        Some(SelfUpdateResult { started: false, message: "no reason".into(), service_too_old })
    }

    #[test]
    fn a_folder_is_updated_by_the_service() {
        let service = FakeBackend::default();
        let mut copy = Copy::new(InstallKind::Folder);
        assert_eq!(run(&copy, &service, true), (End::Restarted, vec!["wait", "relaunch"]));
        assert_eq!(service.made().calls, ["release 1.2.0"]);

        copy.service_comes_back = false;
        assert_eq!(run(&copy, &service, true), (End::Say(tf!("update.restartlater", "1.2.0")), vec!["wait"]));

        service.made().release = refusal(false);
        assert_eq!(run(&copy, &service, false), (End::Refused(tf!("update.failed", "no reason")), vec![]));
    }

    /// Past a service that is too old for it, the way leads through an administrator prompt.
    #[test]
    fn a_prompt_is_only_raised_by_a_click() {
        let service = FakeBackend::default();
        service.made().release = refusal(true);
        let copy = Copy::new(InstallKind::Folder);
        assert_eq!(run(&copy, &service, true), (End::Nothing, vec![]));
        assert_eq!(run(&copy, &service, false), (End::Restarted, vec!["replace", "relaunch"]));
    }

    #[test]
    fn a_single_file_replaces_itself_whatever_its_service_does() {
        let service = FakeBackend::default();
        let mut copy = Copy::new(InstallKind::SingleFile);
        assert_eq!(run(&copy, &service, true), (End::Restarted, vec!["replace", "relaunch"]));
        assert!(service.made().calls.is_empty());

        copy.service_first = true;
        assert_eq!(run(&copy, &service, true), (End::Restarted, vec!["wait", "replace", "relaunch"]));
        service.made().release = refusal(false);
        assert_eq!(run(&copy, &service, true), (End::Restarted, vec!["replace", "relaunch"]));
        service.made().failure = Some("no answer".into());
        assert_eq!(run(&copy, &service, true), (End::Restarted, vec!["replace", "relaunch"]));
    }
}
