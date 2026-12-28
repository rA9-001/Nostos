//! The catalog: what to look for, the list, and everything there is to know about one tweak.

use nostos_core::categories::{self, TweakGroup};
use nostos_core::tweak::{Risk, TweakChoice};

use crate::app::App;
use crate::change_summary::ChangeSummary;
use crate::changes::Change;
use crate::kit::*;
use crate::texts::{admin, catalog};
use crate::tweak_row::TweakRow;

#[derive(Default)]
pub struct State {
    filter: Filter,
    search: String,
    selected: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Category(String),
    /// Not a category: whether a tweak fits this PC is something each look at it finds out.
    NotApplicable,
}

impl Filter {
    fn takes(&self, tweak: &TweakRow) -> bool {
        match self {
            Self::All => true,
            Self::Category(id) => tweak.category().eq_ignore_ascii_case(id),
            Self::NotApplicable => !tweak.is_applicable(),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::All => t("tweaks.all"),
            Self::Category(id) => catalog::category_name(id),
            Self::NotApplicable => t("tweaks.na.name"),
        }
    }

    /// What it says about everything in it.
    fn promise(&self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Category(id) => catalog::category_promise(id),
            Self::NotApplicable => Some(t("tweaks.na.description")),
        }
    }

    /// The heading above it, where it begins a new part of the list.
    fn heading(&self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Category(id) => {
                let group = categories::group_of(id);
                let first = categories::in_group(group).next()?;
                first.id.eq_ignore_ascii_case(id).then(|| catalog::group_name(group))
            }
            Self::NotApplicable => Some(t("tweaks.thispc")),
        }
    }
}

/// The headings a row stands under.
struct Place<'a> {
    /// Only where the whole catalog is listed.
    group: Option<TweakGroup>,
    section: Section<'a>,
}

#[derive(PartialEq)]
enum Section<'a> {
    NotApplicable,
    Category(&'a str),
    /// Inside one category what is left to ask is what a change can cost.
    Risk(Risk),
}

impl<'a> Place<'a> {
    fn of(tweak: &'a TweakRow, filter: &Filter) -> Self {
        let whole = *filter == Filter::All && tweak.is_applicable();
        let section = match filter {
            _ if !tweak.is_applicable() => Section::NotApplicable,
            Filter::Category(_) => Section::Risk(tweak.risk()),
            _ => Section::Category(tweak.category()),
        };
        Self { group: whole.then(|| categories::group_of(tweak.category())), section }
    }
}

/// The headings that begin with a row, if any do.
fn headings<'a>(rows: &[&'a TweakRow], i: usize, filter: &Filter) -> (Option<TweakGroup>, Option<Section<'a>>) {
    let here = Place::of(rows[i], filter);
    let Some(before) = i.checked_sub(1).map(|i| Place::of(rows[i], filter)) else {
        return (here.group, Some(here.section));
    };
    (here.group.filter(|_| here.group != before.group), (here.section != before.section).then_some(here.section))
}

impl<'a> Section<'a> {
    fn words(&self) -> (&'a str, &'static str) {
        match *self {
            Self::NotApplicable => (t("tweaks.na.header"), t("tweaks.na.description")),
            Self::Category(id) => (catalog::category_name(id), catalog::category_promise(id).unwrap_or_default()),
            Self::Risk(risk) => (catalog::risk_band_name(risk), catalog::risk_band_description(risk)),
        }
    }
}

fn offered(app: &App) -> impl Iterator<Item = &TweakRow> {
    app.tweaks.iter().filter(|t| !t.is_retired())
}

/// The filters worth offering, in reading order. One that would find nothing is left out.
fn filters(app: &App) -> Vec<Filter> {
    let mut found: Vec<&str> = Vec::new();
    for tweak in offered(app) {
        if !found.iter().any(|id| id.eq_ignore_ascii_case(tweak.category())) {
            found.push(tweak.category());
        }
    }
    found.sort_by_key(|&id| (categories::group_of(id), categories::order_of(id), id));
    let found = found.into_iter().map(|id| Filter::Category(id.into()));
    let missing = offered(app).any(|t| !t.is_applicable()).then_some(Filter::NotApplicable);
    std::iter::once(Filter::All).chain(found).chain(missing).collect()
}

