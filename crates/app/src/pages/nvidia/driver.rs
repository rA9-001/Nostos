//! What the NVIDIA page asks. A trait, because its tests have a driver of their own and leave this
//! PC's alone.

use std::collections::HashMap;

use nostos_core::Result;
use nostos_core::journal::Outstanding;
use nostos_games::games::installed_games;
use nostos_games::nvidia::driver_profiles::{self, DriverProfile, DriverSetting, DriverSettingInfo};
use nostos_machine::services::display_info;

use crate::pages::app_made;

/// As many programs of one game as are looked for among the profiles' programs.
const PROGRAMS_PER_GAME: usize = 40;

pub struct Game {
    pub name: String,
    /// Paths of the programs that may be it.
    pub programs: Vec<String>,
}

pub trait Driver: Send + Sync {
    /// Quick, and enough to know whether to offer the page.
    fn is_installed(&self) -> bool;
    /// Why there are no profiles, when there are none.
    fn unavailable(&self) -> Option<String>;
    fn profiles(&self) -> Result<Vec<DriverProfile>>;
    fn profile(&self, name: &str) -> Result<Option<DriverProfile>>;
    /// Every setting the driver has a name for.
    fn known_settings(&self) -> Result<Vec<DriverSettingInfo>>;
    /// What a profile stores itself.
    fn stored(&self, profile: &str) -> Result<Vec<DriverSetting>>;
    /// Settings as a profile resolves them. `None` where nothing stores one.
    fn resolved(&self, profile: &str, ids: &[u32]) -> Result<HashMap<u32, Option<DriverSetting>>>;

    fn outstanding(&self) -> Outstanding;
    fn games(&self, added: &[String]) -> Vec<Game>;
    fn refresh_rate(&self) -> Option<u32>;
}

/// The driver of this PC.
pub struct Installed;

impl Driver for Installed {
    fn is_installed(&self) -> bool {
        driver_profiles::is_installed()
    }

    fn unavailable(&self) -> Option<String> {
        driver_profiles::unavailable().map(Into::into)
    }

    fn profiles(&self) -> Result<Vec<DriverProfile>> {
        driver_profiles::list_profiles()
    }

    fn profile(&self, name: &str) -> Result<Option<DriverProfile>> {
        driver_profiles::read_profile(name)
    }

    fn known_settings(&self) -> Result<Vec<DriverSettingInfo>> {
        driver_profiles::list_known_settings()
    }

    fn stored(&self, profile: &str) -> Result<Vec<DriverSetting>> {
        driver_profiles::read_profile_settings(profile)
    }

    fn resolved(&self, profile: &str, ids: &[u32]) -> Result<HashMap<u32, Option<DriverSetting>>> {
        driver_profiles::read_settings(profile, ids)
    }

    fn outstanding(&self) -> Outstanding {
        app_made::outstanding()
    }

    fn games(&self, added: &[String]) -> Vec<Game> {
        let programs = |folder: &str, name: &str| {
            let found = installed_games::candidates(folder, name, PROGRAMS_PER_GAME);
            found.into_iter().map(|c| c.path).collect()
        };
        let games = installed_games::list(added).into_iter();
        games
            .map(|g| {
                let programs = g.executable.map_or_else(|| programs(&g.folder, &g.name), |exe| vec![exe]);
                Game { name: g.name, programs }
            })
            .collect()
    }

    fn refresh_rate(&self) -> Option<u32> {
        display_info::primary_refresh_rate().and_then(|hz| hz.try_into().ok())
    }
}
