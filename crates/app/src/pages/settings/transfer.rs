//! Taking what was chosen here to another PC: one file out, and the same file in.

use std::collections::BTreeSet;
use std::path::PathBuf;

use nostos_apps::apps::storage_map;
use nostos_checks::watch::watch_fixes::WatchSettings;
use nostos_core::engine::Outcome;
use nostos_core::ipc::TweakStatusSummary;
use nostos_core::settings::settings_transfer::{self, SettingsBundle};
use nostos_core::updates::current_version;
use nostos_core::{Result, Timestamp, localization};
use nostos_machine::services::delayed_start;
use nostos_machine::services::startup_items::{self, StartupItem};
use nostos_sys::process;
use nostos_ui::file_dialog;

use super::block;
use crate::app::App;
use crate::backends::Backend;
use crate::kit::*;
use crate::pages;
use crate::startup::watch_control;

#[derive(Default)]
pub struct State {
    /// A file that was picked, until the user says whether to go ahead.
    question: Option<SettingsBundle>,
    working: bool,
    /// Made again every time it is shown, so it follows the language.
    notice: Option<Box<dyn Fn() -> String>>,
}

/// What came of setting up a bundle here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Imported {
    applied: usize,
    switched_off: usize,
    later: usize,
}

fn tell(app: &mut App, words: impl Fn() -> String + 'static) {
    app.pages.settings.transfer.notice = Some(Box::new(words));
}

// ----------------------------------------------------------------------- out

fn export(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.settings.transfer;
    if state.working || !app.live {
        return;
    }
    state.working = true;
    state.notice = None;
    let backend = app.backend.clone();
    cx.spawn(
        move || -> Result<PathBuf> {
            let tweaks = backend.map(|b| b.status()).transpose()?.unwrap_or_default();
            let bundle =
                chosen_here(&tweaks, &startup_items::list(true), &delayed_start::delayed(), watch_control::settings());
            let file = settings_transfer::file_for(storage_map::downloads().as_ref(), Timestamp::now().local());
            settings_transfer::write(&file, &bundle, t("transfer.note"))?;
            let _ = process::open_with("explorer.exe", &format!("/select,\"{}\"", file.display()));
            Ok(file)
        },
        |app, _, file| {
            app.pages.settings.transfer.working = false;
            match file {
                Ok(file) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    tell(app, move || tf!("transfer.exported", name.as_str()));
                }
                Err(e) => tell(app, move || tf!("transfer.exportfailed", e.to_string())),
            }
        },
    );
}

fn chosen_here(
    tweaks: &[TweakStatusSummary],
    startup: &[StartupItem],
    delayed: &BTreeSet<String>,
    watch: WatchSettings,
) -> SettingsBundle {
    let mut ids: Vec<_> = tweaks
        .iter()
        .filter(|s| s.is_applied && s.is_managed_by_us && !s.tweak.retired)
        .map(|s| s.tweak.id.clone())
        .collect();
    ids.sort();
    let names = |wanted: &dyn Fn(&StartupItem) -> bool| {
        let names: BTreeSet<_> = startup.iter().filter(|i| wanted(i)).map(|i| i.name.clone()).collect();
        names.into_iter().collect()
    };
    // Where this program is and what it speaks says nothing about the other PC.
    let watch = WatchSettings { app_path: None, language: None, ..watch };
    SettingsBundle {
        version: settings_transfer::CURRENT_VERSION,
        exported_utc: Timestamp::now(),
        from_version: Some(current_version().to_string()),
        tweaks: ids,
        startup_off: names(&|i| !i.is_enabled && !delayed.contains(&i.id)),
        start_later: names(&|i| delayed.contains(&i.id)),
        watch: serde_json::to_value(watch).ok(),
    }
}

// ------------------------------------------------------------------------ in

fn pick_import(app: &mut App, cx: &mut Cx) {
    if !app.live {
        return;
    }
    cx.spawn(
        move || {
            let file = file_dialog::open_file(t("transfer.import.title"), &[(t("transfer.import.filter"), "*.zip")])?;
            Some(settings_transfer::read(&file))
        },
        |app, _, picked| {
            if let Some(bundle) = picked {
                ask(app, bundle);
            }
        },
    );
}

/// `None` for a file that holds no settings.
fn ask(app: &mut App, bundle: Option<SettingsBundle>) {
    let state = &mut app.pages.settings.transfer;
    state.notice = None;
    state.question = bundle;
    if state.question.is_none() {
        tell(app, || t("transfer.notafile").into());
    }
}

