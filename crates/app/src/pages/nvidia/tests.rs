//! The page against a driver that exists only here. What matters: a click lands on the right
//! profile with the right value, through the backend, which writes it down; and the page tells
//! the truth about where every value comes from.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use nostos_core::tweak::TweakSnapshot;
use nostos_games::nvidia::driver_profiles::{
    DriverSetting, DriverSettingInfo, DriverSettingSource as Source, DriverSettingType as Kind,
};
use nostos_tweaks::native::driver_app_tweak::DriverAppTweak;

use super::settings::COMMON;
use super::suggestions::State as Reached;
use super::*;
use crate::testing::FakeBackend;

const POWER: u32 = 0x1057_EB71;
const CACHE: u32 = 0x0019_8FFF;
const LIMITER: u32 = 0x1083_5002;
const UNNAMED: u32 = 0x00AB_CDEF;
const TEXT: u32 = 0x00F0_0BA4;

const CS2: &str = "Counter-strike 2";
const RACER: &str = "Some Racing Game";

#[derive(Default)]
struct Db {
    unavailable: Option<String>,
    failure: Option<String>,
    profiles: Vec<DriverProfile>,
    stored: HashMap<String, Vec<DriverSetting>>,
    outstanding: Outstanding,
    games: Vec<(&'static str, Vec<&'static str>)>,
    refresh_rate: Option<u32>,
    listed: usize,
}

#[derive(Default)]
struct FakeDriver(Mutex<Db>);

impl FakeDriver {
    fn db(&self) -> MutexGuard<'_, Db> {
        self.0.lock().unwrap()
    }
}

impl Driver for FakeDriver {
    fn is_installed(&self) -> bool {
        self.db().unavailable.is_none()
    }

    fn unavailable(&self) -> Option<String> {
        self.db().unavailable.clone()
    }

    fn profiles(&self) -> Result<Vec<DriverProfile>> {
        let mut db = self.db();
        db.listed += 1;
        db.failure.clone().map_or_else(|| Ok(db.profiles.clone()), |why| Err(Error::other(why)))
    }

    fn profile(&self, name: &str) -> Result<Option<DriverProfile>> {
        Ok(self.db().profiles.iter().find(|p| p.name == name).cloned())
    }

    fn known_settings(&self) -> Result<Vec<DriverSettingInfo>> {
        let known = |id, name: &str, default, values: &[u32]| DriverSettingInfo {
            id,
            name: name.into(),
            default_dword: Some(default),
            values: values.into(),
            ..Default::default()
        };
        Ok(vec![
            known(POWER, "Power management mode", 5, &[0, 1, 2, 3, 4, 5]),
            known(CACHE, "Shader Cache", 1, &[0, 1]),
            known(LIMITER, "Frame Rate Limiter", 0, &[0]),
        ])
    }

    fn stored(&self, profile: &str) -> Result<Vec<DriverSetting>> {
        Ok(self.db().stored.get(profile).cloned().unwrap_or_default())
    }

    fn resolved(&self, profile: &str, ids: &[u32]) -> Result<HashMap<u32, Option<DriverSetting>>> {
        let db = self.db();
        let find = |profile: &str, id| db.stored.get(profile)?.iter().find(|s| s.id == id).cloned();
        let global = |id| {
            let setting = find(BASE_PROFILE_NAME, id)?;
            Some(DriverSetting { source: Source::Global, is_changed: false, ..setting })
        };
        Ok(ids.iter().map(|id| (*id, find(profile, *id).or_else(|| global(*id)))).collect())
    }

    fn outstanding(&self) -> Outstanding {
        Outstanding(self.db().outstanding.0.clone())
    }

    fn games(&self, _added: &[String]) -> Vec<Game> {
        let game = |(name, programs): &(&str, Vec<&str>)| Game {
            name: name.to_string(),
            programs: programs.iter().map(|p| p.to_string()).collect(),
        };
        self.db().games.iter().map(game).collect()
    }