/// The rows to show: what cannot be used here last, and the safest of every section first.
fn listed<'a>(app: &'a App, filter: &Filter) -> Vec<&'a TweakRow> {
    let search = &app.pages.tweaks.search;
    let mut rows: Vec<_> = offered(app).filter(|t| filter.takes(t) && t.matches(search)).collect();
    rows.sort_by_key(|&t| {
        let category = t.category();
        (!t.is_applicable(), categories::group_of(category), categories::order_of(category), category, t.risk(), t.id())
    });
    rows
}

/// Taken out of the catalog since it was applied here.
fn retired(app: &App) -> Vec<&TweakRow> {
    let mut rows: Vec<_> = app.tweaks.iter().filter(|t| t.is_retired() && t.is_managed()).collect();
    rows.sort_by_key(|t| t.title().to_lowercase());
    rows
}

// ------------------------------------------------------------------- actions

/// Shows this one alone, chosen.
pub fn show_only(app: &mut App, cx: &mut Cx, id: &str) {
    app.pages.tweaks = State { filter: Filter::All, search: id.into(), selected: Some(id.into()) };
    cx.scroll_to_top("tweaks");
}

/// Looks for something else. What is no longer in the list is no longer chosen either.
fn look_for(app: &mut App, cx: &mut Cx, change: impl FnOnce(&mut State)) {
    change(&mut app.pages.tweaks);
    let state = &app.pages.tweaks;
    if let Some(id) = &state.selected
        && !listed(app, &state.filter).iter().any(|t| t.is(id))
    {
        app.pages.tweaks.selected = None;
    }
    cx.scroll_to_top("tweaks");
}

fn pick(app: &mut App, cx: &mut Cx, id: &str, choice: usize, option: usize) {
    if let Some(row) = app.tweak_mut(id)
        && row.chosen[choice] != option
    {
        row.chosen[choice] = option;
        app.refresh_tweak(cx, id);
    }
}

fn undo_retired(app: &mut App, cx: &mut Cx) {
    let ids: Vec<_> = retired(app).iter().map(|t| t.id().to_string()).collect();
    app.run_alone(
        cx,
        t("tweaks.retired.undoing").into(),
        move |backend| {
            let mut results = Vec::new();
            for id in &ids {
                results.extend(backend.revert(id)?);
            }
            Ok(results)
        },
        |app, cx, task, results| {
            app.report(move || ChangeSummary::for_many(&results, t("tweaks.retired.title")));
            app.reload_or_say(cx, move |app, cx| app.finish(cx, task));
        },
    );
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    // The columns at the sides give way before the list between them is too narrow to read.
    fit(move |width| {
        let state = &app.pages.tweaks;
        let filters = filters(app);
        let filter = filters.iter().find(|f| **f == state.filter).cloned().unwrap_or_default();
        let rows = listed(app, &filter);
        let chosen = state.selected.as_deref().and_then(|id| rows.iter().find(|t| t.is(id)).copied());
        let (left, right) = ((width * 0.26).min(272.0), (width * 0.34).min(404.0));
        let narrow = width - left - right < 480.0;
        row()
            .align(Align::Stretch)
            .gap(12.0)
            .child(finder(state, filters, &filter, narrow).w(left))
            .child(catalog_list(app, rows, filter, chosen, narrow).grow())
            .child(details(chosen).w(right))
    })
}

fn finder<'a>(state: &'a State, filters: Vec<Filter>, chosen: &Filter, narrow: bool) -> El<'a> {
    let find = search("tweaks.search", &state.search, t("tweaks.search"), |app, cx, words| {
        look_for(app, cx, |state| state.search = words);
    });
    let promise = chosen.promise().map(|p| {
        let words = muted(p).size(FONT_DETAIL).wrapped();
        inset().margin(0.0, 14.0, 0.0, 0.0).child(words)
    });
    // Where it would take the room the filters need, it scrolls along at their end.
    let (inside, below) = if narrow { (promise, None) } else { (None, promise) };
    let pills = filters.into_iter().map(|filter| {
        let selected = filter == *chosen;
        pill(filter, selected)
    });
    let list = col().gap(4.0).child(section(t("tweaks.category")).margin(12.0, 0.0, 0.0, 4.0)).each(pills).each(inside);
    panel().pad(13.0).child(find.margin(0.0, 0.0, 0.0, 16.0)).child(scroll("tweaks.filters", list).grow()).each(below)
}

