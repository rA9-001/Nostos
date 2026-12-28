//! The parts of Nostos that manage Nostos on this PC: its service, its updates, its alerts and
//! its removal. Plus Windows Update, which works the same way.
#![cfg(windows)]

pub mod notifications;
pub mod removal;
pub mod service_control;
pub mod updates;
pub mod windows_update;

/// A fresh folder for one test, deleted when it is dropped.
#[cfg(test)]
pub(crate) struct TestFolder(std::path::PathBuf);

#[cfg(test)]
pub(crate) fn test_folder(name: &str) -> TestFolder {
    let path = std::env::temp_dir().join("nostos-tests").join(format!("system-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TestFolder(path)
}

#[cfg(test)]
impl std::ops::Deref for TestFolder {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
