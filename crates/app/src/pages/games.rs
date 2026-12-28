//! The games on this PC, and what Windows keeps for each of them: the graphics processor it runs
//! on, optimizations for windowed games, fullscreen optimizations. Windows keeps them by program,
//! so every game has one that they belong to. Its NVIDIA profile is named here and changed on the
//! NVIDIA page.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use nostos_core::Result;
use nostos_core::ipc::ChangeResult;
use nostos_core::journal::Outstanding;
use nostos_core::text::strip_prefix_ignore_case;
use nostos_games::games::exe_files;
use nostos_games::games::game_graphics_store::{GameGraphicsStore, GameSetting};
use nostos_games::games::installed_games::{self, CANDIDATE_LIMIT, ExecutableCandidate, InstalledGame};
use nostos_games::nvidia::driver_profiles;
use nostos_machine::services::{file_icons, system_info};
use nostos_tweaks::native::game_setting_tweak::GameSettingTweak;
use nostos_ui::file_dialog;

use super::app_made::{self, Said};
use super::nvidia;
use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::backends::Backend;
use crate::kit::*;

/// Between the facts in one line.
const DOT: &str = "  ·  ";
/// What the launcher of a game picked by hand is called.
const ADDED: &str = "Added";

#[derive(Default)]
pub struct State {
    rows: Vec<GameRow>,
    loaded: bool,
    loading: bool,
    /// The driver's profile by program, for those of its programs that have one. `None`: not read yet.
    profiles: Option<HashMap<String, String>>,
    said: Option<Said>,
}

struct GameRow {
    key: u64,
    game: InstalledGame,
    icon: Option<Image>,
    /// Those in its folder, likeliest first, and the one in use wherever it is.
    programs: Vec<ExecutableCandidate>,
    program: Option<String>,
    values: Values,
    /// Which of them can be undone.
    changed: [bool; 3],
    open: bool,
}

/// What Windows has stored for one program, by the order of `SETTINGS`.
type Values = [Option<String>; 3];

struct Setting {
    kind: GameSetting,
    /// "games.<name>.title" and so on.
    name: &'static str,
    /// The value, `None` for Windows' own choice, and the name of its label.
    options: &'static [(Option<&'static str>, &'static str)],
}

const SETTINGS: [Setting; 3] = [
    Setting {
        kind: GameSetting::GpuPreference,
        name: "gpu",
        options: &[(None, "default"), (Some("1"), "power"), (Some("2"), "high")],
    },
    Setting {
        kind: GameSetting::WindowedOptimizations,
        name: "windowed",
        options: &[(None, "default"), (Some("1"), "on"), (Some("0"), "off")],
    },
    Setting {
        kind: GameSetting::FullscreenOptimizationsOff,
        name: "fso",
        options: &[(None, "on"), (Some("1"), "off")],
    },
];

impl Setting {
    fn text(&self, what: &str) -> String {
        t(&format!("games.{}.{what}", self.name)).into()
    }

    /// Windows' own choice also for a value that is none of these. Its settings page writes 0 for
    /// "let Windows decide" on the graphics processor.
    fn chosen(&self, value: Option<&str>) -> usize {
        self.options.iter().position(|(v, _)| v.is_some() && *v == value).unwrap_or(0)
    }

    fn is_available(&self) -> bool {
        self.kind != GameSetting::WindowedOptimizations
            || system_info::build() >= GameSettingTweak::WINDOWED_OPTIMIZATIONS_BUILD
    }
}

impl GameRow {
    fn new(game: InstalledGame, mut programs: Vec<ExecutableCandidate>, program: Option<String>) -> Self {
        if let Some(path) = &program
            && !programs.iter().any(|p| p.path.eq_ignore_ascii_case(path))
        {
            let size_bytes = std::fs::metadata(path).map_or(0, |m| m.len() as i64);
            programs.insert(0, ExecutableCandidate { path: path.clone(), size_bytes, score: 0 });
        }
        Self {
            key: hash(&game.id),
            game,
            icon: None,
            programs,
            program,
            values: Values::default(),
            changed: [false; 3],
            open: false,
        }
    }