fn pill<'a>(filter: Filter, selected: bool) -> El<'a> {
    let p = Paint::default();
    let (base, hover) = if selected {
        (p.bg(ACCENT_TINT).fg(WHITE), p.bg(ACCENT_TINT).fg(WHITE))
    } else {
        (p.fg(MUTED), p.bg(SURFACE_HOVER).fg(TEXT))
    };
    let bar = stack().w(3.0).radius(2.0).margin(0.0, 1.0, 11.0, 1.0).align_self(Align::Stretch);
    let bar = bar.bg(if selected { ACCENT_BRIGHT } else { Color::NONE });
    let name = text(filter.name().to_string()).grow().apply_if(selected, El::semibold);
    let line = row().paint(base).hover(hover).radius(CORNER_CONTROL).pad_xy(0.0, 8.0).role(Role::Tab(selected));
    let heading = filter.heading().map(str::to_uppercase);
    let line = line.child(bar).child(name).on_click(move |app, cx| {
        look_for(app, cx, |state| state.filter = filter.clone());
    });
    col().with(heading, |h| section(h).margin(12.0, 14.0, 0.0, 6.0)).child(line)
}

fn catalog_list<'a>(
    app: &'a App,
    rows: Vec<&'a TweakRow>,
    filter: Filter,
    chosen: Option<&'a TweakRow>,
    narrow: bool,
) -> El<'a> {
    let retired = retired(app);
    let working = app.activity.is_visible();
    let nothing = rows.is_empty() && !app.pages.tweaks.search.trim().is_empty();
    let body = if nothing {
        empty(icons::SEARCH, FAINT, t("apps.empty")).margin(0.0, 60.0, 0.0, 0.0).grow()
    } else {
        let keys: Vec<_> = rows.iter().map(|t| hash(t.id())).collect();
        let build = move |i: usize| {
            let selected = chosen.is_some_and(|c| c.is(rows[i].id()));
            headed(&rows, i, &filter, entry(rows[i], selected, narrow))
        };
        list("tweaks", keys.len(), 65.0, move |i| keys[i], build).grow()
    };
    panel()
        .pad_xy(8.0, 10.0)
        // Always there, so the list does not move.
        .child(stack().h(2.0).margin(6.0, 0.0, 6.0, 6.0).when(working, || progress(None).h(2.0)))
        .when(!retired.is_empty(), || retired_card(&retired, app.busy, narrow))
        .child(body)
}

/// Without room for the words they are in the tip.
fn retired_card<'a>(retired: &[&'a TweakRow], busy: bool, narrow: bool) -> El<'a> {
    let titles: Vec<_> = retired.iter().map(|t| t.title()).collect();
    let words = tf!("tweaks.retired.text", titles.len(), titles.join(", "));
    let name = text(t("tweaks.retired.title")).semibold().wrapped();
    let undo = button(t("tweaks.retired.undo")).enabled(!busy).on_click(undo_retired);
    let card = inset().pad_xy(14.0, 12.0).margin(6.0, 0.0, 6.0, 10.0);
    if narrow {
        return card.gap(9.0).tip(words).child(name).child(undo);
    }
    let words = col().gap(3.0).grow().child(name).child(muted(words).size(FONT_DETAIL).wrapped());
    card.child(row().gap(14.0).child(words).child(undo))
}

/// The row under the headings that begin with it.
fn headed<'a>(rows: &[&'a TweakRow], i: usize, filter: &Filter, line: El<'a>) -> El<'a> {
    let (group, begun) = headings(rows, i, filter);
    let small = |words| muted(words).size(FONT_DETAIL).wrapped();
    col()
        .with(group, |group| {
            let heading = col().gap(2.0).margin(14.0, if i == 0 { 8.0 } else { 22.0 }, 14.0, 4.0);
            heading.child(title(catalog::group_name(group))).child(small(catalog::group_description(group)))
        })
        .with(begun, |s| {
            let (name, about) = s.words();
            let heading = col().gap(3.0).margin(14.0, 16.0, 14.0, 8.0);
            heading.child(section(name).color(ACCENT_BRIGHT).wrapped()).child(small(about))
        })
        .child(line)
}

