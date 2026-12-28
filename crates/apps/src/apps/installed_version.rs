//! The version a program's own files carry, for when the version Windows has on record is wrong.
//!
//! A program that updates itself does not always update its entry in the list of installed
//! programs. Rockstar Games Launcher is one: its files go to the new version, its entry keeps the
//! old one, and winget, which reads the entry, offers the same update for ever. The files say what
//! is actually installed.

use std::fmt;

use nostos_sys::version::FileVersion;

use super::installed_apps::InstalledApp;
use crate::{files, walk};

/// Two to four numbers, compared as .NET compares them: a part that was not written is less than
/// one that is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version([i32; 4]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = [-1; 4];
        let mut count = 0;
        for part in text.split('.') {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *parts.get_mut(count)? = part.parse().ok()?;
            count += 1;
        }
        (count >= 2).then_some(Self(parts))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.0[0], self.0[1])?;
        self.0[2..].iter().filter(|&&p| p >= 0).try_for_each(|p| write!(f, ".{p}"))
    }
}

/// A version at least `wanted` carried by one of the program's own files, or `None` when none
/// does. Only files whose version starts like the wanted one count, so a runtime the program
/// ships beside itself, with a version of its own, is not mistaken for it.
pub fn at_least(app: &InstalledApp, wanted: &str) -> Option<String> {
    let target = Version::parse(wanted)?;
    let newer = |file: String| {
        let found = from_file(&FileVersion::read(file)?.string("FileVersion")?)?;
        (found.0[..2] == target.0[..2] && found >= target).then(|| found.to_string())
    };

    let icon = app.icon_path.as_deref().and_then(|i| i.split(',').next()).map(|i| i.trim_matches(['"', ' ']));
    let icon = icon.filter(|i| is_exe(i) && files::file_exists(i));
    icon.and_then(|i| newer(i.to_string())).or_else(|| {
        let folder = app.install_location.as_deref().filter(|f| !f.is_empty())?;
        let mut programs = Vec::new();
        walk::list_text(folder, |e| {
            let name = String::from_utf16_lossy(e.name());
            if !e.is_folder() && is_exe(&name) {
                programs.push(files::join(folder, &name));
            }
        });
        programs.into_iter().find_map(newer)
    })
}

pub(crate) fn is_exe(path: &str) -> bool {
    path.len() > 4 && path.as_bytes()[path.len() - 4..].eq_ignore_ascii_case(b".exe")
}

/// "1.0.111.3202", also when a file writes it "1, 0, 111, 3202" or with words after it.
fn from_file(text: &str) -> Option<Version> {
    let text = text.replace(", ", ".").replace(',', ".");
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    Version::parse(text[..end].trim_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn versions_are_read_the_way_files_write_them() {
        for (text, expected) in [
            ("1, 0, 111, 3202", Some("1.0.111.3202")),
            ("10.0.26100.1 (WinBuild.160101.0800)", Some("10.0.26100.1")),
            ("2.5", Some("2.5")),
            ("7", None),
            ("beta", None),
        ] {
            assert_eq!(from_file(text).map(|v| v.to_string()).as_deref(), expected, "{text}");
        }
        assert!(Version::parse("1.0") < Version::parse("1.0.0"));
        assert!(Version::parse("1.10") > Version::parse("1.9.9.9"));
        assert_eq!(Version::parse("1.2.3.4.5"), None);
    }

    #[test]
    fn a_programs_own_files_say_it_is_current_when_its_record_does_not() {
        let root = Folder::new();
        let program = root.path("notepad.exe");
        std::fs::copy(nostos_sys::paths::system32().join("notepad.exe"), &program).unwrap();
        // The copy's: the original takes its texts from a language file beside it.
        let version = from_file(&FileVersion::read(&program).unwrap().string("FileVersion").unwrap()).unwrap();
        let [major, minor, ..] = version.0;
        let app = InstalledApp { install_location: Some(root.root().into()), ..Default::default() };

        assert_eq!(at_least(&app, &format!("{major}.{minor}.0.0")), Some(version.to_string()));
        assert_eq!(at_least(&app, &format!("{major}.{minor}.99999.0")), None);
        assert_eq!(at_least(&app, &format!("{}.0", major + 1)), None);
        assert_eq!(at_least(&app, "newest"), None);
    }
}