    fn is_added(&self) -> bool {
        self.game.launcher == ADDED
    }

    fn runs(&self, program: &str) -> bool {
        self.program.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(program))
    }

    fn tweak_id(&self, setting: &Setting) -> Option<String> {
        self.program.as_deref().map(|p| GameSettingTweak::id_for(setting.kind, p))
    }

    fn mark_changed(&mut self, outstanding: &Outstanding) {
        self.changed = SETTINGS.each_ref().map(|s| self.tweak_id(s).is_some_and(|id| outstanding.contains(&id)));
    }

    fn changed_count(&self) -> usize {
        self.changed.iter().filter(|c| **c).count()
    }

    fn state_text(&self) -> String {
        let one = |(s, value): (&Setting, &Option<String>)| {
            tf!(&format!("games.{}.short", s.name), s.text(s.options[s.chosen(value.as_deref())].1))
        };
        let shown = SETTINGS.iter().zip(&self.values).filter(|(s, _)| s.is_available());
        shown.map(one).collect::<Vec<_>>().join(DOT)
    }

    /// A program's path from the game's folder down, and its size.
    fn program_text(&self, program: &ExecutableCandidate) -> String {
        let root = self.game.folder.trim_end_matches('\\');
        let inside = strip_prefix_ignore_case(&program.path, root).and_then(|rest| rest.strip_prefix('\\'));
        format!("{}{DOT}{}", inside.unwrap_or(&program.path), size_text(program.size_bytes.max(1024)))
    }

    /// Up to two letters, for a game without a picture.
    fn monogram(&self) -> String {
        let initials = self.game.name.split_whitespace().filter_map(|w| w.chars().next());
        initials.filter(|c| c.is_alphanumeric()).take(2).flat_map(char::to_uppercase).collect()
    }
}

impl State {
    fn row(&mut self, key: u64) -> Option<&mut GameRow> {
        self.rows.iter_mut().find(|r| r.key == key)
    }

    /// The driver's profile for a game, once that is known.
    fn profile_of(&self, r: &GameRow) -> Option<Option<&str>> {
        let (profiles, program) = (self.profiles.as_ref()?, r.program.as_deref()?);
        Some(profiles.get(&file_name(program)).map(String::as_str))
    }
}

// ------------------------------------------------------------------ reading

pub fn opened(app: &mut App, cx: &mut Cx) {
    if app.pages.games.loaded {
        // One may have been made or taken away on the NVIDIA page.
        read_profiles(app, cx);
    } else {
        load(app, cx, |_, _| {});
    }
}

/// Reads the launchers again; what is on screen stays there until the answer.
fn load(app: &mut App, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
    let state = &mut app.pages.games;
    if state.loading {
        return;
    }
    state.loading = true;
    let live = app.live;
    let (added, chosen) = (app.settings.added_games.clone(), app.settings.game_executables.clone());
    let task = app.begin(cx, t("games.activity"), Begin::reading(Tab::Games));
    cx.spawn(
        move || if live { read(&added, &chosen) } else { Vec::new() },
        move |app, cx, rows| {
            loaded(app, rows);
            read_profiles(app, cx);
            app.end(cx, task);
            then(app, cx);
        },
    );
}

fn loaded(app: &mut App, mut rows: Vec<GameRow>) {
    let state = &mut app.pages.games;
    for row in &mut rows {
        row.open = state.rows.iter().any(|old| old.open && old.key == row.key);
    }
    state.rows = rows;
    (state.loaded, state.loading) = (true, false);
}

fn read(added: &[String], chosen: &BTreeMap<String, String>) -> Vec<GameRow> {
    let outstanding = app_made::outstanding();
    exe_files::map(&installed_games::list(added), |game| {
        let programs = installed_games::candidates(&game.folder, &game.name, CANDIDATE_LIMIT);
        let picked = chosen.get(&game.id).filter(|picked| Path::new(picked).is_file());
        let program = picked.cloned().or_else(|| installed_games::best_executable(game, &programs));
        let mut row = GameRow::new(game.clone(), programs, program);
        if let Some(path) = &row.program {
            row.values = values_of(path);
            // Not through the shell, which leaves icons out when several threads ask at once.
            let icon = file_icons::try_read_resource(path);
            row.icon = icon.and_then(|i| Image::from_pixels(i.width, i.height, i.pixels));
        }
        row.mark_changed(&outstanding);
        row
    })
}