    fn refresh_rate(&self) -> Option<u32> {
        self.db().refresh_rate
    }
}

fn stored(id: u32, name: &str, value: u32) -> DriverSetting {
    DriverSetting { id, name: name.into(), source: Source::Profile, dword: Some(value), ..Default::default() }
}

fn nvidias(name: &str, programs: &[&str]) -> DriverProfile {
    let applications = programs.iter().map(|p| p.to_string()).collect();
    DriverProfile { name: name.into(), is_predefined: true, applications, ..Default::default() }
}

struct Page {
    app: App,
    cx: Cx,
    backend: FakeBackend,
    driver: Arc<FakeDriver>,
}

impl Page {
    /// Not opened yet.
    fn closed() -> Self {
        let (mut app, cx, backend) = App::with_tweaks(vec![]);
        let changed = |s| DriverSetting { is_changed: true, ..s };
        let base = vec![stored(POWER, "Power management mode", 5), changed(stored(CACHE, "Shader Cache", 0))];
        let cs2 = vec![
            DriverSetting { is_predefined: true, predefined_dword: Some(4), ..stored(UNNAMED, "0x00ABCDEF", 4) },
            changed(DriverSetting { predefined_dword: Some(5), ..stored(POWER, "Power management mode", 1) }),
            DriverSetting {
                kind: Kind::WString,
                dword: None,
                text: Some("text".into()),
                ..stored(TEXT, "Some string", 0)
            },
        ];
        let racer = ["racer.exe", "racer_dx12.exe", "launcher.exe"];
        let db = Db {
            profiles: vec![
                DriverProfile { is_base: true, is_global: true, changed_count: 1, ..nvidias(BASE_PROFILE_NAME, &[]) },
                DriverProfile { changed_count: 1, ..nvidias(CS2, &["cs2.exe"]) },
                DriverProfile { is_predefined: false, ..nvidias(RACER, &racer) },
            ],
            stored: [(BASE_PROFILE_NAME.into(), base), (CS2.into(), cs2)].into(),
            refresh_rate: Some(144),
            ..Default::default()
        };
        let driver = Arc::new(FakeDriver(Mutex::new(db)));
        app.pages.nvidia.driver = Some(driver.clone());
        Self { app, cx, backend, driver }
    }

    fn opened() -> Self {
        let mut page = Self::closed();
        page.act(opened);
        page
    }

    fn on(profile: &str) -> Self {
        let mut page = Self::opened();
        page.go_to(profile);
        page
    }

    fn state(&mut self) -> &mut State {
        &mut self.app.pages.nvidia
    }

    /// Does something, and waits for all that comes of it.
    fn act(&mut self, what: impl FnOnce(&mut App, &mut Cx)) {
        what(&mut self.app, &mut self.cx);
        self.cx.settle(&mut self.app);
        assert!(!self.app.busy);
    }

    fn go_to(&mut self, profile: &str) {
        let i = self.state().find(profile).unwrap();
        self.act(|app, cx| select(app, cx, i));
    }

    fn open(&mut self, setting: u32) {
        self.state().editor.go_to(Some(setting));
        assert!(self.state().editor.row().is_some(), "{setting:08X}");
    }

    fn show(&mut self, show: Show) -> Vec<u32> {
        self.state().editor.show = show;
        self.act(|app, cx| read_selected(app, cx, |_, _| {}));
        self.settings()
    }

    fn settings(&mut self) -> Vec<u32> {
        let editor = &self.state().editor;
        editor.shown.iter().map(|i| editor.rows[*i].id()).collect()
    }

    fn row(&mut self, setting: u32) -> &Row {
        self.state().editor.rows.iter().find(|r| r.id() == setting).unwrap()
    }

    fn names(&mut self) -> Vec<String> {
        let state = self.state();
        state.shown.iter().map(|i| state.profiles[*i].profile.name.clone()).collect()
    }

