//! What the settings dialog holds: the language, taking everything to another PC, what this copy
//! is, updates, and taking Nostos off this PC.

mod removal;
mod this_copy;
mod transfer;

use nostos_core::localization::{self, Language};
use nostos_core::settings::UpdateCadence;
use nostos_core::updates::{Version, current_version};
use nostos_core::{Timestamp, paths};

use crate::app::App;
use crate::kit::*;
use crate::startup::watch_control;
use crate::updating::is_development;

const LANGUAGES: [Language; 2] = [Language::English, Language::German];
const CADENCES: [(UpdateCadence, &str); 3] =
    [(UpdateCadence::EveryLaunch, "everylaunch"), (UpdateCadence::Daily, "daily"), (UpdateCadence::Weekly, "weekly")];

#[derive(Default)]
pub struct State {
    copy: Option<this_copy::ThisCopy>,
    checking: bool,
    /// What the last check found, in the language it was made in.
    found: Option<String>,
    transfer: transfer::State,
    removal: removal::State,
}

/// Runs each time the dialog opens: the service may have come or gone since.
pub fn opened(app: &mut App, cx: &mut Cx) {
    if app.live {
        cx.spawn(this_copy::read, |app, _, copy| app.pages.settings.copy = Some(copy));
    }
    removal::prepare(app, cx);
}

fn choose_language(app: &mut App, cx: &mut Cx, language: Language) {
    app.pages.settings.found = None;
    app.set_language(language);
    if app.may_write() && app.settings.watch_enabled() {
        cx.spawn(watch_control::sync_language, |_, _, ()| {});
    }
}

fn check_now(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.settings;
    if state.checking || app.detached {
        return;
    }
    state.checking = true;
    state.found = None;
    app.check_for_updates(cx, |app, _, words| {
        app.pages.settings.checking = false;
        app.pages.settings.found = Some(words);
    });
}

// ------------------------------------------------------------------- wording

fn policy(app: &App) -> String {
    let settings = &app.settings;
    if !settings.update_checks_enabled() {
        return t("settings.policy.off").into();
    }
    let (_, cadence) = CADENCES[cadence_of(app)];
    let auto = if settings.auto_install_enabled() { ".auto" } else { "" };
    t(&format!("settings.policy.{cadence}{auto}")).into()
}

fn cadence_of(app: &App) -> usize {
    CADENCES.iter().position(|(c, _)| *c == app.settings.cadence).unwrap_or(0)
}

fn last_checked(last: Option<Timestamp>, now: Timestamp) -> String {
    let Some(last) = last else { return t("settings.checked.never").into() };
    match now.since(last).as_secs() / 60 {
        0..2 => t("settings.checked.now").into(),
        minutes @ 2..60 => tf!("settings.checked.minutes", minutes as i64),
        minutes @ 60..1440 => tf!("settings.checked.hours", minutes as i64 / 60),
        _ => tf!("settings.checked.date", localization::date_text(last.local(), true)),
    }
}

/// Whether this version is the newest. `None` for a development build, whose title says it all.
fn update_status(app: &App, current: Version) -> Option<String> {
    match &app.update {
        Some(newer) => Some(tf!("about.update.available", newer.version.to_string(), current.to_string())),
        None if is_development(current) => None,
        None if app.settings.last_checked_utc.is_none() => Some(t("about.update.unchecked").into()),
        None => Some(tf!("about.update.current", current.to_string())),
    }
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.settings;
    col()
        .gap(16.0)
        .margin(24.0, 18.0, 24.0, 24.0)
        .child(language_card())
        .child(transfer::view(app))
        .with(state.copy.as_ref(), this_copy::view)
        .child(updates_card(app))
        .child(removal::view(app))
}

fn block<'a>(gap: f32) -> El<'a> {
    card().pad(18.0).gap(gap)
}

/// A label with a box of choices behind it.
fn pick<'a>(
    label: &'static str,
    items: Vec<String>,
    chosen: usize,
    choose: impl Fn(&mut App, &mut Cx, usize) + 'static,
) -> El<'a> {
    let combo = combo(items[chosen].clone()).w(292.0).label(t(label)).choices(items, Some(chosen), choose);
    row().gap(12.0).child(muted(t(label))).child(combo)
}

fn language_card<'a>() -> El<'a> {
    let names = LANGUAGES.map(|l| localization::native_name_of(l).to_string()).into();
    let chosen = LANGUAGES.iter().position(|l| *l == localization::language()).unwrap_or(0);
    let choice = pick("settings.language.label", names, chosen, |app, cx, i| choose_language(app, cx, LANGUAGES[i]));
    block(14.0).child(section(t("settings.language"))).child(choice).child(faint(t("settings.language.note")).wrapped())
}

