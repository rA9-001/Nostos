//! Everything the Games tab changes, by id.

use std::sync::Arc;

use nostos_core::tweak::Tweak;

use super::game_setting_tweak::GameSettingTweak;

pub fn owns(tweak_id: &str) -> bool {
    GameSettingTweak::owns(tweak_id)
}

pub fn try_create(tweak_id: &str) -> Option<Arc<dyn Tweak>> {
    Some(Arc::new(GameSettingTweak::try_create(tweak_id)?))
}

pub fn title_for(tweak_id: &str) -> Option<String> {
    GameSettingTweak::title_for(tweak_id)
}
