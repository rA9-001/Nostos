//! Shared by the tests of this crate.

use nostos_core::id::new_id;
use nostos_core::tweak::{Options, TweakContext};
use nostos_sys::registry::{self, HKCU, Key, Value};

/// A key of its own for one test, removed afterwards. Not created until something writes to it.
pub struct TestKey {
    pub path: String,
}

impl TestKey {
    const ROOT: &str = r"Software\NostosTests";

    pub fn new() -> Self {
        Self { path: format!(r"{}\tweaks-{}", Self::ROOT, new_id()) }
    }

    /// For a JSON text.
    pub fn escaped(&self) -> String {
        self.path.replace('\\', r"\\")
    }

    pub fn set(&self, name: &str, value: u32) {
        registry::write(HKCU, &self.path, name, &Value::Dword(value)).unwrap();
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        registry::read_dword(HKCU, &self.path, name)
    }

    pub fn exists(&self) -> bool {
        registry::exists(HKCU, &self.path)
    }
}

impl Drop for TestKey {
    fn drop(&mut self) {
        if let Ok(root) = Key::open_write(HKCU, Self::ROOT) {
            let _ = root.delete_tree(&self.path[Self::ROOT.len() + 1..]);
        }
    }
}

pub fn with(options: &[(&str, &str)]) -> TweakContext {
    let options: Options = options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    TweakContext { options, ..Default::default() }
}
