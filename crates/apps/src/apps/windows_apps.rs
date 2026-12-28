//! The apps Microsoft ships with Windows, as packages: which are here, and removing one.
//!
//! Removed for this account, the way Settings does it, not taken out of the Windows image: what is
//! removed can come back from the Store at any time, and nothing about Windows itself is altered.

use std::collections::HashSet;
use std::time::Duration;

use nostos_core::text::strip_prefix_ignore_case;
use nostos_sys::registry::{HKCU, Key};
use nostos_sys::tool;

use super::installed_apps::PACKAGE_REPOSITORY;
use super::package_assets;
use crate::files;

/// Names looked up whatever their case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NameSet(HashSet<String>);

impl NameSet {
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains(&name.to_lowercase())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<S: AsRef<str>> FromIterator<S> for NameSet {
    fn from_iter<I: IntoIterator<Item = S>>(names: I) -> Self {
        Self(names.into_iter().map(|n| n.as_ref().to_lowercase()).collect())
    }
}

/// The folder of each package installed for this account whose name `wanted` picks, when it is there.
fn packages(wanted: impl Fn(&str) -> bool) -> impl Iterator<Item = (String, String)> {
    let root = Key::open(HKCU, PACKAGE_REPOSITORY);
    let names = root.as_ref().map(Key::subkeys).unwrap_or_default();
    names.into_iter().filter(move |full| wanted(full)).filter_map(move |full| {
        let folder = root.as_ref()?.subkey(&full)?.string_expanded("PackageRootFolder")?;
        files::folder_exists(&folder).then_some((full, folder))
    })
}

/// The package names installed for this account, without version or publisher.
pub fn installed_names() -> NameSet {
    packages(|_| true).map(|(full, _)| full.split('_').next().unwrap_or_default().to_string()).collect()
}

/// The logo inside an installed package, or `None` when it is not here or ships none.
pub fn logo_of(name: &str) -> Option<String> {
    packages(|full| strip_prefix_ignore_case(full, name).is_some_and(|rest| rest.starts_with('_')))
        .find_map(|(full, folder)| package_assets::find_logo(&full, Some(&folder)))
}

/// Removes the package for this account. `None` when it went, or why it did not.
pub fn remove(name: &str) -> Option<String> {
    if !is_package_name(name) {
        return Some("not a package name".into());
    }
    let command = format!("Get-AppxPackage -Name '{name}' | Remove-AppxPackage -ErrorAction Stop");
    let arguments = ["-NoProfile", "-NonInteractive", "-Command", command.as_str()];
    // Windows takes its time over a large app; ten minutes is only for one that never answers.
    let Some(result) = tool::run(r"WindowsPowerShell\v1.0\powershell.exe", &arguments, Duration::from_secs(600)) else {
        return Some("PowerShell did not start".into());
    };
    if !installed_names().contains(name) {
        return None;
    }
    let reason = result.error.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from);
    Some(reason.unwrap_or_else(|| format!("PowerShell stopped with code {}", result.exit_code)))
}

/// Letters, digits and dots, the way Microsoft names its packages. The name ends up inside a
/// quoted PowerShell command, so nothing that could end the quote gets through.
fn is_package_name(name: &str) -> bool {
    (3..=101).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_package_name_gets_into_the_command() {
        for name in ["Microsoft.BingNews", "Clipchamp.Clipchamp", "MicrosoftCorporationII.QuickAssist", "A-1"] {
            assert!(is_package_name(name), "{name}");
        }
        for name in ["", "ab", "*", ".Hidden", "Microsoft.*", "x' | calc '", "a b c", "abc\n", "Mïcrosoft"] {
            assert!(!is_package_name(name), "{name:?}");
        }
        assert!(!is_package_name(&"a".repeat(102)));
    }

    #[test]
    fn names_are_known_whatever_their_case() {
        let names: NameSet = ["Microsoft.BingNews"].into_iter().collect();
        assert!(names.contains("microsoft.bingNEWS") && !names.contains("Microsoft.Bing"));
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn an_app_that_is_not_here_has_no_logo() {
        assert_eq!(logo_of("Contoso.NoSuchApp"), None);
        assert!(!installed_names().contains("Contoso.NoSuchApp"));
    }
}
