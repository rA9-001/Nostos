//! Changes the window makes itself, as the signed-in user, and the service leaves alone: NVIDIA
//! driver profiles and per-game settings. One place, so the two cannot disagree about which.

use std::sync::Arc;

use nostos_core::tweak::Tweak;

use super::{game_changes, nvidia_changes};

pub fn owns(tweak_id: &str) -> bool {
    nvidia_changes::owns(tweak_id) || game_changes::owns(tweak_id)
}

pub fn try_create(tweak_id: &str) -> Option<Arc<dyn Tweak>> {
    nvidia_changes::try_create(tweak_id).or_else(|| game_changes::try_create(tweak_id))
}

pub fn title_for(tweak_id: &str) -> Option<String> {
    nvidia_changes::title_for(tweak_id).or_else(|| game_changes::title_for(tweak_id))
}