    /// What Nostos wrote down and has not undone: ids, and whether each made its profile.
    fn wrote(&self, ids: &[(&str, bool)]) {
        let snapshot = |made: bool| serde_json::json!({ "profileExisted": !made });
        let one = |(id, made): &(&str, bool)| (id.to_string(), TweakSnapshot::create(*id, snapshot(*made)));
        self.driver.db().outstanding = Outstanding(ids.iter().map(one).collect());
    }

    fn said(&mut self) -> (bool, String) {
        self.state().said.as_ref().map(|s| (s.is_error, s.words())).unwrap_or_default()
    }

    /// What was asked for since the last time.
    fn calls(&mut self) -> Vec<String> {
        let mut calls = std::mem::take(&mut self.backend.made().calls);
        calls.retain(|c| c != "status");
        calls
    }
}

fn notice(words: impl Into<String>) -> (bool, String) {
    (false, words.into())
}

fn error(words: impl Into<String>) -> (bool, String) {
    (true, words.into())
}

// ----------------------------------------------------------------- profiles

#[test]
fn the_driver_is_asked_when_the_page_is_opened_and_only_once() {
    let mut page = Page::closed();
    assert_eq!(page.driver.db().listed, 0);
    page.act(opened);
    page.act(opened);
    assert_eq!(page.driver.db().listed, 1);
    assert_eq!(page.state().profile().map(display_name).unwrap(), t("nvidia.profile.global"));
    assert_eq!(page.names(), [BASE_PROFILE_NAME, CS2, RACER]);

    let other = DriverProfile { is_global: true, ..nvidias("3D App", &[]) };
    assert_eq!(display_name(&other), tf!("nvidia.profile.globalnamed", "3D App"));
    assert_eq!(display_name(&DriverProfile { is_base: true, ..nvidias("Base Profile", &[]) }), "Base Profile");
}

#[test]
fn without_a_driver_there_is_no_page_and_nothing_else_is_read() {
    let mut page = Page::closed();
    page.driver.db().unavailable = Some("no driver".into());
    assert!(is_available(&page.app));
    page.act(opened);
    page.act(reverted);
    assert!(!is_available(&page.app));
    assert_eq!(page.driver.db().listed, 0);
}

#[test]
fn a_driver_that_does_not_answer_is_asked_again_by_the_button() {
    let mut page = Page::closed();
    page.driver.db().failure = Some("NVAPI_ERROR".into());
    page.act(opened);
    assert_eq!((page.said(), page.state().loaded), (error("NVAPI_ERROR"), false));
    page.driver.db().failure = None;
    page.act(refresh);
    assert_eq!((page.said(), page.state().loaded), (notice(""), true));

    // A profile that has gone in the meantime does not leave another one's settings there.
    page.driver.db().profiles.retain(|p| p.name != CS2);
    page.go_to(CS2);
    assert!(page.said().0 && page.settings().is_empty() && page.state().in_force.is_none());
}

#[test]
fn only_profiles_that_matter_on_this_pc_are_listed_and_a_search_finds_all() {
    let mut page = Page::closed();
    {
        let mut db = page.driver.db();
        db.profiles.extend([
            nvidias("Elden Ring NVIDIA", &["eldenring.exe", "start.exe"]),
            nvidias("Hollow Knight: Silksong", &["unrelated.exe"]),
            nvidias("Some Old Game", &["old.exe", "start.exe"]),
        ]);
        let elden = vec![r"D:\Games\ELDEN RING\Game\EldenRing.exe", r"D:\Games\ELDEN RING\start.exe"];
        db.games = vec![("ELDEN RING", elden), ("Hollow Knight Silksong", vec![])];
    }
    page.act(opened);
    // start.exe is in two profiles, so it tells nothing about either.
    let relevant = [BASE_PROFILE_NAME, CS2, RACER, "Elden Ring NVIDIA", "Hollow Knight: Silksong"];
    assert_eq!(page.names(), relevant);

    let searches: [(&str, &[&str]); 5] = [
        ("old", &["Some Old Game"]),
        (" CS2.exe ", &[CS2]),
        ("global", &[BASE_PROFILE_NAME]),
        ("nobody's", &[]),
        ("", &relevant),
    ];
    for (filter, names) in searches {
        page.state().filter = filter.into();
        page.state().filter_profiles();
        assert_eq!(page.names(), names, "{filter}");
    }
    page.state().shows_all = true;
    page.state().filter_profiles();
    assert_eq!(page.names().len(), 6);
}

