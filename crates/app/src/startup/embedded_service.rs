//! Installing the background service that this file carries.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nostos_core::Result;
use nostos_core::updates::Version;
use nostos_sys::version::FileVersion;
use nostos_system::service_control::service_installer::{self, ServiceState};

use super::carried_files::{self, Carried};

/// Runs this file again, elevated, to put the service in place.
pub const SETUP_ARGUMENT: &str = "--setup-service";
/// Writes the carried service into a folder. The service asks a downloaded release for its next
/// self this way.
pub const EXTRACT_ARGUMENT: &str = "--extract-service";
pub const EXE_NAME: &str = "Nostos.Service.exe";

pub fn install_directory() -> PathBuf {
    nostos_sys::paths::program_files().join("Nostos")
}

pub fn install_path() -> PathBuf {
    install_directory().join(EXE_NAME)
}

pub fn is_carried() -> bool {
    Carried::Service.is_there()
}

/// Whether the installed service is the one in this file.
pub fn is_current() -> bool {
    Carried::Service.is_current(&install_path())
}

/// Whether Windows starts the service from where this file installs it.
pub fn is_registered_here() -> bool {
    service_installer::query_binary_path().is_some_and(|p| nostos_sys::paths::same(&p, &install_path()))
}

pub fn installed_version() -> Option<Version> {
    version_of(&install_path())
}

pub fn version_of(path: &Path) -> Option<Version> {
    let [major, minor, build, _] = FileVersion::read(path)?.file_version()?;
    Some(Version(major.into(), minor.into(), build.into(), 0))
}

/// `--extract-service <dir>`. The exit code: 0 done, 1 failed, 2 nothing to do it with.
pub fn extract(directory: Option<&str>) -> i32 {
    let folder = directory.map(Path::new).filter(|d| d.is_dir());
    match (Carried::Service.bytes(), folder) {
        (Some(carried), Some(folder)) => carried_files::write_to(carried, &folder.join(EXE_NAME)).is_err() as i32,
        _ => 2,
    }
}

/// `--setup-service [sid]`, already elevated. The same exit codes.
pub fn set_up_elevated(allowed_sid: Option<&str>) -> i32 {
    match Carried::Service.bytes() {
        Some(carried) => set_up(carried, allowed_sid).is_err() as i32,
        None => 2,
    }
}

fn set_up(carried: &[u8], allowed_sid: Option<&str>) -> Result<()> {
    let target = install_path();
    let is_current = carried_files::same_as(carried, &target);
    if service_installer::query_state() == ServiceState::Running && !(is_current && is_registered_here()) {
        service_installer::stop()?;
        for _ in 0..40 {
            if !matches!(service_installer::query_state(), ServiceState::Running | ServiceState::Stopping) {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    if !is_current {
        carried_files::write_to(carried, &target)?;
    }
    service_installer::install(&target, allowed_sid)?;
    service_installer::start()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracting_needs_a_folder_that_is_there() {
        assert_eq!(extract(None), 2);
        assert_eq!(extract(Some(r"C:\no\such\folder")), 2);
    }

    #[test]
    fn a_files_version_is_read_and_a_missing_file_has_none() {
        assert!(version_of(&nostos_sys::paths::system32().join("notepad.exe")).unwrap() > Version(6, 0, 0, 0));
        assert_eq!(version_of(Path::new(r"C:\no\such.exe")), None);
    }
}
