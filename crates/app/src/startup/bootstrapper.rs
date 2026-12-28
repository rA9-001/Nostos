//! Makes the installation right before the window opens, and says what it did: the data folder,
//! the profiles, the background service, the connection. Every step is safe to repeat, and none
//! of them can keep the window from opening.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nostos_core::settings::AppSettings;
use nostos_core::updates::current_version;
use nostos_core::{ErrorKind, Result, Timestamp, json, paths};
use nostos_machine::services::system_info::{self, SmartAppControlState};
use nostos_sys::process;
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use nostos_system::service_control::service_installer::{self, ServiceState};
use serde::Serialize;

use super::shipped_state::{ShippedState, hash_of};
use super::{StartupStep, StepId, StepStatus, embedded_service};
use crate::backends::{Backend, LocalBackend, ServiceBackend, SplitBackend};
use crate::kit::{t, tf};

const PROFILES: [(&str, &[u8]); 2] = [
    ("recommended.json", include_bytes!("../../../../profiles/recommended.json")),
    ("security.json", include_bytes!("../../../../profiles/security.json")),
];
/// Profiles earlier releases put there that no longer mean anything, set aside whoever wrote them.
const SUPERSEDED: [&str; 3] = ["conservative.json", "competitive.json", "streaming.json"];
/// And those that are only set aside when nobody edited them.
const RETIRED: [&str; 3] = ["basic.json", "intermediate.json", "expert.json"];

pub struct BootstrapResult {
    /// `None` only when even the engine in this process could not start.
    pub backend: Result<Arc<dyn Backend>>,
    pub service_ready: bool,
    pub service_needs_repair: bool,
    /// A sentence for the banner.
    pub notice: Option<String>,
}

pub struct Bootstrapper<'a> {
    /// Set the service up even though it was declined before, or repair what is there.
    pub force_service_setup: bool,
    pub report: &'a dyn Fn(StartupStep),
}

/// What the service step found out.
struct Service {
    status: StepStatus,
    notice: Option<String>,
    needs_repair: bool,
}

