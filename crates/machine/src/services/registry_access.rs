//! Registry values with snapshot support.
//!
//! The snapshot keeps "the value was 20" apart from "there was no value", because they revert
//! differently: the first restores 20, the second deletes what was created. Conflating them is
//! how tools leave junk behind.

use std::fmt;

use nostos_core::{Error, Result};
use nostos_sys::registry::{self, Hive, Key, Value};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Points at one value: `HKLM`, the path below it, and the value's name (empty for the default value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryValueRef {
    pub hive: String,
    pub sub_key: String,
    pub name: String,
}

impl RegistryValueRef {
    pub fn new(hive: impl Into<String>, sub_key: impl Into<String>, name: impl Into<String>) -> Self {
        Self { hive: hive.into(), sub_key: sub_key.into(), name: name.into() }
    }
}

impl fmt::Display for RegistryValueRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\\{}\\{}", self.hive, self.sub_key, self.name)
    }
}

/// The types by the names the catalog and the journal use, which are .NET's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistryValueKind {
    #[default]
    String,
    ExpandString,
    MultiString,
    DWord,
    QWord,
    Binary,
    None,
    Unknown,
}

impl RegistryValueKind {
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "String" => Self::String,
            "ExpandString" => Self::ExpandString,
            "MultiString" => Self::MultiString,
            "DWord" => Self::DWord,
            "QWord" => Self::QWord,
            "Binary" => Self::Binary,
            "None" => Self::None,
            "Unknown" => Self::Unknown,
            _ => return Err(Error::invalid(format!("'{name}' is not a registry value type"))),
        })
    }
}

/// `None` when there is no such key or value; an error when Windows would not let it be read.
pub fn read(reference: &RegistryValueRef) -> Result<Option<Value>> {
    match Key::try_open(Hive::parse(&reference.hive)?, &reference.sub_key)? {
        Some(key) => key.try_get(&reference.name),
        None => Ok(None),
    }
}

/// `None` when it is absent, unreadable or not a DWORD.
pub fn read_dword(reference: &RegistryValueRef) -> Option<u32> {
    read(reference).ok()??.as_dword()
}

pub fn write(reference: &RegistryValueRef, value: &Value) -> Result<()> {
    registry::write(Hive::parse(&reference.hive)?, &reference.sub_key, &reference.name, value)
}

/// Fine when there is nothing to delete.
pub fn delete_value(reference: &RegistryValueRef) -> Result<()> {
    registry::delete_value(Hive::parse(&reference.hive)?, &reference.sub_key, &reference.name)
}

/// The value as it is now, in the form the journal keeps.
pub fn capture(reference: &RegistryValueRef) -> Result<serde_json::Value> {
    let value = read(reference)?;
    Ok(json!({
        "hive": reference.hive,
        "subKey": reference.sub_key,
        "name": reference.name,
        "existed": value.is_some(),
        "kind": value.as_ref().map_or("Unknown", Value::kind_name),
        "value": value.as_ref().map(encode),
    }))
}

/// Puts a captured value back, which includes deleting one that was not there before.
pub fn restore(snapshot: &serde_json::Value) -> Result<()> {
    let text = |name: &str| snapshot[name].as_str();
    let missing = |name: &str| Error::invalid(format!("snapshot missing '{name}'"));
    let reference = RegistryValueRef::new(
        text("hive").ok_or_else(|| missing("hive"))?,
        text("subKey").ok_or_else(|| missing("subKey"))?,
        text("name").unwrap_or_default(),
    );
    if snapshot["existed"].as_bool() != Some(true) {
        return delete_value(&reference);
    }
    let kind = text("kind").map_or(Ok(RegistryValueKind::String), RegistryValueKind::parse)?;
    write(&reference, &decode(text("value").unwrap_or_default(), kind)?)
}

/// The snapshot and comparison format: stable, and exact both ways.
pub fn encode(value: &Value) -> String {
    match value {
        Value::Dword(v) => (*v as i32).to_string(),
        Value::Qword(v) => (*v as i64).to_string(),
        Value::MultiString(items) => items.join("\n"),
        Value::String(s) | Value::ExpandString(s) => s.clone(),
        Value::Binary(bytes) | Value::Other(_, bytes) => bytes.iter().map(|b| format!("{b:02X}")).collect(),
    }
}

/// The value as a person should read it. A DWORD with its top bit set is a mask or a sentinel,
/// never a count, and `-2147483647` reads like a bug, so those are shown as hex.
pub fn describe(value: &Value) -> String {
    match value {
        Value::Dword(v) if *v > i32::MAX as u32 => format!("0x{v:08X}"),
        _ => encode(value),
    }
}

