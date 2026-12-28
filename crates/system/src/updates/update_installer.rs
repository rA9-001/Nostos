//! Puts a downloaded release in place.
//!
//! Windows does not let a running executable be overwritten or deleted, but it can be renamed: the
//! program goes on running from the same file under its new name. So the old build is renamed out
//! of the way, the new one moved in, and the leftover deleted on the next start.
//!
//! Nothing is installed before everything is verified, and the check fails closed.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nostos_core::log::Log;
use nostos_core::updates::update_client::MAX_ASSET_BYTES;
use nostos_core::updates::{ReleaseInfo, UpdateClient, release_integrity, update_source};
use nostos_core::{Cancel, Error, Result, paths, zip};
use nostos_sys::{WinResult, crypto, process, wide};
use windows::Win32::Storage::FileSystem::{MOVEFILE_COPY_ALLOWED, MoveFileExW};
use windows::core::PCWSTR;

use crate::removal::system_removal::is_inside;

/// Which shape of installation is being updated, which decides how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// One `Nostos.exe`, replaced by swapping that file.
    SingleFile,
    /// A folder with the service beside the app, replaced whole.
    Folder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateOutcome {
    /// False means nothing was changed; `message` says why.
    pub applied: bool,
    pub message: String,
    /// The new build is in place and the running one is stale.
    pub needs_relaunch: bool,
}

/// What came of a download.
#[derive(Clone, Debug, PartialEq)]
pub enum Download {
    /// The file, and the release key vouches for it.
    Verified(PathBuf),
    /// Why there is none.
    Refused(String),
}

/// Added to the name of the displaced build.
pub const DISPLACED_SUFFIX: &str = ".old";

/// And to the new one's, until it takes its place.
const INCOMING_SUFFIX: &str = ".new";

const SERVICE_EXE: &str = "Nostos.Service.exe";
const UPDATED: &str = "Updated. Restart to run the new version.";

fn refused(message: impl Into<String>) -> UpdateOutcome {
    UpdateOutcome { applied: false, message: message.into(), needs_relaunch: false }
}

fn updated() -> UpdateOutcome {
    UpdateOutcome { applied: true, message: UPDATED.into(), needs_relaunch: true }
}

pub struct UpdateInstaller {
    log: Log,
    public_key: &'static str,
}

impl UpdateInstaller {
    pub fn new(log: Log) -> Self {
        Self { log, public_key: release_integrity::SIGNING_PUBLIC_KEY_BASE64 }
    }

    /// The folder the running build is in.
    pub fn install_directory() -> PathBuf {
        nostos_sys::paths::current_dir_of_exe()
    }

    /// Decided by whether the service is beside the app, because that is what changes the work: a
    /// service may be registered and running from there, with its files locked.
    pub fn kind() -> InstallKind {
        if Self::install_directory().join(SERVICE_EXE).is_file() {
            InstallKind::Folder
        } else {
            InstallKind::SingleFile
        }
    }

    /// Scratch space for downloads, in the app's own data folder.
    pub fn staging_directory() -> PathBuf {
        paths::root().join("update")
    }

    /// Removes the build an update displaced. Called on startup: at the end of an update that file
    /// is the program doing the deleting. One still in use goes on the launch after this one.
    pub fn clean_up_displaced_build() {
        clean_up(&nostos_sys::paths::current_exe(), Self::kind());
    }

