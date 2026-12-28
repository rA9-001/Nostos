//! Presets: named sets of tweaks, applied in one go, with every tweak on show beforehand.

use nostos_core::categories;
use nostos_core::engine::{BatchProgress, Outcome};
use nostos_core::ipc::{ChangeResult, ProfileSummary};
use nostos_core::localization;

use crate::app::App;
use crate::change_summary::ChangeSummary;
use crate::kit::*;
use crate::texts::{admin, catalog};
use crate::tweak_row::TweakRow;

#[derive(Default)]
pub struct State {
    cards: Vec<Card>,
}

struct Card {
    profile: ProfileSummary,
    open: bool,
    run: Option<Run>,
}

/// How far applying one has got.
#[derive(Default)]
struct Run {
    done: usize,
    /// Zero until the first report.
    total: usize,
    /// By the tweak's place in the profile.
    states: Vec<RowState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RowState {
    #[default]
    Idle,
    Running,
    Done,
    Skipped,
    Failed,
}

impl Card {
    fn ids(&self) -> &[String] {
        self.profile.tweak_ids.as_deref().unwrap_or_default()
    }

    fn name(&self) -> &str {
        localization::translate(&format!("profile.{}.name", self.profile.name), &self.profile.name)
    }

    fn description(&self) -> &str {
        localization::translate(&format!("profile.{}.description", self.profile.name), &self.profile.description)
    }
}

pub fn loaded(app: &mut App, profiles: Vec<ProfileSummary>) {
    let mut old = std::mem::take(&mut app.pages.profiles.cards);
    app.pages.profiles.cards = profiles
        .into_iter()
        .map(|profile| match old.iter().position(|c| c.profile.name.eq_ignore_ascii_case(&profile.name)) {
            Some(i) => Card { profile, ..old.swap_remove(i) },
            None => Card { profile, open: false, run: None },
        })
        .collect();
}

// ------------------------------------------------------- what applying it does

/// What applying a profile would do on this PC.
#[derive(Debug, Default, PartialEq)]
struct Outlook {
    known: usize,
    applied: usize,
    /// Cannot work on this PC.
    unavailable: usize,
    needs_admin: usize,
    will_apply: usize,
}

fn outlook(app: &App, card: &Card) -> Outlook {
    let mut o = Outlook::default();
    for tweak in card.ids().iter().filter_map(|id| app.tweak(id)) {
        o.known += 1;
        match (tweak.shows_as_applied(), tweak.is_applicable(), tweak.needs_admin()) {
            (true, ..) => o.applied += 1,
            (_, false, _) => o.unavailable += 1,
            (.., true) => o.needs_admin += 1,
            _ => o.will_apply += 1,
        }
    }
    o
}

impl Outlook {
    fn can_apply(&self, card: &Card) -> bool {
        card.ids().is_empty() || self.will_apply > 0 || (self.needs_admin == 0 && self.known > self.unavailable)
    }

    fn button(&self, card: &Card) -> String {
        match self.will_apply {
            _ if card.ids().is_empty() => t("profiles.apply").into(),
            0 if self.needs_admin > 0 => t("profiles.apply").into(),
            0 => t("profiles.apply.again").into(),
            n => tf!("profiles.apply.count", n),
        }
    }
}

// ------------------------------------------------------------------- applying

fn apply(app: &mut App, cx: &mut Cx, i: usize) {
    if app.busy || app.backend.is_none() {
        return;
    }
    let card = &mut app.pages.profiles.cards[i];
    card.open = true;
    card.run = Some(Run { states: vec![RowState::Idle; card.ids().len()], ..Default::default() });
    let name = card.profile.name.clone();
    let caption = tf!("activity.applying.profile", name.as_str(), card.profile.tweak_count);
    let Some(backend) = app.backend.clone() else { return };
    app.busy = true;
    let task = app.begin(cx, caption, Default::default());
    let (asked, told) = (name.clone(), name.clone());
    cx.spawn_progress(
        move |progress| backend.apply_profile(&asked, &|p| progress.send(p)),
        move |app, _, p: BatchProgress| {
            if let Some(title) = app.tweak(&p.tweak_id).filter(|_| p.is_running()).map(|t| t.title().to_string()) {
                app.describe(task, tf!("activity.applying.one", title));
            }
            progressed(app, &told, &p);
        },
        move |app, cx, results| {
            let ended = {
                let name = name.clone();
                move |app: &mut App, cx: &mut Cx| {
                    if let Some(card) = card_of(app, &name) {
                        card.run = None;
                    }
                    app.finish(cx, task);
                }
            };
            match results {
                Ok(results) => {
                    // What cannot work here was marked before the click, so skipping it is no news.
                    let expected = |r: &ChangeResult| {
                        r.outcome == Outcome::Skipped && app.tweak(&r.tweak_id).is_some_and(|t| !t.is_applicable())
                    };
                    let news: Vec<_> = results.into_iter().filter(|r| !expected(r)).collect();
                    app.report(move || ChangeSummary::for_many(&news, &tf!("activity.preset.named", name.as_str())));
                    app.reload_or_say(cx, ended);
                }
                Err(e) => {
                    app.say_problem(e.to_string());
                    ended(app, cx);
                }
            }
        },
    );
}

fn card_of<'a>(app: &'a mut App, name: &str) -> Option<&'a mut Card> {
    app.pages.profiles.cards.iter_mut().find(|c| c.profile.name == name)
}