fn updates_card(app: &App) -> El<'_> {
    let (state, settings) = (&app.pages.settings, &app.settings);
    let current = current_version();
    let version = match is_development(current) {
        true => t("settings.version.dev").into(),
        false => tf!("settings.version", current.to_string()),
    };
    let install = || {
        let button = accent(t("banner.update.install")).enabled(app.can_install_update());
        button.on_click(|app, cx| app.install_update(cx, false))
    };
    let status =
        |words: String| row().gap(12.0).child(text(words).wrapped().grow()).when(app.update.is_some(), install);

    let on = settings.update_checks_enabled();
    let checks = check(t("settings.check"), on).on_click(|app, _| {
        app.settings.check_for_updates = Some(!app.settings.update_checks_enabled());
        app.save_settings();
    });
    let names = CADENCES.map(|(_, name)| t(&format!("cadence.{name}")).to_string()).into();
    let cadence = pick("settings.howoften", names, cadence_of(app), |app, _, i| {
        app.settings.cadence = CADENCES[i].0;
        app.save_settings();
    });
    let auto = check(t("settings.autoinstall"), settings.auto_install_enabled()).on_click(|app, _| {
        app.settings.install_updates_automatically = Some(!app.settings.auto_install_enabled());
        app.save_settings();
    });
    let now = button(t("settings.checknow")).enabled(!state.checking && !app.detached).on_click(check_now);
    let now = row().gap(12.0).child(now).child(muted(last_checked(settings.last_checked_utc, Timestamp::now())));
    let unsaved = || {
        let words = tf!("settings.saveproblem", paths::settings_path().display().to_string());
        muted(words).wrapped().color(WARNING_TEXT)
    };
    block(14.0)
        .child(col().gap(6.0).child(section(t("settings.updates"))).child(title(version).wrapped()))
        .with(update_status(app, current), status)
        .child(checks)
        .child(cadence.enabled(on))
        .child(auto.enabled(on))
        .child(muted(policy(app)).wrapped())
        .child(now)
        .when(state.checking, || progress(None).h(3.0))
        .with(state.found.as_deref(), |words| inset().child(muted(words).wrapped()))
        .when(app.settings_unsaved, unsaved)
        .child(faint(t("settings.updatenote")).wrapped())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nostos_core::updates::ReleaseInfo;

    use super::*;

    #[test]
    fn the_policy_says_what_the_choices_come_to() {
        let mut app = App::for_test();
        assert_eq!(policy(&app), t("settings.policy.everylaunch.auto"));
        app.settings.install_updates_automatically = Some(false);
        app.settings.cadence = UpdateCadence::Weekly;
        assert_eq!(policy(&app), t("settings.policy.weekly"));
        app.settings.install_updates_automatically = Some(true);
        app.settings.check_for_updates = Some(false);
        assert_eq!(policy(&app), t("settings.policy.off"));
        assert!(!app.settings.auto_install_enabled());
    }

    #[test]
    fn the_last_check_is_told_by_how_long_ago_it_was() {
        let now = Timestamp::now();
        let ago = |minutes: u64| last_checked(Some(now - Duration::from_secs(minutes * 60)), now);
        assert_eq!(last_checked(None, now), t("settings.checked.never"));
        assert_eq!(ago(1), t("settings.checked.now"));
        assert_eq!(ago(59), tf!("settings.checked.minutes", 59));
        assert_eq!(ago(150), tf!("settings.checked.hours", 2));
        assert!(ago(3 * 1440).ends_with(&format!("{}.", (now - Duration::from_secs(3 * 86400)).local().year)));
    }

    #[test]
    fn the_update_line_says_whether_this_copy_is_current() {
        let mut app = App::for_test();
        let mine = Version(0, 4, 0, 0);
        assert_eq!(update_status(&app, Version::default()), None);
        assert_eq!(update_status(&app, mine).unwrap(), t("about.update.unchecked"));
        app.settings.last_checked_utc = Some(Timestamp::now());
        assert_eq!(update_status(&app, mine).unwrap(), tf!("about.update.current", "0.4.0"));
        app.update = Some(ReleaseInfo { version: Version(0, 5, 0, 0), ..Default::default() });
        assert_eq!(update_status(&app, mine).unwrap(), tf!("about.update.available", "0.5.0", "0.4.0"));
    }
}