    /// Downloads, verifies and installs a release. Until everything is verified nothing installed
    /// is touched, and a failure leaves the installed copy as it was.
    pub fn apply(
        &self,
        client: &UpdateClient,
        release: &ReleaseInfo,
        progress: &dyn Fn(f64),
        cancel: &Cancel,
    ) -> Result<UpdateOutcome> {
        let kind = Self::kind();
        let folder_asset = update_source::folder_asset(release.version);
        // Releases stopped carrying the folder archive in 0.6. An older folder install moves over
        // by hand, once.
        if kind == InstallKind::Folder && release.asset(&folder_asset).is_none() {
            return Ok(refused(format!(
                "Nostos {} comes as one file only. Download Nostos.exe from {} once, and it keeps itself up to date \
                 from then on.",
                release.version,
                update_source::RELEASES_PAGE
            )));
        }

        let staging = Self::staging_directory();
        std::fs::create_dir_all(&staging)?;
        let wanted = if kind == InstallKind::Folder { &folder_asset } else { update_source::PORTABLE_ASSET };
        let downloaded = match self.download_verified(client, release, wanted, &staging, progress, cancel)? {
            Download::Verified(file) => file,
            Download::Refused(why) => return Ok(refused(why)),
        };
        Ok(match kind {
            InstallKind::SingleFile => self.swap_single_file(&downloaded, &nostos_sys::paths::current_exe()),
            InstallKind::Folder => hand_over(client, release, &downloaded, &staging.join("staged")),
        })
    }

    /// Downloads one asset of a release into `directory` and proves it is the one the release key
    /// signed: the checksum file's signature against the key in this build, then the asset's hash
    /// against the checksum file. A file that fails is deleted, never returned.
    ///
    /// Shared by the app, which installs a single file, and the service, which updates itself.
    pub fn download_verified(
        &self,
        client: &UpdateClient,
        release: &ReleaseInfo,
        wanted: &str,
        directory: &Path,
        progress: &dyn Fn(f64),
        cancel: &Cancel,
    ) -> Result<Download> {
        let refuse = |why: String| Ok(Download::Refused(why));
        let Some(asset) = release.asset(wanted) else {
            return refuse(format!("Release {} has no '{wanted}' to download.", release.tag));
        };
        let (Some(sums), Some(signature)) =
            (release.asset(update_source::CHECKSUM_ASSET), release.asset(update_source::SIGNATURE_ASSET))
        else {
            return refuse(format!(
                "Release {} is not signed: it has no {} and {}. Refusing to install it.",
                release.tag,
                update_source::CHECKSUM_ASSET,
                update_source::SIGNATURE_ASSET
            ));
        };

        let sums = client.download_bytes(sums)?;
        let signature = client.download_bytes(signature)?;
        let signature = release_integrity::decode_signature(&signature);
        if !release_integrity::verify_checksums(&sums, &signature, self.public_key, crypto::verify_p256) {
            return refuse(
                "The release's checksum file is not signed by the key this build trusts. Nothing was installed. If \
                 you changed signing keys, download by hand once."
                    .into(),
            );
        }
        let Some(expected) = release_integrity::expected_hash(&String::from_utf8_lossy(&sums), &asset.name) else {
            return refuse(format!("'{}' is not listed in the signed checksums.", asset.name));
        };

        let downloaded = client.download(asset, directory, progress, cancel)?;
        // Read back from the disk: that is what gets installed.
        let actual = File::open(&downloaded).map_err(Error::from).and_then(crypto::sha256_reader);
        if !actual.is_ok_and(|hash| release_integrity::hashes_match(&expected, &crypto::hex(&hash))) {
            let _ = std::fs::remove_file(&downloaded);
            return refuse(format!("'{}' does not match its signed hash. Nothing was installed.", asset.name));
        }
        self.log.info(format!("update: verified {} for {}", asset.name, release.tag));
        Ok(Download::Verified(downloaded))
    }