#[test]
fn a_profile_names_two_of_its_programs_and_counts_the_rest() {
    let global = DriverProfile { is_global: true, ..Default::default() };
    let more = tf!("nvidia.profile.apps.more", "a.exe, b.exe", 2);
    let cases = [
        (global, t("nvidia.profile.everything").to_string()),
        (nvidias("", &[]), t("nvidia.profile.apps.none").into()),
        (nvidias("", &["a.exe", "b.exe"]), "a.exe, b.exe".into()),
        (nvidias("", &["a.exe", "b.exe", "c.exe", "d.exe"]), more),
    ];
    for (profile, words) in cases {
        assert_eq!(view::programs_text(&profile), words);
    }
}

#[test]
fn another_page_can_open_a_profile_by_its_name_or_a_program() {
    let mut page = Page::closed();
    page.act(|app, cx| show_profile(app, cx, "counter-STRIKE 2"));
    assert_eq!(page.state().profile().unwrap().name, CS2);
    assert_eq!((page.names(), page.app.tab), (vec![CS2.to_string()], Tab::Nvidia));
    page.act(|app, cx| show_profile(app, cx, "Racer_dx12.exe"));
    assert_eq!(page.state().profile().unwrap().name, RACER);
    assert_eq!(page.names(), [RACER]);
}

// ----------------------------------------------------------------- settings

#[test]
fn common_settings_come_first_and_unnamed_ones_last() {
    let mut page = Page::closed();
    let more = [stored(0x2075_14C5, "0x207514C5", 0), stored(0x00AA_AAAA, "ambient Occlusion", 0)];
    page.driver.db().stored.get_mut(BASE_PROFILE_NAME).unwrap().extend(more);
    page.act(opened);
    let want: Vec<_> = COMMON.into_iter().chain([0x00AA_AAAA, 0x2075_14C5]).collect();
    assert_eq!(page.settings(), want);
    for id in COMMON {
        let key = format!("nvidia.common.{id:08X}");
        assert_ne!(t(&key), key);
    }
    assert_eq!(page.row(0x2075_14C5).name(), t("nvidia.undocumented"));

    // A search keeps what is typed for a setting that is still listed, and closes any other.
    page.open(POWER);
    page.state().editor.typed = "1".into();
    for (filter, ids, is_open) in [("POWER", vec![POWER], true), (t("nvidia.undocumented"), vec![0x2075_14C5], false)] {
        page.state().editor.filter = filter.into();
        page.state().editor.apply_filter();
        let editor = &page.state().editor;
        assert_eq!((editor.open.is_some(), editor.typed == "1"), (is_open, is_open));
        assert_eq!(page.settings(), ids);
    }
}

#[test]
fn a_setting_says_where_its_value_comes_from() {
    let mut page = Page::on(CS2);
    page.show(Show::All);
    let cases = [
        (UNNAMED, "nvidia.source.predefined", true, false),
        (POWER, "nvidia.source.profile", true, true),
        (TEXT, "nvidia.source.profile", true, false),
        (CACHE, "nvidia.source.global", false, false),
        (LIMITER, "nvidia.source.default", false, false),
    ];
    for (id, source, is_stored, can_reset) in cases {
        let row = page.row(id);
        let is = (row.source_text(), row.is_stored(), row.can_reset(), row.is_editable());
        assert_eq!(is, (t(source), is_stored, can_reset, id != TEXT), "{id:08X}");
    }
    assert_eq!(page.row(TEXT).value_text(), "text");
    assert_eq!(page.row(POWER).value_text(), "Prefer max (1)");

    // The driver calls every value of the base profile somebody's own. Taking away one that nobody
    // has shown to be changed would lose what NVIDIA put there.
    page.go_to(BASE_PROFILE_NAME);
    assert_eq!((page.row(CACHE).can_reset(), page.row(POWER).can_reset()), (true, false));
}

