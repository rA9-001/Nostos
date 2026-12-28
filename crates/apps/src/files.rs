//! Paths as text, compared the way Windows compares them, and the few questions asked of the disk.
//!
//! Every guard on what may be removed is built from these, so they lean towards "the same place":
//! case, a trailing separator, forward slashes and 8.3 names must not hide a protected folder.

use std::path::{Path, PathBuf};

use nostos_core::Result;
use nostos_sys::{WinResult, from_wide, wide};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, GetLongPathNameW, INVALID_FILE_ATTRIBUTES, MOVE_FILE_FLAGS,
    MoveFileExW,
};
use windows::core::PCWSTR;

fn folded(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}

/// Two names or paths that differ at most in case.
pub fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right) || (!(left.is_ascii() && right.is_ascii()) && folded(left).eq(folded(right)))
}

pub fn starts_with(text: &str, prefix: &str) -> bool {
    rest_after(text, prefix).is_some()
}

fn rest_after<'a>(text: &'a str, prefix: &str) -> Option<impl Iterator<Item = char> + 'a> {
    let mut rest = folded(text);
    folded(prefix).all(|c| rest.next() == Some(c)).then_some(rest)
}

/// `path` is somewhere below `folder`, and not `folder` itself. `C:\cacheother` is not in `C:\cache`.
pub fn below(path: &str, folder: &str) -> bool {
    rest_after(path, trimmed(folder)).is_some_and(|mut rest| rest.next() == Some('\\') && rest.next().is_some())
}

/// `path` is `folder` or somewhere below it.
pub fn within(path: &str, folder: &str) -> bool {
    same(trimmed(path), trimmed(folder)) || below(path, folder)
}

pub fn trimmed(path: &str) -> &str {
    path.trim_end_matches('\\')
}

/// The registry is written by hand as often as by a tool: `C:/ProgramData/...` is real.
pub fn backslashed(path: &str) -> String {
    trimmed(&path.replace('/', "\\")).to_string()
}

/// The last part of a path.
pub fn name_of(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Everything before the last separator, or `None` when there is nothing above: a drive root or a
/// bare name.
pub fn folder_of(path: &str) -> Option<&str> {
    let at = path.rfind(['\\', '/'])?;
    let folder = path[..at].trim_end_matches(['\\', '/']);
    match folder.len() {
        0 => None,
        2 if folder.ends_with(':') => (at + 1 < path.len()).then(|| &path[..3]),
        _ => Some(folder),
    }
}

/// A whole drive or network share.
pub fn is_root(path: &str) -> bool {
    let path = trimmed(path);
    match path.strip_prefix(r"\\") {
        Some(share) => share.matches('\\').count() < 2,
        None => path.len() <= 2 && path.ends_with(':'),
    }
}

/// Whether Windows would look a path up as it stands rather than along the search path.
pub fn is_rooted(path: &str) -> bool {
    path.starts_with(['\\', '/']) || path.as_bytes().get(1) == Some(&b':')
}

/// The full, normalised path: `..` resolved, one kind of separator, 8.3 names written out. Without
/// that last step `C:\PROGRA~1` would walk past every rule about Program Files.
pub fn full(path: &str) -> Result<String> {
    let full = std::path::absolute(path)?.to_string_lossy().into_owned();
    Ok(if full.contains('~') { long_name(&full) } else { full })
}

fn long_name(path: &str) -> String {
    // The end of the path may not exist; what does exist above it still has a long name.
    let mut known = path;
    loop {
        let name = wide(known);
        let mut buffer = [0u16; 1024];
        let length = unsafe { GetLongPathNameW(PCWSTR(name.as_ptr()), Some(&mut buffer)) } as usize;
        if length > 0 && length < buffer.len() {
            return from_wide(&buffer) + &path[known.len()..];
        }
        match folder_of(known) {
            Some(parent) if parent.len() < known.len() => known = trimmed(parent),
            _ => return path.to_string(),
        }
    }
}

/// UTF-16 for a Windows call, in the form that has no length limit where one would matter.
pub fn wide_path(path: &str) -> Vec<u16> {
    if path.len() < 240 || path.starts_with(r"\\?\") {
        return wide(path);
    }
    let full = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    wide(verbatim(&full.to_string_lossy()))
}

pub fn verbatim(full: &str) -> String {
    if full.starts_with(r"\\?\") || full.starts_with(r"\\.\") {
        full.to_string()
    } else if let Some(share) = full.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{share}")
    } else {
        format!(r"\\?\{full}")
    }
}

/// The attributes, asked without opening anything: opening fails for the Store's launchers and
/// for files another program holds, and those are there all the same.
pub fn attributes(path: &str) -> Option<u32> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let name = wide_path(path);
    let found = unsafe { GetFileAttributesW(PCWSTR(name.as_ptr())) };
    (found != INVALID_FILE_ATTRIBUTES).then_some(found)
}

pub fn file_exists(path: &str) -> bool {
    attributes(path).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY.0 == 0)
}

pub fn folder_exists(path: &str) -> bool {
    attributes(path).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
}

/// Renames a folder. Fails when the new name is taken or on another drive; `std::fs::rename`
/// would replace an empty folder that is in the way.
pub fn move_folder(from: &str, to: &str) -> Result<()> {
    let (from, to) = (wide_path(from), wide_path(to));
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.win()
}

pub fn text(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

/// `parent\child`, whether or not the parent ends in a separator.
pub fn join(parent: &str, child: &str) -> String {
    format!("{}\\{child}", trimmed(parent))
}

/// Strips what cannot be in a file name, which is also what could lead out of a folder.
pub fn is_invalid_in_name(c: char) -> bool {
    c < ' ' || matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_holds_what_is_below_it_and_not_its_neighbours() {
        for (path, folder, inside) in [
            (r"C:\cache\a\b.txt", r"C:\cache", true),
            (r"c:\CACHE\a", r"C:\cache\", true),
            (r"C:\cache", r"C:\cache", false),
            (r"C:\cacheother\b.txt", r"C:\cache", false),
            (r"C:\Users\JÖRG\x", r"C:\Users\jörg", true),
        ] {
            assert_eq!(below(path, folder), inside, "{path} in {folder}");
        }
        assert!(within(r"C:\cache\", r"C:\cache"));
    }

    #[test]
    fn the_folder_above_is_found_as_text() {
        for (path, folder) in [
            (r"C:\a\b.exe", Some(r"C:\a")),
            ("C:/a/b/c.ico", Some("C:/a/b")),
            (r"C:\b.exe", Some(r"C:\")),
            (r"C:\", None),
            ("b.exe", None),
        ] {
            assert_eq!(folder_of(path), folder, "{path}");
        }
    }

    #[test]
    fn a_short_name_does_not_hide_where_a_path_leads() {
        let program_files = text(nostos_sys::paths::program_files());
        // Only drives that keep 8.3 names have one to resolve.
        if folder_exists(r"C:\PROGRA~1") && same(&program_files, r"C:\Program Files") {
            assert!(same(&full(r"C:\PROGRA~1\..\PROGRA~1\nothing here").unwrap(), r"C:\Program Files\nothing here"));
        }
        assert_eq!(full(r"C:\a\..\b/c").unwrap(), r"C:\b\c");
    }
}