fn entry(tweak: &TweakRow, selected: bool, narrow: bool) -> El<'_> {
    let state = if tweak.busy {
        ring(18.0).align_self(Align::Center)
    } else {
        let on = tweak.shows_as_applied();
        chip(catalog::state(on), if on { Tone::Good } else { Tone::Faint }).align_self(Align::Start)
    };
    let ratings = if narrow { wrap().margin(0.0, 4.0, 0.0, 0.0) } else { row().margin(12.0, 0.0, 2.0, 0.0) };
    let ratings = ratings
        .gap(5.0)
        .child(risk_chip(tweak))
        .child(evidence_chip(tweak))
        .when(tweak.is_managed(), || chip(t("tweaks.managed"), Tone::Accent))
        .when(tweak.needs_admin(), || chip(admin::badge(), Tone::Warn));
    let words = col().gap(3.0).grow().child(text(tweak.title()).semibold().apply_if(narrow, El::wrapped));
    let words = if narrow {
        words.child(mono(tweak.id())).child(faint(tweak.facets()).wrapped())
    } else {
        words.child(row().gap(9.0).child(mono(tweak.id())).child(faint(tweak.facets()).grow()))
    };
    let words = words.with(tweak.why_not_applicable().filter(|_| !tweak.is_applicable()), |why| {
        muted(why).size(FONT_DETAIL).wrapped().color(WARNING)
    });
    let id = tweak.id().to_string();
    let line = row_look(selected)
        .margin(2.0, 1.0, 2.0, 1.0)
        .role(Role::Radio(selected))
        .child(stack().w(if narrow { 42.0 } else { 56.0 }).margin(0.0, 0.0, 12.0, 0.0).child(state))
        .on_click(move |app, _| app.pages.tweaks.selected = Some(id.clone()));
    if narrow { line.child(words.child(ratings)) } else { line.child(words).child(ratings) }
}

fn risk_chip<'a>(tweak: &TweakRow) -> El<'a> {
    chip(catalog::risk(tweak.risk()), tweak.risk_tone())
}

fn evidence_chip<'a>(tweak: &TweakRow) -> El<'a> {
    chip(catalog::evidence(tweak.status.tweak.evidence), tweak.evidence_tone())
}

fn details<'a>(chosen: Option<&'a TweakRow>) -> El<'a> {
    let Some(tweak) = chosen else {
        let hint = empty(icons::SEARCH, FAINT, t("tweaks.empty")).margin(0.0, 60.0, 0.0, 0.0);
        return panel().pad(18.0).child(hint);
    };
    let labelled = |label, quoted: El<'a>| col().gap(6.0).child(section(t(label))).child(quoted);
    let state = mono(tweak.status.state_description.as_str()).wrapped().color(TEXT);
    let docs = mono(format!("docs/tweaks/{}.md", tweak.id())).wrapped().color(ACCENT_BRIGHT);
    let warning = |label: &'static str, words: El<'a>| {
        let words = col().gap(4.0).grow().child(section(label).color(WARNING_TEXT)).child(words.wrapped());
        nostos_ui::theme::banner(Tone::Warn).margin(0.0, 0.0, 0.0, 0.0).child(words)
    };
    let why_not = (!tweak.is_applicable()).then(|| tweak.why_not_applicable().unwrap_or_default().into_owned());
    let choices = tweak.status.tweak.choices.iter().enumerate().map(|(i, c)| choice(tweak, i, c));
    let body = col()
        .gap(14.0)
        .child(
            col()
                .gap(6.0)
                .child(text(tweak.title()).size(FONT_HEADING).bold().wrapped())
                .child(mono(tweak.id()).wrapped()),
        )
        .child(
            wrap()
                .gap(7.0)
                .child(risk_chip(tweak))
                .child(evidence_chip(tweak))
                .child(chip(catalog::scope(tweak.status.tweak.scope), Tone::Neutral)),
        )
        .child(text(tweak.summary()).wrapped().line_height(24.0))
        .child(labelled("tweaks.currentvalue", inset().child(state)))
        .each(choices)
        .when(tweak.needs_admin(), || warning(admin::badge(), muted(tweak.admin_note())))
        .with(why_not, |why| warning(t("tweaks.na.heading"), muted(why)))
        .child(labelled("tweaks.documentation", docs))
        .child(actions(tweak));
    // Each with a place of its own: another tweak is read from its beginning.
    panel().pad(18.0).child(scroll(&format!("tweak:{}", tweak.id()), body).grow())
}