#[test]
fn a_profile_can_be_narrowed_to_what_is_changed_or_differs() {
    let mut page = Page::closed();
    page.driver.db().stored.get_mut(CS2).unwrap().push(stored(CACHE, "Shader Cache", 0));
    page.act(opened);
    assert!(page.show(Show::DiffersFromGlobal).is_empty());
    assert_eq!(Show::DiffersFromGlobal.nothing(true), t("nvidia.empty.isglobal"));

    page.go_to(CS2);
    assert_eq!(page.show(Show::Changed), [POWER]);
    // The cache is the same on both. Of the others the global profile says nothing.
    assert_eq!(page.show(Show::DiffersFromGlobal), [POWER, TEXT, UNNAMED]);

    page.go_to(RACER);
    assert_eq!(page.show(Show::Stored), COMMON);
}

// ------------------------------------------------------------------- editor

#[test]
fn a_value_is_set_on_the_open_profile_through_the_backend() {
    let mut page = Page::opened();
    page.open(POWER);
    assert_eq!(page.state().editor.value, Some(5));
    let known = page.state().known.clone();
    assert_eq!(known.values_for(&page.row(POWER).setting), [0, 1, 2, 3, 4, 5]);

    page.state().editor.value = Some(1);
    page.driver.db().stored.get_mut(BASE_PROFILE_NAME).unwrap()[0].dword = Some(1);
    page.wrote(&[("nvidia:Base Profile:1057EB71", false)]);
    page.act(apply);
    assert_eq!(page.calls(), ["apply nvidia:Base Profile:1057EB71 value=0x00000001"]);
    assert_eq!(page.said(), notice(tf!("nvidia.applied", "Power management mode", "Prefer max (1)")));
    assert_eq!(page.state().editor.value, Some(1));
    assert!(page.row(POWER).is_by_nostos && !page.row(CACHE).is_by_nostos);

    page.act(undo);
    assert_eq!(page.calls(), ["revert nvidia:Base Profile:1057EB71"]);
    assert_eq!(page.said(), notice(tf!("nvidia.undone", "Power management mode")));
}

#[test]
fn a_typed_value_counts_instead_of_the_picked_one_unless_it_is_none() {
    let mut page = Page::opened();
    let cases = [
        (CACHE, "ten", Err(tf!("nvidia.editor.badvalue", "ten"))),
        (CACHE, "0x2710", Ok("0x00002710")),
        (LIMITER, "2000", Err(tf!("nvidia.editor.outofrange", 2000, 0, 1023))),
        (LIMITER, " 141 ", Ok("0x0000008D")),
    ];
    for (id, typed, want) in cases {
        page.open(id);
        page.state().editor.typed = typed.into();
        page.act(apply);
        match want {
            Ok(value) => assert_eq!(page.calls(), [format!("apply nvidia:Base Profile:{id:08X} value={value}")]),
            Err(words) => assert_eq!((page.said(), page.calls().len()), (error(words), 0)),
        }
    }
    page.go_to(CS2);
    page.open(TEXT);
    page.state().editor.typed = "1".into();
    page.act(apply);
    assert!(page.calls().is_empty());
}

