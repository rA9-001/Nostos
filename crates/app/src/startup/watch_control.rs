//! Putting the background watcher in place, and taking it away.

use std::path::PathBuf;

use nostos_checks::watch::watch_fixes::WatchSettings;
use nostos_core::text::contains_ignore_case;
use nostos_core::{ErrorKind, Result, localization, paths};
use nostos_net::watch::watch_registration;

use super::carried_files::{self, Carried};
use crate::kit::t;

pub fn installed_path() -> PathBuf {
    paths::watch_directory().join(watch_registration::EXE_NAME)
}

pub fn is_installed() -> bool {
    installed_path().is_file()
}

pub fn is_carried() -> bool {
    Carried::Watcher.is_there()
}

/// Whether the watcher Windows starts is this copy's. A portable copy must not switch off the
/// one that belongs to an installed Nostos.
fn is_registered_here() -> bool {
    watch_registration::registered_command()
        .is_some_and(|command| contains_ignore_case(&command, &installed_path().to_string_lossy()))
}

pub fn install() -> Result<()> {
    let target = installed_path();
    match Carried::Watcher.bytes() {
        None if !target.is_file() => {
            return Err(nostos_core::Error::new(ErrorKind::NotFound, t("watch.unavailable.title")));
        }
        Some(carried) if !carried_files::same_as(carried, &target) => {
            watch_registration::stop();
            carried_files::write_to(carried, &target)?;
        }
        _ => {}
    }
    watch_registration::register(&target)?;
    watch_registration::start(&target);
    Ok(())
}

/// Whether there was one.
pub fn remove() -> bool {
    let was_there = is_installed() || is_registered_here();
    if is_registered_here() {
        let _ = watch_registration::unregister();
    }
    if was_there {
        watch_registration::stop();
        let _ = std::fs::remove_dir_all(paths::watch_directory());
    }
    was_there
}

/// After an update: puts this build's watcher where the last one's is. A failure leaves that one
/// running, which is better than none.
pub fn refresh() {
    if is_installed() {
        let _ = install();
    }
}

// ------------------------------------------------------- what the watcher reads

pub fn settings() -> WatchSettings {
    WatchSettings::read(&paths::watch_settings_path())
}

pub fn write_settings(settings: &WatchSettings) -> bool {
    let app_path = Some(nostos_sys::paths::current_exe().to_string_lossy().into_owned());
    WatchSettings { app_path, ..settings.clone() }.write(&paths::watch_settings_path())
}

/// Lets the watcher speak the language of the window, and know where the window is.
pub fn sync_language() {
    let current = settings();
    let code = localization::code_of(localization::language());
    let here = nostos_sys::paths::current_exe();
    if current.language.as_deref() != Some(code) || current.app_path.as_deref() != Some(&here.to_string_lossy()) {
        write_settings(&WatchSettings { language: Some(code.into()), ..current });
    }
}