fn import(app: &mut App, cx: &mut Cx) {
    // Asked again later rather than lost, when something else is still being changed.
    if app.busy || app.backend.is_none() {
        return;
    }
    let Some(bundle) = app.pages.settings.transfer.question.take() else { return };
    app.pages.settings.transfer.working = true;
    tell(app, || t("transfer.importing").into());
    let live = app.live;
    let watch = bundle.watch.clone().and_then(|w| serde_json::from_value::<WatchSettings>(w).ok());
    let wanted = bundle.tweaks.len();
    app.run_alone(
        cx,
        t("transfer.importing").into(),
        move |backend| {
            let startup = if live { startup_items::list(true) } else { Vec::new() };
            Ok(set_up(&**backend, &bundle, &startup, &delayed_start::start))
        },
        move |app, cx, task, result| {
            app.pages.settings.transfer.working = false;
            match result {
                Ok(done) => {
                    if let Some(watch) = watch {
                        pages::check::watch::use_settings(app, watch);
                    }
                    tell(app, move || tf!("transfer.imported", done.applied, wanted, done.switched_off, done.later));
                }
                Err(e) => tell(app, move || tf!("transfer.importfailed", e.to_string())),
            }
            pages::startup::reload(app, cx);
            app.reload_or_say(cx, move |app, cx| app.finish(cx, task));
        },
    );
}

/// Applies what fits this PC and is not so already.
fn set_up(
    backend: &dyn Backend,
    bundle: &SettingsBundle,
    startup: &[StartupItem],
    start_later: &dyn Fn(&StartupItem) -> bool,
) -> Result<Imported> {
    let mut done = Imported::default();
    let here = backend.status()?;
    for id in &bundle.tweaks {
        if here.iter().any(|s| s.tweak.id == *id && s.is_applicable && !s.is_applied && !s.tweak.retired) {
            let results = backend.apply(id, &Default::default(), false)?;
            let worked = |outcome| matches!(outcome, Outcome::Applied | Outcome::AlreadyApplied);
            if !results.is_empty() && results.iter().all(|r| worked(r.outcome)) {
                done.applied += 1;
            }
        }
    }
    let among = |names: &[String], item: &StartupItem| {
        let name = item.name.to_lowercase();
        names.iter().any(|n| n.to_lowercase() == name)
    };
    for item in startup.iter().filter(|i| i.is_enabled) {
        if among(&bundle.start_later, item) && delayed_start::can_delay(item) && start_later(item) {
            done.later += 1;
        } else if among(&bundle.startup_off, item) && backend.set_startup_enabled(&item.id, false)?.ok {
            done.switched_off += 1;
        }
    }
    Ok(done)
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.settings.transfer;
    let idle = !state.working && !app.detached;
    let buttons = row()
        .gap(10.0)
        .child(button(t("transfer.export")).enabled(idle).on_click(export))
        .child(ghost(t("transfer.import")).enabled(idle).on_click(pick_import));
    let question = |bundle: &SettingsBundle| {
        let words = tf!(
            "transfer.import.question",
            bundle.tweaks.len(),
            bundle.startup_off.len(),
            bundle.start_later.len(),
            localization::regional(bundle.exported_utc.local(), "d"),
        );
        let cancel = ghost(t("storage.bin.cancel"));
        let buttons = row()
            .gap(8.0)
            .child(cancel.on_click(|app, _| app.pages.settings.transfer.question = None))
            .child(button(t("transfer.import.apply")).enabled(idle && !app.busy).on_click(import));
        banner(Tone::Info).margin(0.0, 0.0, 0.0, 0.0).gap(12.0).child(text(words).wrapped().grow()).child(buttons)
    };
    block(10.0)
        .child(section(t("transfer.heading")))
        .child(muted(t("transfer.text")).wrapped())
        .child(buttons)
        .with(state.question.as_ref(), question)
        .with(state.notice.as_ref(), |words| muted(words()).wrapped())
}

#[cfg(test)]
mod tests {
    use nostos_core::ipc::ChangeResult;
    use nostos_machine::services::startup_items::StartupSource;

    use super::*;
    use crate::testing::tweak;

    fn item(id: &str, source: StartupSource, is_enabled: bool) -> StartupItem {
        StartupItem {
            id: id.into(),
            name: id.to_uppercase(),
            source,
            command: String::new(),
            executable_path: None,
            is_enabled,
            location: String::new(),
        }
    }