#[test]
fn a_reset_asks_for_nvidias_own_state_where_there_is_one() {
    let mut page = Page::on(CS2);
    page.open(UNNAMED);
    page.act(reset);
    assert!(page.calls().is_empty());
    page.open(POWER);
    page.act(reset);
    assert_eq!(page.calls(), ["apply nvidia:Counter-strike 2:1057EB71 value=reset"]);
    assert_eq!(page.said(), notice(tf!("nvidia.reset.done", "Power management mode")));
}

#[test]
fn a_change_that_did_not_work_is_told_as_such() {
    const ID: &str = "nvidia:Base Profile:1057EB71";
    let mut page = Page::opened();
    let outcomes = [
        (Outcome::RolledBack, error("why")),
        (Outcome::Unverified, error("why")),
        (Outcome::AlreadyApplied, notice(t("nvidia.already"))),
        (Outcome::NothingToRevert, notice(t("nvidia.nothingtoundo"))),
    ];
    for (outcome, said) in outcomes {
        page.backend.made().results = vec![ChangeResult::new(ID, outcome, "why")];
        page.open(POWER);
        page.act(apply);
        assert_eq!(page.said(), said, "{outcome:?}");
    }
    page.backend.made().failure = Some("the service is gone".into());
    page.act(apply);
    assert_eq!(page.said(), error("the service is gone"));
    page.app.backend = None;
    page.act(apply);
    assert_eq!(page.said(), error(t("nvidia.error.nobackend")));
}

#[test]
fn an_answer_for_a_profile_that_was_left_is_not_shown() {
    let mut page = Page::opened();
    let [cs2, racer] = [CS2, RACER].map(|name| page.state().find(name).unwrap());
    page.act(|app, cx| {
        select(app, cx, cs2);
        select(app, cx, racer);
        // Nor is anything changed meanwhile: what is on screen is still the global profile's.
        app.pages.nvidia.editor.go_to(Some(POWER));
        apply(app, cx);
        apply_suggestion(app, cx, &suggestions::ALL[0]);
    });
    assert!(page.calls().is_empty());
    assert_eq!(page.settings(), COMMON);
}

#[test]
fn after_revert_everything_an_open_page_is_read_again() {
    let mut page = Page::closed();
    page.wrote(&[("nvidia:Base Profile:1057EB71", false)]);
    page.act(reverted);
    assert_eq!(page.driver.db().listed, 0);
    page.act(opened);
    assert!(page.row(POWER).is_by_nostos);
    page.wrote(&[]);
    page.act(reverted);
    assert!(!page.row(POWER).is_by_nostos);
}

// ----------------------------------------------------------------- programs

#[test]
fn a_new_profile_is_one_change_and_is_opened() {
    let mut page = Page::opened();
    page.state().filter = "nothing like it".into();
    page.state().creating = Some(NewProfile { name: " My Game".into(), program: "mygame.exe ".into() });
    let made = DriverProfile { is_predefined: false, ..nvidias("My Game", &["mygame.exe"]) };
    page.driver.db().profiles.push(made);
    page.wrote(&[("nvidia-app:My Game|mygame.exe", true)]);
    page.act(create);
    assert_eq!(page.calls(), ["apply nvidia-app:My Game|mygame.exe create=true"]);
    assert_eq!(page.said(), notice(tf!("nvidia.create.done", "My Game", "mygame.exe")));
    let state = page.state();
    assert!(state.creating.is_none() && state.filter.is_empty());
    assert_eq!(state.profile().unwrap().name, "My Game");
    assert_eq!(state.own_programs().collect::<Vec<_>>(), ["mygame.exe"]);
}

#[test]
fn a_profile_that_cannot_be_made_is_refused_with_the_reason() {
    let mut page = Page::opened();
    let cases = [
        ("My Game", r"C:\Games\mygame.exe", t("nvidia.name.app.folder").to_string()),
        ("My Game", "mygame", t("nvidia.name.app.notexe").into()),
        ("", "mygame.exe", t("nvidia.name.profile.empty").into()),
        ("counter-strike 2", "mygame.exe", tf!("nvidia.create.exists", CS2)),
        ("My Game", "CS2.EXE", tf!("nvidia.app.taken", "CS2.EXE", CS2)),
    ];
    for (name, program, reason) in cases {
        page.state().creating = Some(NewProfile { name: name.into(), program: program.into() });
        page.act(create);
        assert_eq!(page.said(), error(reason));
        assert!(page.state().creating.is_some() && page.calls().is_empty());
    }
}

