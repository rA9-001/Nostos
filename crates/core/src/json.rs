//! Helpers for the file and wire formats, which are older than this code and must not change.

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::Result;

/// `#[serde(default, deserialize_with = "nostos_core::json::null_default")]`: a missing field and
/// an explicit `null` both become the default.
pub fn null_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Blanks out comments and trailing commas, for files people edit by hand. Lengths and line
/// breaks are kept, so an error still names the right line and column.
pub fn strip_comments(text: &str) -> String {
    let mut out = text.trim_start_matches('\u{feff}').as_bytes().to_vec();
    let (mut i, n) = (0, out.len());
    let mut comma: Option<usize> = None;
    while i < n {
        match out[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < n && out[i] != b'"' {
                    i += if out[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'/' if i + 1 < n && out[i + 1] == b'/' => {
                while i < n && out[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if i + 1 < n && out[i + 1] == b'*' => {
                while i < n && !(out[i] == b'*' && i + 1 < n && out[i + 1] == b'/') {
                    if out[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                }
                for b in out.iter_mut().skip(i).take(2) {
                    *b = b' ';
                }
                i += 2;
            }
            b',' => {
                comma = Some(i);
                i += 1;
            }
            b']' | b'}' => {
                if let Some(at) = comma.take() {
                    out[at] = b' ';
                }
                i += 1;
            }
            b => {
                if !b.is_ascii_whitespace() {
                    comma = None;
                }
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Reads hand-edited JSON: comments and trailing commas are fine.
pub fn from_lenient<T: DeserializeOwned>(text: &str) -> Result<T> {
    Ok(serde_json::from_str(&strip_comments(text))?)
}

/// Writes a file in one step, so a reader never finds half of it: beside it first, then in its
/// place.
pub fn replace_file(path: &Path, content: &[u8]) -> Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    std::fs::write(&temp, content)?;
    Ok(std::fs::rename(&temp, path)?)
}

/// [`replace_file`] with indented JSON.
pub fn write_file(path: &Path, value: &impl Serialize) -> Result<()> {
    replace_file(path, &serde_json::to_vec_pretty(value)?)
}

/// Object keys with their first letter upper-cased, so `tweakId` and `TweakId` both match a
/// `rename_all = "PascalCase"` struct. Does not descend into the keys listed in `keep`, whose
/// values are dictionaries with names of their own.
pub fn pascal_keys(value: Value, keep: &[&str]) -> Value {
    recase(value, keep, |c| c.to_ascii_uppercase())
}

/// The same towards `rename_all = "camelCase"`.
pub fn camel_keys(value: Value, keep: &[&str]) -> Value {
    recase(value, keep, |c| c.to_ascii_lowercase())
}

fn recase(value: Value, keep: &[&str], case: fn(&char) -> char) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(|v| recase(v, keep, case)).collect(),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, v)| {
                    let mut chars = key.chars();
                    let name: String = chars.next().iter().map(case).chain(chars).collect();
                    let v = if keep.iter().any(|k| k.eq_ignore_ascii_case(&name)) { v } else { recase(v, keep, case) };
                    (name, v)
                })
                .collect::<Map<_, _>>(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_accepted() {
        let v: Value = from_lenient("\u{feff}{ // x\n \"a\": [1, 2, /* , */ ], \"b\": \"//,]\", }").unwrap();
        assert_eq!(v, serde_json::json!({"a": [1, 2], "b": "//,]"}));
    }

    #[test]
    fn keys_are_recased_but_dictionaries_are_left_alone() {
        let v = pascal_keys(serde_json::json!({"tweakId": 1, "options": {"level": "x"}}), &["Options"]);
        assert_eq!(v, serde_json::json!({"TweakId": 1, "Options": {"level": "x"}}));
    }
}
