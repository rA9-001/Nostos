use std::path::PathBuf;

/// A folder of the test's own, gone with it.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("nostos-games-{}", nostos_core::id::new_id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    /// A file of so many megabytes that takes up none.
    pub fn file(&self, relative: &str, megabytes: u64) -> String {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path).unwrap().set_len(megabytes << 20).unwrap();
        path.to_str().unwrap().to_string()
    }

    pub fn text(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