    fn swap_single_file(&self, downloaded: &Path, current: &Path) -> UpdateOutcome {
        match swap(downloaded, current) {
            Ok(()) => {
                self.log.info(format!("update: replaced {}", current.display()));
                updated()
            }
            Err(e) => {
                let name = current.file_name().unwrap_or_default().to_string_lossy();
                refused(format!("Could not replace {name}: {}. Nothing was changed.", e.message.trim_end_matches('.')))
            }
        }
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Renames `current` aside and moves `downloaded` into its place, or leaves both as they were.
fn swap(downloaded: &Path, current: &Path) -> Result<()> {
    let displaced = with_suffix(current, DISPLACED_SUFFIX);
    let incoming = with_suffix(current, INCOMING_SUFFIX);
    for stale in [&displaced, &incoming] {
        if stale.exists() {
            std::fs::remove_file(stale)?;
        }
    }

    // Next to the target first. The data folder may be on another drive, and then this is a copy,
    // which can run out of space or be interrupted; what follows is two renames in one folder.
    if let Err(e) = move_file(downloaded, &incoming) {
        let _ = std::fs::remove_file(&incoming);
        return Err(e);
    }
    let traded = trade(&incoming, current, &displaced);
    if traded.is_err() {
        let _ = std::fs::remove_file(&incoming);
    }
    traded
}

fn trade(incoming: &Path, current: &Path, displaced: &Path) -> Result<()> {
    move_file(current, displaced)?;
    move_file(incoming, current).inspect_err(|_| {
        // Put it back: no Nostos.exe at all is far worse than a failed update. Whatever held the
        // move up, such as a virus scanner, may need a moment to let go.
        for _ in 0..20 {
            if move_file(displaced, current).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })
}

/// Never replaces an existing file, and works across drives.
fn move_file(from: &Path, to: &Path) -> Result<()> {
    let (from, to) = (wide(from), wide(to));
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_COPY_ALLOWED) }.win()
}

fn clean_up(executable: &Path, kind: InstallKind) {
    // A one-file copy is usually in Downloads, where any other "*.old" is somebody else's.
    for suffix in [DISPLACED_SUFFIX, INCOMING_SUFFIX] {
        let _ = std::fs::remove_file(with_suffix(executable, suffix));
    }
    if kind == InstallKind::SingleFile {
        return;
    }
    let folder = executable.parent().unwrap_or(executable);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().to_lowercase().ends_with(DISPLACED_SUFFIX);
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Leaves the swap to the elevated helper: only an administrator can stop the service that holds
/// its files open.
///
/// The helper gets the archive as it came, with its signature, and checks both again. Every
/// program of this user can write to this folder, so what is unpacked here proves nothing there.
fn hand_over(client: &UpdateClient, release: &ReleaseInfo, archive: &Path, staged: &Path) -> UpdateOutcome {
    if let Err(e) = gather(client, release, archive, staged) {
        return refused(format!("Could not unpack the update: {}", e.message));
    }

    let helper = UpdateInstaller::install_directory().join(SERVICE_EXE);
    match process::run_elevated(&helper, &["apply-update", &staged.to_string_lossy()], false) {
        Ok(0) => updated(),
        Ok(code) => refused(format!("The elevated updater failed (exit {code}).")),
        // A declined prompt is a decision, not an error.
        Err(e) if e.code == Some(1223) => {
            refused("Update cancelled: administrator approval is needed to replace the service.")
        }
        Err(_) => refused("Could not start the elevated updater."),
    }
}

fn gather(client: &UpdateClient, release: &ReleaseInfo, archive: &Path, staged: &Path) -> Result<()> {
    if staged.exists() {
        std::fs::remove_dir_all(staged)?;
    }
    std::fs::create_dir_all(staged)?;
    for name in [update_source::CHECKSUM_ASSET, update_source::SIGNATURE_ASSET] {
        let asset = release.asset(name).ok_or_else(|| Error::not_found(format!("the release has no {name}")))?;
        std::fs::write(staged.join(name), client.download_bytes(asset)?)?;
    }
    Ok(std::fs::rename(archive, staged.join(archive.file_name().unwrap_or_default()))?)
}

/// Unpacks an archive, refusing entries that point outside the destination: without that check a
/// malicious archive could write anywhere.
pub fn extract(archive: &Path, destination: &Path) -> Result<()> {
    std::fs::create_dir_all(destination)?;
    let archive = std::fs::read(archive)?;
    for entry in zip::entries(&archive)?.iter().filter(|e| !e.is_folder()) {
        let name = entry.name();
        let target = std::path::absolute(destination.join(&name))?;
        if !is_inside(&target, destination) {
            return Err(Error::invalid(format!("Archive entry '{name}' points outside the target folder.")));
        }
        std::fs::create_dir_all(target.parent().unwrap_or(destination))?;
        std::fs::write(&target, entry.read(MAX_ASSET_BYTES as usize)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TestFolder, test_folder};
    use nostos_core::updates::{HttpAnswer, ReleaseAsset, Transport};
    use std::process::{Command, Stdio};

    fn write(folder: &Path, name: &str, content: &[u8]) -> PathBuf {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> =
            std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_running_program_is_replaced_and_its_old_build_goes_later() {
        let folder = test_folder("swap-running");
        let current = folder.join("Nostos.exe");
        std::fs::copy(nostos_sys::paths::system32().join("ping.exe"), &current).unwrap();
        let mut running = Command::new(&current).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let downloaded = write(&folder, r"update\Nostos.exe", b"new");
        write(&folder, "Nostos.exe.old", b"older");

        let outcome = UpdateInstaller::new(Log::default()).swap_single_file(&downloaded, &current);
        let still_running = running.try_wait().unwrap().is_none();
        clean_up(&current, InstallKind::SingleFile);
        let while_running = folder.join("Nostos.exe.old").exists();
        running.kill().unwrap();
        running.wait().unwrap();

        assert_eq!(outcome, updated());
        assert!(still_running && while_running);
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        assert!(!downloaded.exists());
        clean_up(&current, InstallKind::SingleFile);
        assert_eq!(names(&folder), ["Nostos.exe", "update"]);
    }

    #[test]
    fn a_failed_swap_leaves_the_installed_copy_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = test_folder("swap-failed");
        let current = write(&folder, "Nostos.exe", b"installed");
        let intact = || std::fs::read(&current).unwrap() == b"installed" && names(&folder) == ["Nostos.exe"];

        // Nothing to move in, noticed before the swap and in the middle of it.
        assert!(swap(&folder.join("missing"), &current).is_err());
        assert!(intact());
        assert!(trade(&folder.join("missing"), &current, &folder.join("Nostos.exe.old")).is_err());
        assert!(intact());

        // The installed copy will not move.
        let elsewhere = test_folder("swap-failed-download");
        let downloaded = write(&elsewhere, "Nostos.exe", b"new");
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&current).unwrap();
        let outcome = UpdateInstaller::new(Log::default()).swap_single_file(&downloaded, &current);
        assert!(!outcome.applied && !outcome.needs_relaunch);
        assert!(outcome.message.starts_with("Could not replace Nostos.exe: "), "{}", outcome.message);
        assert!(outcome.message.ends_with(". Nothing was changed."));
        drop(held);
        assert!(intact());
    }

    #[test]
    fn only_a_folder_of_our_own_is_swept_for_old_files() {
        for (kind, left) in [
            (InstallKind::SingleFile, vec!["Nostos.exe", "letter.old", "old.txt"]),
            (InstallKind::Folder, vec!["Nostos.exe", "old.txt"]),
        ] {
            let folder = test_folder("clean-up");
            for name in ["Nostos.exe", "Nostos.exe.old", "Nostos.exe.new", "letter.old", "old.txt"] {
                write(&folder, name, b"x");
            }
            clean_up(&folder.join("Nostos.exe"), kind);
            assert_eq!(names(&folder), left);
        }
    }

    #[test]
    fn an_archive_windows_made_comes_out_as_it_went_in() {
        let folder = test_folder("extract");
        let text = "Nostos keeps a journal of every change. ".repeat(20_000).into_bytes();
        // Nothing to compress: the generator's output looks random.
        let mut seed = 1u32;
        let noise: Vec<u8> = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .take(300_000)
        .collect();
        let files: [(&str, &[u8]); 5] = [
            ("Nostos.exe", &noise),
            ("Nostos.Service.exe", &text),
            (r"profiles\Größe.json", b"{}"),
            (r"profiles\deep\empty.txt", b""),
            (r"docs\short.txt", b"x"),
        ];
        for (name, content) in files {
            write(&folder.join("in"), name, content);
        }
        let archive = folder.join("made.zip");
        let made = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Compress-Archive -Path in\\* -DestinationPath made.zip",
            ])
            .current_dir(&*folder)
            .env_remove("PSModulePath")
            .output()
            .unwrap();
        assert!(archive.is_file(), "{}", String::from_utf8_lossy(&made.stderr));
        assert!(std::fs::metadata(&archive).unwrap().len() < (noise.len() + text.len() / 10) as u64);

        let out = folder.join("out");
        write(&out, "Nostos.exe", b"an older one");
        extract(&archive, &out).unwrap();
        for (name, content) in files {
            assert!(std::fs::read(out.join(name)).unwrap() == content, "{name}");
        }
    }

