//! Installs the latest Nostos release over this installation without asking anybody for
//! administrator rights: the service already has them.
//!
//! What the caller decides, and what it does not. The caller names a version and nothing else.
//! The service asks GitHub for the latest release itself, and goes on only when that is the
//! version named, is newer than this service, and carries checksums signed by the release key in
//! this build that the download matches. So the most that anybody who reaches the pipe can do is
//! install the newest genuine release a little sooner; no path, address or file of theirs is used.
//!
//! Where it unpacks. Into a new folder in LocalSystem's own profile that only SYSTEM and
//! administrators can touch. Nobody else can swap the files between the check and the copy.
//!
//! Two kinds of installation. A folder with the app and the service side by side, from the old
//! zip, is replaced whole from the release's folder archive, when it still has one. The one-file
//! download installs only the service, in `Program Files\Nostos`, and the window updates itself.
//! For that one the release's `Nostos.exe` is downloaded, verified the same way, and started with
//! `--extract-service` to hand over the service it carries.
//!
//! Replacing itself. A service cannot overwrite the file it runs from, so the last step is left to
//! the new build's own `Nostos.Service.exe apply-update`, started from the verified folder. It
//! stops this service, puts the new files in place and starts the service again. It has this
//! process's rights, so nothing asks. The caller has its answer before the service stops.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use nostos_core::id::new_id;
use nostos_core::ipc::SelfUpdateResult;
use nostos_core::log::Log;
use nostos_core::updates::update_source::{self, RELEASES_PAGE};
use nostos_core::updates::{ReleaseInfo, UpdateClient, current_version, release_version};
use nostos_core::{Cancel, Error, Result};
use nostos_sys::{WinResult, paths, wide};
use nostos_system::updates::update_installer::{self, Download, UpdateInstaller};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

use crate::apply_update::{APP_EXE, SERVICE_EXE};
use crate::security::SecurityDescriptor;

/// SYSTEM and administrators have full access to the folder and all that is made in it, nobody
/// else has any, and nothing is inherited.
const ADMINISTRATORS_ONLY: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// `Program Files\Nostos`, where the one-file download installs the service.
pub fn one_file_install_directory() -> PathBuf {
    paths::program_files().join("Nostos")
}

/// What the service keeps in LocalSystem's own profile, which ordinary users cannot write to.
pub fn system_state_root() -> PathBuf {
    paths::system32().join(r"config\systemprofile\AppData\Local\Nostos")
}

/// Everything short of an error in the transport is a refusal with a reason, for the caller and
/// for the log.
pub fn run(
    client: &UpdateClient,
    install: &Path,
    version: &str,
    log: &Log,
    cancel: &Cancel,
) -> Result<SelfUpdateResult> {
    let staging = paths::local_app_data().join(r"Nostos\self-update");
    match hand_over(client, install, &staging, version, log, cancel)? {
        Ok(version) => {
            let message = format!("installing {version}; the service restarts in a moment");
            Ok(SelfUpdateResult { started: true, message, ..Default::default() })
        }
        Err(reason) => {
            log.warn(format!("self-update refused: {reason}"));
            Ok(SelfUpdateResult { started: false, message: reason, ..Default::default() })
        }
    }
}

/// The version now being installed, or why there is none.
type Attempt<T> = Result<std::result::Result<T, String>>;

fn hand_over(
    client: &UpdateClient,
    install: &Path,
    staging: &Path,
    version: &str,
    log: &Log,
    cancel: &Cancel,
) -> Attempt<release_version::Version> {
    let folder_install = install.join(APP_EXE).is_file();
    if !folder_install && !paths::same(install, &one_file_install_directory()) {
        return Ok(Err(format!("this service is not running from a Nostos installation ({})", install.display())));
    }

    let status = client.check();
    if let Some(problem) = status.problem {
        return Ok(Err(format!("could not check for updates: {problem}")));
    }
    if let Some(refusal) = release_version::refusal_for(current_version(), status.latest.as_ref(), Some(version)) {
        return Ok(Err(refusal));
    }
    let Some(latest) = status.latest else { return Err(Error::other("there is no release to install")) };
    let archive = update_source::folder_asset(latest.version);
    if folder_install && latest.asset(&archive).is_none() {
        return Ok(Err(format!(
            "release {} comes as one file only; download Nostos.exe from {RELEASES_PAGE} once, and it keeps itself \
             up to date from then on",
            latest.tag
        )));
    }

    let folder = prepare_folder(staging)?;
    let staged = folder.join("staged");
    let ready = if folder_install {
        stage_folder(client, &latest, &archive, &folder, &staged, log, cancel)?
    } else {
        stage_service(client, &latest, &folder, &staged, log, cancel)?
    };
    if let Err(refusal) = ready {
        return Ok(Err(refusal));
    }

    let helper = staged.join(SERVICE_EXE);
    let started = Command::new(&helper)
        .arg("apply-update")
        .args([&staged, install])
        .current_dir(&staged)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    if let Err(e) = started {
        return Ok(Err(format!("could not start the update: {}", Error::from(e))));
    }
    log.info(format!("self-update: {} verified and unpacked; handing over to {}", latest.version, helper.display()));
    Ok(Ok(latest.version))
}