#[test]
fn a_program_is_attached_to_a_game_but_never_to_the_global_profile() {
    let mut page = Page::opened();
    page.state().program = "mygame.exe".into();
    page.act(attach);
    assert!(!page.state().can_attach() && page.calls().is_empty());

    page.go_to(RACER);
    assert_eq!(page.state().program, "");
    for (program, said) in [
        ("RACER.exe", notice(t("nvidia.already"))),
        ("cs2.exe", error(tf!("nvidia.app.taken", "cs2.exe", CS2))),
        ("racer", error(t("nvidia.name.app.notexe"))),
    ] {
        page.state().program = program.into();
        page.act(attach);
        assert_eq!((page.said(), page.calls().len()), (said, 0));
    }
    page.state().program = "racer_vk.exe".into();
    page.driver.db().profiles[2].applications.push("racer_vk.exe".into());
    page.wrote(&[("nvidia-app:Some Racing Game|racer_vk.exe", false)]);
    page.act(attach);
    assert_eq!(page.calls(), ["apply nvidia-app:Some Racing Game|racer_vk.exe"]);
    assert_eq!(page.said(), notice(tf!("nvidia.app.added", "racer_vk.exe", RACER)));
    assert_eq!(page.state().program, "");
    // The other three are NVIDIA's or somebody's own.
    assert_eq!(page.state().own_programs().collect::<Vec<_>>(), ["racer_vk.exe"]);
}

#[test]
fn the_program_a_profile_was_made_for_goes_last_and_the_profile_with_it() {
    let ids = ["a.exe", "b.exe", "c.exe"].map(|p| DriverAppTweak::id_for("My Game", p));
    let page = || {
        let mut page = Page::closed();
        page.driver.db().profiles.push(nvidias("My Game", &["a.exe", "b.exe", "c.exe", "theirs.exe"]));
        page.wrote(&[(&ids[0], false), (&ids[1], true), (&ids[2], false)]);
        page.act(opened);
        page.go_to("My Game");
        page
    };
    let mut one = page();
    one.act(|app, cx| detach(app, cx, "a.exe"));
    assert_eq!(one.calls(), [format!("revert {}", ids[0])]);
    assert_eq!(one.said(), notice(tf!("nvidia.app.removed", "a.exe", "My Game")));

    let mut all = page();
    all.driver.db().profiles.pop();
    all.act(|app, cx| detach(app, cx, "b.exe"));
    assert_eq!(all.calls(), [&ids[0], &ids[2], &ids[1]].map(|id| format!("revert {id}")));
    assert_eq!(all.said(), notice(tf!("nvidia.app.removedall", "b.exe", "My Game")));
    assert!(all.state().find("My Game").is_none() && all.state().profile().unwrap().is_global);

    // One that stays keeps the profile, so the one that made it is left alone.
    let mut stuck = page();
    stuck.backend.made().results = vec![ChangeResult::new(&ids[0], Outcome::Failed, "in use")];
    stuck.act(|app, cx| detach(app, cx, "b.exe"));
    assert_eq!((stuck.calls().len(), stuck.said()), (1, error("in use")));
}

// ---------------------------------------------------------------- suggested

const LATENCY: &Suggestion = &suggestions::ALL[0];
const GSYNC: &Suggestion = &suggestions::ALL[1];
const PREFER_MAX: &Suggestion = &suggestions::ALL[2];