pub fn decode(encoded: &str, kind: RegistryValueKind) -> Result<Value> {
    let bad = || Error::invalid(format!("'{encoded}' is not a {kind:?} value"));
    Ok(match kind {
        RegistryValueKind::String => Value::String(encoded.into()),
        RegistryValueKind::ExpandString => Value::ExpandString(encoded.into()),
        RegistryValueKind::MultiString if encoded.is_empty() => Value::MultiString(Vec::new()),
        RegistryValueKind::MultiString => Value::MultiString(encoded.split('\n').map(String::from).collect()),
        RegistryValueKind::DWord => Value::Dword(parse_dword(encoded)?),
        RegistryValueKind::QWord => Value::Qword(encoded.trim().parse::<i64>().map_err(|_| bad())? as u64),
        RegistryValueKind::Binary => Value::Binary(parse_hex(encoded).ok_or_else(bad)?),
        RegistryValueKind::None => Value::Other(0, parse_hex(encoded).ok_or_else(bad)?),
        // The snapshot does not say which type it was, and a guess would write something else.
        RegistryValueKind::Unknown => return Err(bad()),
    })
}

/// `10`, `-1`, `0xFFFFFFFF` and `4294967295` alike: many settings are documented as unsigned hex,
/// and making people convert them to signed decimal invites mistakes.
pub fn parse_dword(text: &str) -> Result<u32> {
    let text = text.trim();
    let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    match hex {
        Some(digits) => u32::from_str_radix(digits, 16).ok(),
        None => text.parse::<i32>().map(|v| v as u32).or_else(|_| text.parse::<u32>()).ok(),
    }
    .ok_or_else(|| Error::invalid(format!("'{text}' is not a DWORD")))
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    digits.as_chunks::<2>().0.iter().map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dword_is_encoded_signed_and_shown_so_that_masks_read_as_masks() {
        for (written, encoded, shown) in [
            ("0xFFFFFFFF", "-1", "0xFFFFFFFF"),
            ("4294967295", "-1", "0xFFFFFFFF"),
            ("0x80000001", "-2147483647", "0x80000001"),
            ("0x20", "32", "32"),
            (" 10 ", "10", "10"),
            ("0", "0", "0"),
        ] {
            let value = decode(written, RegistryValueKind::DWord).unwrap();
            assert_eq!((encode(&value).as_str(), describe(&value).as_str()), (encoded, shown), "{written}");
        }
        assert!(parse_dword("ten").is_err());
        assert_eq!(describe(&Value::String("506".into())), "506");
        assert_eq!(describe(&Value::MultiString(vec!["a".into(), "b".into()])), "a\nb");
    }

    #[test]
    fn a_snapshot_written_by_the_old_version_is_understood() {
        let root = format!("Software\\NostosTests\\access-{}", std::process::id());
        let snapshot =
            json!({"hive": "HKCU", "subKey": root, "name": "x", "existed": true, "kind": "Binary", "value": "00FF10"});
        restore(&snapshot).unwrap();
        let reference = RegistryValueRef::new("HKCU", &root, "x");
        assert_eq!(read(&reference).unwrap(), Some(Value::Binary(vec![0, 255, 16])));
        assert_eq!(capture(&reference).unwrap(), snapshot);
        cleanup(&root);
    }

    #[test]
    fn every_type_survives_capture_and_restore_and_a_new_value_is_deleted_again() {
        let root = format!("Software\\NostosTests\\capture-{}", std::process::id());
        let reference = RegistryValueRef::new("HKCU", &root, "x");
        let before = capture(&reference).unwrap();
        assert_eq!(
            before,
            json!({"hive": "HKCU", "subKey": root, "name": "x", "existed": false, "kind": "Unknown", "value": null})
        );

        for value in [
            Value::String("a b".into()),
            Value::ExpandString("%TEMP%\\x".into()),
            Value::MultiString(vec!["a".into(), "b c".into()]),
            Value::MultiString(Vec::new()),
            Value::Dword(0x8000_0001),
            Value::Qword(u64::MAX - 1),
            Value::Binary(vec![1, 2, 0xAB]),
            Value::Other(0, vec![7]),
        ] {
            write(&reference, &value).unwrap();
            let snapshot = capture(&reference).unwrap();
            write(&reference, &Value::Dword(1)).unwrap();
            restore(&snapshot).unwrap();
            assert_eq!(read(&reference).unwrap(), Some(value));
        }

        restore(&before).unwrap();
        assert_eq!(read(&reference).unwrap(), None);
        restore(&before).unwrap();
        cleanup(&root);
    }

    #[test]
    fn a_broken_snapshot_is_an_error_and_not_a_deletion() {
        assert!(restore(&json!({"subKey": "x", "name": "y"})).is_err());
        assert!(restore(&json!({"hive": "HKXX", "subKey": "x"})).is_err());
        assert!(
            restore(&json!({"hive": "HKCU", "subKey": "x", "existed": true, "kind": "Unknown", "value": ""})).is_err()
        );
    }

    fn cleanup(root: &str) {
        Key::open_write(registry::HKCU, "Software").unwrap().delete_tree(&root["Software\\".len()..]).unwrap();
    }
}