/// The app and the service, from the release's folder archive.
fn stage_folder(
    client: &UpdateClient,
    latest: &ReleaseInfo,
    name: &str,
    folder: &Path,
    staged: &Path,
    log: &Log,
    cancel: &Cancel,
) -> Attempt<()> {
    let archive = match download(client, latest, name, folder, log, cancel)? {
        Download::Verified(archive) => archive,
        Download::Refused(why) => return Ok(Err(why)),
    };
    let unpacked = update_installer::extract(&archive, staged).and_then(|()| Ok(std::fs::remove_file(&archive)?));
    if let Err(e) = unpacked {
        return Ok(Err(format!("could not unpack the update: {e}")));
    }
    let complete = [SERVICE_EXE, APP_EXE].iter().all(|name| staged.join(name).is_file());
    Ok(complete.then_some(()).ok_or_else(|| "the release archive does not contain a Nostos installation".into()))
}

/// The service alone, out of the release's `Nostos.exe`.
fn stage_service(
    client: &UpdateClient,
    latest: &ReleaseInfo,
    folder: &Path,
    staged: &Path,
    log: &Log,
    cancel: &Cancel,
) -> Attempt<()> {
    match download(client, latest, update_source::PORTABLE_ASSET, folder, log, cancel)? {
        Download::Verified(app) => {
            let extracted = extract_service(&app, staged, cancel);
            let _ = std::fs::remove_file(&app);
            extracted
        }
        Download::Refused(why) => Ok(Err(why)),
    }
}

fn download(
    client: &UpdateClient,
    latest: &ReleaseInfo,
    name: &str,
    folder: &Path,
    log: &Log,
    cancel: &Cancel,
) -> Result<Download> {
    UpdateInstaller::new(log.clone()).download_verified(client, latest, name, folder, &|_| {}, cancel)
}

/// Has a verified `Nostos.exe` write the service it carries into `staged`.
fn extract_service(app: &Path, staged: &Path, cancel: &Cancel) -> Attempt<()> {
    const LIMIT: Duration = Duration::from_secs(60);

    std::fs::create_dir_all(staged)?;
    let started = Command::new(app)
        .arg("--extract-service")
        .arg(staged)
        .current_dir(app.parent().unwrap_or(staged))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    let mut process = match started {
        Ok(process) => process,
        Err(e) => return Ok(Err(format!("could not start the downloaded release: {}", Error::from(e)))),
    };
    let until = Instant::now() + LIMIT;
    let ended = loop {
        if let Some(status) = process.try_wait()? {
            break status;
        }
        let cancelled = cancel.sleep(Duration::from_millis(50));
        if cancelled || Instant::now() >= until {
            let _ = process.kill();
            let _ = process.wait();
            cancel.check()?;
            return Ok(Err("the downloaded release did not hand over its service in time".into()));
        }
    };
    if !ended.success() {
        let code = ended.code().unwrap_or(-1);
        return Ok(Err(format!("the downloaded release could not hand over its service (exit code {code})")));
    }
    if !staged.join(SERVICE_EXE).is_file() {
        return Ok(Err("the downloaded release does not carry the background service".into()));
    }
    Ok(Ok(()))
}

