use std::path::Path;

use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::tweak::{Applicability, Tweak, TweakContext, TweakMetadata, TweakScope, TweakSnapshot, TweakState};
use nostos_core::{Result, categories};
use nostos_games::games::game_graphics_store::{GameGraphicsStore, GameSetting};
use nostos_machine::services::system_info;
use serde_json::json;

use crate::snapshots::field;

/// One graphics setting for one game: which GPU it runs on, optimizations for windowed games, or
/// fullscreen optimizations.
///
/// Not in the catalog, like the NVIDIA settings, but resolved from an id. They live in the
/// signed-in user's own registry, so the window makes them itself and never the service, whose
/// HKCU is SYSTEM's.
pub struct GameSettingTweak {
    metadata: TweakMetadata,
    setting: GameSetting,
    executable: String,
    store: GameGraphicsStore,
}

impl GameSettingTweak {
    /// Ids look like `game:gpu:C:\Games\Foo\foo.exe`: the setting, then the program's full path,
    /// which is how Windows keys them.
    pub const ID_PREFIX: &str = "game:";
    pub const VALUE_OPTION: &str = "value";

    /// Every setting takes this: it is removed, and Windows decides again.
    pub const DEFAULT_VALUE: &str = "default";

    /// Optimizations for windowed games arrived in Windows 11 22H2.
    pub const WINDOWED_OPTIMIZATIONS_BUILD: i32 = 22621;

    pub fn owns(tweak_id: &str) -> bool {
        strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX).is_some()
    }

    pub fn id_for(setting: GameSetting, executable: &str) -> String {
        format!("{}{}:{executable}", Self::ID_PREFIX, token(setting))
    }

    /// The setting and the program an id names.
    pub fn try_parse(tweak_id: &str) -> Option<(GameSetting, &str)> {
        let (name, executable) = strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX)?.split_once(':')?;
        let settings =
            [GameSetting::GpuPreference, GameSetting::WindowedOptimizations, GameSetting::FullscreenOptimizationsOff];
        let setting = settings.into_iter().find(|s| token(*s).eq_ignore_ascii_case(name))?;
        Self::is_program_path(executable).then_some((setting, executable))
    }

    /// A full path to a .exe, with nothing in it Windows would refuse.
    pub fn is_program_path(path: &str) -> bool {
        let extension = path.len().checked_sub(4).and_then(|at| path.get(at..));
        Path::new(path).is_absolute()
            && extension.is_some_and(|e| e.eq_ignore_ascii_case(".exe"))
            && !path.contains(|c: char| c < ' ' || c == '|')
            && !file_name(path).contains(['"', '<', '>', ':', '*', '?'])
    }

    pub fn try_create(tweak_id: &str) -> Option<Self> {
        Self::try_create_in(tweak_id, GameGraphicsStore::current())
    }

    /// The same against another place in the registry, which is what the tests use.
    pub fn try_create_in(tweak_id: &str, store: GameGraphicsStore) -> Option<Self> {
        let (setting, executable) = Self::try_parse(tweak_id)?;
        Some(Self {
            metadata: TweakMetadata {
                id: Self::id_for(setting, executable),
                title: title(setting, executable),
                summary: format!(
                    "{} for {executable}, the way Windows' own setting for it is stored.",
                    name_of(setting)
                ),
                category: categories::PERFORMANCE,
                scope: TweakScope::User,
                requires_elevation: false,
                reapplies_on_drift: false,
                tags: vec!["game".into(), "graphics".into()],
                ..Default::default()
            },
            setting,
            executable: executable.into(),
            store,
        })
    }

    pub fn title_for(tweak_id: &str) -> Option<String> {
        Self::try_parse(tweak_id).map(|(setting, executable)| title(setting, executable))
    }

    /// The values a setting takes, besides [`DEFAULT_VALUE`](Self::DEFAULT_VALUE).
    pub fn values_of(setting: GameSetting) -> &'static [&'static str] {
        match setting {
            // Power saving, high performance.
            GameSetting::GpuPreference => &["1", "2"],
            GameSetting::WindowedOptimizations => &["0", "1"],
            // Set means the optimizations are off.
            GameSetting::FullscreenOptimizationsOff => &["1"],
        }
    }

    /// The value asked for, as it is stored: `None` for "default".
    fn requested(context: &TweakContext) -> Option<&str> {
        let value = context.get_string(Self::VALUE_OPTION)?.trim();
        (!value.eq_ignore_ascii_case(Self::DEFAULT_VALUE)).then_some(value)
    }

    fn current(&self) -> Option<String> {
        self.store.read(self.setting, &self.executable)
    }
}

