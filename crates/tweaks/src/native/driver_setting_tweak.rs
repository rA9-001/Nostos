use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::tweak::{Applicability, Risk, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Error, ErrorKind, Result, categories};
use nostos_games::nvidia::driver_profiles::{self, DriverSetting, DriverSettingSource, DriverSettingType};
use nostos_games::nvidia::driver_setting_labels as labels;
use serde_json::json;

use crate::snapshots::field;

/// One NVIDIA driver setting on one driver profile.
///
/// These are not in the catalog: there are thousands of profiles and over a hundred settings, and
/// which matter is a decision about one game. The NVIDIA tab builds the id for the cell somebody
/// edits, the registry resolves it, and from there it is a tweak like any other.
///
/// The profile goes by name, because a handle means nothing outside the session it came from. The
/// value travels as an option, which the journal keeps as the record of what was asked for.
pub struct DriverSettingTweak {
    metadata: TweakMetadata,
    profile: String,
    setting_id: u32,
}

impl DriverSettingTweak {
    /// Ids look like `nvidia:Base Profile:1057EB71`.
    pub const ID_PREFIX: &str = "nvidia:";

    /// The option that carries the value to set.
    pub const VALUE_OPTION: &str = "value";

    /// The value that asks for NVIDIA's own state: the value it predefined for the profile, or none
    /// at all, so the setting is inherited again.
    pub const RESET_VALUE: &str = "reset";

    fn new(profile: &str, setting_id: u32) -> Self {
        Self {
            metadata: TweakMetadata {
                id: Self::id_for(profile, setting_id),
                title: format!("NVIDIA: {}", name_of(setting_id)),
                summary: format!("Driver setting 0x{setting_id:08X} on the profile '{profile}'."),
                category: categories::PERFORMANCE,
                // One profile serves every user, but the driver takes the write from the signed-in
                // one, as it does from the NVIDIA Control Panel. So the window does it, not the service.
                requires_elevation: false,
                reapplies_on_drift: false,
                // Nobody can rate a raw driver setting honestly. The tab says so.
                risk: Risk::Moderate,
                tags: vec!["nvidia".into(), "driver-profile".into()],
                ..Default::default()
            },
            profile: profile.into(),
            setting_id,
        }
    }

    pub fn owns(tweak_id: &str) -> bool {
        strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX).is_some()
    }

    pub fn id_for(profile: &str, setting_id: u32) -> String {
        format!("{}{profile}:{setting_id:08X}", Self::ID_PREFIX)
    }

    /// The profile and the setting an id names. The setting comes after the last colon: some
    /// profiles have one in their name.
    pub fn try_parse(tweak_id: &str) -> Option<(&str, u32)> {
        let (profile, setting) = strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX)?.rsplit_once(':')?;
        if profile.is_empty() { None } else { Some((profile, hex(setting)?)) }
    }

    pub fn try_create(tweak_id: &str) -> Option<Self> {
        Self::try_parse(tweak_id).map(|(profile, setting_id)| Self::new(profile, setting_id))
    }

    /// "NVIDIA: Power management mode (Base Profile)".
    pub fn title_for(tweak_id: &str) -> Option<String> {
        Self::try_parse(tweak_id).map(|(profile, setting_id)| format!("NVIDIA: {} ({profile})", name_of(setting_id)))
    }

    /// Reads "0x00000001" or "1".
    pub fn parse_value(text: &str) -> Option<u32> {
        let text = text.trim();
        match strip_prefix_ignore_case(text, "0x") {
            Some(digits) => hex(digits),
            None if text.bytes().all(|b| b.is_ascii_digit()) => text.parse().ok(),
            None => None,
        }
    }

    /// Whether the options ask for NVIDIA's own state rather than a number.
    pub fn is_reset(context: &TweakContext) -> bool {
        context.get_string(Self::VALUE_OPTION).is_some_and(|v| v.trim().eq_ignore_ascii_case(Self::RESET_VALUE))
    }

    /// Why a value cannot be set, or `None` when it can: neither named by NVIDIA's SDK nor inside
    /// the range it declares. 1100 frames per second is a typo, not a request.
    pub fn refusal_for(&self, value: u32) -> Option<String> {
        if labels::is_known_value(self.setting_id, value) {
            return None;
        }
        let (min, max) = labels::range_of(self.setting_id)?;
        Some(format!("{value} is outside the range NVIDIA documents for this setting ({min} to {max})"))
    }

    fn setting(&self) -> Result<Option<DriverSetting>> {
        driver_profiles::read_setting(&self.profile, self.setting_id)
    }

    fn describe(&self, setting: Option<&DriverSetting>) -> String {
        let profile = &self.profile;
        let Some(s) = setting else {
            return format!("{} = driver default ({profile})", name_of(self.setting_id));
        };
        let value = match s.dword {
            Some(value) if s.kind == DriverSettingType::Dword => labels::describe(self.setting_id, value),
            _ => s.text.clone().unwrap_or_default(),
        };
        let source = match s.source {
            DriverSettingSource::Profile if s.is_predefined => "NVIDIA's predefined value",
            DriverSettingSource::Profile => "set on this profile",
            DriverSettingSource::Global => "inherited from the global profile",
            DriverSettingSource::Base => "inherited from the base profile",
            DriverSettingSource::Default => "driver default",
        };
        format!("{} = {value}, {source} ({profile})", s.name)
    }
}

