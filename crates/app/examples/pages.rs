//! Pictures of the real pages without a window, for looking at while changing them. Runs in
//! portable mode with a data folder of its own: it reads this PC and changes nothing.
//!
//! `pages <folder> [--en] [--small] [--tall] [page...]`. A page can be followed by buttons to press,
//! `apps/Speicherplatz`. This is a real PC, so [`ReadOnly`] stands between the pages and it, and
//! no update is on offer. Still press only what opens or shows something.

use std::sync::Arc;
use std::time::Instant;

use nostos_app::app::{App, Tab};
use nostos_app::backends::Backend;
use nostos_core::engine::BatchProgress;
use nostos_core::ipc::*;
use nostos_core::localization::{Language, set_language};
use nostos_core::settings::AppSettings;
use nostos_core::tweak::Options;
use nostos_core::{Error, Result};
use nostos_ui::{Stage, WindowOptions};

const PAGES: [(&str, Tab); 15] = [
    ("home", Tab::Home),
    ("check", Tab::SystemCheck),
    ("problems", Tab::Problems),
    ("tweaks", Tab::Tweaks),
    ("profiles", Tab::Profiles),
    ("startup", Tab::Startup),
    ("network", Tab::Network),
    ("security", Tab::Security),
    ("privacy", Tab::Privacy),
    ("games", Tab::Games),
    ("nvidia", Tab::Nvidia),
    ("updates", Tab::Updates),
    ("apps", Tab::Apps),
    ("cleanup", Tab::Cleanup),
    ("history", Tab::History),
];

/// Shows this PC and refuses to change it.
struct ReadOnly(Arc<dyn Backend>);

fn refused<T>() -> Result<T> {
    Err(Error::access("this program only draws pictures"))
}

impl Backend for ReadOnly {
    fn description(&self) -> String {
        self.0.description()
    }

    fn is_service(&self) -> bool {
        self.0.is_service()
    }

    fn can_apply_machine_scope(&self) -> bool {
        self.0.can_apply_machine_scope()
    }

    fn status(&self) -> Result<Vec<TweakStatusSummary>> {
        self.0.status()
    }

    fn status_of(&self, tweak_id: &str, options: &Options) -> Result<Option<TweakStatusSummary>> {
        self.0.status_of(tweak_id, options)
    }

    fn journal(&self, tail: usize) -> Result<Vec<JournalLine>> {
        self.0.journal(tail)
    }

    fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        self.0.profiles()
    }

    fn scan_cleanup(&self) -> Result<Vec<nostos_apps::cleanup::cleanup::CleanupFinding>> {
        self.0.scan_cleanup()
    }

    fn apply(&self, _: &str, _: &Options, _: bool) -> Result<Vec<ChangeResult>> {
        refused()
    }

    fn revert(&self, _: &str) -> Result<Vec<ChangeResult>> {
        refused()
    }

    fn revert_all(&self) -> Result<Vec<ChangeResult>> {
        refused()
    }

    fn apply_profile(&self, _: &str, _: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>> {
        refused()
    }

    fn set_startup_enabled(&self, _: &str, _: bool) -> Result<StartupSetResult> {
        refused()
    }

    fn repair_network(&self, _: &str, _: Option<&str>) -> Result<NetworkRepairResult> {
        refused()
    }

    fn install_windows_update(&self, _: &str) -> Result<WindowsUpdateInstallResult> {
        refused()
    }

    fn install_release(&self, _: &str) -> Result<SelfUpdateResult> {
        refused()
    }
}

fn main() {
    nostos_sys::time::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (flags, words): (Vec<_>, Vec<_>) = args.iter().partition(|a| a.starts_with("--"));
    let has = |flag: &str| flags.iter().any(|f| *f == flag);
    let folder = std::path::absolute(words.first().expect("a folder for the pictures")).unwrap();
    nostos_core::paths::use_portable_root(folder.join("data")).unwrap();
    set_language(if has("--en") { Language::English } else { Language::German });

    let size = match (has("--small"), has("--tall")) {
        (true, _) => (1024.0, 690.0),
        (_, true) => (1600.0, 3000.0),
        _ => (1600.0, 1000.0),
    };
    let started = Instant::now();
    let options = WindowOptions { size, ..nostos_app::options() };
    let mut stage = Stage::new(App::new(AppSettings::default()), options, 1.0).unwrap();
    stage.settle();
    stage.act(|app, _| {
        app.setup = None;
        app.update = None;
        app.backend = app.backend.take().map(|backend| Arc::new(ReadOnly(backend)) as _);
    });
    println!("ready after {} ms", started.elapsed().as_millis());
    let all: Vec<String> = PAGES.iter().map(|(name, _)| name.to_string()).collect();
    for wanted in if words.len() < 2 { all.iter().collect() } else { words[1..].to_vec() } {
        let started = Instant::now();
        let mut steps = wanted.split('/');
        let name = steps.next().unwrap_or_default();
        stage.act(|app, cx| match PAGES.iter().find(|(n, _)| *n == name) {
            Some((_, tab)) => app.open(cx, *tab),
            None => nostos_app::shell::open_settings(app, cx),
        });
        stage.settle();
        for label in steps {
            if !stage.click_on(label) {
                println!("{label} is not among {:?}", stage.labels());
            }
            stage.settle();
        }
        println!("{wanted}: {} ms", started.elapsed().as_millis());
        stage.save_png(&format!("{}/{}.png", folder.display(), wanted.replace('/', "-"))).unwrap();
        stage.act(|app, _| app.show_settings = false);
    }
}