fn token(setting: GameSetting) -> &'static str {
    match setting {
        GameSetting::GpuPreference => "gpu",
        GameSetting::WindowedOptimizations => "windowed",
        GameSetting::FullscreenOptimizationsOff => "fullscreen",
    }
}

fn name_of(setting: GameSetting) -> &'static str {
    match setting {
        GameSetting::GpuPreference => "graphics processor",
        GameSetting::WindowedOptimizations => "optimizations for windowed games",
        GameSetting::FullscreenOptimizationsOff => "fullscreen optimizations",
    }
}

fn title(setting: GameSetting, executable: &str) -> String {
    format!("Game: {} for {}", name_of(setting), file_name(executable))
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

const WINDOWS_DEFAULT: &str = "Windows default";

impl Tweak for GameSettingTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        if self.setting == GameSetting::WindowedOptimizations
            && system_info::build() < Self::WINDOWED_OPTIMIZATIONS_BUILD
        {
            return Ok(Applicability::no("optimizations for windowed games need Windows 11 version 22H2 or later"));
        }
        // A status read carries no value and asks for nothing.
        if context.get_string(Self::VALUE_OPTION).is_none() {
            return Ok(Applicability::APPLICABLE);
        }
        if let Some(value) = Self::requested(context).filter(|v| !Self::values_of(self.setting).contains(v)) {
            return Ok(Applicability::no(format!("'{value}' is not a value for {}", name_of(self.setting))));
        }
        if !Path::new(&self.executable).is_file() {
            return Ok(Applicability::no(format!("{} is not there any more", self.executable)));
        }
        Ok(Applicability::APPLICABLE)
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        let current = self.current();
        let shown = current.as_deref().unwrap_or(WINDOWS_DEFAULT);
        Ok(TweakState::new(
            current.as_deref() == Self::requested(context),
            format!("{} for {}: {shown}", name_of(self.setting), file_name(&self.executable)),
        ))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let data = json!({ "executable": self.executable, "setting": token(self.setting), "value": self.current() });
        Ok(TweakSnapshot::create(&self.metadata.id, data))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        let value = Self::requested(context);
        self.store.write(self.setting, &self.executable, value)?;
        context.log.info(format!("{}: set to {}", self.metadata.id, value.unwrap_or(WINDOWS_DEFAULT)));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let prior: Option<String> = field(snapshot, "value")?;
        self.store.write(self.setting, &self.executable, prior.as_deref())?;
        let shown = prior.as_deref().unwrap_or(WINDOWS_DEFAULT);
        context.log.info(format!("{}: put back to {shown}", self.metadata.id));
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{app_made_changes, game_changes};
    use nostos_sys::registry::HKCU;

    use crate::test::{TestKey, with};

    const EXE: &str = r"C:\Games\NostosTests\game.exe";

    fn store(key: &TestKey) -> GameGraphicsStore {
        GameGraphicsStore::new(HKCU, format!(r"{}\Gpu", key.path), format!(r"{}\Layers", key.path))
    }

    fn tweak(setting: GameSetting, exe: &str, key: &TestKey) -> GameSettingTweak {
        GameSettingTweak::try_create_in(&GameSettingTweak::id_for(setting, exe), store(key)).unwrap()
    }

    #[test]
    fn an_id_names_the_setting_and_the_program_and_round_trips() {
        let exe = r"C:\Games\My: Game\game.exe";
        let id = GameSettingTweak::id_for(GameSetting::FullscreenOptimizationsOff, exe);
        assert_eq!(id, r"game:fullscreen:C:\Games\My: Game\game.exe");
        assert_eq!(GameSettingTweak::try_parse(&id), Some((GameSetting::FullscreenOptimizationsOff, exe)));
        assert_eq!(game_changes::title_for(&id).unwrap(), "Game: fullscreen optimizations for game.exe");

        for id in [
            "game:gpu:game.exe",
            r"game:gpu:\game.exe",
            r"game:gpu:C:game.exe",
            r"game:gpu:C:\Games\notes.txt",
            r"game:gpu:C:\Games\a.exe:b.exe",
            r"game:gpu:C:\Gam|es\game.exe",
            r"game:colour:C:\Games\game.exe",
            r"game::C:\Games\game.exe",
            "game:gpu",
        ] {
            assert!(GameSettingTweak::try_create(id).is_none(), "{id}");
        }
    }

    #[test]
    fn the_window_makes_the_change_itself_and_nobody_puts_it_back() {
        let id = GameSettingTweak::id_for(GameSetting::GpuPreference, EXE);
        let tweak = app_made_changes::try_create(&id).unwrap();
        let m = tweak.metadata();
        assert_eq!(m.scope, TweakScope::User);
        assert!(!m.requires_elevation && !m.reapplies_on_drift && app_made_changes::owns(&id));
        assert_eq!(app_made_changes::title_for(&id).unwrap(), "Game: graphics processor for game.exe");
    }

    #[test]
    fn setting_a_value_and_undoing_it_puts_back_exactly_what_was_there() {
        let key = TestKey::new();
        let store = store(&key);
        // Set by something else, before.
        store.write(GameSetting::WindowedOptimizations, EXE, Some("0")).unwrap();
        store.write(GameSetting::GpuPreference, EXE, Some("1")).unwrap();
        let gpu = tweak(GameSetting::GpuPreference, EXE, &key);
        let fast = with(&[("value", "2")]);

        let snapshot = gpu.capture(&fast).unwrap();
        assert_eq!(snapshot.data, json!({ "executable": EXE, "setting": "gpu", "value": "1" }));
        gpu.apply(&fast).unwrap();
        assert!(gpu.verify(&fast).unwrap());
        assert_eq!(gpu.read(&fast).unwrap().description, "graphics processor for game.exe: 2");
        assert_eq!(store.read(GameSetting::WindowedOptimizations, EXE).as_deref(), Some("0"));

        gpu.revert(&snapshot, &with(&[])).unwrap();
        assert_eq!(store.read(GameSetting::GpuPreference, EXE).as_deref(), Some("1"));
        assert_eq!(store.read(GameSetting::WindowedOptimizations, EXE).as_deref(), Some("0"));

        let default = with(&[("value", "Default")]);
        gpu.apply(&default).unwrap();
        assert!(gpu.verify(&default).unwrap());
        assert_eq!(store.read(GameSetting::GpuPreference, EXE), None);
    }

    #[test]
    fn undoing_a_setting_that_was_never_there_takes_it_off_again() {
        let key = TestKey::new();
        let fullscreen = tweak(GameSetting::FullscreenOptimizationsOff, EXE, &key);
        let off = with(&[("value", "1")]);
        let snapshot = fullscreen.capture(&off).unwrap();
        assert_eq!(snapshot.data["value"], json!(null));
        fullscreen.apply(&off).unwrap();
        assert_eq!(store(&key).read(GameSetting::FullscreenOptimizationsOff, EXE).as_deref(), Some("1"));
        fullscreen.revert(&snapshot, &off).unwrap();
        assert_eq!(store(&key).read(GameSetting::FullscreenOptimizationsOff, EXE), None);
    }

    #[test]
    fn a_value_the_setting_does_not_take_or_a_program_that_is_gone_is_refused() {
        let key = TestKey::new();
        let here = std::env::current_exe().unwrap();
        let ask = |exe: &str, value: &[(&str, &str)]| {
            tweak(GameSetting::GpuPreference, exe, &key).check_applicability(&with(value)).unwrap().is_applicable
        };
        let here = here.to_str().unwrap();
        assert!(ask(here, &[("value", "2")]) && ask(here, &[("value", "default")]));
        assert!(!ask(here, &[("value", "7")]) && !ask(EXE, &[("value", "2")]));
        assert!(ask(EXE, &[]));
    }
}