fn actions<'a>(tweak: &'a TweakRow) -> El<'a> {
    let act = |button: El<'a>, change: Change| {
        let id = tweak.id().to_string();
        let possible = !tweak.busy && (tweak.is_applicable() || change == Change::Revert);
        button.enabled(possible).on_click(move |app, cx| app.change_tweak(cx, &id, change))
    };
    let less = row()
        .gap(8.0)
        .child(act(button(t("tweaks.dryrun")), Change::DryRun).grow())
        .child(act(danger(t("tweaks.revert")), Change::Revert).grow());
    col()
        .gap(8.0)
        .child(act(accent(t("tweaks.apply")), Change::Apply))
        .child(less)
        .child(faint(t("tweaks.revertnote")).wrapped())
}

/// Every option with its explanation in sight: those are what is being chosen between.
fn choice<'a>(tweak: &'a TweakRow, at: usize, choice: &'a TweakChoice) -> El<'a> {
    let options = choice.options.iter().enumerate().map(|(i, option)| {
        let chosen = tweak.chosen[at] == i;
        let name = catalog::option_title(tweak.id(), &choice.id, &option.id, &option.title);
        let label = wrap()
            .gap(8.0)
            .grow()
            .child(text(name).semibold().size(FONT_SECONDARY).wrapped())
            .when(option.recommended, || chip(t("tweaks.recommended"), Tone::Good));
        let about = catalog::option_description(tweak.id(), &choice.id, &option.id, &option.description);
        let about = muted(about).size(FONT_DETAIL).wrapped().margin(31.0, 0.0, 0.0, 0.0);
        let id = tweak.id().to_string();
        card()
            .pad_xy(12.0, 10.0)
            .gap(4.0)
            .role(Role::Radio(chosen))
            .hover(Paint::default().bg(SURFACE_FLAT).border(STROKE_STRONG))
            .on_click(move |app, cx| pick(app, cx, &id, at, i))
            .child(radio(label, chosen))
            .child(about)
    });
    let title = catalog::choice_title(tweak.id(), &choice.id, &choice.title);
    let about = catalog::choice_description(tweak.id(), &choice.id, &choice.description);
    col()
        .gap(8.0)
        .child(section(title.to_uppercase()))
        .when(!about.is_empty(), || muted(about).wrapped())
        .child(col().gap(6.0).each(options))
}

#[cfg(test)]
mod tests {
    use nostos_core::ipc::TweakStatusSummary;

    use super::*;
    use crate::testing::{FakeBackend, choice, tweak};

    fn filed(id: &str, category: &str, risk: Risk) -> TweakStatusSummary {
        let mut t = tweak(id);
        t.tweak.category = category.into();
        t.tweak.risk = risk;
        t
    }

    fn unavailable(id: &str, category: &str) -> TweakStatusSummary {
        TweakStatusSummary {
            is_applicable: false,
            not_applicable_reason: Some("'x' does not exist on this PC".into()),
            ..filed(id, category, Risk::Safe)
        }
    }

    /// Both halves of the catalog, more than one risk in a category, one that cannot run here.
    fn mixed() -> (App, Cx, FakeBackend) {
        App::with_tweaks(vec![
            filed("startup.a", categories::STARTUP, Risk::Safe),
            filed("perf.z", categories::PERFORMANCE, Risk::Safe),
            filed("perf.a", categories::PERFORMANCE, Risk::Risky),
            unavailable("ping.gone", categories::PING),
            filed("ping.b", categories::PING, Risk::Moderate),
            filed("perf.m", categories::PERFORMANCE, Risk::Moderate),
            filed("notify.a", categories::INTERRUPTIONS, Risk::Safe),
        ])
    }

