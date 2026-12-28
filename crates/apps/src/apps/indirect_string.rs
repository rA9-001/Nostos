//! Resolves an MSIX package's display name out of its compiled resource index.
//!
//! A package stores its name as a reference, literally "ms-resource:AppStoreName", because the
//! real string depends on the language and lives in the package's resources.pri. The form the
//! registry holds is not the form `SHLoadIndirectString` accepts: it has to be rebuilt as
//! `@{<PackageFullName>?ms-resource://<PackageName>/resources/<Key>}` first.

use nostos_core::text::strip_prefix_ignore_case;
use nostos_sys::{from_wide, wide};
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::core::PCWSTR;

/// The resolved name, or `None` when the package cannot supply one. `stored` is whatever the
/// registry had.
pub(crate) fn resolve(package_full_name: &str, identity: &str, stored: &str) -> Option<String> {
    candidates(package_full_name, identity, stored)
        .iter()
        .filter_map(|c| load(c))
        .find(|text| !text.is_empty() && strip_prefix_ignore_case(text, "ms-resource:").is_none())
}

/// The forms worth trying, in order. A stored value that is already a full `ms-resource://` URI
/// needs only wrapping; a bare key needs the package name and the `resources/` path put back
/// around it. Both appear on an ordinary machine.
fn candidates(full_name: &str, identity: &str, stored: &str) -> Vec<String> {
    if stored.starts_with("@{") {
        return vec![stored.to_string()];
    }
    if strip_prefix_ignore_case(stored, "ms-resource://").is_some() {
        return vec![format!("@{{{full_name}?{stored}}}")];
    }
    let key = strip_prefix_ignore_case(stored, "ms-resource:").map_or(stored, |k| k.trim_start_matches('/'));
    vec![
        format!("@{{{full_name}?ms-resource://{identity}/resources/{key}}}"),
        format!("@{{{full_name}?ms-resource://{identity}/{key}}}"),
    ]
}

fn load(source: &str) -> Option<String> {
    let source = wide(source);
    let mut buffer = [0u16; 1024];
    unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buffer, None) }.ok()?;
    Some(from_wide(&buffer))
}

#[cfg(test)]
mod tests {
    use super::candidates;

    #[test]
    fn a_reference_is_rebuilt_into_the_form_windows_accepts() {
        for (stored, expected) in [
            ("@{already}", vec!["@{already}"]),
            ("ms-resource://A.B/x", vec!["@{A.B_1?ms-resource://A.B/x}"]),
            ("ms-resource:/Name", vec!["@{A.B_1?ms-resource://A.B/resources/Name}", "@{A.B_1?ms-resource://A.B/Name}"]),
        ] {
            assert_eq!(candidates("A.B_1", "A.B", stored), expected);
        }
    }
}
