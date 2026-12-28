//! How the page looks: the profiles on the left, and beside them either what is suggested for the
//! selected one or all of its settings with the open one's editor.

use nostos_core::tweak::Evidence;
use nostos_games::nvidia::driver_profiles::DriverProfile;
use nostos_games::nvidia::driver_setting_labels as labels;

use super::settings::{Row, Show, id_text};
use super::suggestions::{self, State as Reached, Suggestion};
use super::{NewProfile, State, display_name};
use crate::app::App;
use crate::kit::*;
use crate::texts::catalog;

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.nvidia;
    let shows_profiles = state.loaded && state.unavailable.is_none();
    let warning = state.unavailable.as_ref().map(|reason| {
        let words = muted(tf!("nvidia.unavailable", reason)).wrapped().grow();
        banner(Tone::Warn).margin(14.0, 0.0, 14.0, 12.0).child(words)
    });
    let body = if shows_profiles {
        let profiles = profiles(state).grow_by(0.9).max_w(290.0);
        let body = row().align(Align::Stretch).gap(12.0).margin(4.0, 0.0, 4.0, 4.0).child(profiles);
        if state.shows_settings {
            body.child(settings(app).grow()).child(editor(app).grow().max_w(330.0))
        } else {
            body.child(suggested(app).grow_by(2.0))
        }
    } else {
        let words = || row().gap(12.0).child(ring(18.0)).child(muted(t("nvidia.loading")));
        col().align(Align::Center).pad_ltrb(14.0, 20.0, 14.0, 0.0).when(state.loading, words)
    };
    let said = state.said.as_ref().map(|s| s.view());
    let page = col().grow().min_h(540.0).child(head(app, shows_profiles)).each(warning).each(said).child(body.grow());
    panel().pad_ltrb(10.0, 14.0, 10.0, 10.0).child(scroll("nvidia", page).grow())
}

fn head(app: &App, shows_profiles: bool) -> El<'_> {
    let state = &app.pages.nvidia;
    let mode = |key, settings: bool| {
        let tab = mode_tab(t(key), state.shows_settings == settings);
        tab.on_click(move |app, _| app.pages.nvidia.shows_settings = settings)
    };
    let start = |app: &mut App, cx: &mut Cx| {
        app.pages.nvidia.creating = Some(NewProfile::default());
        cx.focus("nvidia-new-name");
    };
    let name = row()
        .gap(10.0)
        .grow()
        .min_w(310.0)
        .min_h(38.0)
        .child(title(t("nvidia.heading")))
        .when(shows_profiles, || chip(tf!("nvidia.count", state.profiles.len()), Tone::Neutral));
    let buttons = row()
        .gap(8.0)
        .when(shows_profiles, || {
            let modes = [mode("nvidia.mode.settings", true), mode("nvidia.mode.suggested", false)];
            row().bg(SURFACE_HOVER).radius(PILL).pad(3.0).gap(2.0).each(modes)
        })
        .when(shows_profiles, || ghost(t("nvidia.new.button")).enabled(state.creating.is_none()).on_click(start))
        .child(ghost(t("nvidia.refresh")).enabled(!app.busy && !state.loading).on_click(super::refresh));
    col()
        .gap(4.0)
        .margin(14.0, 0.0, 14.0, 14.0)
        .child(wrap().gap(8.0).child(name).child(buttons))
        .child(readable(muted(t("nvidia.blurb")).wrapped().line_height(22.0)))
        .child(readable(faint(t("nvidia.hint")).wrapped().line_height(20.0)).margin(0.0, 2.0, 0.0, 0.0))
}

// ----------------------------------------------------------------- profiles

