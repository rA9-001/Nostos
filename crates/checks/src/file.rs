//! Reading and writing the small JSON files the app and the watcher share.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// What the file holds, or the default when it is missing, torn or not ours to read.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Writes the whole file through a temporary one, so a reader never sees half of it.
pub fn write<T: Serialize>(path: &Path, value: &T, pretty: bool) -> bool {
    let bytes = if pretty { serde_json::to_vec_pretty(value) } else { serde_json::to_vec(value) };
    let Ok(bytes) = bytes else { return false };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let temp = beside(path, ".tmp");
    fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path)).is_ok()
}

/// `health.json` -> `health.json.tmp`.
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
