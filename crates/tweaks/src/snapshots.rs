//! What the snapshots of several tweaks have in common. 0.8.1 reads and writes the same shapes.

use nostos_core::tweak::{TweakContext, TweakSnapshot};
use nostos_core::{Error, Result};
use nostos_machine::services::registry_access::{self, RegistryValueRef};
use nostos_sys::registry::{self, Hive};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// One field of a snapshot. `None` when it is missing or null; an error when it is there and is
/// not what it should be, because a revert must not guess.
pub fn field<T: DeserializeOwned>(snapshot: &TweakSnapshot, name: &str) -> Result<Option<T>> {
    Option::<T>::deserialize(&snapshot.data[name])
        .map_err(|e| Error::invalid(format!("{}: snapshot has no usable '{name}': {e}", snapshot.tweak_id)))
}

/// Registry values as they are now, under `values`.
pub fn capture_values<'a>(id: &str, values: impl IntoIterator<Item = &'a RegistryValueRef>) -> Result<TweakSnapshot> {
    let values = values.into_iter().map(registry_access::capture).collect::<Result<Vec<_>>>()?;
    Ok(TweakSnapshot::create(id, json!({ "values": values })))
}

/// Puts the captured values back that `wanted` accepts. Goes on after a failure, so as much as
/// possible is restored, and then reports the first one.
pub fn restore_values(snapshot: &TweakSnapshot, context: &TweakContext, wanted: fn(&Value) -> bool) -> Result<()> {
    let id = &snapshot.tweak_id;
    let values = snapshot.data["values"]
        .as_array()
        .ok_or_else(|| Error::invalid(format!("{id}: snapshot has no 'values' array.")))?;
    let mut result = Ok(());
    for value in values.iter().filter(|v| v.is_object() && wanted(v)) {
        if let Err(e) = registry_access::restore(value) {
            context.log.error(format!("{id}: could not restore a value"), Some(&e));
            result = result.and(Err(e));
        }
    }
    result
}

/// For keys that belong to a device: once it is gone there is nothing to put back, and writing the
/// value would create a key for hardware that does not exist.
pub fn key_exists(value: &Value) -> bool {
    match (value["hive"].as_str().map(Hive::parse), value["subKey"].as_str()) {
        (Some(Ok(hive)), Some(key)) => registry::exists(hive, key),
        // Left for the restore to complain about.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TestKey;

    fn snapshot(data: Value) -> TweakSnapshot {
        TweakSnapshot::create("test.x", data)
    }

    #[test]
    fn a_field_of_the_wrong_type_is_an_error_and_not_a_missing_one() {
        let s = snapshot(json!({ "a": true, "n": null }));
        assert_eq!(field::<bool>(&s, "a").unwrap(), Some(true));
        assert_eq!(field::<bool>(&s, "n").unwrap(), None);
        assert_eq!(field::<bool>(&s, "missing").unwrap(), None);
        assert!(field::<i32>(&s, "a").unwrap_err().message.contains("'a'"));
    }

    #[test]
    fn a_failure_does_not_keep_the_other_values_from_being_restored() {
        let key = TestKey::new();
        let value = |hive: &str| json!({ "hive": hive, "subKey": key.path, "name": hive, "existed": true, "kind": "DWord", "value": "7" });
        let context = TweakContext::default();
        let result =
            restore_values(&snapshot(json!({ "values": [value("HKXX"), 3, value("HKCU")] })), &context, |_| true);
        assert!(result.unwrap_err().message.contains("HKXX"));
        assert_eq!(key.dword("HKCU"), Some(7));
        assert!(restore_values(&snapshot(json!({})), &context, |_| true).is_err());
    }

    #[test]
    fn nothing_is_written_for_a_device_that_is_gone() {
        let key = TestKey::new();
        let gone =
            json!({ "hive": "HKCU", "subKey": key.path, "name": "x", "existed": true, "kind": "String", "value": "0" });
        restore_values(&snapshot(json!({ "values": [gone] })), &TweakContext::default(), key_exists).unwrap();
        assert!(!key.exists());
    }
}