fn values_of(program: &str) -> Values {
    let store = GameGraphicsStore::current();
    SETTINGS.each_ref().map(|s| store.read(s.kind, program))
}

/// As the driver compares them.
fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_lowercase()
}

/// Which profile the driver has for each game. The games do not wait for it: its first answer takes
/// several times as long as they do. Nor is each asked for alone, which would be a search through
/// all the profiles every time.
fn read_profiles(app: &mut App, cx: &mut Cx) {
    if !app.live || !nvidia::is_available(app) {
        return;
    }
    let programs = app.pages.games.rows.iter().flat_map(|r| &r.programs);
    let wanted: HashSet<_> = programs.map(|p| file_name(&p.path)).collect();
    cx.spawn(
        move || {
            let mut owners = HashMap::new();
            for profile in driver_profiles::list_profiles().unwrap_or_default() {
                let programs = profile.applications.iter().map(|a| a.to_lowercase()).filter(|a| wanted.contains(a));
                owners.extend(programs.map(|p| (p, profile.name.clone())));
            }
            owners
        },
        |app, _, owners| app.pages.games.profiles = Some(owners),
    );
}

/// Reads what may have changed: the settings of the games on screen.
fn refresh(app: &mut App, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
    if !app.live {
        return then(app, cx);
    }
    let programs: Vec<_> = app.pages.games.rows.iter().filter_map(|r| Some((r.key, r.program.clone()?))).collect();
    cx.spawn(
        move || {
            let values = programs.into_iter().map(|(key, path)| (key, values_of(&path), path)).collect::<Vec<_>>();
            (values, app_made::outstanding())
        },
        move |app, cx, (values, outstanding)| {
            for (key, values, program) in values {
                if let Some(row) = app.pages.games.row(key).filter(|r| r.runs(&program)) {
                    row.values = values;
                }
            }
            app.pages.games.rows.iter_mut().for_each(|r| r.mark_changed(&outstanding));
            then(app, cx);
        },
    );
}

/// After "revert everything".
pub fn reverted(app: &mut App, cx: &mut Cx) {
    if app.pages.games.loaded {
        refresh(app, cx, |_, _| {});
    }
}

// ----------------------------------------------------------------- changing

fn choose(app: &mut App, cx: &mut Cx, key: u64, which: usize, option: usize) {
    let setting = &SETTINGS[which];
    let Some(row) = app.pages.games.row(key) else { return };
    let Some(id) = row.tweak_id(setting) else { return };
    if setting.chosen(row.values[which].as_deref()) == option {
        return;
    }
    let (value, label) = setting.options[option];
    let options = [(GameSettingTweak::VALUE_OPTION, value.unwrap_or(GameSettingTweak::DEFAULT_VALUE))];
    let options = options.map(|(k, v)| (k.to_string(), v.to_string())).into();
    let name = row.game.name.clone();
    let caption = tf!("activity.applying.one", setting.text("title"));
    let done = move || tf!("games.changed", setting.text("title"), &name, setting.text(label));
    send(app, cx, caption, move |backend| backend.apply(&id, &options, false), done);
}

fn undo(app: &mut App, cx: &mut Cx, key: u64, which: usize) {
    let setting = &SETTINGS[which];
    let Some(row) = app.pages.games.row(key) else { return };
    let Some(id) = row.tweak_id(setting) else { return };
    let name = row.game.name.clone();
    let caption = tf!("activity.reverting.one", setting.text("title"));
    let done = move || tf!("games.undone", setting.text("title"), &name);
    send(app, cx, caption, move |backend| backend.revert(&id), done);
}

