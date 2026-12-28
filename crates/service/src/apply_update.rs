//! `apply-update`: puts a new build in the place of the installed one.
//!
//! It has two callers. The service itself, with no prompt: then this is the new build, started
//! from the folder it was unpacked into, which only administrators can write to, and the
//! installation is named. And the app of a folder installation, behind a prompt: then this is the
//! installed build, and what it is given lies where every program of the user can write. So that
//! one hands over the release's archive with its signature, and nothing is believed that does not
//! verify here, in memory, where nobody can change it any more.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nostos_core::log::{Log, LogLevel};
use nostos_core::updates::update_client::MAX_ASSET_BYTES;
use nostos_core::updates::update_source::{CHECKSUM_ASSET, SIGNATURE_ASSET, folder_asset};
use nostos_core::updates::{current_version, release_integrity, release_version};
use nostos_core::{Error, Result, paths, zip};
use nostos_sys::{crypto, paths as folders};
use nostos_system::removal::system_removal::is_inside;
use nostos_system::service_control::service_installer::{self, ServiceState};
use nostos_system::updates::update_installer::DISPLACED_SUFFIX;

use crate::file_log_sink::FileLogSink;
use crate::{complain, say, security};

pub const SERVICE_EXE: &str = "Nostos.Service.exe";
pub const APP_EXE: &str = "Nostos.exe";

/// Added to the name of a new file until it takes its place.
const INCOMING_SUFFIX: &str = ".new";

pub fn run(staged: Option<&str>, named: Option<&str>) -> Result<u8> {
    let Some(staged) = staged.map(Path::new).filter(|path| path.is_dir()) else {
        complain!("usage: {SERVICE_EXE} apply-update <staged-directory> [<installation>]");
        return Ok(2);
    };
    let target = named.map_or_else(folders::current_dir_of_exe, PathBuf::from);
    let _ = paths::ensure_created();
    let log = Log::new(FileLogSink::new(paths::logs_directory(), LogLevel::Info, true));

    if named.is_some() {
        let registered = service_installer::query_binary_path();
        let registered = registered.as_deref().and_then(Path::parent);
        // Only the service names an installation, and it has verified what it hands over. Anybody
        // else has to bring the signature.
        if !registered.is_some_and(|folder| folders::same(folder, &target)) || !security::is_system() {
            let target = target.display();
            log.error(format!("apply-update: '{target}' is not the folder the service runs from; refusing."), None);
            return Ok(2);
        }
        // The service is still answering the request that started this. Its answer has to leave
        // before it is stopped.
        std::thread::sleep(Duration::from_secs(2));
    }
    log.info(format!("apply-update: installing from {} into {}", staged.display(), target.display()));

    let files = if named.is_some() {
        files_in(staged)?
    } else {
        match signed_files(staged, release_integrity::SIGNING_PUBLIC_KEY_BASE64, current_version())? {
            Ok(files) => files,
            Err(why) => {
                log.error(format!("apply-update: {why}; refusing."), None);
                return Ok(2);
            }
        }
    };
    if !is_build(&files, &target) {
        complain!("'{}' does not look like a Nostos build; refusing.", staged.display());
        return Ok(2);
    }

    install(&files, &target, &InstalledService, &log).inspect_err(|e| {
        log.error("apply-update: failed; the installation is as it was", Some(e));
    })?;

    // This may be running from there, and then the next update clears it away.
    let _ = std::fs::remove_dir_all(staged);
    Ok(0)
}

/// A file of the new build: where it goes in the installation, and what is in it.
struct NewFile {
    name: PathBuf,
    content: Content,
}

enum Content {
    File(PathBuf),
    Bytes(Vec<u8>),
}

fn files_in(folder: &Path) -> Result<Vec<NewFile>> {
    fn add(folder: &Path, name: &Path, files: &mut Vec<NewFile>) -> Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let name = name.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                add(&entry.path(), &name, files)?;
            } else {
                files.push(NewFile { name, content: Content::File(entry.path()) });
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    add(folder, Path::new(""), &mut files)?;
    Ok(files)
}

