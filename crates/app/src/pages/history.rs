//! Everything this program has done to the PC, newest first, in sentences.

use nostos_core::ipc::JournalLine;
use nostos_core::journal::{app_update_journal, removal_journal, startup_journal, windows_update_journal};
use nostos_core::localization;
use nostos_core::time::Civil;
use nostos_core::{Timestamp, text::strip_prefix_ignore_case};
use nostos_tweaks::native::app_made_changes;

use crate::app::App;
use crate::kit::*;

#[derive(Default)]
pub struct State {
    /// Newest first.
    entries: Vec<Entry>,
}

struct Entry {
    line: JournalLine,
    /// Begun and never heard of again: the program or the PC went down in the middle of it.
    unfinished: bool,
}

pub fn loaded(app: &mut App, lines: Vec<JournalLine>) {
    app.pages.history.entries = entries(lines);
}

/// "Starting to apply" lines are left out once anything later was written about the same tweak.
fn entries(mut lines: Vec<JournalLine>) -> Vec<Entry> {
    lines.sort_by_key(|l| l.timestamp_utc);
    let mut answered: Vec<String> = Vec::new();
    let mut entries = Vec::with_capacity(lines.len());
    for line in lines.into_iter().rev() {
        let known = answered.iter().any(|id| id.eq_ignore_ascii_case(&line.tweak_id));
        if !known {
            answered.push(line.tweak_id.clone());
        }
        let begins = line.action == "ApplyIntent";
        if !(begins && known) {
            entries.push(Entry { line, unfinished: begins });
        }
    }
    entries
}

/// What an entry is about, which decides how it is told.
enum Kind<'a> {
    Startup {
        on: bool,
    },
    WindowsUpdate(&'a str),
    /// A program installed, updated, removed or brought back.
    App(&'static str),
    Uninstalled,
    Tweak,
}

impl Entry {
    fn kind(&self) -> Kind<'_> {
        let l = &self.line;
        if app_update_journal::owns(&l.tweak_id) {
            Kind::App(match l.origin.as_str() {
                app_update_journal::REMOVED_ORIGIN => "winapp.removed",
                app_update_journal::RESTORED_ORIGIN => "winapp.restored",
                app_update_journal::INSTALL_ORIGIN => "appinstalled",
                _ => "appupdated",
            })
        } else if windows_update_journal::owns(&l.tweak_id) {
            Kind::WindowsUpdate(&l.tweak_id[windows_update_journal::ID_PREFIX.len()..])
        } else if startup_journal::owns(&l.tweak_id) {
            Kind::Startup { on: startup_journal::was_enabled(l.detail.as_deref()) }
        } else if removal_journal::owns(&l.tweak_id) {
            Kind::Uninstalled
        } else {
            Kind::Tweak
        }
    }

    fn worked(&self) -> bool {
        self.line.action == "ApplyCommitted"
    }

    fn failed(&self) -> bool {
        matches!(self.line.action.as_str(), "ApplyFailed" | "RevertFailed")
    }

    fn title(&self, app: &App) -> String {
        let id = &self.line.tweak_id;
        match app.tweak(id) {
            Some(tweak) => tweak.title().into(),
            None => app_made_changes::title_for(id).unwrap_or_else(|| id.clone()),
        }
    }

    fn headline(&self, app: &App) -> String {
        let l = &self.line;
        match self.kind() {
            Kind::App(what) => {
                let id = &l.tweak_id[app_update_journal::ID_PREFIX.len()..];
                let is_windows = what.starts_with("winapp");
                let name = l.detail.as_deref().unwrap_or(if is_windows { "" } else { id });
                let key = match (self.worked(), what) {
                    (true, _) => what.to_string(),
                    (false, "appinstalled") => "appinstallfailed".into(),
                    (false, "appupdated") => "appupdatefailed".into(),
                    (false, _) => format!("{what}.failed"),
                };
                tf!(&format!("journal.headline.{key}"), name)
            }
            Kind::WindowsUpdate(label) => {
                tf!(if self.worked() { "journal.headline.wuinstalled" } else { "journal.headline.wufailed" }, label)
            }
            Kind::Uninstalled => {
                let name = removal_journal::name_of(&l.tweak_id, l.detail.as_deref());
                tf!("journal.headline.uninstalled", name)
            }
            Kind::Startup { on } => {
                let name = startup_journal::name_of(&l.tweak_id, l.detail.as_deref());
                tf!(if on { "journal.headline.startupon" } else { "journal.headline.startupoff" }, name)
            }
            Kind::Tweak => {
                let title = self.title(app);
                match l.action.as_str() {
                    _ if self.unfinished => tf!("journal.headline.interrupted", title),
                    "ApplyCommitted" => tf!("journal.headline.applied", title),
                    "RevertCommitted" => tf!("journal.headline.undone", title),
                    "ApplyFailed" => tf!("journal.headline.applyfailed", title),
                    "RevertFailed" => tf!("journal.headline.revertfailed", title),
                    other => tf!("journal.headline.other", other, title),
                }
            }
        }
    }

    fn explanation(&self) -> String {
        let l = &self.line;
        let who = || origin(&l.origin);
        match self.kind() {
            Kind::Startup { on } => {
                t(if on { "journal.explain.startupon" } else { "journal.explain.startupoff" }).into()
            }
            Kind::Uninstalled => t("journal.explain.uninstalled").into(),
            Kind::App(what) if self.worked() => t(&format!("journal.explain.{what}")).into(),
            Kind::App(_) => tf!("journal.explain.appupdatefailed", l.error.as_deref().unwrap_or_default()),
            Kind::WindowsUpdate(_) => {
                t(if self.worked() { "journal.explain.wuinstalled" } else { "journal.explain.wufailed" }).into()
            }
            Kind::Tweak => match l.action.as_str() {
                _ if self.unfinished => tf!("journal.explain.interrupted", who()),
                "ApplyCommitted" => tf!("journal.explain.applied", who()),
                "RevertCommitted" => tf!("journal.explain.undone", who()),
                "ApplyFailed" => tf!("journal.explain.applyfailed", who()),
                "RevertFailed" => tf!("journal.explain.revertfailed", who()),
                _ => tf!("journal.explain.other", who()),
            },
        }
    }

    fn glyph(&self) -> (&'static str, Tone) {
        match self.kind() {
            Kind::Startup { on: true } => ("▲", Tone::Good),
            Kind::Startup { on: false } => ("▼", Tone::Neutral),
            _ if self.failed() => ("×", Tone::Bad),
            _ if self.unfinished => ("!", Tone::Warn),
            _ if self.line.action == "RevertCommitted" => ("↩", Tone::Good),
            _ => ("✓", Tone::Good),
        }
    }
}