    fn only(category: &str) -> Filter {
        Filter::Category(category.into())
    }

    fn choose(app: &mut App, cx: &mut Cx, filter: Filter) {
        look_for(app, cx, |s| s.filter = filter);
    }

    fn type_in(app: &mut App, cx: &mut Cx, words: &str) {
        look_for(app, cx, |s| s.search = words.into());
    }

    fn ids(app: &App) -> Vec<&str> {
        listed(app, &app.pages.tweaks.filter).iter().map(|t| t.id()).collect()
    }

    /// Which headings are drawn above which rows.
    fn headed_rows(app: &App) -> Vec<(&str, Option<TweakGroup>, &str)> {
        let filter = &app.pages.tweaks.filter;
        let rows = listed(app, filter);
        let found = (0..rows.len()).filter_map(|i| {
            let (group, section) = headings(&rows, i, filter);
            Some((rows[i].id(), group, section?.words().0))
        });
        found.collect()
    }

    #[test]
    fn the_catalog_is_in_reading_order_and_the_safest_of_each_beguncomes_first() {
        let (app, ..) = mixed();
        assert_eq!(ids(&app), ["perf.z", "perf.m", "perf.a", "ping.b", "notify.a", "startup.a", "ping.gone"]);
        let name = catalog::category_name;
        assert_eq!(
            headed_rows(&app),
            [
                ("perf.z", Some(TweakGroup::Gaming), name(categories::PERFORMANCE)),
                ("ping.b", None, name(categories::PING)),
                ("notify.a", Some(TweakGroup::Windows), name(categories::INTERRUPTIONS)),
                ("startup.a", None, name(categories::STARTUP)),
                ("ping.gone", None, t("tweaks.na.header")),
            ]
        );
    }

    #[test]
    fn inside_a_category_the_headings_are_the_risks_and_what_cannot_run_comes_last() {
        let (mut app, mut cx, _) = mixed();
        choose(&mut app, &mut cx, only(categories::PERFORMANCE));
        let risks = [("perf.z", Risk::Safe), ("perf.m", Risk::Moderate), ("perf.a", Risk::Risky)];
        assert_eq!(headed_rows(&app), risks.map(|(id, r)| (id, None, catalog::risk_band_name(r))));
        choose(&mut app, &mut cx, only(categories::PING));
        assert_eq!(headed_rows(&app)[1..], [("ping.gone", None, t("tweaks.na.header"))]);
    }

    #[test]
    fn what_cannot_run_here_is_a_filter_of_its_own_only_where_there_is_any() {
        let (mut app, mut cx, fake) = mixed();
        assert_eq!(
            filters(&app),
            [
                Filter::All,
                only(categories::PERFORMANCE),
                only(categories::PING),
                only(categories::INTERRUPTIONS),
                only(categories::STARTUP),
                Filter::NotApplicable,
            ]
        );
        choose(&mut app, &mut cx, Filter::NotApplicable);
        assert_eq!(ids(&app), ["ping.gone"]);
        assert!(app.pages.tweaks.filter.promise().is_some());

        fake.made().statuses.retain(|s| s.is_applicable);
        app.reload(&mut cx, false, |_, _, _| {});
        cx.settle(&mut app);
        assert!(!filters(&app).contains(&Filter::NotApplicable));
    }

    #[test]
    fn every_filter_but_everything_says_what_it_promises() {
        assert_eq!(Filter::All.promise(), None);
        let headed: Vec<_> = categories::ALL.iter().filter(|c| only(c.id).heading().is_some()).map(|c| c.id).collect();
        assert_eq!(headed, [categories::PERFORMANCE, categories::SECURITY, categories::INTERRUPTIONS]);
        for c in &categories::ALL {
            assert!(!only(c.id).promise().unwrap().is_empty());
        }
    }