fn profiles(state: &State) -> El<'_> {
    let filter = search("nvidia-filter", &state.filter, t("nvidia.search.profiles"), |app, cx, typed| {
        app.pages.nvidia.filter = typed;
        app.pages.nvidia.filter_profiles();
        cx.scroll_to_top("nvidia-profiles");
    });
    let everything = check(tf!("nvidia.showall", state.profiles.len()), state.shows_all).on_click(|app, cx| {
        let state = &mut app.pages.nvidia;
        state.shows_all = !state.shows_all;
        state.filter_profiles();
        cx.scroll_to_top("nvidia-profiles");
    });
    let shown = &state.shown;
    let row = |i: usize| profile(state, shown[i]);
    let rows = list("nvidia-profiles", shown.len(), 58.0, |i| state.profiles[shown[i]].key, row);
    col()
        .child(filter.margin(0.0, 0.0, 0.0, 8.0))
        .child(everything.margin(2.0, 0.0, 0.0, 8.0))
        .with(state.creating.as_ref(), new_profile)
        .child(rows.grow())
}

fn profile(state: &State, i: usize) -> El<'_> {
    let p = &state.profiles[i].profile;
    let words = col().gap(2.0).grow().child(text(display_name(p)).semibold()).child(faint(programs_text(p)));
    row_look(state.selected == Some(i))
        .pad_xy(11.0, 8.0)
        .gap(8.0)
        .child(words)
        .when(p.changed_count > 0, || chip(tf!("nvidia.profile.changed", p.changed_count), Tone::Warn))
        .on_click(move |app, cx| super::select(app, cx, i))
}

pub fn programs_text(p: &DriverProfile) -> String {
    match &p.applications[..] {
        [] if p.is_global => t("nvidia.profile.everything").into(),
        [] => t("nvidia.profile.apps.none").into(),
        few @ ([_] | [_, _]) => few.join(", "),
        [first, second, more @ ..] => tf!("nvidia.profile.apps.more", format!("{first}, {second}"), more.len()),
    }
}

/// For a game NVIDIA has never heard of. Undone at the top of the profile it makes.
fn new_profile(new: &NewProfile) -> El<'_> {
    let name = input("nvidia-new-name", &new.name, t("nvidia.new.name"), |app, _, typed| {
        if let Some(new) = &mut app.pages.nvidia.creating {
            new.name = typed;
        }
    });
    let program = input("nvidia-new-program", &new.program, t("nvidia.new.app"), |app, _, typed| {
        if let Some(new) = &mut app.pages.nvidia.creating {
            new.program = typed;
        }
    });
    let create = accent(t("nvidia.new.create")).on_click(super::create);
    let cancel = ghost(t("nvidia.new.cancel")).on_click(|app, _| app.pages.nvidia.creating = None);
    card()
        .pad_xy(12.0, 10.0)
        .margin(0.0, 0.0, 0.0, 10.0)
        .gap(8.0)
        .child(section(t("nvidia.new.heading")))
        .child(field().child(name.on_submit(super::create).grow()))
        .child(field().child(program.on_submit(super::create).mono().grow()))
        .child(faint(t("nvidia.new.hint")).wrapped().line_height(19.0))
        .child(wrap().gap(8.0).child(create).child(cancel))
}

// ----------------------------------------------------------------- settings

fn settings(app: &App) -> El<'_> {
    let state = &app.pages.nvidia;
    let editor = &state.editor;
    let filter = search("nvidia-setting-filter", &editor.filter, t("nvidia.search.settings"), |app, cx, typed| {
        app.pages.nvidia.editor.filter = typed;
        app.pages.nvidia.editor.apply_filter();
        cx.scroll_to_top("nvidia-settings");
    });
    let shows = Show::ALL.iter().position(|s| *s == editor.show);
    let choices = Show::ALL.map(|s| s.name().to_string()).into();
    let choice = combo(editor.show.name()).w(250.0).choices(choices, shows, |app, cx, i| {
        app.pages.nvidia.editor.show = Show::ALL[i];
        cx.scroll_to_top("nvidia-settings");
        super::read_selected(app, cx, |_, _| {});
    });
    let choice = row().gap(10.0).child(faint(t("nvidia.show"))).child(choice);
    let bar = wrap().gap(10.0).margin(0.0, 0.0, 0.0, 10.0).child(filter.grow().min_w(180.0)).child(choice);

    let shown = &editor.shown;
    let rows = if shown.is_empty() {
        let on_global = state.profile().is_some_and(|p| p.is_global);
        let is_filtered = !editor.filter.trim().is_empty();
        let words = if is_filtered { t("nvidia.empty.filter") } else { editor.show.nothing(on_global) };
        let words = muted(words).wrapped().text_align(Align::Center);
        col().pad_ltrb(0.0, 20.0, 0.0, 0.0).when(!state.reading, || words)
    } else {
        let key = |i: usize| hash(("setting", editor.rows[shown[i]].id()));
        let on_base = state.profile().is_some_and(|p| p.is_base);
        list("nvidia-settings", shown.len(), 58.0, key, move |i| setting(app, &editor.rows[shown[i]], on_base))
    };
    col().with(state.profile(), |p| profile_head(app, p)).child(bar).child(rows.grow())
}

