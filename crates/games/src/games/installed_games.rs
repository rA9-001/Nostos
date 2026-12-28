//! The games on this machine, read from the launchers' own records.
//!
//! What it reads: Steam's library list and its `appmanifest_*.acf` files, Epic's `.item`
//! manifests, GOG Galaxy's and Ubisoft Connect's registry keys. Battle.net, Riot, Rockstar and the
//! EA app keep no readable library, so their games come from Windows' own list of installed
//! programs. What it cannot see is a game copied in by hand; those are added by picking their
//! program, and remembered.
//!
//! Nothing here is written, and nothing needs privilege.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf, absolute};

use nostos_apps::apps::app_folder;
use nostos_apps::apps::installed_apps::{self, InstalledApp};
use nostos_core::Timestamp;
use nostos_core::text::{contains_ignore_case, strip_prefix_ignore_case};
use nostos_machine::system_check::storage;
use nostos_sys::registry::{HKLM, Key};
use nostos_sys::version::FileVersion;
use nostos_sys::{from_wide, paths, wide};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringEx, LINGUISTIC_IGNORECASE};
use windows::Win32::Storage::FileSystem::{
    FIND_FIRST_EX_FLAGS, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use super::exe_files::{self, has_extension};

/// One game, as the launcher that installed it describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstalledGame {
    /// "steam:1172470", "epic:Fortnite", "gog:1207658924", "ubisoft:4", `custom:C:\...\game.exe`.
    pub id: String,
    pub name: String,
    /// "Steam", "Epic", "GOG", "Ubisoft", or "Added" for one picked by hand.
    pub launcher: String,
    pub folder: String,
    /// The program the launcher says it starts, when it says. Steam never does, and Epic and GOG
    /// often name a launcher rather than the game; see [`candidates`].
    pub executable: Option<String>,
    /// From the launcher's own record; 0 when it does not keep one.
    pub size_bytes: i64,
    /// When it was last played, for launchers that record it (Steam); `None` otherwise or never.
    pub last_played_utc: Option<Timestamp>,
}

impl InstalledGame {
    fn new(id: String, name: impl Into<String>, launcher: &str, folder: impl Into<String>) -> Self {
        Self { id, name: name.into(), launcher: launcher.into(), folder: folder.into(), ..Default::default() }
    }
}

/// A program in a game's folder that might be the game, and how likely.
#[derive(Clone, Debug, PartialEq)]
pub struct ExecutableCandidate {
    pub path: String,
    pub size_bytes: i64,
    pub score: i32,
}

/// The launchers' games and those `added` by their program, sorted by name.
pub fn list(added: &[String]) -> Vec<InstalledGame> {
    list_with(added, &installed_apps::list())
}

/// The same, for a caller that has read the installed programs already.
pub fn list_with(added: &[String], programs: &[InstalledApp]) -> Vec<InstalledGame> {
    let mut games = steam();
    games.extend(epic());
    games.extend(gog());
    games.extend(ubisoft());
    games.extend(programs.iter().filter_map(from_installed_program));
    games.extend(added.iter().filter_map(|exe| self::added(exe)));

    // One row per folder: a game bought twice, or added by hand after a launcher already listed
    // it, is still one game. The launcher's record comes first and wins over a hand-added one.
    let mut seen = HashSet::new();
    games.retain(|g| seen.insert(text(absolute(&g.folder).unwrap_or_default()).trim_end_matches('\\').to_lowercase()));

    // Paths are put in the case they have on disk: Steam records its own in lower case, and
    // Windows keys the per-program settings by the path as written.
    for game in &mut games {
        game.folder = true_case(&game.folder);
        game.executable = game.executable.as_deref().map(true_case);
    }

    let mut named: Vec<(Vec<u16>, InstalledGame)> =
        games.into_iter().map(|g| (g.name.encode_utf16().collect(), g)).collect();
    named.sort_by(|(a, _), (b, _)| {
        // By this user's language, where Ä sorts beside A.
        unsafe { CompareStringEx(PCWSTR::null(), LINGUISTIC_IGNORECASE, a, b, None, None, None) }.0.cmp(&CSTR_EQUAL.0)
    });
    named.into_iter().map(|(_, game)| game).collect()
}