    #[test]
    fn a_search_knows_the_words_players_use_and_narrows_a_category() {
        let (mut app, mut cx, _) = mixed();
        type_in(&mut app, &mut cx, "hitching");
        assert_eq!(ids(&app), ["perf.z", "perf.m", "perf.a"]);
        type_in(&mut app, &mut cx, "a");
        choose(&mut app, &mut cx, only(categories::PING));
        assert_eq!(ids(&app), ["ping.b", "ping.gone"]);
        type_in(&mut app, &mut cx, "GONE");
        assert_eq!(ids(&app), ["ping.gone"]);
        type_in(&mut app, &mut cx, "  ");
        assert_eq!(ids(&app).len(), 2);
    }

    #[test]
    fn a_choice_the_filter_removes_is_gone_for_good() {
        let (mut app, mut cx, _) = mixed();
        app.pages.tweaks.selected = Some("notify.a".into());
        choose(&mut app, &mut cx, only(categories::INTERRUPTIONS));
        assert_eq!(app.pages.tweaks.selected.as_deref(), Some("notify.a"));
        choose(&mut app, &mut cx, only(categories::PERFORMANCE));
        choose(&mut app, &mut cx, Filter::All);
        assert_eq!(app.pages.tweaks.selected, None);
    }

    #[test]
    fn a_look_at_the_machine_keeps_the_filter_and_the_choice() {
        let (mut app, mut cx, _) = mixed();
        choose(&mut app, &mut cx, only(categories::PING));
        app.pages.tweaks.selected = Some("ping.b".into());
        app.refresh(&mut cx);
        cx.settle(&mut app);
        assert_eq!(app.pages.tweaks.filter, only(categories::PING));
        assert_eq!(app.pages.tweaks.selected.as_deref(), Some("ping.b"));
    }

    #[test]
    fn another_page_can_show_one_tweak() {
        let (mut app, mut cx, _) = mixed();
        choose(&mut app, &mut cx, only(categories::PING));
        app.show_tweak(&mut cx, "perf.m");
        assert_eq!(app.tab, crate::app::Tab::Tweaks);
        assert_eq!(ids(&app), ["perf.m"]);
        assert_eq!(app.pages.tweaks.selected.as_deref(), Some("perf.m"));
    }

    #[test]
    fn what_cannot_run_here_never_reads_as_on() {
        let mut gone = unavailable("gone", categories::PING);
        gone.is_applied = true;
        let (app, ..) = App::with_tweaks(vec![gone]);
        assert!(!app.tweaks[0].shows_as_applied() && !app.tweaks[0].is_interactive());
    }

    #[test]
    fn another_option_is_read_again_and_sent_with_a_change() {
        let mut t = tweak("a");
        t.tweak.choices = vec![choice("level", &["basic", "deep"])];
        let mut deep = t.clone();
        deep.state_description = "deep state".into();
        let (mut app, mut cx, fake) = App::with_tweaks(vec![t]);
        fake.made().by_option = vec![("a:deep".into(), deep)];

        pick(&mut app, &mut cx, "a", 0, 0);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty(), "it was that one already");
        pick(&mut app, &mut cx, "a", 0, 1);
        cx.settle(&mut app);
        assert_eq!(app.tweaks[0].status.state_description, "deep state");
        app.change_tweak(&mut cx, "a", Change::DryRun);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls[..2], ["status a level=deep", "try a level=deep"]);
        assert!(!fake.made().calls.iter().any(|c| c.starts_with("apply")));
    }

    #[test]
    fn what_is_no_longer_offered_is_only_a_card_that_undoes_it() {
        let old = |id: &str, managed: bool| {
            let mut t = tweak(id);
            t.tweak.retired = true;
            t.is_managed_by_us = managed;
            t
        };
        let statuses = vec![old("b.old", true), tweak("now"), old("never", false), old("a.old", true)];
        let (mut app, mut cx, fake) = App::with_tweaks(statuses);
        assert_eq!(ids(&app), ["now"]);
        assert_eq!(retired(&app).iter().map(|t| t.id()).collect::<Vec<_>>(), ["a.old", "b.old"]);
        fake.made().statuses.retain(|s| !s.is_managed_by_us);
        undo_retired(&mut app, &mut cx);
        assert!(app.busy);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["revert a.old", "revert b.old", "status"]);
        assert!(retired(&app).is_empty() && !app.busy);
        assert!(app.status().unwrap().headline.contains(t("tweaks.retired.title")));
    }
}