fn name_and_chip<'a>(p: &DriverProfile, words: &'a str) -> El<'a> {
    wrap().gap(8.0).child(text(display_name(p)).semibold()).child(chip(words, Tone::Neutral))
}

fn profile_head<'a>(app: &'a App, p: &'a DriverProfile) -> El<'a> {
    let state = &app.pages.nvidia;
    let origin = t(if p.is_predefined { "nvidia.profile.predefined" } else { "nvidia.profile.user" });
    // Only what Nostos attached: a program NVIDIA attached may carry rules that adding it back loses.
    let own: Vec<_> = state.own_programs().map(|program| own_program(app, program)).collect();
    let attach = || {
        let hint = t("nvidia.app.placeholder");
        let typed = input("nvidia-program", &state.program, hint, |app, _, typed| app.pages.nvidia.program = typed);
        let add = ghost(t("nvidia.app.add")).enabled(!app.busy).on_click(super::attach);
        let typed = field().grow().min_w(180.0).child(typed.on_submit(super::attach).mono().grow());
        wrap().gap(8.0).margin(0.0, 2.0, 0.0, 0.0).child(typed).child(add)
    };
    col()
        .gap(4.0)
        .margin(2.0, 0.0, 0.0, 10.0)
        .child(name_and_chip(p, origin))
        .child(faint(programs_text(p)).wrapped())
        .when(!own.is_empty(), || {
            wrap().gap(6.0).child(faint(t("nvidia.app.nostos")).margin(0.0, 5.0, 2.0, 0.0)).each(own)
        })
        .when(state.can_attach(), attach)
}

fn own_program<'a>(app: &App, program: &'a str) -> El<'a> {
    let name = text(program).mono().size(FONT_LABEL).color(ACCENT_BRIGHT);
    let undo = ghost(t("nvidia.app.undo")).pad_xy(6.0, 2.0).size(FONT_LABEL).enabled(!app.busy);
    let program = program.to_string();
    let undo = undo.label(format!("{} ({program})", t("nvidia.app.undo"))).tip(t("nvidia.app.undo.hint"));
    let undo = undo.on_click(move |app, cx| super::detach(app, cx, &program));
    row().bg(ACCENT_TINT).radius(PILL).pad_ltrb(10.0, 3.0, 4.0, 3.0).gap(6.0).child(name).child(undo)
}

fn setting<'a>(app: &App, r: &'a Row, on_base: bool) -> El<'a> {
    let id = r.id();
    // What is not stored here is only looked through to.
    let opacity = if r.is_stored() { 1.0 } else { 0.62 };
    let name = row()
        .gap(6.0)
        .when(r.is_common(), || chip(t("nvidia.common.label"), Tone::Accent).pad_xy(6.0, 1.0))
        .child(text(r.name()));
    let value = mono(r.value_text()).color(TEXT).max_w(300.0);
    let chips = wrap()
        .gap(6.0)
        .when(r.is_by_nostos, || chip(t("nvidia.changed"), Tone::Accent))
        .when(r.setting.is_changed, || {
            chip(t(if on_base { "nvidia.changed.base" } else { "nvidia.changed.other" }), Tone::Warn)
        })
        .child(chip(r.source_text(), Tone::Neutral));
    let id_words = mono(id_text(id)).size(FONT_LABEL).color(FAINT).opacity(opacity);
    let words = col()
        .gap(3.0)
        .grow()
        .child(wrap().gap(8.0).opacity(opacity).child(name.grow().min_w(190.0)).child(value))
        .child(wrap().gap(8.0).child(id_words.grow().min_w(80.0)).child(chips));
    let is_open = app.pages.nvidia.editor.open == Some(id);
    row_look(is_open).pad_xy(11.0, 7.0).child(words).on_click(move |app, _| app.pages.nvidia.editor.go_to(Some(id)))
}