/// The files of a release's folder archive, if the release key vouches for it: a folder with the
/// archive, the checksums and their signature, under the names they have in the release. Each is
/// read once, and what was read is what is checked and installed. The reason when it is refused.
fn signed_files(
    folder: &Path,
    public_key: &str,
    installed: release_version::Version,
) -> Result<std::result::Result<Vec<NewFile>, String>> {
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap_or_default();
    let (sums, signature) = (read(CHECKSUM_ASSET), release_integrity::decode_signature(&read(SIGNATURE_ASSET)));
    if !release_integrity::verify_checksums(&sums, &signature, public_key, crypto::verify_p256) {
        return Ok(Err(format!("'{}' is not signed by the key this build trusts", folder.display())));
    }
    // The archive's name carries the version, and is covered by the signature with the hash. An
    // older release is just as genuine, and may have a hole that has been closed since.
    let sums = String::from_utf8_lossy(&sums);
    let release = sums.split_whitespace().map(|word| word.trim_start_matches('*')).find_map(|name| {
        let version = release_version::parse(name.strip_prefix("Nostos-")?.strip_suffix("-win-x64.zip")?)?;
        (folder_asset(version) == name).then_some((name, version))
    });
    let Some((name, version)) = release else {
        return Ok(Err("the signed checksums name no archive with an installation".into()));
    };
    if !release_version::is_newer(installed, version) {
        return Ok(Err(format!("{version} is not newer than this installation ({installed})")));
    }
    let archive = read(name);
    let hash = crypto::hex(&crypto::sha256(&archive));
    if !release_integrity::expected_hash(&sums, name).is_some_and(|e| release_integrity::hashes_match(&e, &hash)) {
        return Ok(Err(format!("'{name}' does not match its signed hash")));
    }
    let mut files = Vec::new();
    for entry in zip::entries(&archive)?.iter().filter(|entry| !entry.is_folder()) {
        let content = Content::Bytes(entry.read(MAX_ASSET_BYTES as usize)?);
        files.push(NewFile { name: entry.name().into(), content });
    }
    Ok(Ok(files))
}

/// Without a service in it this is no update, and for a folder installation neither is one
/// without the app: half a build in place of a whole one is a broken installation. The one-file
/// download installs the service alone, so there it is the service alone.
fn is_build(files: &[NewFile], target: &Path) -> bool {
    let has = |name: &str| files.iter().any(|file| file.name == Path::new(name));
    has(SERVICE_EXE) && (has(APP_EXE) || !target.join(APP_EXE).is_file())
}

/// The service as an update sees it, so that tests can stand in for it.
trait ServiceControl {
    fn is_running(&self) -> bool;
    fn stop(&self) -> Result<()>;
    /// Points the registration at this file.
    fn register(&self, executable: &Path) -> Result<()>;
    fn start(&self) -> Result<()>;
}

struct InstalledService;

impl ServiceControl for InstalledService {
    fn is_running(&self) -> bool {
        service_installer::query_state() == ServiceState::Running
    }

    fn stop(&self) -> Result<()> {
        say!("Stopping the service...");
        service_installer::stop()
    }

    fn register(&self, executable: &Path) -> Result<()> {
        service_installer::install(executable, None)
    }

    fn start(&self) -> Result<()> {
        service_installer::start()
    }
}

/// Puts the new files in place and restarts the service. On any failure the old build is put back
/// and started again: a PC without its service is worse than one that is a version behind.
fn install(files: &[NewFile], target: &Path, service: &dyn ServiceControl, log: &Log) -> Result<()> {
    // Everything that can take long or run out of space happens while the old build still runs.
    let mut swap = Swap::prepare(files, target)?;

    let was_running = service.is_running();
    let result = (|| {
        if was_running {
            service.stop()?;
        }
        swap.trade()?;
        log.info(format!("apply-update: replaced {} file(s) in {}.", files.len(), target.display()));

        // Registered again and not only started: the registration holds a full path, and a folder
        // that was moved would leave it pointing at nothing. At the installation's copy, never at
        // this one, which may run from the folder it was unpacked into.
        service.register(&target.join(SERVICE_EXE))?;
        if was_running { service.start() } else { Ok(()) }
    })();
    if result.is_err() {
        swap.undo();
        if was_running {
            let _ = service.start();
        }
        return result;
    }
    if was_running {
        log.info(format!("apply-update: service {}", service_installer::query_state()));
    }
    swap.finish();
    Ok(())
}