/// `done`: what to say when it worked.
fn send(
    app: &mut App,
    cx: &mut Cx,
    caption: String,
    change: impl FnOnce(&dyn Backend) -> Result<Vec<ChangeResult>> + Send + 'static,
    done: impl Fn() -> String + 'static,
) {
    if app.backend.is_none() {
        app.pages.games.said = Some(Said::error(|| t("games.error.nobackend").into()));
        return;
    }
    let then = move |app: &mut App, cx: &mut Cx, task, results| {
        let checked = app_made::check(results, "games.error.nothing");
        app.pages.games.said = Some(checked.map_or_else(|error| error, |_| Said::notice(done)));
        app.reload_history(cx);
        refresh(app, cx, move |app, cx| app.finish(cx, task));
    };
    app.run_alone(cx, caption, move |backend| Ok(change(&**backend)), then);
}

/// Takes another program for the one the settings belong to, and remembers it.
fn pick(app: &mut App, cx: &mut Cx, key: u64, program: &str) {
    let Some(row) = app.pages.games.row(key).filter(|r| !r.runs(program)) else { return };
    row.program = Some(program.into());
    (row.values, row.changed) = Default::default();
    app.settings.game_executables.insert(row.game.id.clone(), program.into());
    app.save_settings();
    if !app.live {
        return;
    }
    let program = program.to_string();
    cx.spawn(
        move || (values_of(&program), app_made::outstanding(), program),
        move |app, _, (values, outstanding, program)| {
            if let Some(row) = app.pages.games.row(key).filter(|r| r.runs(&program)) {
                row.values = values;
                row.mark_changed(&outstanding);
            }
        },
    );
}

fn ask_for_a_game(app: &mut App, cx: &mut Cx) {
    if !app.live {
        return;
    }
    let (title, programs) = (t("games.add.title"), t("games.add.filter"));
    cx.spawn(
        move || file_dialog::open_file(title, &[(programs, "*.exe")]),
        |app, cx, picked| {
            if let Some(picked) = picked {
                add(app, cx, &picked.to_string_lossy());
            }
        },
    );
}

fn add(app: &mut App, cx: &mut Cx, program: &str) {
    if !GameSettingTweak::is_program_path(program) || !Path::new(program).is_file() {
        app.pages.games.said = Some(Said::error(|| t("games.error.notexe").into()));
        return;
    }
    let added = &mut app.settings.added_games;
    if !added.iter().any(|a| a.eq_ignore_ascii_case(program)) {
        added.push(program.into());
        app.save_settings();
    }
    app.pages.games.said = None;
    let program = program.to_string();
    load(app, cx, move |app, cx| show_added(app, cx, &program));
}

/// Opens the game that was just added. It may be one a launcher listed already, or Nostos may take
/// another of its programs for the game: the one somebody picked by hand counts.
fn show_added(app: &mut App, cx: &mut Cx, program: &str) {
    let rows = &mut app.pages.games.rows;
    let has = |r: &GameRow| r.programs.iter().any(|p| p.path.eq_ignore_ascii_case(program));
    let at = rows.iter().position(|r| r.runs(program)).or_else(|| rows.iter().position(has));
    let Some(row) = at.map(|i| &mut rows[i]) else { return };
    row.open = true;
    let key = row.key;
    pick(app, cx, key, program);
}

/// Takes a game that was added by hand off the list. What was changed for it stays, and stays undoable.
fn remove(app: &mut App, key: u64) {
    let Some(at) = app.pages.games.rows.iter().position(|r| r.key == key && r.is_added()) else { return };
    let game = app.pages.games.rows.remove(at).game;
    let program = game.executable.unwrap_or_default();
    app.settings.added_games.retain(|a| !a.eq_ignore_ascii_case(&program));
    app.settings.game_executables.remove(&game.id);
    app.save_settings();
}

fn open_folder(cx: &mut Cx, folder: &str) {
    let folder = folder.to_string();
    let open = move || Path::new(&folder).is_dir().then(|| nostos_sys::process::open(&folder));
    cx.spawn(open, |_, _, _| {});
}