fn text(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

/// The files in a folder whose names start and end like this. None when it is not there.
fn files(folder: &Path, prefix: &str, extension: &str) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).filter(move |path| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        strip_prefix_ignore_case(name, prefix).is_some_and(|rest| has_extension(rest, extension))
    })
}

// ---------------------------------------------------------------- Steam

/// Steam's tools that install like games and are not: runtimes, Proton, redistributables.
const STEAM_TOOLS: [&str; 8] = [
    "Steamworks Common Redistributables",
    "Steam Linux Runtime",
    "Proton",
    "SteamVR",
    "Steam Audio",
    "Steam Controller Configs",
    "Spacewar",
    "Lossless Scaling",
];

fn steam() -> Vec<InstalledGame> {
    let Some(steam) = storage::steam_folder() else { return Vec::new() };
    let list = std::fs::read(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    let mut libraries = vec![steam];
    libraries.extend(storage::parse_library_folders(&String::from_utf8_lossy(&list)));
    let mut seen = HashSet::new();
    libraries.retain(|library| seen.insert(text(library).to_lowercase()));

    let mut games = Vec::new();
    for library in libraries {
        let apps = library.join("steamapps");
        for manifest in files(&apps, "appmanifest_", ".acf") {
            if let Ok(manifest) = std::fs::read(manifest) {
                games.extend(steam_game(&parse_acf(&String::from_utf8_lossy(&manifest)), &apps));
            }
        }
    }
    games
}

/// A game from one appmanifest's top-level fields, or `None` for a tool or a missing folder.
pub fn steam_game(fields: &HashMap<String, String>, steamapps: &Path) -> Option<InstalledGame> {
    let (id, name) = (fields.get("appid")?, fields.get("name")?);
    let folder = steamapps.join("common").join(fields.get("installdir")?);
    if id == "228980"
        || STEAM_TOOLS.iter().any(|tool| strip_prefix_ignore_case(name, tool).is_some())
        || !folder.is_dir()
    {
        return None;
    }
    let number = |field| fields.get(field).and_then(|n| n.trim().parse::<i64>().ok());
    // Zero for one never played; the end is the last second of the year 9999.
    let played = number("lastplayed").filter(|seconds| (1..=253_402_300_799).contains(seconds));
    Some(InstalledGame {
        size_bytes: number("sizeondisk").unwrap_or(0),
        last_played_utc: played.map(Timestamp::from_unix_seconds),
        ..InstalledGame::new(format!("steam:{id}"), name, "Steam", text(folder))
    })
}

/// The fields of a Steam .acf file, by their names in lower case. The first occurrence of each
/// wins, which is the top-level one: the nested blocks below it reuse names such as "size".
pub fn parse_acf(text: &str) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    // Every second part is in quotes, unless a block's name shifted them by one.
    let parts: Vec<&str> = text.split('"').collect();
    let mut at = 1;
    // The last part has no quote after it, and so ends no value.
    while at + 3 < parts.len() {
        let (key, gap, value) = (parts[at], parts[at + 1], parts[at + 2]);
        if key.is_empty() || gap.is_empty() || !gap.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            at += 1;
            continue;
        }
        fields.entry(key.to_lowercase()).or_insert_with(|| value.replace(r"\\", r"\"));
        at += 4;
    }
    fields
}

// ---------------------------------------------------------------- Epic

fn epic() -> Vec<InstalledGame> {
    let manifests = paths::program_data().join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let read = |file: PathBuf| epic_game(&String::from_utf8_lossy(&std::fs::read(file).ok()?));
    files(&manifests, "", ".item").filter_map(read).collect()
}

/// A game from one Epic manifest, or `None` for an engine, a plugin or an unfinished install.
pub fn epic_game(json: &str) -> Option<InstalledGame> {
    let manifest: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let field = |name: &str| manifest.get(name)?.as_str();
    if manifest.get("bIsIncompleteInstall").is_some_and(|v| v == true) {
        return None;
    }
    if let Some(categories) = manifest.get("AppCategories").and_then(|v| v.as_array())
        && !categories.iter().any(|category| category == "games")
    {
        return None;
    }

    let (folder, name) = (field("InstallLocation")?, field("DisplayName")?);
    if !Path::new(folder).is_dir() {
        return None;
    }
    let program = field("LaunchExecutable").filter(|program| !program.is_empty());
    Some(InstalledGame {
        executable: program.map(|program| text(Path::new(folder).join(program))),
        size_bytes: manifest.get("InstallSize").and_then(|v| v.as_i64()).unwrap_or(0),
        ..InstalledGame::new(format!("epic:{}", field("AppName").unwrap_or(name)), name, "Epic", folder)
    })
}

// ---------------------------------------------------------------- GOG, Ubisoft

/// What `read` makes of each key directly below this one.
fn each_key(path: &str, read: impl Fn(String, &Key) -> Option<InstalledGame>) -> Vec<InstalledGame> {
    let Some(games) = Key::open(HKLM, path) else { return Vec::new() };
    let game = |id: String| {
        let key = games.subkey(&id)?;
        read(id, &key)
    };
    games.subkeys().into_iter().filter_map(game).collect()
}

fn gog() -> Vec<InstalledGame> {
    each_key(r"SOFTWARE\WOW6432Node\GOG.com\Games", |id, key| {
        // DLC is registered too, pointing at its game's folder.
        if key.string("dependsOn").is_some_and(|game| !game.is_empty()) {
            return None;
        }
        let (name, folder) = (key.string("gameName")?, key.string_expanded("path")?);
        let executable = key.string_expanded("exe");
        Path::new(&folder)
            .is_dir()
            .then(|| InstalledGame { executable, ..InstalledGame::new(format!("gog:{id}"), name, "GOG", folder) })
    })
}

fn ubisoft() -> Vec<InstalledGame> {
    each_key(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", |id, key| {
        let folder = text(absolute(key.string_expanded("InstallDir")?.replace('/', r"\")).ok()?);
        let folder = folder.trim_end_matches('\\');
        let name = folder.rsplit('\\').next().unwrap_or(folder);
        Path::new(folder).is_dir().then(|| InstalledGame::new(format!("ubisoft:{id}"), name, "Ubisoft", folder))
    })
}

// ---------------------------------------------------------------- the rest

/// Publishers whose games register with Windows but keep no list a program can read.
const PUBLISHERS: [(&str, &str); 5] = [
    ("Blizzard", "Battle.net"),
    ("Riot Games", "Riot"),
    ("Rockstar Games", "Rockstar"),
    ("Electronic Arts", "EA"),
    ("Activision", "Battle.net"),
];

/// The launchers themselves, which share a publisher with their games.
const LAUNCHER_NAMES: [&str; 9] = [
    "Battle.net",
    "Riot Client",
    "Rockstar Games Launcher",
    "Rockstar Games Social Club",
    "Rockstar Games SDK",
    "Social Club",
    "EA app",
    "Origin",
    "EA Desktop",
];

fn from_installed_program(app: &InstalledApp) -> Option<InstalledGame> {
    let publisher = app.publisher.as_deref()?;
    let (_, launcher) = PUBLISHERS.iter().find(|(name, _)| contains_ignore_case(publisher, name))?;
    if LAUNCHER_NAMES.iter().any(|name| strip_prefix_ignore_case(&app.name, name).is_some()) {
        return None;
    }
    let folder = app_folder::locate(app)?.path;
    let game = InstalledGame::new(format!("program:{}", app.id), &app.name, launcher, folder);
    Some(InstalledGame { size_bytes: app.size_bytes, ..game })
}

/// A game added by picking its program. Named from the program's own version information.
pub fn added(exe: &str) -> Option<InstalledGame> {
    let path = Path::new(exe);
    if !path.is_file() {
        return None;
    }
    let name = FileVersion::read(path).and_then(|v| v.string("ProductName").or_else(|| v.string("FileDescription")));
    let name = name.unwrap_or_else(|| text(path.file_stem().unwrap_or_default()));
    Some(InstalledGame {
        executable: Some(exe.into()),
        ..InstalledGame::new(format!("custom:{exe}"), name, "Added", text(path.parent()?))
    })
}

/// The path with each part in the case it has on disk. A part that cannot be read stays as it is
/// written, and so does a path that is not there.
pub fn true_case(path: &str) -> String {
    let Ok(full) = absolute(path) else { return path.into() };
    if !full.exists() {
        return text(full);
    }
    let mut parts = full.components();
    let drive = parts.next().map(|drive| text(drive.as_os_str()).to_uppercase()).unwrap_or_default();
    let mut cased = PathBuf::from(drive);
    for part in parts {
        let next = cased.join(part);
        match name_on_disk(&next) {
            Some(name) => cased.push(name),
            None => cased = next,
        }
    }
    text(cased)
}

fn name_on_disk(path: &Path) -> Option<String> {
    // The root of a drive has no name of its own.
    path.file_name()?;
    let path = wide(path);
    let mut found = WIN32_FIND_DATAW::default();
    unsafe {
        let search = FindFirstFileExW(
            PCWSTR(path.as_ptr()),
            FindExInfoBasic,
            (&raw mut found).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_FLAGS(0),
        )
        .ok()?;
        let _ = FindClose(search);
    }
    Some(from_wide(&found.cFileName))
}

// ---------------------------------------------------------------- which program is the game

/// Programs that ship beside a game and are never the game.
const NEVER_THE_GAME: [&str; 33] = [
    "unins",
    "setup",
    "install",
    "redist",
    "vcredist",
    "dxsetup",
    "dotnet",
    "crash",
    "report",
    "easyanticheat",
    "battleye",
    "beservice",
    "anticheat",
    "eac_",
    "webhelper",
    "cefprocess",
    "qtwebengine",
    "ffmpeg",
    "7z",
    "python",
    "update",
    "patcher",
    "dedicated",
    "server",
    "uploader",
    "touchup",
    "cleanup",
    "prereq",
    "directx",
    "physx",
    "overlay",
    "bugsplat",
    "sentry",
];

/// As many programs as are worth weighing up in one game's folder.
pub const CANDIDATE_LIMIT: usize = 400;

/// Every program in a game's folder that might be the game, best first.
///
/// The game is usually the largest program in its folder and named after it. The exception that
/// matters is Unreal Engine: the program at the top of the folder is a small bootstrap, and the
/// one that draws the frames is `Binaries\Win64\Name-Win64-Shipping.exe`. A GPU preference or a
/// compatibility flag on the bootstrap does nothing, so a Shipping build wins over everything.
/// Installers, crash reporters, anti-cheat and the rest are pushed to the bottom rather than
/// dropped, so the person can still pick one if the guess is wrong.
pub fn candidates(folder: &str, game_name: &str, limit: usize) -> Vec<ExecutableCandidate> {
    let root = folder.trim_end_matches('\\');
    // A drive needs its separator to be the root and not wherever it last was.
    let folder = if root.ends_with(':') { folder } else { root };
    let game = GameName::new(game_name);
    let mut found = Vec::new();
    exe_files::each(folder, 4, |at, name, size| {
        let path = format!("{}\\{name}", at.trim_end_matches('\\'));
        let score = game.score(path.get(root.len() + 1..).unwrap_or(&name), size);
        found.push((name.encode_utf16().count(), ExecutableCandidate { path, size_bytes: size, score }));
        if found.len() < limit { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
    });
    // Two programs scoring the same are usually one game in two variants, tlou-ii.exe and
    // tlou-ii-l.exe, and the plain name is the usual one.
    found.sort_by_key(|(length, c)| (Reverse(c.score), *length, Reverse(c.size_bytes)));
    found.into_iter().map(|(_, candidate)| candidate).collect()
}

/// The program to apply settings to: a Shipping build when there is one, then the program the
/// launcher names, then the best guess.
pub fn best_executable(game: &InstalledGame, candidates: &[ExecutableCandidate]) -> Option<String> {
    if let Some(shipping) = candidates.iter().find(|c| is_shipping(stem(&c.path))) {
        return Some(shipping.path.clone());
    }
    let named = game.executable.as_deref().map(Path::new).filter(|named| named.is_file());
    named.and_then(|named| absolute(named).ok()).map(text).or_else(|| candidates.first().map(|c| c.path.clone()))
}

/// What a game's name gives to compare file names with.
struct GameName {
    compact: String,
    words: Vec<String>,
}

impl GameName {
    fn new(name: &str) -> Self {
        let name = name.to_lowercase();
        let words = name
            .split([' ', ':', '-', '_', '.', '\'', '’', '™', '®'])
            .map(compact)
            .filter(|w| w.chars().count() >= 3)
            .filter(|w| !["the", "and", "edition", "remastered", "definitive"].contains(&w.as_str()))
            .collect();
        Self { compact: compact(&name), words }
    }

    /// `relative` is the program's path from the game's folder down.
    fn score(&self, relative: &str, size: i64) -> i32 {
        let relative = relative.to_lowercase();
        let file = stem(&relative);
        let mut score = ((size as f64 / 1_048_576.0 + 1.0).log2() * 2.0).round_ties_even() as i32;

        if is_shipping(file) {
            score += 30;
        }
        if relative.contains(r"binaries\win64\") {
            score += 4;
        }

        let short = compact(file);
        let long_enough = self.compact.chars().count() >= 3 && short.chars().count() >= 3;
        if long_enough && (short.contains(&self.compact) || self.compact.contains(&short)) {
            score += 10;
        } else {
            let named = self.words.iter().filter(|word| short.contains(*word)).count() as i32;
            score += (named * 4).min(8);
        }

        if NEVER_THE_GAME.iter().any(|word| file.contains(word)) {
            score -= 40;
        }
        if file.contains("launcher") {
            score -= 12;
        }
        if file.contains("editor") || file.contains("benchmark") {
            score -= 6;
        }
        score - relative.matches('\\').count() as i32
    }
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn is_shipping(stem: &str) -> bool {
    has_extension(stem, "-Shipping")
}

/// Letters and digits only.
fn compact(lower: &str) -> String {
    lower.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn a_steam_manifest_is_read_and_its_tools_are_not_games() {
        let folder = Folder::new();
        std::fs::create_dir_all(folder.0.join(r"common\Ready Or Not")).unwrap();
        let mut fields = parse_acf(
            r#"
            "AppState"
            {
                "appid"		"1144200"
                "name"		"Ready or Not"
                "installdir"		"Ready Or Not"
                "SizeOnDisk"		"52446420992"
                "LastPlayed"		"1798329600"
                "LauncherPath"		"C:\\Steam\\steam.exe"
                "InstalledDepots" { "1144201" { "manifest" "1" "size" "1" "SIZEONDISK" "2" } }
            }
            "#,
        );
        assert_eq!(fields["launcherpath"], r"C:\Steam\steam.exe");
        let game = steam_game(&fields, &folder.0).unwrap();
        assert_eq!((game.id.as_str(), game.name.as_str()), ("steam:1144200", "Ready or Not"));
        assert_eq!(game.size_bytes, 52_446_420_992);
        assert_eq!(game.last_played_utc, Some(Timestamp::from_unix_seconds(1_798_329_600)));

        // The second installs like a game and is a tool for other games.
        for (id, name) in [("228980", "Steamworks Common Redistributables"), ("993090", "Lossless Scaling")] {
            fields.insert("appid".into(), id.into());
            fields.insert("name".into(), name.into());
            assert_eq!(steam_game(&fields, &folder.0), None, "{name}");
        }
    }

    #[test]
    fn an_epic_manifest_gives_a_game_and_an_engine_or_an_unfinished_install_does_not() {
        let folder = Folder::new();
        let at = folder.text().replace('\\', r"\\");
        let manifest = |rest: &str| format!(r#"{{"DisplayName":"Fortnite","InstallLocation":"{at}",{rest}}}"#);

        let whole =
            r#""AppName":"Fort","LaunchExecutable":"game.exe","InstallSize":1000,"AppCategories":["public","games"]"#;
        let game = epic_game(&manifest(whole)).unwrap();
        assert_eq!((game.id.as_str(), game.size_bytes), ("epic:Fort", 1000));
        assert_eq!(game.executable, Some(text(folder.0.join("game.exe"))));

        assert_eq!(epic_game(&manifest(r#""AppCategories":["engines"]"#)), None);
        assert_eq!(epic_game(&manifest(r#""bIsIncompleteInstall":true"#)), None);
        assert_eq!(epic_game("not json"), None);
    }

    #[test]
    fn an_unreal_engine_games_shipping_build_wins_over_the_bootstrap_at_the_top() {
        let folder = Folder::new();
        let bootstrap = folder.file("ReadyOrNot.exe", 3);
        let shipping = folder.file(r"ReadyOrNot\Binaries\Win64\ReadyOrNotSteam-Win64-Shipping.exe", 147);
        folder.file("EpicOnlineServicesInstaller.exe", 290);
        folder.file(r"Engine\Extras\Redist\en-us\UEPrereqSetup_x64.exe", 48);
        folder.file(r"1\2\3\4\5\too deep.exe", 1);

        let candidates = candidates(folder.text(), "Ready or Not", CANDIDATE_LIMIT);
        assert_eq!(candidates.len(), 4);
        assert_eq!(candidates[0].path, shipping);
        let game = InstalledGame { executable: Some(bootstrap), ..Default::default() };
        assert_eq!(best_executable(&game, &candidates), Some(shipping));
    }

    #[test]
    fn installers_and_crash_reporters_sink_and_the_game_named_after_its_folder_rises() {
        let folder = Folder::new();
        let uninstaller = folder.file("unins000.exe", 80);
        let crash = folder.file("UnityCrashHandler64.exe", 2);
        let game = folder.file("BloonsTD6.exe", 1);

        let found: Vec<_> =
            candidates(folder.text(), "Bloons TD 6", CANDIDATE_LIMIT).into_iter().map(|c| c.path).collect();
        assert_eq!(found, [game, uninstaller, crash]);
        assert_eq!(candidates(folder.text(), "Bloons TD 6", 2).len(), 2);
    }

    #[test]
    fn the_launchers_own_program_is_used_when_there_is_no_shipping_build() {
        let folder = Folder::new();
        let bigger = folder.file("bigger.exe", 50);
        let named = folder.file("Game.exe", 10);
        let candidates = candidates(folder.text(), "Something Else", CANDIDATE_LIMIT);

        let mut game = InstalledGame { executable: Some(named.clone()), ..Default::default() };
        assert_eq!(best_executable(&game, &candidates), Some(named));
        game.executable = Some(folder.text().to_string() + r"\gone.exe");
        assert_eq!(best_executable(&game, &candidates), Some(bigger));
    }

    #[test]
    fn a_path_is_put_in_the_case_it_has_on_disk() {
        let folder = Folder::new();
        let exe = folder.file(r"My Game\Game.exe", 0);
        let cased = true_case(&exe.to_lowercase());
        assert!(cased.ends_with(&exe[folder.text().len()..]), "{cased}");
        assert!(cased.starts_with(|c: char| c.is_ascii_uppercase()));
        assert_eq!(true_case(r"C:\does\not\exist.exe"), r"C:\does\not\exist.exe");
        assert_eq!(true_case(r"c:\"), r"C:\");
    }

    #[test]
    fn a_program_picked_by_hand_is_a_game_once() {
        let folder = Folder::new();
        let exe = folder.file("Game.exe", 0);
        let picked = [exe.clone(), exe.to_uppercase(), folder.text().to_string() + r"\gone.exe"];
        let games = list_with(&picked, &[]);
        let added: Vec<_> = games.iter().filter(|g| g.launcher == "Added").collect();
        assert_eq!(added.len(), 1);
        assert_eq!((added[0].id.as_str(), added[0].name.as_str()), (format!("custom:{exe}").as_str(), "Game"));
    }
}
