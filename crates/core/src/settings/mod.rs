//! What the user decides about the app itself, and taking their choices to another PC.

pub mod app_settings;
pub mod settings_transfer;

pub use app_settings::{AppSettings, ExcludedUpdate, FileSettingsStore, SettingsStore, UpdateCadence};
pub use settings_transfer::SettingsBundle;