// --------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.games;
    let changed = state.rows.iter().filter(|r| r.changed_count() > 0).count();
    let summary = chip(tf!("games.summary", state.rows.len(), changed), Tone::Neutral);
    let words = col()
        .gap(4.0)
        .child(row().gap(10.0).child(title(t("games.heading"))).child(summary))
        .child(muted(t("games.blurb")).wrapped().line_height(22.0))
        .child(faint(t("games.hint")).wrapped().line_height(20.0).margin(0.0, 2.0, 0.0, 0.0));
    let buttons = row()
        .gap(8.0)
        .child(accent(t("games.add")).enabled(!state.loading).on_click(ask_for_a_game))
        .child(ghost(t("games.refresh")).enabled(!state.loading).on_click(|app, cx| load(app, cx, |_, _| {})));
    let head = row().align(Align::Start).gap(20.0).margin(14.0, 2.0, 14.0, 14.0).child(readable(words)).child(buttons);

    let body = if !state.loaded {
        row()
            .gap(12.0)
            .justify(Align::Center)
            .align(Align::Start)
            .margin(0.0, 40.0, 0.0, 0.0)
            .when(state.loading, || row().gap(12.0).child(ring(18.0)).child(muted(t("games.loading"))))
    } else if state.rows.is_empty() {
        let words = muted(t("games.empty")).wrapped().text_align(Align::Center).max_w(620.0);
        row().justify(Align::Center).align(Align::Start).margin(0.0, 40.0, 0.0, 0.0).child(words)
    } else {
        let rows = &state.rows;
        list("games", rows.len(), 70.0, |i| rows[i].key, |i| game(app, &rows[i])).margin(4.0, 0.0, 4.0, 4.0)
    };
    let said = state.said.as_ref().map(Said::view);
    let page = col().grow().min_h(420.0).child(head).each(said).child(body.grow());
    panel().pad_ltrb(10.0, 14.0, 10.0, 10.0).child(scroll("games-page", page).grow())
}

fn game<'a>(app: &'a App, r: &'a GameRow) -> El<'a> {
    let key = r.key;
    let picture = match &r.icon {
        Some(icon) => image(icon, 32.0, 32.0),
        None => {
            let letters = text(r.monogram()).semibold().color(ACCENT_BRIGHT);
            row().w(32.0).h(32.0).radius(8.0).bg(ACCENT_TINT).justify(Align::Center).child(letters)
        }
    };
    let launcher = if r.is_added() { t("games.launcher.added") } else { &r.game.launcher };
    let name = row()
        .gap(8.0)
        .child(text(&r.game.name).size(FONT_LEAD).semibold())
        .child(chip(launcher, Tone::Neutral))
        .child(faint(size_text(r.game.size_bytes)));
    let toggle = move |app: &mut App, _: &mut Cx| {
        if let Some(row) = app.pages.games.row(key) {
            row.open = !row.open;
        }
    };
    let label = t(if r.open { "games.less" } else { "games.more" });
    let toggle = ghost(label).label(format!("{label} ({})", r.game.name)).min_w(112.0).on_click(toggle);
    let changes = r.changed_count();
    let line = row()
        .gap(14.0)
        .child(stack().w(34.0).h(34.0).pad(1.0).child(picture))
        .child(col().gap(3.0).grow().child(name).child(faint(r.state_text())))
        .when(changes > 0, || changed_chip(tf!("games.changedcount", changes)))
        .child(toggle);
    let card = card().pad_xy(16.0, 12.0).margin(0.0, 0.0, 0.0, 8.0).child(line);
    card.when(r.open, || settings(app, r).margin(48.0, 14.0, 0.0, 4.0))
}

fn changed_chip<'a>(words: String) -> El<'a> {
    let words = text(words).size(FONT_LABEL).bold().color(ACCENT_BRIGHT);
    row().bg(ACCENT_TINT).radius(PILL).pad_xy(9.0, 2.0).child(words)
}

fn settings<'a>(app: &'a App, r: &'a GameRow) -> El<'a> {
    let mut parts = vec![program(r)];
    if r.program.is_some() {
        parts.extend(SETTINGS.iter().enumerate().map(|(which, s)| setting(app, r, which, s)));
        let known = app.pages.games.profile_of(r).filter(|_| nvidia::is_available(app));
        parts.extend(known.map(nvidia_profile));
    }
    col().gap(14.0).each(parts)
}