// ------------------------------------------------------------------- editor

fn editor(app: &App) -> El<'_> {
    let state = &app.pages.nvidia;
    let card = card().pad_xy(16.0, 14.0).gap(10.0);
    let Some(r) = state.editor.row() else {
        let card = card.child(muted(t("nvidia.editor.empty")).wrapped());
        return scroll("nvidia-editor", card);
    };
    let id = r.id();
    let more = |words: String| faint(words).wrapped();
    let default = state.known.default_of(id).map(|d| more(tf!("nvidia.editor.default", labels::describe(id, d))));
    let nvidias = r.setting.predefined_dword;
    let nvidias = nvidias.map(|v| more(tf!("nvidia.editor.predefined", labels::describe(id, v))));
    let now = col()
        .gap(3.0)
        .child(section(t("nvidia.editor.current")))
        .child(mono(r.value_text()).wrapped().color(TEXT))
        .child(faint(r.source_text()))
        .each(nvidias)
        .each(default);
    let note = |words: String| muted(words).wrapped().line_height(20.0);
    let card = card
        .child(col().gap(2.0).child(text(r.name()).semibold().wrapped()).child(mono(id_text(id)).color(FAINT)))
        .when(r.is_undocumented(), || note(t("nvidia.editor.undocumented").into()))
        .when(r.is_common(), || note(t(&format!("nvidia.common.{id:08X}")).into()))
        .child(now)
        .child(if r.is_editable() {
            new_value(app, r)
        } else {
            note(tf!("nvidia.editor.readonly", format!("{:?}", r.setting.kind).to_uppercase()))
        });
    scroll("nvidia-editor", card)
}

fn new_value<'a>(app: &'a App, r: &'a Row) -> El<'a> {
    let state = &app.pages.nvidia;
    let (id, editor) = (r.id(), &state.editor);
    let default = state.known.default_of(id);
    let name = |value: u32| {
        let is_default = if default == Some(value) { t("nvidia.editor.isdefault") } else { "" };
        [labels::describe(id, value).as_str(), is_default].join(if is_default.is_empty() { "" } else { " · " })
    };
    let values = state.known.values_for(&r.setting);
    let chosen = values.iter().position(|v| Some(*v) == editor.value);
    let names = values.iter().map(|v| name(*v)).collect();
    let choice = combo(editor.value.map(name).unwrap_or_default());
    let choice = choice.choices(names, chosen, move |app, _, i| app.pages.nvidia.editor.value = Some(values[i]));
    let hint = t("nvidia.editor.custom");
    let typed = input("nvidia-value", &editor.typed, hint, |app, _, typed| app.pages.nvidia.editor.typed = typed);

    let can_apply = !app.busy && (editor.value.is_some() || !editor.typed.trim().is_empty());
    let undo = || ghost(t("nvidia.editor.undo")).tip(t("nvidia.editor.undo.hint")).enabled(!app.busy);
    let reset = || {
        let on_base = state.profile().is_some_and(|p| p.is_base);
        let words = match (r.setting.predefined_dword, on_base) {
            (Some(_), _) => "nvidia.editor.reset.predefined",
            (None, true) => "nvidia.editor.reset.default",
            (None, false) => "nvidia.editor.reset.inherit",
        };
        ghost(t(words)).tip(t("nvidia.editor.reset.hint")).enabled(!app.busy).on_click(super::reset)
    };
    let buttons = wrap()
        .gap(8.0)
        .child(accent(t("nvidia.editor.apply")).enabled(can_apply).on_click(super::apply))
        .when(r.is_by_nostos, || undo().on_click(super::undo))
        .when(r.can_reset(), reset);
    col()
        .gap(8.0)
        .child(section(t("nvidia.editor.value")))
        .child(choice)
        .child(field().child(typed.on_submit(super::apply).mono().grow()))
        .with(labels::range_of(id), |(min, max)| faint(tf!("nvidia.editor.range", min, max)).wrapped())
        .child(buttons)
        .child(faint(t("nvidia.editor.note")).wrapped().line_height(19.0))
}

