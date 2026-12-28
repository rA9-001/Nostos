//! The settings of one profile: what it stores, what it inherits, and which of them to show.

use std::collections::{HashMap, HashSet};

use nostos_core::Result;
use nostos_core::journal::Outstanding;
use nostos_core::text::contains_ignore_case;
use nostos_games::nvidia::driver_profiles::{
    DriverProfile, DriverSetting, DriverSettingInfo, DriverSettingSource as Source, DriverSettingType as Kind,
};
use nostos_games::nvidia::driver_setting_labels as labels;
use nostos_tweaks::native::driver_setting_tweak::DriverSettingTweak;

use super::driver::Driver;
use crate::kit::*;

/// The settings people come here for, in the order they are listed: first, on every profile, set
/// or not. Each has a note, `nvidia.common.<id>`.
pub const COMMON: [u32; 8] = [
    0x1057_EB71, // Power management mode
    0x007B_A09E, // Maximum pre-rendered frames
    0x1083_5002, // Frame Rate Limiter
    0x00A8_79CF, // Vertical Sync
    0x10A8_79CF, // G-SYNC, per application
    0x0064_B541, // Preferred refresh rate
    0x00CE_2691, // Texture filtering - Quality
    0x0019_8FFF, // Shader Cache
];

/// Which of a profile's settings are listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Stored,
    All,
    Changed,
    DiffersFromGlobal,
}

impl Show {
    pub const ALL: [Self; 4] = [Self::Stored, Self::All, Self::Changed, Self::DiffersFromGlobal];

    pub fn name(self) -> &'static str {
        t(match self {
            Self::Stored => "nvidia.view.stored",
            Self::All => "nvidia.view.all",
            Self::Changed => "nvidia.view.changed",
            Self::DiffersFromGlobal => "nvidia.view.differs",
        })
    }

    /// What to say when that leaves nothing.
    pub fn nothing(self, on_global: bool) -> &'static str {
        t(match self {
            Self::Changed => "nvidia.empty.changed",
            Self::DiffersFromGlobal if on_global => "nvidia.empty.isglobal",
            Self::DiffersFromGlobal => "nvidia.empty.differs",
            Self::Stored | Self::All => "nvidia.nosettings",
        })
    }
}

/// The settings the installed driver has a name for.
#[derive(Default)]
pub struct Known(HashMap<u32, DriverSettingInfo>);

impl Known {
    pub fn new(settings: Vec<DriverSettingInfo>) -> Self {
        Self(settings.into_iter().map(|s| (s.id, s)).collect())
    }

    pub fn default_of(&self, id: u32) -> Option<u32> {
        self.0.get(&id).and_then(|s| s.default_dword).or_else(|| labels::default_of(id))
    }

    fn name_of(&self, id: u32) -> String {
        let known = self.0.get(&id).map(|s| s.name.clone());
        known.or_else(|| labels::name_of(id).map(Into::into)).unwrap_or_else(|| id_text(id))
    }

    /// The values worth offering for a setting: every one with a name, the one it has, the default.
    pub fn values_for(&self, setting: &DriverSetting) -> Vec<u32> {
        let id = setting.id;
        let mut values = self.0.get(&id).map(|s| s.values.clone()).unwrap_or_default();
        values.extend(labels::values_of(id).keys());
        values.extend(setting.dword);
        values.extend(self.default_of(id));
        values.sort_unstable();
        values.dedup();
        values
    }
}

pub fn id_text(id: u32) -> String {
    format!("0x{id:08X}")
}

pub struct Row {
    /// Also for one that nothing stores: from the driver's default then, and without a value when
    /// that is unknown.
    pub setting: DriverSetting,
    pub is_by_nostos: bool,
    pub differs_from_global: bool,
}

impl Row {
    pub fn id(&self) -> u32 {
        self.setting.id
    }

    pub fn is_common(&self) -> bool {
        COMMON.contains(&self.id())
    }

    /// Named by neither the driver nor NVIDIA's SDK.
    pub fn is_undocumented(&self) -> bool {
        self.setting.name.eq_ignore_ascii_case(&id_text(self.id()))
    }