#[test]
fn a_suggestion_says_how_much_of_it_is_in_force() {
    let mut page = Page::on(RACER);
    assert!(!page.state().shows_settings);
    let now = page.state().in_force.clone().unwrap();
    // G-SYNC is allowed by default already: one of three.
    let reached = |now: &InForce, hz| suggestions::ALL.each_ref().map(|s| s.state(now, hz));
    assert_eq!(reached(&now, Some(144)), [Reached::Off, Reached::Partly, Reached::Off]);

    let mut all = now.clone();
    for (id, value) in GSYNC.missing(&now, Some(141)) {
        all.insert(id, Some(value));
    }
    assert_eq!(GSYNC.state(&all, Some(144)), Reached::InForce);
    assert_eq!(GSYNC.state(&all, Some(120)), Reached::Partly);
    assert_eq!(GSYNC.state(&all, None), Reached::InForce);
    for s in &suggestions::ALL {
        for what in ["title", "what", "when", "cost", "source"] {
            let key = format!("nvidia.suggest.{}.{what}", s.name);
            assert_ne!(t(&key), key);
        }
    }
}

#[test]
fn a_suggestion_writes_only_what_is_missing_and_undoes_only_what_nostos_did() {
    let mut page = Page::on(RACER);
    let id = |setting: &str| format!("nvidia:{RACER}:{setting}");
    page.act(|app, cx| apply_suggestion(app, cx, LATENCY));
    assert_eq!(page.calls(), [format!("apply {} value=0x00000001", id("007BA09E"))]);
    assert_eq!(page.said(), notice(tf!("nvidia.suggest.applied", LATENCY.text("title"), RACER)));

    assert_eq!(page.state().frame_cap, "141");
    page.act(|app, cx| apply_suggestion(app, cx, GSYNC));
    let vsync = id("00A879CF");
    let cap = format!("apply {} value=0x0000008D", id("10835002"));
    assert_eq!(page.calls(), [format!("apply {vsync} value=0x47814940"), cap]);

    page.wrote(&[(&vsync, false)]);
    page.act(refresh);
    assert!(page.state().is_by_nostos(GSYNC) && !page.state().is_by_nostos(PREFER_MAX));
    page.act(|app, cx| undo_suggestion(app, cx, GSYNC));
    assert_eq!(page.calls(), [format!("revert {vsync}")]);
    assert_eq!(page.said(), notice(tf!("nvidia.suggest.undone", GSYNC.text("title"))));
    page.act(|app, cx| undo_suggestion(app, cx, PREFER_MAX));
    assert_eq!((page.said(), page.calls().len()), (notice(t("nvidia.suggest.nothingtoundo")), 0));

    let frames = stored(0x007B_A09E, "Maximum pre-rendered frames", 1);
    page.driver.db().stored.insert(RACER.into(), vec![frames]);
    page.act(refresh);
    page.act(|app, cx| apply_suggestion(app, cx, LATENCY));
    assert_eq!((page.said(), page.calls().len()), (notice(t("nvidia.already")), 0));
}

#[test]
fn a_frame_cap_has_to_be_below_the_refresh_rate() {
    let mut page = Page::on(RACER);
    let above = |cap: u32| tf!("nvidia.suggest.capabove", cap, 144, 141);
    let bad = || t("nvidia.suggest.badcap").to_string();
    for (cap, words) in
        [("150", above(150)), ("144", above(144)), ("fast", bad()), ("+9", bad()), ("0", bad()), ("", bad())]
    {
        page.state().frame_cap = cap.into();
        page.act(|app, cx| apply_suggestion(app, cx, GSYNC));
        assert_eq!((page.said(), page.calls().len()), (error(words), 0), "{cap}");
    }

    // On a display that does not say, any cap is as good as another.
    page.driver.db().refresh_rate = None;
    page.act(refresh);
    assert_eq!(page.state().frame_cap, "");
    page.state().frame_cap = "1000".into();
    page.act(|app, cx| apply_suggestion(app, cx, GSYNC));
    assert!(page.calls()[1].ends_with("value=0x000003E8"));
}