    #[test]
    fn an_entry_that_points_outside_is_refused() {
        let folder = test_folder("extract-outside");
        for name in
            ["../evil.txt", r"..\evil.txt", "ok/../../evil.txt", "/evil.txt", r"C:\evil.txt", "../staged-2/evil.txt"]
        {
            let archive = write(&folder, "bad.zip", &zip::write(&[(name, b"x")]));
            let error = extract(&archive, &folder.join("staged")).unwrap_err();
            assert!(error.message.contains("points outside the target folder"), "{name}: {error}");
            assert_eq!(names(&folder), ["bad.zip", "staged"]);
            assert!(names(&folder.join("staged")).is_empty());
        }
        let archive = write(&folder, "bad.zip", b"not a zip");
        assert!(extract(&archive, &folder.join("staged")).is_err());
    }

    /// Hands out files by the last part of their address.
    struct Served(Vec<(String, Vec<u8>)>);

    impl Served {
        fn body(&self, url: &str) -> Result<Vec<u8>> {
            let name = url.rsplit('/').next().unwrap();
            self.0.iter().find(|(n, _)| n == name).map(|(_, b)| b.clone()).ok_or_else(|| Error::other("offline"))
        }
    }

    impl Transport for Served {
        fn get(&self, url: &str, _: &[(&str, &str)], _: usize) -> Result<HttpAnswer> {
            Ok(HttpAnswer { status: 200, headers: vec![], body: self.body(url)? })
        }