/// Who made a change, as the end of a sentence.
fn origin(origin: &str) -> String {
    if let Some(profile) = strip_prefix_ignore_case(origin, "profile:") {
        return tf!("journal.origin.profile", profile);
    }
    match origin.to_ascii_lowercase().as_str() {
        known @ ("gui" | "cli" | "manual" | "watchdog" | "service" | "watcher") => {
            t(&format!("journal.origin.{known}")).into()
        }
        "reconcile" | "reconciler" => t("journal.origin.reconcile").into(),
        _ => tf!("journal.origin.unknown", origin),
    }
}

fn day(when: Civil, today: Civil) -> String {
    match today.day_number() - when.day_number() {
        0 => t("journal.day.today").into(),
        1 => t("journal.day.yesterday").into(),
        _ => localization::date_text(when, when.year != today.year),
    }
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.history;
    let words =
        col().gap(4.0).child(title(t("history.title"))).child(muted(t("history.intro")).wrapped().line_height(20.0));
    let undo = danger(t("app.revert.all")).enabled(app.can_revert_all()).on_click(|app, cx| app.revert_all(cx));
    let head = row().align(Align::Start).margin(14.0, 2.0, 14.0, 16.0).gap(20.0).child(readable(words)).child(undo);

    let unfinished = state.entries.iter().any(|e| e.unfinished);
    let body = if state.entries.is_empty() {
        empty(icons::CHECK, SUCCESS, t("history.empty")).margin(0.0, 70.0, 0.0, 0.0)
    } else {
        let today = Timestamp::now().local();
        let key = |i: usize| hash((state.entries[i].line.timestamp_utc, &state.entries[i].line.action, i));
        list("history", state.entries.len(), 84.0, key, move |i| entry(app, i, today)).grow()
    };
    panel()
        .pad_ltrb(10.0, 14.0, 10.0, 10.0)
        .child(head)
        .when(unfinished, || {
            let detail = muted(t("history.interrupted.detail")).wrapped();
            notice(Tone::Warn, t("history.interrupted.title"), [detail]).margin(14.0, 0.0, 14.0, 14.0)
        })
        .child(body)
}