fn progressed(app: &mut App, name: &str, p: &BatchProgress) {
    let Some(card) = card_of(app, name) else { return };
    let row = card.ids().iter().position(|id| id.eq_ignore_ascii_case(&p.tweak_id));
    let Some(run) = &mut card.run else { return };
    run.total = p.total;
    if !p.is_running() {
        run.done = p.index;
    }
    if let Some(state) = row.and_then(|i| run.states.get_mut(i)) {
        *state = match p.outcome {
            None => RowState::Running,
            Some(Outcome::Failed | Outcome::RolledBack) => RowState::Failed,
            Some(Outcome::Skipped | Outcome::NothingToRevert) => RowState::Skipped,
            Some(_) => RowState::Done,
        };
    }
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let cards = &app.pages.profiles.cards;
    scroll("profiles", col().gap(10.0).each(cards.iter().enumerate().map(|(i, c)| card(app, i, c))))
}

fn card<'a>(app: &'a App, i: usize, c: &'a Card) -> El<'a> {
    let o = outlook(app, c);
    let expands = !c.ids().is_empty();
    let chevron = if c.open { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN };
    let name = row()
        .gap(10.0)
        .when(expands, || icon(chevron, 9.0).color(MUTED))
        .child(title(c.name()))
        .child(chip(tf!("profiles.count", c.profile.tweak_count), Tone::Neutral))
        .when(expands, || chip(tf!("profiles.applied", o.applied, c.ids().len() - o.unavailable), Tone::Good))
        .when(o.unavailable > 0, || chip(tf!("profiles.unavailable", o.unavailable), Tone::Neutral));
    let words =
        col().gap(7.0).max_w(980.0).grow().child(name).child(muted(c.description()).wrapped().line_height(22.0)).when(
            o.needs_admin > 0,
            || {
                let note = format!("{} {}", tf!("admin.profile", o.needs_admin), admin::remedy_machine_wide());
                faint(note).wrapped().color(WARNING).line_height(20.0)
            },
        );
    let words = words.apply_if(expands, |w| {
        w.label(c.name()).on_click(move |app, _| {
            let card = &mut app.pages.profiles.cards[i];
            card.open = !card.open;
        })
    });
    let run = button(o.button(c)).enabled(!app.busy && o.can_apply(c)).on_click(move |app, cx| apply(app, cx, i));
    panel()
        .pad(20.0)
        .key(&c.profile.name)
        .child(row().gap(20.0).child(readable(words)).child(run))
        .with(c.run.as_ref(), |run| {
            let counted = run.total > 0;
            let done = counted.then_some(run.done as f32 / run.total as f32);
            col()
                .gap(6.0)
                .margin(0.0, 14.0, 0.0, 0.0)
                .child(progress(done).h(3.0))
                .when(counted, || faint(tf!("profiles.progress", run.done, run.total)))
        })
        .when(c.open && expands, || {
            inset().pad_ltrb(4.0, 8.0, 14.0, 10.0).margin(0.0, 16.0, 0.0, 0.0).gap(12.0).each(groups(app, c))
        })
}

/// The tweaks of a profile by category, in the catalog's order.
fn groups<'a>(app: &'a App, c: &'a Card) -> Vec<El<'a>> {
    let mut rows: Vec<_> = c.ids().iter().enumerate().map(|(i, id)| (i, id, app.tweak(id))).collect();
    let place = |t: Option<&TweakRow>| {
        t.map(|t| {
            (categories::group_of(t.category()), categories::order_of(t.category()), t.category_name().to_lowercase())
        })
    };
    // Those this build does not know come last.
    rows.sort_by_cached_key(|(_, _, t)| (t.is_none(), place(*t)));
    rows.chunk_by(|a, b| a.2.map(|t| t.category()) == b.2.map(|t| t.category()))
        .map(|group| {
            let name = group[0].2.map_or(t("profiles.unknown"), |t| t.category_name());
            let applied = group.iter().filter(|r| r.2.is_some_and(TweakRow::shows_as_applied)).count();
            let possible = group.iter().filter(|r| r.2.is_none_or(TweakRow::is_applicable)).count();
            let head = row()
                .margin(14.0, 0.0, 0.0, 6.0)
                .child(section(name).grow())
                .child(faint(format!("{applied}/{possible}")).size(FONT_LABEL));
            let states = c.run.as_ref().map(|r| &r.states);
            let state = |i: usize| states.and_then(|s| s.get(i)).copied().unwrap_or_default();
            col().gap(1.0).child(head).each(group.iter().map(|(i, id, tweak)| tweak_line(id, *tweak, state(*i))))
        })
        .collect()
}

