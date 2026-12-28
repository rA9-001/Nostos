//! The background service and the watcher, carried inside `Nostos.exe` so that one file is the
//! whole download.

use std::path::Path;
use std::time::Duration;

use nostos_core::Result;
use nostos_sys::crypto::{sha256, sha256_reader};

/// A build made without them carries nothing, and says so where it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carried {
    Service,
    Watcher,
}

impl Carried {
    pub fn bytes(self) -> Option<&'static [u8]> {
        #[cfg(carries_service)]
        const SERVICE: Option<&[u8]> = Some(include_bytes!(env!("NOSTOS_SERVICE_EXE")));
        #[cfg(not(carries_service))]
        const SERVICE: Option<&[u8]> = None;
        #[cfg(carries_watcher)]
        const WATCHER: Option<&[u8]> = Some(include_bytes!(env!("NOSTOS_WATCH_EXE")));
        #[cfg(not(carries_watcher))]
        const WATCHER: Option<&[u8]> = None;
        match self {
            Self::Service => SERVICE,
            Self::Watcher => WATCHER,
        }
    }

    pub fn is_there(self) -> bool {
        self.bytes().is_some()
    }

    /// Whether the file at `path` is the one this build carries.
    pub fn is_current(self, path: &Path) -> bool {
        self.bytes().is_some_and(|carried| same_as(carried, path))
    }
}

pub fn same_as(carried: &[u8], path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    file.metadata().is_ok_and(|m| m.len() == carried.len() as u64)
        && sha256_reader(file).is_ok_and(|hash| hash == sha256(carried))
}

/// Written beside its place and moved there, so what is installed is always whole. The program
/// being replaced may still be on its way out, so the move gets five seconds.
pub fn write_to(carried: &[u8], path: &Path) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut incoming = path.as_os_str().to_owned();
    incoming.push(".new");
    std::fs::write(&incoming, carried)?;
    for _ in 0..20 {
        if std::fs::rename(&incoming, path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(std::fs::rename(&incoming, path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole_and_then_recognised() {
        let folder = std::env::temp_dir().join(format!("nostos-carried-{}", std::process::id()));
        let path = folder.join("deeper").join("x.exe");
        assert!(!same_as(b"one", &path));
        write_to(b"one", &path).unwrap();
        assert!(same_as(b"one", &path));
        assert!(!same_as(b"two", &path) && !same_as(b"longer", &path));
        write_to(b"two", &path).unwrap();
        assert!(same_as(b"two", &path));
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "nothing is left beside it");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