/// New files on their way into the place of old ones.
///
/// Windows does not let a running program be overwritten or deleted, this one among them, but it
/// can be renamed. So the new files are written beside the old ones, and then each old one is
/// renamed out of the way and the new one into its place.
struct Swap(Vec<Place>);

struct Place {
    path: PathBuf,
    incoming: PathBuf,
    /// Where the old file is, once it was moved.
    displaced: Option<PathBuf>,
    /// The new file has taken its place.
    done: bool,
}

impl Swap {
    fn prepare(files: &[NewFile], target: &Path) -> Result<Self> {
        let mut swap = Self(Vec::with_capacity(files.len()));
        let written = files.iter().try_for_each(|file| {
            let path = std::path::absolute(target.join(&file.name))?;
            if !is_inside(&path, target) {
                return Err(Error::invalid(format!("'{}' points outside the installation.", file.name.display())));
            }
            std::fs::create_dir_all(path.parent().unwrap_or(target))?;
            let incoming = with_suffix(&path, INCOMING_SUFFIX);
            swap.0.push(Place { path, incoming: incoming.clone(), displaced: None, done: false });
            match &file.content {
                Content::File(source) => std::fs::copy(source, incoming).map(drop)?,
                Content::Bytes(bytes) => std::fs::write(incoming, bytes)?,
            }
            Ok(())
        });
        if written.is_err() {
            swap.undo();
        }
        written.map(|()| swap)
    }

    fn trade(&mut self) -> Result<()> {
        for place in &mut self.0 {
            if place.path.exists() {
                let displaced = free_name(&place.path);
                persistently(|| std::fs::rename(&place.path, &displaced))?;
                place.displaced = Some(displaced);
            }
            persistently(|| std::fs::rename(&place.incoming, &place.path))?;
            place.done = true;
        }
        Ok(())
    }

    /// Leaves the folder as it was.
    fn undo(&mut self) {
        for place in self.0.iter().rev() {
            let _ = std::fs::remove_file(&place.incoming);
            if place.done && place.displaced.is_none() {
                let _ = std::fs::remove_file(&place.path);
            }
            if let Some(displaced) = &place.displaced {
                // Over the new one. If that already runs, it goes aside first.
                if persistently(|| std::fs::rename(displaced, &place.path)).is_err() {
                    let _ = std::fs::rename(&place.path, &place.incoming);
                    let _ = std::fs::rename(displaced, &place.path);
                }
            }
        }
        self.0.clear();
    }

    /// Deletes the old files. One that still runs is left to the next start of the app, or to the
    /// next update.
    fn finish(self) {
        let own = folders::current_exe();
        for Place { path, displaced, .. } in &self.0 {
            let Some(displaced) = displaced else { continue };
            let delete = || std::fs::remove_file(displaced);
            // The service reports that it stopped a moment before its process is gone.
            let _ = if folders::same(path, &own) { delete() } else { persistently(delete) };
        }
    }
}

/// Virus scanners open new files and programs on their way out hold old ones, both for a moment.
fn persistently(action: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..20 {
        if action().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    action()
}

/// "Nostos.exe.old", or "Nostos.exe.2.old" while the last update's still runs. What is left from
/// earlier updates is deleted on the way.
fn free_name(path: &Path) -> PathBuf {
    let numbered = (2..).map(|n| with_suffix(path, &format!(".{n}{DISPLACED_SUFFIX}")));
    std::iter::once(with_suffix(path, DISPLACED_SUFFIX))
        .chain(numbered)
        .find(|name| std::fs::remove_file(name).is_ok() || !name.exists())
        .unwrap_or_default()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests;
