//! What NVIDIA calls each value of each driver setting.
//!
//! The driver can name a setting and list the numbers it accepts, but not say what they mean.
//! NVIDIA's public SDK can: NvApiDriverSettings.h (MIT licence) has an enum per setting, which
//! scripts/gen-nvidia-labels.py turned into driver-settings.json. A value the header does not name
//! is shown as its number; nothing is guessed.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

struct Entry {
    name: &'static str,
    values: BTreeMap<u32, &'static str>,
    default: Option<u32>,
    range: Option<(u32, u32)>,
}

fn entry(setting_id: u32) -> Option<&'static Entry> {
    static TABLE: OnceLock<BTreeMap<u32, Entry>> = OnceLock::new();
    TABLE.get_or_init(load).get(&setting_id)
}

/// NVIDIA's name for a setting, when the SDK has one.
pub fn name_of(setting_id: u32) -> Option<&'static str> {
    entry(setting_id).map(|e| e.name)
}

/// NVIDIA's name for one value of a setting: "Prefer max" for power management 1.
pub fn label_of(setting_id: u32, value: u32) -> Option<&'static str> {
    entry(setting_id)?.values.get(&value).copied()
}

/// Every named value of a setting, in numeric order.
pub fn values_of(setting_id: u32) -> &'static BTreeMap<u32, &'static str> {
    static NONE: BTreeMap<u32, &'static str> = BTreeMap::new();
    entry(setting_id).map_or(&NONE, |e| &e.values)
}

/// The SDK's default, which is what applies when nothing stores one.
pub fn default_of(setting_id: u32) -> Option<u32> {
    entry(setting_id)?.default
}

/// The declared minimum and maximum of a setting that takes a number rather than a code, such as
/// the frames per second of the frame rate limiter.
pub fn range_of(setting_id: u32) -> Option<(u32, u32)> {
    entry(setting_id)?.range
}

/// Whether anybody can vouch for a value: named in the SDK, or inside the declared range. A
/// setting with neither takes anything, because nothing says what it may not take.
pub fn is_known_value(setting_id: u32, value: u32) -> bool {
    entry(setting_id)
        .is_none_or(|e| e.values.contains_key(&value) || e.range.is_none_or(|(min, max)| (min..=max).contains(&value)))
}

/// "Prefer max (1)" or "Passive (0x60925292)". Decimal for a setting with a range, because 141
/// frames per second means something and 0x0000008D does not; hex for codes, as NVIDIA writes them.
pub fn describe(setting_id: u32, value: u32) -> String {
    let number = if range_of(setting_id).is_some() { value.to_string() } else { format!("0x{value:08X}") };
    match label_of(setting_id, value) {
        Some(label) => format!("{label} ({number})"),
        None => number,
    }
}

fn load() -> BTreeMap<u32, Entry> {
    #[derive(Deserialize)]
    struct File {
        #[serde(borrow)]
        settings: BTreeMap<&'static str, Setting>,
    }
    #[derive(Deserialize)]
    struct Setting {
        name: &'static str,
        #[serde(borrow, default)]
        values: BTreeMap<&'static str, &'static str>,
        default: Option<&'static str>,
        min: Option<&'static str>,
        max: Option<&'static str>,
    }

    let hex = |text: &str| u32::from_str_radix(text, 16).ok();
    let Ok(file) = serde_json::from_str::<File>(include_str!("driver-settings.json")) else {
        return BTreeMap::new();
    };
    file.settings
        .into_iter()
        .filter_map(|(id, s)| {
            let entry = Entry {
                name: s.name,
                values: s.values.into_iter().filter_map(|(value, label)| Some((hex(value)?, label))).collect(),
                default: s.default.and_then(hex),
                range: s.min.and_then(hex).zip(s.max.and_then(hex)),
            };
            Some((hex(id)?, entry))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const POWER: u32 = 0x1057_EB71;
    const VSYNC: u32 = 0x00A8_79CF;
    const LIMITER: u32 = 0x1083_5002;
    const NOBODYS: u32 = 0x00AB_CDEF;

    #[test]
    fn value_names_come_from_nvidias_sdk() {
        assert_eq!(name_of(POWER), Some("Power management mode"));
        assert_eq!(label_of(POWER, 1), Some("Prefer max"));
        assert_eq!(label_of(POWER, 5), Some("Optimal power"));
        assert_eq!(default_of(POWER), Some(5));
        assert_eq!((name_of(NOBODYS), label_of(POWER, 0xDEAD)), (None, None));
    }

    #[test]
    fn numbers_are_shown_in_decimal_and_codes_in_hex() {
        for (id, value, text) in [
            (POWER, 1, "Prefer max (1)"),
            (VSYNC, 0xDEAD, "0x0000DEAD"),
            (NOBODYS, 1, "0x00000001"),
            (LIMITER, 141, "141"),
            (LIMITER, 0, "Disabled (0)"),
            (VSYNC, 0x6092_5292, "Passive (0x60925292)"),
        ] {
            assert_eq!(describe(id, value), text);
        }
    }

    #[test]
    fn the_documented_range_decides_what_a_number_setting_accepts() {
        assert_eq!(range_of(LIMITER), Some((0, 1023)));
        assert!(is_known_value(LIMITER, 1023) && !is_known_value(LIMITER, 1024));
        assert_eq!(range_of(VSYNC), None);
        assert!(is_known_value(VSYNC, 0xDEAD_BEEF) && is_known_value(NOBODYS, 12345));
    }

    /// Guards the generator: masks, shifts and the enum's bookkeeping members are not values.
    #[test]
    fn only_real_values_are_offered() {
        for id in [POWER, 0x0019_8FFF, 0x005A_375C, LIMITER, 0x10EC_DB82, 0x0064_B541] {
            assert!(!values_of(id).is_empty(), "{id:08X}");
            for label in values_of(id).values() {
                let lower = label.to_lowercase();
                assert!(!lower.contains("mask") && !lower.contains("shift"), "{label}");
                assert!(!["Num values", "Default", "Min", "Max"].contains(label), "{label}");
            }
        }
        assert!(values_of(NOBODYS).is_empty());
    }
}