/// Named here and changed on the NVIDIA page: two places to change one thing is one too many.
fn nvidia_profile(name: Option<&str>) -> El<'_> {
    let words = name.map_or_else(|| t("games.nvidia.none").into(), |name| tf!("games.nvidia.profile", name));
    let words = muted(words).wrapped().line_height(20.0);
    let words = col().gap(2.0).child(text(t("games.nvidia.title")).semibold()).child(words);
    let show = |name: &str| {
        let name = name.to_string();
        button(t("games.nvidia.open")).on_click(move |app, cx| nvidia::show_profile(app, cx, &name))
    };
    row().gap(16.0).child(readable(words)).each(name.map(show))
}

/// The program the settings belong to: a launcher or a bootstrap is not the one that draws the game.
fn program(r: &GameRow) -> El<'_> {
    let key = r.key;
    let shown = r.programs.iter().position(|p| r.runs(&p.path));
    let choice = match shown {
        Some(now) => {
            let items: Vec<_> = r.programs.iter().map(|p| r.program_text(p)).collect();
            combo(items[now].clone()).choices(items, shown, move |app, cx, i| {
                let picked = app.pages.games.row(key).and_then(|r| r.programs.get(i)).map(|p| p.path.clone());
                if let Some(picked) = picked {
                    pick(app, cx, key, &picked);
                }
            })
        }
        None => muted(t("games.program.none")).wrapped(),
    };
    let folder = r.game.folder.as_str();
    let open = move |app: &mut App, cx: &mut Cx| {
        if let Some(row) = app.pages.games.row(key) {
            open_folder(cx, &row.game.folder);
        }
    };
    let buttons = row()
        .gap(8.0)
        .child(button(t("games.openfolder")).on_click(open))
        .when(r.is_added(), || ghost(t("games.remove")).on_click(move |app, _| remove(app, key)))
        .child(faint(folder).grow().tip(folder));
    inset()
        .gap(8.0)
        .child(section(t("games.program.label")))
        .child(choice)
        .child(faint(t("games.program.hint")).wrapped())
        .child(buttons)
}

fn setting<'a>(app: &App, r: &GameRow, which: usize, s: &Setting) -> El<'a> {
    let key = r.key;
    let name = row()
        .gap(8.0)
        .child(text(s.text("title")).semibold())
        .when(r.changed[which], || changed_chip(t("games.changedbynostos").into()));
    let words = muted(s.text("description")).wrapped().line_height(20.0);
    let words = row()
        .gap(16.0)
        .align(Align::Start)
        .child(readable(col().gap(2.0).child(name).child(words)))
        .when(r.changed[which], || {
            ghost(t("games.undo")).enabled(!app.busy).on_click(move |app, cx| undo(app, cx, key, which))
        });
    let options = if s.is_available() {
        let chosen = s.chosen(r.values[which].as_deref());
        let option = |(i, (_, label)): (usize, &(_, &str))| {
            let tab = mode_tab(s.text(label), i == chosen).enabled(!app.busy);
            tab.on_click(move |app, cx| choose(app, cx, key, which, i))
        };
        let pill = row().bg(SURFACE_HOVER).radius(PILL).pad(3.0).gap(2.0).align_self(Align::Start);
        pill.each(s.options.iter().enumerate().map(option))
    } else {
        faint(s.text("unavailable")).wrapped()
    };
    col().gap(8.0).child(words).child(options)
}

#[cfg(test)]
mod tests {
    use nostos_core::engine::Outcome;
    use nostos_core::tweak::TweakSnapshot;

    use super::*;
    use crate::testing::FakeBackend;

    const SHIPPING: &str = r"C:\Games\Ready Or Not\ReadyOrNot\Binaries\Win64\ReadyOrNotSteam-Win64-Shipping.exe";
    const BOOTSTRAP: &str = r"C:\Games\Ready Or Not\ReadyOrNot.exe";
    const FORTNITE: &str = r"C:\Games\Fortnite\Fortnite.exe";