fn name_of(setting_id: u32) -> String {
    labels::name_of(setting_id).map_or_else(|| format!("0x{setting_id:08X}"), Into::into)
}

fn hex(digits: &str) -> Option<u32> {
    // The parser would take a sign.
    if digits.starts_with('+') { None } else { u32::from_str_radix(digits, 16).ok() }
}

/// Stored on the profile itself, rather than inherited.
fn stored(setting: Option<&DriverSetting>) -> Option<&DriverSetting> {
    setting.filter(|s| s.source == DriverSettingSource::Profile)
}

impl Tweak for DriverSettingTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        if let Some(reason) = driver_profiles::unavailable() {
            return Ok(Applicability::no(reason));
        }
        // A status read carries no value and asks for nothing.
        let Some(text) = context.get_string(Self::VALUE_OPTION).filter(|_| !Self::is_reset(context)) else {
            return Ok(Applicability::APPLICABLE);
        };
        Ok(match Self::parse_value(text) {
            Some(value) => self.refusal_for(value).map_or(Applicability::APPLICABLE, Applicability::no),
            None => {
                Applicability::no(format!("'{text}' is not a value; use hex such as 0x00000001, or a plain number"))
            }
        })
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        let setting = self.setting()?;
        let on_profile = stored(setting.as_ref());
        let is_applied = if Self::is_reset(context) {
            on_profile.is_none_or(|s| s.is_predefined)
        } else {
            let requested = context.get_string(Self::VALUE_OPTION).and_then(Self::parse_value);
            requested.is_some()
                && on_profile.is_some_and(|s| s.kind == DriverSettingType::Dword && s.dword == requested)
        };
        Ok(TweakState::new(is_applied, self.describe(setting.as_ref())))
    }

    /// Inherited, NVIDIA's predefined value and a value somebody set each go back a different way,
    /// so the snapshot says which it was and not only the number.
    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let setting = self.setting()?;
        if let Some(s) = setting.as_ref().filter(|s| s.kind != DriverSettingType::Dword) {
            return Err(Error::other(format!(
                "0x{:08X} is a {:?} setting; only DWORD settings can be changed here.",
                self.setting_id, s.kind
            )));
        }
        let on_profile = stored(setting.as_ref());
        let data = json!({
            "profile": self.profile,
            "settingId": format!("{:08X}", self.setting_id),
            "stored": on_profile.is_some(),
            "predefined": on_profile.is_some_and(|s| s.is_predefined),
            "value": on_profile.and_then(|s| s.dword),
            "description": self.describe(setting.as_ref()),
        });
        Ok(TweakSnapshot::create(&self.metadata.id, data))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        let Self { profile, setting_id, metadata } = self;
        if Self::is_reset(context) {
            let setting = self.setting()?;
            if stored(setting.as_ref()).is_some_and(|s| s.predefined_dword.is_some()) {
                driver_profiles::restore_predefined(profile, *setting_id)?;
            } else {
                driver_profiles::delete_setting(profile, *setting_id)?;
            }
            context.log.info(format!("{}: reset to NVIDIA's state", metadata.id));
            return Ok(());
        }

        let value = context.get_string(Self::VALUE_OPTION).and_then(Self::parse_value).ok_or_else(|| {
            let option = Self::VALUE_OPTION;
            Error::invalid(format!("{}: pass the value to set as {option}=0x... or a decimal number.", metadata.id))
        })?;
        if let Some(refusal) = self.refusal_for(value) {
            return Err(Error::invalid(format!("{}: {refusal}.", metadata.id)));
        }
        driver_profiles::set_dword(profile, *setting_id, value)?;
        context.log.info(format!("{}: set to {}", metadata.id, labels::describe(*setting_id, value)));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let Self { profile, setting_id, metadata } = self;
        let stored = field(snapshot, "stored")?.unwrap_or(false);
        let predefined = field(snapshot, "predefined")?.unwrap_or(false);
        let value: Option<u32> = field(snapshot, "value")?;

        let result = match value {
            _ if !stored => driver_profiles::delete_setting(profile, *setting_id),
            _ if predefined => driver_profiles::restore_predefined(profile, *setting_id),
            Some(value) => driver_profiles::set_dword(profile, *setting_id, value),
            None => {
                let id = &metadata.id;
                return Err(Error::invalid(format!("{id}: snapshot says the value was stored but not what it was.")));
            }
        };
        match result {
            // Deleted in the Control Panel or dropped by a driver update: nothing left to undo.
            Err(e) if e.kind == ErrorKind::NotFound => {
                context.log.warn(format!("{}: the profile no longer exists; nothing to restore", metadata.id));
                Ok(())
            }
            other => other,
        }
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

