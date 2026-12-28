//! A folder of its own for each test, gone afterwards.

use crate::files;

pub struct Folder(String);

impl Folder {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("nostos-apps-{}", nostos_core::id::new_id()));
        std::fs::create_dir_all(&path).unwrap();
        // Windows may give the folder by its short name, as it does on GitHub's machines.
        Self(files::full(&files::text(path)).unwrap())
    }

    pub fn root(&self) -> &str {
        &self.0
    }

    pub fn path(&self, relative: &str) -> String {
        files::join(&self.0, relative)
    }

    pub fn folder(&self, relative: &str) -> String {
        let path = self.path(relative);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// Writes a file of so many bytes, with the folders above it.
    pub fn file(&self, relative: &str, bytes: usize) -> String {
        let path = self.path(relative);
        std::fs::create_dir_all(files::folder_of(&path).unwrap()).unwrap();
        std::fs::write(&path, vec![b'x'; bytes]).unwrap();
        path
    }

    /// A junction, which needs no rights to make.
    pub fn junction(&self, relative: &str, target: &str) -> String {
        let path = self.path(relative);
        let made = nostos_sys::tool::run_default("cmd.exe", &["/c", "mklink", "/J", &path, target]);
        assert!(made.unwrap().ok(), "could not make a junction");
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