fn entry(app: &App, i: usize, today: Civil) -> El<'_> {
    let entries = &app.pages.history.entries;
    let e = &entries[i];
    let at = e.line.timestamp_utc.local();
    let starts_day = i == 0 || entries[i - 1].line.timestamp_utc.local().day_number() != at.day_number();
    let (glyph, tone) = e.glyph();
    let badge = stack().w(28.0).h(28.0).radius(14.0).bg(tone.tint()).margin(0.0, 1.0, 13.0, 0.0);
    let badge = badge.child(text(glyph).color(tone.color()).text_align(Align::Center).align_self(Align::Center));
    let written = |s: &'_ Option<String>| s.as_ref().is_some_and(|s| !s.is_empty());
    let words = col()
        .gap(3.0)
        .grow()
        .child(text(e.headline(app)).semibold().wrapped())
        .child(muted(e.explanation()).wrapped())
        .with(e.line.detail.as_deref().filter(|_| written(&e.line.detail)), |d| mono(d).wrapped().color(FAINT))
        .with(e.line.error.as_deref().filter(|_| written(&e.line.error)), |x| muted(x).wrapped().color(DANGER));
    let line = row_look(false)
        .align(Align::Start)
        .margin(2.0, 1.0, 2.0, 1.0)
        .child(badge)
        .child(faint(format!("{:02}:{:02}", at.hour, at.minute)).w(56.0).margin(0.0, 7.0, 10.0, 0.0))
        .child(words);
    col().when(starts_day, || section(day(at, today)).color(ACCENT_BRIGHT).margin(14.0, 16.0, 0.0, 6.0)).child(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(minute: i64, id: &str, action: &str) -> JournalLine {
        JournalLine {
            timestamp_utc: Timestamp::from_unix_seconds(1_700_000_000 + minute * 60),
            tweak_id: id.into(),
            action: action.into(),
            origin: "gui".into(),
            detail: None,
            error: None,
        }
    }

    #[test]
    fn a_beginning_is_only_told_when_nothing_followed() {
        let lines = vec![
            line(0, "a", "ApplyIntent"),
            line(1, "A", "ApplyCommitted"),
            line(3, "b", "ApplyIntent"),
            line(2, "a", "RevertCommitted"),
        ];
        let got = entries(lines);
        let got: Vec<_> =
            got.iter().map(|e| (e.line.tweak_id.as_str(), e.line.action.as_str(), e.unfinished)).collect();
        let want = [("b", "ApplyIntent", true), ("a", "RevertCommitted", false), ("A", "ApplyCommitted", false)];
        assert_eq!(got, want);
    }

    #[test]
    fn every_kind_of_entry_has_words_in_both_languages() {
        let mut app = App::for_test();
        let mut told = Vec::new();
        for (id, origin) in [
            ("some.tweak", "gui"),
            ("some.tweak", "profile:Recommended"),
            ("startup:x", "gui"),
            ("windows-update:KB5", "gui"),
            ("app:Git", removal_journal::ORIGIN),
            ("app-update:Git.Git", "gui"),
            ("app-update:Git.Git", app_update_journal::INSTALL_ORIGIN),
            ("app-update:Git.Git", app_update_journal::REMOVED_ORIGIN),
            ("app-update:Git.Git", app_update_journal::RESTORED_ORIGIN),
        ] {
            for action in ["ApplyIntent", "ApplyCommitted", "ApplyFailed", "RevertCommitted", "RevertFailed"] {
                told.push(JournalLine { origin: origin.into(), ..line(0, id, action) });
            }
        }
        for l in told {
            loaded(&mut app, vec![l]);
            let e = &app.pages.history.entries[0];
            for words in [e.headline(&app), e.explanation()] {
                assert!(!words.is_empty() && !words.starts_with("journal."), "{:?}: {words}", e.line);
            }
        }
    }
}