/// None of these talk to a driver. They cover what decides which setting on which profile gets
/// which value.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::nvidia_changes;
    use crate::test::with;

    const POWER: u32 = 0x1057_EB71;
    const LIMITER: u32 = 0x1083_5002;

    #[test]
    fn an_id_round_trips_its_profile_and_setting() {
        for (profile, setting, id) in [
            ("Counter-strike 2", POWER, "nvidia:Counter-strike 2:1057EB71"),
            ("Halo: The Master Chief Collection", 0x007B_A09E, "nvidia:Halo: The Master Chief Collection:007BA09E"),
        ] {
            assert_eq!(DriverSettingTweak::id_for(profile, setting), id);
            assert_eq!(DriverSettingTweak::try_parse(id), Some((profile, setting)));
        }
    }

    #[test]
    fn something_that_is_not_a_driver_setting_id_does_not_resolve() {
        for id in [
            "power.ultimate-performance",
            "nvidia:",
            "nvidia:Base Profile",
            "nvidia:Base Profile:",
            "nvidia::1057EB71",
            "nvidia:Base Profile:not-hex",
            "nvidia:Base Profile:+1",
        ] {
            assert!(DriverSettingTweak::try_create(id).is_none(), "{id}");
        }
    }

    #[test]
    fn every_nvidia_id_is_recognised_and_never_reapplied_behind_the_users_back() {
        let id = "nvidia:Base Profile:1057EB71";
        assert!(nvidia_changes::owns(id) && nvidia_changes::owns("nvidia-app:My Game|game.exe"));
        assert!(!nvidia_changes::owns("power.ultimate-performance"));

        let tweak = nvidia_changes::try_create(id).unwrap();
        let m = tweak.metadata();
        assert_eq!((m.id.as_str(), m.title.as_str()), (id, "NVIDIA: Power management mode"));
        assert!(!m.reapplies_on_drift && !m.requires_elevation);
    }

    #[test]
    fn a_journal_line_gets_a_title_a_person_can_read() {
        let title = nvidia_changes::title_for;
        assert_eq!(title("nvidia:Base Profile:1057EB71").unwrap(), "NVIDIA: Power management mode (Base Profile)");
        assert_eq!(title("nvidia:Some Game:00ABCDEF").unwrap(), "NVIDIA: 0x00ABCDEF (Some Game)");
        assert_eq!(title("power.ultimate-performance"), None);
    }

    #[test]
    fn values_are_read_as_hex_or_decimal_and_nothing_else_is_one() {
        for (text, value) in [
            ("0x00000001", Some(1)),
            ("0X1", Some(1)),
            ("5", Some(5)),
            (" 0x96861077 ", Some(0x9686_1077)),
            ("4294967295", Some(u32::MAX)),
            ("", None),
            ("0x", None),
            ("-1", None),
            ("+1", None),
            ("1.5", None),
            ("4294967296", None),
            ("prefer max", None),
        ] {
            assert_eq!(DriverSettingTweak::parse_value(text), value, "{text}");
        }
    }

    #[test]
    fn applying_without_a_usable_value_is_refused_before_the_driver_is_asked() {
        let limiter = DriverSettingTweak::new("no such profile, surely", LIMITER);
        assert_eq!(limiter.refusal_for(141), None);
        let refusal = "2000 is outside the range NVIDIA documents for this setting (0 to 1023)";
        assert_eq!(limiter.refusal_for(2000).unwrap(), refusal);

        assert_eq!(limiter.apply(&with(&[])).unwrap_err().kind, ErrorKind::Invalid);
        assert!(limiter.apply(&with(&[("value", "2000")])).unwrap_err().message.contains(refusal));
    }

    #[test]
    fn reset_is_asked_for_by_name() {
        assert!(DriverSettingTweak::is_reset(&with(&[("value", " RESET ")])));
        assert!(!DriverSettingTweak::is_reset(&with(&[("value", "0x1")])));
        assert!(!DriverSettingTweak::is_reset(&with(&[])));
    }

    #[test]
    fn a_state_says_where_the_value_comes_from() {
        let tweak = DriverSettingTweak::new("My Game", POWER);
        let setting = |source, is_predefined| DriverSetting {
            name: "Power".into(),
            dword: Some(1),
            source,
            is_predefined,
            ..Default::default()
        };
        assert_eq!(tweak.describe(None), "Power management mode = driver default (My Game)");
        for (source, predefined, text) in [
            (DriverSettingSource::Profile, true, "NVIDIA's predefined value"),
            (DriverSettingSource::Profile, false, "set on this profile"),
            (DriverSettingSource::Base, false, "inherited from the base profile"),
        ] {
            let shown = tweak.describe(Some(&setting(source, predefined)));
            assert_eq!(shown, format!("Power = Prefer max (1), {text} (My Game)"));
        }
    }
}