    fn row(id: &str, name: &str, folder: &str, programs: &[(&str, i64)]) -> GameRow {
        let launcher = if id.starts_with("custom:") { ADDED } else { "Steam" }.into();
        let candidate =
            |(path, mb): &(&str, i64)| ExecutableCandidate { path: path.to_string(), size_bytes: mb << 20, score: 0 };
        let executable = programs.first().map(|p| p.0.to_string());
        let game = InstalledGame {
            id: id.into(),
            name: name.into(),
            launcher,
            folder: folder.into(),
            executable: executable.clone(),
            size_bytes: 50 << 30,
            ..Default::default()
        };
        GameRow::new(game, programs.iter().map(candidate).collect(), executable)
    }

    fn page() -> (App, Cx, FakeBackend) {
        let (mut app, cx, fake) = App::with_tweaks(vec![]);
        let ready = [(SHIPPING, 147), (BOOTSTRAP, 3)];
        let rows = vec![
            row("epic:Fortnite", "Fortnite", r"C:\Games\Fortnite", &[(FORTNITE, 1)]),
            row("steam:1144200", "Ready or Not", r"C:\Games\Ready Or Not\", &ready),
        ];
        loaded(&mut app, rows);
        (app, cx, fake)
    }

    fn said(app: &App) -> (bool, String) {
        app.pages.games.said.as_ref().map(|s| (s.is_error, s.words())).unwrap_or_default()
    }

    #[test]
    fn a_game_shows_its_programs_and_what_windows_has_set() {
        let (mut app, ..) = page();
        let r = &mut app.pages.games.rows[1];
        let programs: Vec<_> = r.programs.iter().map(|p| r.program_text(p)).collect();
        let shipping = r"ReadyOrNot\Binaries\Win64\ReadyOrNotSteam-Win64-Shipping.exe";
        assert_eq!(programs, [format!("{shipping}{DOT}147 MB"), format!("ReadyOrNot.exe{DOT}3 MB")]);
        assert_eq!((r.monogram().as_str(), r.is_added()), ("RO", false));

        // What Settings writes for "let Windows decide" is no choice of its own, nor is anything unknown.
        for (value, option) in [(None, 0), (Some("0"), 0), (Some("7"), 0), (Some("1"), 1), (Some("2"), 2)] {
            assert_eq!(SETTINGS[0].chosen(value), option, "{value:?}");
        }
        r.values = [Some("2".into()), None, Some("1".into())];
        let state = r.state_text();
        for part in [tf!("games.gpu.short", t("games.gpu.high")), tf!("games.fso.short", t("games.fso.off"))] {
            assert!(state.contains(&part), "{state}");
        }
    }

    #[test]
    fn a_choice_is_one_change_for_that_program_and_the_same_again_is_none() {
        let (mut app, mut cx, fake) = page();
        let key = app.pages.games.rows[1].key;
        app.pages.games.rows[1].values[2] = Some("1".into());

        choose(&mut app, &mut cx, key, 2, 1);
        assert!(!app.busy && fake.made().calls.is_empty());
        choose(&mut app, &mut cx, key, 0, 2);
        assert!(app.busy);
        cx.settle(&mut app);
        choose(&mut app, &mut cx, key, 2, 0);
        cx.settle(&mut app);
        let changed = tf!("games.changed", t("games.fso.title"), "Ready or Not", t("games.fso.on"));
        assert_eq!(said(&app), (false, changed));
        undo(&mut app, &mut cx, key, 0);
        cx.settle(&mut app);
        assert_eq!(said(&app), (false, tf!("games.undone", t("games.gpu.title"), "Ready or Not")));
        assert!(!app.busy);

        let want = [
            format!("apply game:gpu:{SHIPPING} value=2"),
            format!("apply game:fullscreen:{SHIPPING} value=default"),
            format!("revert game:gpu:{SHIPPING}"),
        ];
        assert_eq!(fake.made().calls, want);
    }

    #[test]
    fn a_change_that_did_not_work_says_why() {
        let (mut app, mut cx, fake) = page();
        let key = app.pages.games.rows[0].key;
        let id = format!("game:gpu:{FORTNITE}");
        fake.made().results = vec![ChangeResult::new(&id, Outcome::Skipped, "not there any more")];
        choose(&mut app, &mut cx, key, 0, 2);
        cx.settle(&mut app);
        assert_eq!(said(&app), (true, "not there any more".into()));

        fake.made().failure = Some("the disk is full".into());
        choose(&mut app, &mut cx, key, 0, 2);
        cx.settle(&mut app);
        assert_eq!((said(&app), app.busy), ((true, "the disk is full".into()), false));

        app.backend = None;
        undo(&mut app, &mut cx, key, 0);
        assert_eq!(said(&app), (true, t("games.error.nobackend").into()));
    }

    #[test]
    fn what_can_be_undone_is_marked_for_the_program_in_use() {
        let (mut app, mut cx, _) = page();
        let r = &mut app.pages.games.rows[1];
        let id = format!("game:GPU:{SHIPPING}");
        r.mark_changed(&Outstanding(vec![(id.clone(), TweakSnapshot::create(id, Default::default()))]));
        assert_eq!((r.changed, r.changed_count()), ([true, false, false], 1));

        let key = r.key;
        pick(&mut app, &mut cx, key, BOOTSTRAP);
        let r = &app.pages.games.rows[1];
        assert_eq!((r.changed_count(), r.program.as_deref()), (0, Some(BOOTSTRAP)));
        assert_eq!(app.settings.game_executables["steam:1144200"], BOOTSTRAP);
    }

    #[test]
    fn the_nvidia_profile_of_the_program_in_use_is_named_and_opened() {
        let (mut app, mut cx, _) = page();
        assert_eq!(app.pages.games.profile_of(&app.pages.games.rows[0]), None);
        let owner = (file_name(SHIPPING), "Ready or Not".to_string());
        app.pages.games.profiles = Some([owner].into());
        let known = |app: &App, i: usize| app.pages.games.profile_of(&app.pages.games.rows[i]).map(|p| p.is_some());
        assert_eq!((known(&app, 0), known(&app, 1)), (Some(false), Some(true)));

        let key = app.pages.games.rows[1].key;
        pick(&mut app, &mut cx, key, BOOTSTRAP);
        assert_eq!(known(&app, 1), Some(false));
        nvidia::show_profile(&mut app, &mut cx, "Ready or Not");
        assert_eq!(app.tab, Tab::Nvidia);
    }

    #[test]
    fn a_game_added_by_hand_is_remembered_opened_and_taken_off_again() {
        let (mut app, mut cx, _) = page();
        add(&mut app, &mut cx, r"C:\Games\notes.txt");
        add(&mut app, &mut cx, r"C:\Games\not there.exe");
        assert_eq!(said(&app), (true, t("games.error.notexe").into()));
        assert!(app.settings.added_games.is_empty());

        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        add(&mut app, &mut cx, &exe);
        cx.settle(&mut app);
        add(&mut app, &mut cx, &exe.to_uppercase());
        cx.settle(&mut app);
        assert_eq!((said(&app).0, &app.settings.added_games), (false, &vec![exe.clone()]));

        // Nostos took the shipping build for the game; the program somebody picked counts.
        let id = format!("custom:{exe}");
        let mut added = row(&id, "Mine", r"C:\Mine", &[(SHIPPING, 9), (&exe, 1)]);
        added.game.executable = Some(exe.clone());
        let key = added.key;
        loaded(&mut app, vec![added]);
        show_added(&mut app, &mut cx, &exe);
        let r = &app.pages.games.rows[0];
        assert!(r.open && r.is_added() && r.runs(&exe));

        remove(&mut app, key);
        assert!(app.pages.games.rows.is_empty());
        assert!(app.settings.added_games.is_empty() && app.settings.game_executables.is_empty());
    }

    #[test]
    fn reading_the_games_again_keeps_the_open_ones_open() {
        let (mut app, ..) = page();
        app.pages.games.rows[1].open = true;
        let again = page().0.pages.games.rows;
        loaded(&mut app, again);
        assert_eq!(app.pages.games.rows.iter().map(|r| r.open).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn every_setting_has_its_words() {
        for s in &SETTINGS {
            let labels = s.options.iter().map(|(_, label)| *label);
            for words in labels.chain(["title", "description"]).map(|what| s.text(what)) {
                assert!(!words.is_empty() && !words.starts_with("games."), "{words}");
            }
        }
    }
}
