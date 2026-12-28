//! The window: what `Nostos.exe` shows, and how it gets things done.
#![cfg(windows)]

pub mod activity;
pub mod app;
pub mod backends;
pub mod change_summary;
pub mod changes;
pub mod kit;
pub mod pages;
pub mod shell;
pub mod start;
pub mod startup;
pub mod texts;
pub mod tweak_row;
pub mod updating;

#[cfg(test)]
mod testing;

use nostos_core::Result;
use nostos_core::settings::AppSettings;
use nostos_ui::WindowOptions;

use app::App;

pub fn options() -> WindowOptions<App> {
    WindowOptions {
        title: shell::TITLE,
        size: (1260.0, 840.0),
        min_size: (1024.0, 690.0),
        maximised: true,
        view: shell::view,
        start: start::start,
        escape: shell::escape,
    }
}

/// Shows the window until it is closed.
pub fn run(open_problems: bool) -> Result<()> {
    let settings = AppSettings::load();
    nostos_core::localization::set_language(settings.interface_language());
    let mut app = App::new(settings);
    app.open_problems = open_problems;
    nostos_ui::run(app, options()).map(drop).map_err(|e| nostos_core::Error::other(e.message()))
}