impl Bootstrapper<'_> {
    pub fn run(&self) -> BootstrapResult {
        self.prepare_storage();
        self.seed_profiles();
        let service = self.ensure_service();
        self.connect(service)
    }

    fn say(&self, id: StepId, status: StepStatus, detail: impl Into<String>) {
        (self.report)(StartupStep { id, status, detail: detail.into() });
    }

    // ------------------------------------------------------ data and profiles

    fn prepare_storage(&self) {
        // The graphics libraries that versions up to 0.8 unpacked: 18 MB nothing loads any more.
        let _ = std::fs::remove_dir_all(paths::unpacked_libraries());
        self.say(StepId::Data, StepStatus::Running, "");
        let existed = paths::root().is_dir();
        match paths::ensure_created() {
            Ok(()) => {
                let status = if existed { StepStatus::Ok } else { StepStatus::Fixed };
                self.say(StepId::Data, status, paths::root().to_string_lossy());
            }
            Err(e) => self.say(StepId::Data, StepStatus::Failed, e.to_string()),
        }
    }

    fn seed_profiles(&self) {
        self.say(StepId::Profiles, StepStatus::Running, "");
        let folder = paths::profiles_directory();
        match write_profiles(&folder) {
            Ok(0) => {
                let count = std::fs::read_dir(&folder).into_iter().flatten().flatten();
                let count = count.filter(|f| f.path().extension().is_some_and(|e| e == "json")).count();
                self.say(StepId::Profiles, StepStatus::Ok, tf!("setup.profiles.existing", count));
            }
            Ok(written) => self.say(StepId::Profiles, StepStatus::Fixed, tf!("setup.profiles.installed", written)),
            Err(e) => self.say(StepId::Profiles, StepStatus::Failed, e.to_string()),
        }
    }

    // ------------------------------------------------------------- the service

    fn ensure_service(&self) -> Service {
        let end = |status, detail: &str, notice: Option<String>| {
            self.say(StepId::Service, status, t(detail));
            Service { status, notice, needs_repair: false }
        };
        self.say(StepId::Service, StepStatus::Running, "");
        if paths::is_portable() {
            return end(StepStatus::Skipped, "setup.service.portable", Some(t("notice.portable").into()));
        }

        let state = service_installer::query_state();
        let registration = Registration::inspect();
        let beside = find_service_executable();
        let carried = beside.is_none() && embedded_service::is_carried();
        let is_ours = matches!(registration, Registration::Ours);
        let stale = carried && state != ServiceState::NotInstalled && is_ours && !embedded_service::is_current();

        if stale && state == ServiceState::Running && self.update_service_quietly() {
            return end(StepStatus::Fixed, "setup.service.updated", None);
        }
        if state == ServiceState::Running && !stale && (is_ours || !self.force_service_setup) {
            let (detail, notice) = match &registration {
                Registration::Ours => ("setup.service.running", None),
                Registration::OtherCopy(folder) => {
                    ("setup.service.othercopy", Some(tf!("notice.service.othercopy", folder.as_str())))
                }
                Registration::Orphaned(folder) => {
                    ("setup.service.orphaned", Some(tf!("notice.service.orphaned", folder.as_str())))
                }
            };
            let needs_repair = matches!(registration, Registration::Orphaned(_));
            return Service { needs_repair, ..end(StepStatus::Ok, detail, notice) };
        }
        if !self.force_service_setup && !stale && decline_marker().exists() {
            let notice = t("notice.service.declined").into();
            return end(StepStatus::Skipped, "setup.service.declined", Some(notice));
        }

        // Installing needs administrator rights: the service program sets itself up when it lies
        // beside this one, and otherwise this file does it, started again elevated.
        let (program, argument) = match beside {
            Some(path) => (path, "setup"),
            None if carried => (nostos_sys::paths::current_exe(), embedded_service::SETUP_ARGUMENT),
            None => {
                let notice = t("notice.service.incomplete").into();
                return end(StepStatus::Failed, "setup.service.missingexe", Some(notice));
            }
        };
        let sid = ServiceConfiguration::current_user_sid().unwrap_or_default();
        if !matches!(process::run_elevated(&program, &[argument, &sid], true), Ok(0)) {
            record_decline();
            let notice = t("notice.service.uacdeclined").into();
            return end(StepStatus::Skipped, "setup.service.uacdeclined", Some(notice));
        }

        let is_running = || service_installer::query_state() == ServiceState::Running;
        let until = Instant::now() + Duration::from_secs(5);
        while !is_running() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        if !is_running() {
            let notice = t("notice.service.notrunning").into();
            return end(StepStatus::Failed, "setup.service.notrunning", Some(notice));
        }
        let detail = match (stale, is_ours) {
            (true, _) => "setup.service.updated",
            (false, true) => "setup.service.installed",
            (false, false) => "setup.service.repaired",
        };
        end(StepStatus::Fixed, detail, None)
    }

    /// Has a running service fetch this version itself, which needs no administrator prompt. It
    /// only takes a published release, checked against the release key, so this passes over
    /// versions it cannot find and people who switched update checks off.
    fn update_service_quietly(&self) -> bool {
        let version = current_version();
        let is_older = embedded_service::installed_version().is_some_and(|installed| installed < version);
        if !is_older || !AppSettings::load().update_checks_enabled() {
            return false;
        }
        self.say(StepId::Service, StepStatus::Running, t("setup.service.updating"));
        let answer = ServiceBackend::connect().and_then(|service| service.install_release(&version.to_string()));
        if !answer.is_ok_and(|a| a.started) {
            return false;
        }
        let until = Instant::now() + Duration::from_secs(180);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_secs(1));
            if service_installer::query_state() != ServiceState::Running {
                continue;
            }
            if embedded_service::is_current() {
                return true;
            }
            // It did update, just not to the bytes in this file: a build of one's own.
            if embedded_service::installed_version().is_some_and(|now| now >= version) {
                return false;
            }
        }
        false
    }

    // -------------------------------------------------------------- connecting

    fn connect(&self, service: Service) -> BootstrapResult {
        self.say(StepId::Connect, StepStatus::Running, "");
        let reachable = !paths::is_portable()
            && (!matches!(service.status, StepStatus::Skipped | StepStatus::Failed)
                || service_installer::query_state() == ServiceState::Running);
        // `connect` itself waits a few seconds for a service that has only just started.
        let over_pipe = if reachable { ServiceBackend::connect().ok() } else { None };
        let service_ready = over_pipe.is_some();
        let backend = LocalBackend::new().map(|local| match over_pipe {
            Some(over_pipe) => Arc::new(SplitBackend::new(over_pipe, local)) as Arc<dyn Backend>,
            None => Arc::new(local),
        });
        match &backend {
            Ok(backend) => self.say(StepId::Connect, StepStatus::Ok, backend.description()),
            Err(e) => self.say(StepId::Connect, StepStatus::Failed, e.to_string()),
        }
        BootstrapResult {
            backend,
            service_ready,
            service_needs_repair: service.needs_repair && !paths::is_portable(),
            notice: service.notice,
        }
    }
}

/// Whose service Windows has on its list. The others carry the folder it points into.
enum Registration {
    Ours,
    OtherCopy(String),
    /// The program it starts is gone.
    Orphaned(String),
}