fn tweak_line<'a>(id: &'a str, tweak: Option<&'a TweakRow>, state: RowState) -> El<'a> {
    let applied = tweak.is_some_and(TweakRow::shows_as_applied);
    let why_not = tweak.filter(|t| !t.is_applicable());
    let why_not = why_not.map(|t| t.why_not_applicable().unwrap_or(crate::kit::t("tweaks.na.header").into()));
    let available = tweak.is_some() && why_not.is_none();
    let (glyph, color) = match state {
        RowState::Done => ("✓", SUCCESS),
        RowState::Skipped => ("–", MUTED),
        RowState::Failed => ("✕", DANGER_TEXT),
        _ if !available => ("–", MUTED),
        _ if applied => ("✓", SUCCESS),
        _ => ("○", FAINT),
    };
    let opacity = match state {
        RowState::Running => 1.0,
        RowState::Idle if applied || !available => 0.5,
        RowState::Idle => 1.0,
        _ => 0.75,
    };
    let mark = stack().w(26.0).align(Align::Center);
    let mark = match state {
        RowState::Running => mark.child(ring(14.0).align_self(Align::Center)),
        _ => mark.child(text(glyph).size(FONT_SECONDARY).color(color).text_align(Align::Center)),
    };
    let words =
        col().gap(1.0).grow().child(text(tweak.map_or(id, TweakRow::title))).with(why_not, |why| muted(why).wrapped());
    let risk = match tweak {
        Some(tweak) => chip(catalog::risk(tweak.risk()), tweak.risk_tone()),
        None => chip(t("profiles.unknown"), Tone::Bad),
    };
    row()
        .margin(0.0, 3.0, 0.0, 3.0)
        .opacity(opacity)
        .when(state == RowState::Running, || {
            stack().w(2.0).h(16.0).radius(1.0).bg(ACCENT_BRIGHT).margin(0.0, 0.0, 4.0, 0.0)
        })
        .child(mark)
        .child(words)
        .child(risk.margin(10.0, 0.0, 0.0, 0.0))
}

#[cfg(test)]
mod tests {
    use nostos_core::ipc::TweakStatusSummary;

    use super::*;
    use crate::testing::tweak;

    fn profile(ids: &[&str]) -> ProfileSummary {
        ProfileSummary {
            name: "Mine".into(),
            description: "x".into(),
            tweak_count: ids.len(),
            tweak_ids: Some(ids.iter().map(|i| i.to_string()).collect()),
        }
    }

    fn on(s: TweakStatusSummary) -> TweakStatusSummary {
        TweakStatusSummary { is_applied: true, ..s }
    }

    fn not_here(s: TweakStatusSummary) -> TweakStatusSummary {
        TweakStatusSummary { is_applicable: false, ..s }
    }

    #[test]
    fn a_card_says_what_applying_it_would_do() {
        let (mut app, ..) = App::with_tweaks(vec![tweak("a"), on(tweak("b")), not_here(tweak("c")), tweak("d")]);
        app.tweak_mut("d").unwrap().machine_scope = false;
        loaded(&mut app, vec![profile(&["a", "b", "c", "d", "gone"])]);
        let card = &app.pages.profiles.cards[0];
        let o = outlook(&app, card);
        assert_eq!(o, Outlook { known: 4, applied: 1, unavailable: 1, needs_admin: 1, will_apply: 1 });
        assert_eq!(o.button(card), tf!("profiles.apply.count", 1));
        assert!(o.can_apply(card));

        let only = |id: &str| {
            let card = Card { profile: profile(&[id]), open: false, run: None };
            let o = outlook(&app, &card);
            (o.can_apply(&card), o.button(&card))
        };
        assert_eq!(only("b"), (true, t("profiles.apply.again").to_string()));
        assert!(!only("c").0);
        assert_eq!(only("d"), (false, t("profiles.apply").to_string()));
    }

    #[test]
    fn applying_shows_every_step_and_does_not_report_what_was_expected() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a"), not_here(tweak("b"))]);
        fake.made().profiles = vec![profile(&["a", "b"])];
        fake.made().results = vec![ChangeResult::new("b", Outcome::Skipped, "not here")];
        loaded(&mut app, vec![profile(&["a", "b"])]);
        apply(&mut app, &mut cx, 0);
        assert!(app.busy && app.pages.profiles.cards[0].open);
        let step = |i, id: &str, outcome| BatchProgress { index: i, total: 2, tweak_id: id.into(), outcome };
        progressed(&mut app, "Mine", &step(1, "A", None));
        let state = |app: &App| {
            let run = app.pages.profiles.cards[0].run.as_ref().unwrap();
            (run.done, run.total, run.states.clone())
        };
        assert_eq!(state(&app), (0, 2, vec![RowState::Running, RowState::Idle]));
        progressed(&mut app, "Mine", &step(2, "b", Some(Outcome::Skipped)));
        assert_eq!(state(&app), (2, 2, vec![RowState::Running, RowState::Skipped]));

        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["profile Mine", "status"]);
        assert!(!app.busy && app.pages.profiles.cards[0].run.is_none());
        let told = app.status().unwrap();
        assert_eq!(
            told,
            ChangeSummary::for_many(
                &[ChangeResult::new("a", Outcome::Applied, "ok")],
                &tf!("activity.preset.named", "Mine")
            )
        );
    }
}
