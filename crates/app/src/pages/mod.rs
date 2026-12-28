//! The pages of the window. Each has its state, what happens on it, and how it looks.

pub mod app_install;
mod app_made;
pub mod app_updates;
pub mod apps;
pub mod check;
pub mod cleanup;
pub mod games;
pub mod history;
pub mod home;
pub mod nvidia;
pub mod profiles;
pub mod programs;
pub mod settings;
pub mod startup;
pub mod storage;
pub mod tweaks;
pub mod updates;
pub mod windows_apps;

use crate::app::{App, Tab};
use crate::kit::{Cx, El};
use check::CheckPage;

#[derive(Default)]
pub struct Pages {
    pub app_install: app_install::State,
    pub app_updates: app_updates::State,
    pub apps: apps::State,
    pub checks: check::States,
    pub cleanup: cleanup::State,
    pub games: games::State,
    pub history: history::State,
    pub home: home::State,
    pub nvidia: nvidia::State,
    pub profiles: profiles::State,
    pub programs: programs::State,
    pub settings: settings::State,
    pub startup: startup::State,
    pub storage: storage::State,
    pub tweaks: tweaks::State,
    pub updates: updates::State,
    pub windows_apps: windows_apps::State,
}

/// Called when somebody goes to a page. Most pages read what they show the first time.
pub fn opened(app: &mut App, cx: &mut Cx, tab: Tab) {
    match tab {
        Tab::Home => home::opened(app, cx),
        Tab::Problems => check::opened(app, cx, CheckPage::Problems),
        Tab::SystemCheck => check::opened(app, cx, CheckPage::System),
        Tab::Network => check::opened(app, cx, CheckPage::Network),
        Tab::Security => check::opened(app, cx, CheckPage::Security),
        Tab::Privacy => check::opened(app, cx, CheckPage::Privacy),
        Tab::Games => games::opened(app, cx),
        Tab::Nvidia => nvidia::opened(app, cx),
        Tab::Apps => apps::opened(app, cx),
        Tab::Cleanup => cleanup::opened(app, cx),
        Tab::Tweaks | Tab::Profiles | Tab::Startup | Tab::Updates | Tab::History => {}
    }
}

pub fn view(app: &App) -> El<'_> {
    match app.tab {
        Tab::Home => home::view(app),
        Tab::Problems => check::view(app, CheckPage::Problems),
        Tab::SystemCheck => check::view(app, CheckPage::System),
        Tab::Network => check::view(app, CheckPage::Network),
        Tab::Security => check::view(app, CheckPage::Security),
        Tab::Privacy => check::view(app, CheckPage::Privacy),
        Tab::Tweaks => tweaks::view(app),
        Tab::Profiles => profiles::view(app),
        Tab::Startup => startup::view(app),
        Tab::Games => games::view(app),
        Tab::Nvidia => nvidia::view(app),
        Tab::Updates => updates::view(app),
        Tab::Apps => apps::view(app),
        Tab::Cleanup => cleanup::view(app),
        Tab::History => history::view(app),
    }
}