/// A new, empty folder that only SYSTEM and administrators can touch. Earlier updates' folders
/// go first; one that a finishing helper still runs from is left for next time.
fn prepare_folder(root: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    for old in std::fs::read_dir(root)?.flatten() {
        let _ = std::fs::remove_dir_all(old.path());
    }
    let folder = root.join(new_id());
    let name = wide(&folder);
    let security = SecurityDescriptor::parse(ADMINISTRATORS_ONLY)?;
    // Created with its access rules, so that there is no moment without them.
    unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&security.attributes())) }.win()?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::{self, Lines};
    use nostos_core::updates::{HttpAnswer, Transport};
    use nostos_sys::from_pwstr;
    use windows::Win32::Foundation::HLOCAL;
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
    use windows::core::{Owned, PWSTR};

    fn access_rules(path: &Path) -> String {
        let name = wide(path);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let mut text = PWSTR::null();
        unsafe {
            let what = DACL_SECURITY_INFORMATION;
            let name = PCWSTR(name.as_ptr());
            GetNamedSecurityInfoW(name, SE_FILE_OBJECT, what, None, None, None, None, &mut descriptor).ok().unwrap();
            let descriptor = Owned::new(HLOCAL(descriptor.0));
            let descriptor = PSECURITY_DESCRIPTOR(descriptor.0);
            ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor, SDDL_REVISION_1, what, &mut text, None)
                .unwrap();
            let text = Owned::new(HLOCAL(text.0.cast()));
            from_pwstr(PWSTR(text.0.cast()))
        }
    }

    #[test]
    fn the_folder_is_new_and_for_administrators_only() {
        let root = test::folder("self-update");
        std::fs::create_dir_all(root.join(r"earlier\staged")).unwrap();
        std::fs::write(root.join(r"earlier\staged\Nostos.Service.exe"), b"old").unwrap();
        let folder = prepare_folder(&root).unwrap();
        assert_eq!(folder.parent().unwrap(), &*root);
        assert!(!root.join("earlier").exists());
        assert_eq!(access_rules(&folder), ADMINISTRATORS_ONLY);
        // Whoever runs this test is kept out as well, but owns the folder and may say otherwise.
        let icacls = paths::system32().join("icacls.exe");
        assert!(Command::new(icacls).arg(&folder).args(["/reset", "/q"]).output().unwrap().status.success());
    }

    /// GitHub, as far as the check goes. Nothing can be downloaded from it.
    struct Answers(&'static str);

    impl Transport for Answers {
        fn get(&self, url: &str, _: &[(&str, &str)], _: usize) -> Result<HttpAnswer> {
            if self.0.is_empty() || !url.contains("api.github.com") {
                return Err(Error::other("offline"));
            }
            Ok(HttpAnswer { status: 200, headers: vec![], body: self.0.into() })
        }

        fn download(&self, _: &str, _: &Path, _: u64, _: &dyn Fn(f64), _: &Cancel) -> Result<()> {
            Err(Error::other("offline"))
        }
    }

    const RELEASE: &str = r#"{"tag_name":"v99.0.0","name":"Nostos 99.0.0","body":"","html_url":"https://github.com/x",
        "draft":false,"prerelease":false,"published_at":"2026-12-01T00:00:00Z","assets":[]}"#;

    #[test]
    fn it_only_installs_the_version_that_really_is_the_latest() {
        let folder = test::folder("self-update-refusals");
        std::fs::write(folder.join(APP_EXE), b"app").unwrap();
        let elsewhere = test::folder("self-update-elsewhere");
        for (release, install, version, reason) in [
            (RELEASE, &elsewhere, "99.0.0", "this service is not running from a Nostos installation ("),
            ("", &folder, "99.0.0", "could not check for updates: "),
            (RELEASE, &folder, "98.0.0", "the latest release is 99.0.0, not 98.0.0"),
            (RELEASE, &folder, "", "the latest release is 99.0.0, not "),
            (RELEASE, &folder, "99.0.0", "release v99.0.0 comes as one file only; download Nostos.exe from "),
        ] {
            let staging = folder.join("staging");
            let client = UpdateClient::new(Answers(release));
            let attempt = hand_over(&client, install, &staging, version, &Log::default(), &Cancel::new());
            let refusal = attempt.unwrap().unwrap_err();
            assert!(refusal.starts_with(reason), "{refusal}");
        }

        // And the caller hears why.
        let lines = Lines::default();
        let client = UpdateClient::new(Answers(""));
        let result = run(&client, &elsewhere, "99.0.0", &lines.log(), &Cancel::new()).unwrap();
        assert!(!result.started && result.message.starts_with("this service is not running from"));
        assert!(lines.has("Warn self-update refused: this service is not running from"));
    }

    /// Programs every Windows has stand in for a release.
    #[test]
    fn a_release_that_does_not_hand_over_its_service_is_refused() {
        let folder = test::folder("extract-service");
        let system = paths::system32();
        let extract = |program: &Path| extract_service(program, &folder.join("staged"), &Cancel::new()).unwrap();
        assert!(extract(&folder.join("none.exe")).unwrap_err().starts_with("could not start the downloaded release: "));
        let failed = extract(&system.join("ping.exe")).unwrap_err();
        assert_eq!(failed, "the downloaded release could not hand over its service (exit code 1)");
        let nothing = extract(&system.join("whoami.exe"));
        assert!(nothing.is_err());

        std::fs::write(folder.join(r"staged\Nostos.Service.exe"), b"service").unwrap();
        assert_eq!(extract(&system.join("rundll32.exe")), Ok(()));
    }
}
