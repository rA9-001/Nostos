//! Shared by the tests of this crate.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nostos_core::Error;
use nostos_core::log::{Log, LogLevel, LogSink};

/// A folder of its own for one test, deleted when it is dropped.
pub struct TestFolder(PathBuf);

pub fn folder(name: &str) -> TestFolder {
    let path = std::env::temp_dir().join("nostos-tests").join(format!("service {name} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TestFolder(path)
}

impl Deref for TestFolder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Keeps what is logged, a line each: "INFO started".
#[derive(Clone, Default)]
pub struct Lines(Arc<Mutex<Vec<String>>>);

impl Lines {
    pub fn log(&self) -> Log {
        Log::new(self.clone())
    }

    pub fn has(&self, text: &str) -> bool {
        self.0.lock().unwrap().iter().any(|line| line.contains(text))
    }
}

impl LogSink for Lines {
    fn log(&self, level: LogLevel, message: &str, error: Option<&Error>) {
        let error = error.map(|e| format!(": {e}")).unwrap_or_default();
        self.0.lock().unwrap().push(format!("{level:?} {message}{error}"));
    }
}