        fn download(&self, url: &str, to: &Path, _: u64, _: &dyn Fn(f64), _: &Cancel) -> Result<()> {
            Ok(std::fs::write(to, self.body(url)?)?)
        }
    }

    /// A key pair made for one test: the public half as the program holds it, and a signer.
    fn signer() -> (&'static str, impl Fn(&[u8]) -> Vec<u8>) {
        use windows::Win32::Security::Cryptography::*;
        let mut key = BCRYPT_KEY_HANDLE::default();
        let mut blob = [0u8; 72];
        unsafe {
            let mut size = 0;
            BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut key, 256, 0).ok().unwrap();
            BCryptFinalizeKeyPair(key, 0).ok().unwrap();
            BCryptExportKey(key, None, BCRYPT_ECCPUBLIC_BLOB, Some(&mut blob), &mut size, 0).ok().unwrap();
        }
        let mut info = crypto::base64_decode("MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE").unwrap();
        info.extend_from_slice(&blob[8..]);
        let sign = move |message: &[u8]| {
            let mut raw = [0u8; 64];
            let mut size = 0;
            unsafe {
                BCryptSignHash(key, None, &crypto::sha256(message), Some(&mut raw), &mut size, BCRYPT_FLAGS(0))
                    .ok()
                    .unwrap();
            }
            let mut der = Vec::new();
            for number in raw.chunks(32) {
                let number = &number[number.iter().take_while(|&&b| b == 0).count()..];
                let sign_byte = number[0] >> 7;
                der.extend([2, number.len() as u8 + sign_byte]);
                der.extend(vec![0; sign_byte.into()]);
                der.extend(number);
            }
            der.splice(0..0, [0x30, der.len() as u8]);
            base64_encode(&der).into_bytes()
        };
        (base64_encode(&info).leak(), sign)
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0u32, |n, &b| (n << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
            for i in 0..4 {
                let digit = DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char;
                text.push(if i <= chunk.len() { digit } else { '=' });
            }
        }
        text
    }

    #[test]
    fn a_download_is_returned_only_when_the_release_key_vouches_for_it() {
        let (public_key, sign) = signer();
        let (_, other_sign) = signer();
        let sums = format!("{}  Nostos.exe\n", crypto::hex(&crypto::sha256(b"new build"))).into_bytes();
        let signature = sign(&sums);

        let attempt = |files: &[(&str, &[u8])], listed: &[&str]| -> (TestFolder, Result<Download>) {
            let folder = test_folder("download");
            let release = ReleaseInfo {
                tag: "v9.0.0".into(),
                assets: listed
                    .iter()
                    .map(|name| ReleaseAsset {
                        name: name.to_string(),
                        download_url: format!("https://github.com/x/{name}"),
                        size_bytes: 1,
                    })
                    .collect(),
                ..Default::default()
            };
            let served = Served(files.iter().map(|(n, b)| (n.to_string(), b.to_vec())).collect());
            let installer = UpdateInstaller { log: Log::default(), public_key };
            let client = UpdateClient::new(served);
            let got = installer.download_verified(&client, &release, "Nostos.exe", &folder, &|_| {}, &Cancel::new());
            (folder, got)
        };
        const ALL: [&str; 3] = ["Nostos.exe", "SHA256SUMS.txt", "SHA256SUMS.txt.sig"];
        let files = |exe: &'static [u8], sums: &[u8], signature: &[u8]| {
            [(ALL[0], exe.to_vec()), (ALL[1], sums.to_vec()), (ALL[2], signature.to_vec())]
        };
        fn borrowed<'a>(files: &'a [(&'a str, Vec<u8>)]) -> Vec<(&'a str, &'a [u8])> {
            files.iter().map(|(n, b)| (*n, b.as_slice())).collect()
        }

        let (folder, got) = attempt(&borrowed(&files(b"new build", &sums, &signature)), &ALL);
        assert_eq!(got.unwrap(), Download::Verified(folder.join("Nostos.exe")));
        assert_eq!(std::fs::read(folder.join("Nostos.exe")).unwrap(), b"new build");

        let unlisted = b"# nothing here\n".to_vec();
        for (files, listed, reason) in [
            (files(b"new build", &sums, &signature), &ALL[1..], "has no 'Nostos.exe' to download"),
            (files(b"new build", &sums, &signature), &ALL[..2], "is not signed"),
            (files(b"new build", &sums, &other_sign(&sums)), &ALL[..], "not signed by the key this build trusts"),
            (files(b"new build", &unlisted, &signature), &ALL[..], "not signed by the key this build trusts"),
            (files(b"new build", &unlisted, &sign(&unlisted)), &ALL[..], "not listed in the signed checksums"),
            (files(b"tampered", &sums, &signature), &ALL[..], "does not match its signed hash"),
        ] {
            let (folder, got) = attempt(&borrowed(&files), listed);
            let Download::Refused(why) = got.unwrap() else { panic!("accepted: {reason}") };
            assert!(why.contains(reason), "{why}");
            assert!(names(&folder).is_empty());
        }

        // No connection is a failure, not a verdict on the release.
        assert!(attempt(&[], &ALL).1.is_err());
    }

    #[test]
    fn the_elevated_helper_gets_the_archive_with_its_signature() {
        let folder = test_folder("hand-over");
        let archive = write(&folder, "Nostos-9.0.0-win-x64.zip", b"archive");
        write(&folder, r"staged\left over.exe", b"from before");
        let asset = |name: &str| ReleaseAsset {
            name: name.into(),
            download_url: format!("https://github.com/x/{name}"),
            size_bytes: 1,
        };
        let names = [update_source::CHECKSUM_ASSET, update_source::SIGNATURE_ASSET];
        let release = ReleaseInfo { assets: names.map(asset).into(), ..Default::default() };
        let client = UpdateClient::new(Served(names.map(|n| (n.to_string(), n.as_bytes().to_vec())).into()));
        gather(&client, &release, &archive, &folder.join("staged")).unwrap();
        let files = [
            ("Nostos-9.0.0-win-x64.zip", &b"archive"[..]),
            (names[0], names[0].as_bytes()),
            (names[1], names[1].as_bytes()),
        ];
        for (name, content) in files {
            assert_eq!(std::fs::read(folder.join("staged").join(name)).unwrap(), content);
        }
        assert_eq!(std::fs::read_dir(folder.join("staged")).unwrap().count(), 3);
    }
}