    pub fn name(&self) -> &str {
        if self.is_undocumented() { t("nvidia.undocumented") } else { &self.setting.name }
    }

    pub fn is_editable(&self) -> bool {
        self.setting.kind == Kind::Dword
    }

    pub fn is_stored(&self) -> bool {
        self.setting.source == Source::Profile
    }

    /// Whether NVIDIA's own state can be put back: for a value on this profile that is not NVIDIA's.
    pub fn can_reset(&self) -> bool {
        self.is_editable() && self.is_stored() && !self.setting.is_predefined && self.setting.is_changed
    }

    pub fn value_text(&self) -> String {
        match (self.setting.kind, self.setting.dword) {
            (Kind::Dword, Some(value)) => labels::describe(self.id(), value),
            (Kind::Dword, None) => t("nvidia.value.unset").into(),
            _ => self.setting.text.clone().unwrap_or_default(),
        }
    }

    pub fn source_text(&self) -> &'static str {
        t(match self.setting.source {
            Source::Profile if self.setting.is_predefined => "nvidia.source.predefined",
            Source::Profile => "nvidia.source.profile",
            Source::Global => "nvidia.source.global",
            Source::Base => "nvidia.source.base",
            Source::Default => "nvidia.source.default",
        })
    }

    pub fn matches(&self, filter: &str) -> bool {
        let has = |text: &str| contains_ignore_case(text, filter);
        has(&self.setting.name) || has(self.name()) || has(&id_text(self.id())) || has(&self.value_text())
    }
}

/// The settings of a profile to list, in their order.
pub fn read(
    driver: &dyn Driver,
    profile: &DriverProfile,
    global: &str,
    show: Show,
    known: &Known,
    outstanding: &Outstanding,
) -> Result<Vec<Row>> {
    let row = |setting: DriverSetting| {
        let is_by_nostos = outstanding.contains(&DriverSettingTweak::id_for(&profile.name, setting.id));
        Row { setting, is_by_nostos, differs_from_global: false }
    };
    let mut rows: Vec<_> = driver.stored(&profile.name)?.into_iter().map(row).collect();

    let mut have: HashSet<_> = rows.iter().map(Row::id).collect();
    let mut missing: Vec<_> = COMMON.into_iter().filter(|id| have.insert(*id)).collect();
    if show == Show::All {
        missing.extend(known.0.keys().copied().filter(|id| have.insert(*id)));
    }
    let nowhere = |id| DriverSetting { id, name: known.name_of(id), dword: known.default_of(id), ..Default::default() };
    let inherited = driver.resolved(&profile.name, &missing)?;
    rows.extend(inherited.into_iter().map(|(id, setting)| row(setting.unwrap_or_else(|| nowhere(id)))));

    if show == Show::DiffersFromGlobal && !profile.is_global {
        let stored: Vec<_> = rows.iter().filter(|r| r.is_stored()).map(Row::id).collect();
        let theirs = driver.resolved(global, &stored)?;
        for row in rows.iter_mut().filter(|r| r.is_stored()) {
            let mine = &row.setting;
            row.differs_from_global = match theirs.get(&mine.id).and_then(Option::as_ref) {
                Some(theirs) if mine.kind == Kind::Dword => theirs.dword != mine.dword,
                Some(theirs) => theirs.text != mine.text,
                None => mine.kind != Kind::Dword || mine.dword.is_none() || mine.dword != known.default_of(mine.id),
            };
        }
    }

    rows.retain(|r| match show {
        Show::Stored => r.is_stored() || r.is_common(),
        Show::All => true,
        Show::Changed => r.setting.is_changed,
        Show::DiffersFromGlobal => r.differs_from_global,
    });
    rows.sort_by_cached_key(|r| {
        let place = COMMON.iter().position(|id| *id == r.id()).unwrap_or(COMMON.len());
        (place, r.is_undocumented(), r.setting.name.to_lowercase(), r.id())
    });
    Ok(rows)
}