impl Registration {
    fn inspect() -> Self {
        let Some(registered) = service_installer::query_binary_path() else { return Self::Ours };
        let folder = || registered.parent().unwrap_or(Path::new("")).to_string_lossy().into_owned();
        match service_executable() {
            _ if !registered.is_file() => Self::Orphaned(folder()),
            Some(ours) if !nostos_sys::paths::same(&registered, &ours) => Self::OtherCopy(folder()),
            _ => Self::Ours,
        }
    }
}

/// The service program that belongs to this copy: beside it, or where it installs the one it carries.
pub fn service_executable() -> Option<PathBuf> {
    find_service_executable().or_else(|| {
        let installed = embedded_service::install_path();
        (embedded_service::is_carried() || installed.is_file()).then_some(installed)
    })
}

pub fn find_service_executable() -> Option<PathBuf> {
    Some(nostos_sys::paths::current_dir_of_exe().join(embedded_service::EXE_NAME)).filter(|p| p.is_file())
}

/// Something about this PC worth a banner even when everything started.
pub fn environment_warning() -> Option<String> {
    (system_info::smart_app_control() == SmartAppControlState::Enforced).then(|| t("notice.smartappcontrol").into())
}

// ----------------------------------------------------------------- the profiles

/// Writes the profiles Nostos comes with, and leaves alone every file somebody edited. How many
/// were written.
fn write_profiles(folder: &Path) -> Result<usize> {
    std::fs::create_dir_all(folder)?;
    let mut state = ShippedState::load();
    let set_aside = |name: &str| {
        let _ = std::fs::rename(folder.join(name), folder.join(format!("{name}.superseded")));
    };
    SUPERSEDED.into_iter().for_each(set_aside);
    for name in RETIRED {
        if std::fs::read(folder.join(name)).is_ok_and(|old| state.was_written_by_us(name, &hash_of(&old))) {
            set_aside(name);
        }
    }

    let mut written = 0;
    for (name, content) in PROFILES {
        let path = folder.join(name);
        let hash = hash_of(content);
        match std::fs::read(&path) {
            Ok(current) if current == content => {}
            Ok(current) if !state.was_written_by_us(name, &hash_of(&current)) => continue,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {
                json::replace_file(&path, content)?;
                written += 1;
            }
        }
        state.record(name, hash);
    }
    state.save();
    Ok(written)
}

// ----------------------------------------------------------------- saying no

/// There once the administrator prompt was declined, so that it is asked once and not at every start.
fn decline_marker() -> PathBuf {
    paths::root().join("service-declined.json")
}

fn record_decline() {
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Marker {
        declined_utc: Timestamp,
        note: &'static str,
    }
    let note = "Delete this file, or use Enable background service in the app, to be asked again.";
    let _ = json::write_file(&decline_marker(), &Marker { declined_utc: Timestamp::now(), note });
}

pub fn clear_decline() -> Result<()> {
    match std::fs::remove_file(decline_marker()).map_err(nostos_core::Error::from) {
        Err(e) if e.kind != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one test of this program that needs a data folder, so nothing else can be using it.
    #[test]
    fn profiles_are_replaced_until_somebody_edits_them() {
        let root = std::env::temp_dir().join(format!("nostos-profiles-{}", std::process::id()));
        paths::use_portable_root(&root).unwrap();
        let folder = paths::profiles_directory();
        let read = |name: &str| std::fs::read(folder.join(name)).unwrap();

        assert_eq!(write_profiles(&folder).unwrap(), 2);
        assert_eq!(write_profiles(&folder).unwrap(), 0);

        // An older release's own file is replaced, an edited one is not.
        let mut state = ShippedState::load();
        std::fs::write(folder.join("recommended.json"), "older").unwrap();
        state.record("Recommended.json", hash_of(b"older"));
        std::fs::write(folder.join("basic.json"), "ours").unwrap();
        state.record("basic.json", hash_of(b"ours"));
        state.save();
        std::fs::write(folder.join("security.json"), "edited").unwrap();
        std::fs::write(folder.join("expert.json"), "edited").unwrap();
        std::fs::write(folder.join("streaming.json"), "whatever").unwrap();
        assert_eq!(write_profiles(&folder).unwrap(), 1);
        assert_eq!(read("recommended.json"), PROFILES[0].1);
        assert_eq!(read("security.json"), b"edited");
        assert_eq!(read("expert.json"), b"edited");
        assert_eq!(read("basic.json.superseded"), b"ours");
        assert_eq!(read("streaming.json.superseded"), b"whatever");
        std::fs::remove_dir_all(root).unwrap();
    }
}
