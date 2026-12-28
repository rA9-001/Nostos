//! What this program last wrote into the profiles folder, so it can tell its own files from the
//! person's.
//!
//! The folder holds two kinds of file that look alike: the profiles Nostos comes with, and those
//! somebody wrote or edited. A new release may replace the first kind and must not touch the
//! second. So the hash of every file written here is kept, and a file that still matches is one
//! nobody has touched. Going by name would undo edits, which people are invited to make.
//!
//! Losing this record is safe in the direction that matters: every profile then looks edited,
//! and nothing is overwritten.

use std::collections::BTreeMap;
use std::path::PathBuf;

use nostos_core::{json, paths};
use nostos_sys::crypto;

#[derive(Default)]
pub struct ShippedState(BTreeMap<String, String>);

fn path() -> PathBuf {
    paths::root().join("shipped-profiles.json")
}

pub fn hash_of(content: &[u8]) -> String {
    crypto::hex(&crypto::sha256(content)).to_lowercase()
}

impl ShippedState {
    pub fn load() -> Self {
        let stored = std::fs::read(path()).ok().and_then(|text| serde_json::from_slice(&text).ok());
        Self(stored.unwrap_or_default())
    }

    pub fn was_written_by_us(&self, file_name: &str, current_hash: &str) -> bool {
        self.0
            .iter()
            .any(|(name, hash)| name.eq_ignore_ascii_case(file_name) && hash.eq_ignore_ascii_case(current_hash))
    }

    pub fn record(&mut self, file_name: &str, hash: String) {
        self.0.retain(|name, _| !name.eq_ignore_ascii_case(file_name));
        self.0.insert(file_name.into(), hash);
    }

    /// A failure costs only the next improvement to a profile, so it is not worth a word.
    pub fn save(&self) {
        let _ = paths::ensure_created().and_then(|()| json::write_file(&path(), &self.0));
    }
}