// ---------------------------------------------------------------- suggested

fn suggested(app: &App) -> El<'_> {
    let state = &app.pages.nvidia;
    let intro = muted(t("nvidia.suggest.intro")).wrapped().line_height(21.0);
    let cards = suggestions::ALL.iter().map(|s| suggestion(app, s));
    let cards = col().gap(10.0).child(readable(intro).margin(2.0, 0.0, 0.0, 2.0)).each(cards);
    col()
        .gap(6.0)
        .with(state.profile(), |p| name_and_chip(p, t("nvidia.suggest.heading")).margin(2.0, 0.0, 0.0, 0.0))
        .child(scroll("nvidia-suggested", cards).grow())
}

fn suggestion<'a>(app: &'a App, s: &'static Suggestion) -> El<'a> {
    let state = &app.pages.nvidia;
    let on_global = state.profile().is_some_and(|p| p.is_global);
    let is_ours = state.is_by_nostos(s);
    let reached = state.in_force.as_ref().map(|now| s.state(now, state.refresh_rate));
    let evidence = match s.evidence {
        Evidence::Measured => Tone::Good,
        Evidence::Plausible => Tone::Neutral,
    };
    let chips = wrap()
        .gap(6.0)
        .child(text(s.text("title")).size(FONT_LEAD).semibold().margin(0.0, 1.0, 4.0, 0.0))
        .child(chip(catalog::evidence(s.evidence), evidence))
        .with(reached, |r| chip(r.name(), if r == Reached::InForce { Tone::Good } else { Tone::Neutral }))
        .when(is_ours, || chip(t("nvidia.changed"), Tone::Accent));
    let long = |words: String| muted(words).wrapped().line_height(21.0);
    let words = col()
        .gap(7.0)
        .grow()
        .min_w(330.0)
        .child(chips)
        .child(text(s.text("what")).wrapped().line_height(21.0))
        .child(long(s.text("when")))
        .child(long(s.text("cost")))
        .child(faint(tf!("nvidia.suggest.source", s.text("source"))).wrapped())
        .with(state.in_force.as_ref(), |now| mono(s.now_text(now)).wrapped().color(FAINT))
        .when(s.warns_on_global && on_global, || {
            banner(Tone::Warn).margin(0.0, 0.0, 0.0, 0.0).child(muted(s.text("global")).wrapped().grow())
        });

    let cap = || {
        let hint = state.refresh_rate.map(|hz| tf!("nvidia.suggest.gsync.caphint", hz));
        let hint = hint.unwrap_or_else(|| t("nvidia.suggest.gsync.caphint.unknown").into());
        let typed = input("nvidia-cap", &state.frame_cap, "", |app, _, typed| app.pages.nvidia.frame_cap = typed);
        let typed = typed.label(s.text("cap")).on_submit(move |app, cx| super::apply_suggestion(app, cx, s));
        let typed = field().child(typed.mono().grow());
        col().gap(4.0).child(section(s.text("cap"))).child(typed).child(faint(hint).wrapped())
    };
    let named = |key: &str| format!("{} ({})", t(key), s.text("title"));
    let apply = accent(t("nvidia.suggest.apply")).label(named("nvidia.suggest.apply")).enabled(!app.busy);
    let undo = || {
        let undo = ghost(t("nvidia.suggest.undo")).label(named("nvidia.suggest.undo")).enabled(!app.busy);
        undo.tip(t("nvidia.suggest.undo.hint")).on_click(move |app, cx| super::undo_suggestion(app, cx, s))
    };
    let controls = col()
        .gap(8.0)
        .w(230.0)
        .when(s.takes_cap(), cap)
        .child(apply.on_click(move |app, cx| super::apply_suggestion(app, cx, s)))
        .when(is_ours, undo);
    card().pad_xy(18.0, 14.0).child(wrap().gap(18.0).child(words).child(controls))
}