    fn bundle() -> SettingsBundle {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect();
        SettingsBundle {
            version: 1,
            exported_utc: Timestamp::now(),
            from_version: None,
            tweaks: words(&["on", "off", "refused", "unfit", "retired", "unknown"]),
            startup_off: words(&["steam", "service"]),
            start_later: words(&["discord", "machine"]),
            watch: serde_json::to_value(WatchSettings { alerts: false, ..Default::default() }).ok(),
        }
    }

    #[test]
    fn the_file_holds_what_was_chosen_here_and_nothing_about_this_pc() {
        let applied = |id: &str| TweakStatusSummary { is_applied: true, is_managed_by_us: true, ..tweak(id) };
        let mut retired = applied("retired");
        retired.tweak.retired = true;
        let by_somebody_else = TweakStatusSummary { is_managed_by_us: false, ..applied("theirs") };
        let startup = [
            item("off", StartupSource::UserRun, false),
            item("later", StartupSource::UserRun, false),
            item("on", StartupSource::UserRun, true),
        ];
        let watch = WatchSettings { app_path: Some("here".into()), language: Some("de".into()), ..Default::default() };
        let tweaks = [applied("b"), retired, by_somebody_else, applied("a"), tweak("c")];
        let made = chosen_here(&tweaks, &startup, &BTreeSet::from(["later".to_string()]), watch);
        assert_eq!(made.tweaks, ["a", "b"]);
        assert_eq!((made.startup_off, made.start_later), (vec!["OFF".to_string()], vec!["LATER".to_string()]));
        let watch: WatchSettings = serde_json::from_value(made.watch.unwrap()).unwrap();
        assert_eq!(watch, WatchSettings::default());
    }

    #[test]
    fn only_what_fits_this_pc_and_is_not_so_already_is_set_up() {
        let on = TweakStatusSummary { is_applied: true, ..tweak("on") };
        let unfit = TweakStatusSummary { is_applicable: false, ..tweak("unfit") };
        let mut retired = tweak("retired");
        retired.tweak.retired = true;
        let (_, _, fake) = App::with_tweaks(vec![on, tweak("off"), tweak("refused"), unfit, retired]);
        fake.made().results = vec![ChangeResult::new("refused", Outcome::Skipped, "no")];
        let startup = [
            item("discord", StartupSource::UserRun, true),
            item("machine", StartupSource::MachineRun, true),
            item("steam", StartupSource::UserRun, true),
            item("service", StartupSource::UserRun, false),
        ];
        let delayed = std::cell::RefCell::new(Vec::new());
        let start_later = |i: &StartupItem| {
            delayed.borrow_mut().push(i.id.clone());
            true
        };
        let done = set_up(&fake, &bundle(), &startup, &start_later).unwrap();
        assert_eq!(done, Imported { applied: 1, switched_off: 1, later: 1 });
        assert_eq!(fake.made().calls, ["status", "apply off", "apply refused", "startup steam false"]);
        assert_eq!(*delayed.borrow(), ["discord"], "only this account's own entries can start later");
    }

    #[test]
    fn a_picked_file_is_asked_about_before_anything_is_changed() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("off")]);
        ask(&mut app, Some(bundle()));
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());

        app.busy = true;
        import(&mut app, &mut cx);
        assert!(app.pages.settings.transfer.question.is_some(), "it waits for what is going on");
        app.busy = false;
        import(&mut app, &mut cx);
        assert!(app.busy && app.pages.settings.transfer.working);
        cx.settle(&mut app);
        let state = &app.pages.settings.transfer;
        assert!(!app.busy && !state.working && state.question.is_none());
        assert_eq!(state.notice.as_ref().unwrap()(), tf!("transfer.imported", 1, 6, 0, 0));
        assert!(!app.pages.checks.watch.settings.as_ref().unwrap().alerts);
    }

    #[test]
    fn a_file_that_is_no_settings_file_and_a_failure_part_way_are_told() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("off")]);
        let notice = |app: &App| app.pages.settings.transfer.notice.as_ref().unwrap()();
        ask(&mut app, None);
        assert_eq!(notice(&app), t("transfer.notafile"));
        ask(&mut app, Some(bundle()));
        assert!(app.pages.settings.transfer.notice.is_none());
        fake.made().failure = Some("the pipe broke".into());
        import(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(notice(&app), tf!("transfer.importfailed", "the pipe broke"));
        assert!(!app.busy);
    }
}
