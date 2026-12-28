//! Everything the NVIDIA tab changes, by id: settings and attached programs.

use std::sync::Arc;

use nostos_core::tweak::Tweak;

use super::driver_app_tweak::DriverAppTweak;
use super::driver_setting_tweak::DriverSettingTweak;

pub fn owns(tweak_id: &str) -> bool {
    DriverSettingTweak::owns(tweak_id) || DriverAppTweak::owns(tweak_id)
}

pub fn try_create(tweak_id: &str) -> Option<Arc<dyn Tweak>> {
    match DriverSettingTweak::try_create(tweak_id) {
        Some(setting) => Some(Arc::new(setting)),
        None => Some(Arc::new(DriverAppTweak::try_create(tweak_id)?)),
    }
}

/// A readable title for a journal line. Needs no driver: History shows these on a PC whose NVIDIA
/// card has since been taken out.
pub fn title_for(tweak_id: &str) -> Option<String> {
    DriverSettingTweak::title_for(tweak_id).or_else(|| DriverAppTweak::title_for(tweak_id))
}
