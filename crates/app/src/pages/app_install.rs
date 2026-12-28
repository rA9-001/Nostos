//! Programs to install, the way this program can update them later: common ones people set a PC up
//! with, and everything winget has through the search.

use std::collections::HashMap;

use nostos_apps::apps::windows_apps::NameSet;
use nostos_apps::apps::winget::INSTALL_PREFIX;
use nostos_core::journal::app_update_journal::INSTALL_ORIGIN;
use nostos_core::localization::{self, Language};
use nostos_core::{Cancel, Result};
use nostos_sys::com::ComGuard;

use super::programs::{self, Entry, Failure, Progress, Step, Wanted, Words};
use crate::activity::{Begin, Task};
use crate::app::{App, Tab};
use crate::kit::*;

/// A program suggested without a search, by its winget id.
struct Suggestion {
    id: &'static str,
    name: &'static str,
    category: &'static str,
    english: &'static str,
    german: &'static str,
    logo: &'static [u8],
}

macro_rules! app {
    ($id:literal, $name:literal, $category:literal, $english:literal, $german:literal) => {
        Suggestion {
            id: $id,
            name: $name,
            category: $category,
            english: $english,
            german: $german,
            logo: include_bytes!(concat!("../../assets/apps/", $id, ".png")),
        }
    };
}

/// With the text of each. `search` is where a search's results go that are not suggested anyway.
const CATEGORIES: [(&str, &str); 9] = [
    ("browsers", "install.cat.browsers"),
    ("chat", "install.cat.chat"),
    ("gaming", "install.cat.gaming"),
    ("media", "install.cat.media"),
    ("tools", "install.cat.tools"),
    ("office", "install.cat.office"),
    ("security", "install.cat.security"),
    ("hardware", "install.cat.hardware"),
    ("developer", "install.cat.developer"),
];

#[rustfmt::skip]
static SUGGESTIONS: [Suggestion; 48] = [
    app!("Mozilla.Firefox", "Firefox", "browsers", "Mozilla's browser, independent of Google.", "Der Browser von Mozilla, unabhängig von Google."),
    app!("Google.Chrome", "Google Chrome", "browsers", "Google's browser.", "Der Browser von Google."),
    app!("Brave.Brave", "Brave", "browsers", "A Chrome-based browser that blocks ads and trackers.", "Ein Browser auf Chrome-Basis, der Werbung und Tracker blockiert."),
    app!("LibreWolf.LibreWolf", "LibreWolf", "browsers", "Firefox with privacy settings switched on.", "Firefox mit eingeschalteten Datenschutz-Einstellungen."),
    app!("Vivaldi.Vivaldi", "Vivaldi", "browsers", "A browser with many settings and built-in tools.", "Ein Browser mit vielen Einstellungen und eingebauten Werkzeugen."),

    app!("Discord.Discord", "Discord", "chat", "Voice and text chat, mostly for gaming.", "Sprach- und Textchat, vor allem zum Spielen."),
    app!("Telegram.TelegramDesktop", "Telegram", "chat", "Messenger, on the desktop.", "Messenger für den Desktop."),
    app!("OpenWhisperSystems.Signal", "Signal", "chat", "Encrypted messenger, linked to your phone.", "Verschlüsselter Messenger, mit dem Handy verbunden."),
    app!("Zoom.Zoom", "Zoom", "chat", "Video calls and meetings.", "Videoanrufe und Besprechungen."),
    app!("Microsoft.Teams", "Microsoft Teams", "chat", "Microsoft's chat and meetings.", "Chat und Besprechungen von Microsoft."),
    app!("SlackTechnologies.Slack", "Slack", "chat", "Team chat.", "Team-Chat."),
    app!("Mozilla.Thunderbird", "Thunderbird", "chat", "E-mail and calendar.", "E-Mail und Kalender."),

    app!("Valve.Steam", "Steam", "gaming", "The biggest PC game store and launcher.", "Der größte Spiele-Shop und Launcher für PC."),
    app!("EpicGames.EpicGamesLauncher", "Epic Games Launcher", "gaming", "Epic's store, with free games every week.", "Der Shop von Epic, mit Gratisspielen jede Woche."),
    app!("GOG.Galaxy", "GOG Galaxy", "gaming", "GOG's launcher, for games without copy protection.", "Der Launcher von GOG, für Spiele ohne Kopierschutz."),
    app!("Ubisoft.Connect", "Ubisoft Connect", "gaming", "Ubisoft's launcher.", "Der Launcher von Ubisoft."),
    app!("ElectronicArts.EADesktop", "EA app", "gaming", "EA's launcher.", "Der Launcher von EA."),
    app!("Blizzard.BattleNet", "Battle.net", "gaming", "Blizzard's and Activision's launcher.", "Der Launcher von Blizzard und Activision."),
    app!("Guru3D.Afterburner", "MSI Afterburner", "gaming", "Shows FPS and temperatures in games, and tunes the graphics card.", "Zeigt FPS und Temperaturen im Spiel und stellt die Grafikkarte ein."),

    app!("VideoLAN.VLC", "VLC", "media", "Plays any video or audio file.", "Spielt jede Video- und Audiodatei ab."),
    app!("Spotify.Spotify", "Spotify", "media", "Music streaming.", "Musik-Streaming."),
    app!("OBSProject.OBSStudio", "OBS Studio", "media", "Records and streams the screen.", "Nimmt den Bildschirm auf und streamt ihn."),
    app!("HandBrake.HandBrake", "HandBrake", "media", "Converts and shrinks videos.", "Wandelt Videos um und macht sie kleiner."),
    app!("Audacity.Audacity", "Audacity", "media", "Records and edits audio.", "Nimmt Audio auf und schneidet es."),
    app!("DuongDieuPhap.ImageGlass", "ImageGlass", "media", "A fast image viewer.", "Ein schneller Bildbetrachter."),
    app!("ShareX.ShareX", "ShareX", "media", "Screenshots and screen recordings, with editing.", "Screenshots und Bildschirmaufnahmen, mit Bearbeitung."),

    app!("7zip.7zip", "7-Zip", "tools", "Opens and makes zip, rar and 7z archives.", "Öffnet und erstellt Zip-, Rar- und 7z-Archive."),
    app!("voidtools.Everything", "Everything", "tools", "Finds any file on the PC instantly.", "Findet jede Datei auf dem PC sofort."),
    app!("Microsoft.PowerToys", "PowerToys", "tools", "Microsoft's extra tools for Windows.", "Zusätzliche Werkzeuge von Microsoft für Windows."),
    app!("Notepad++.Notepad++", "Notepad++", "tools", "A text editor that does much more than Notepad.", "Ein Texteditor, der viel mehr kann als der Editor."),
    app!("AntibodySoftware.WizTree", "WizTree", "tools", "Shows what fills a drive, in seconds.", "Zeigt in Sekunden, was ein Laufwerk füllt."),
    app!("qBittorrent.qBittorrent", "qBittorrent", "tools", "A torrent client without ads.", "Ein Torrent-Programm ohne Werbung."),
    app!("Microsoft.WindowsTerminal", "Windows Terminal", "tools", "Microsoft's modern command line.", "Die moderne Befehlszeile von Microsoft."),

    app!("TheDocumentFoundation.LibreOffice", "LibreOffice", "office", "A free office suite: documents, spreadsheets, presentations.", "Ein kostenloses Office-Paket: Texte, Tabellen, Präsentationen."),
    app!("SumatraPDF.SumatraPDF", "SumatraPDF", "office", "A small, fast PDF reader.", "Ein kleiner, schneller PDF-Leser."),
    app!("Obsidian.Obsidian", "Obsidian", "office", "Notes, kept as files on your PC.", "Notizen, als Dateien auf Ihrem PC."),

    app!("KeePassXCTeam.KeePassXC", "KeePassXC", "security", "A password manager that keeps everything on your PC.", "Ein Passwort-Manager, der alles auf Ihrem PC behält."),
    app!("Bitwarden.Bitwarden", "Bitwarden", "security", "A password manager, synced across devices.", "Ein Passwort-Manager, über Geräte hinweg abgeglichen."),
    app!("Malwarebytes.Malwarebytes", "Malwarebytes", "security", "A second opinion beside Windows Security.", "Eine zweite Meinung neben der Windows-Sicherheit."),

    app!("CPUID.CPU-Z", "CPU-Z", "hardware", "Shows the processor, memory and mainboard in detail.", "Zeigt Prozessor, Arbeitsspeicher und Mainboard im Detail."),
    app!("TechPowerUp.GPU-Z", "GPU-Z", "hardware", "Shows the graphics card in detail.", "Zeigt die Grafikkarte im Detail."),
    app!("CrystalDewWorld.CrystalDiskInfo", "CrystalDiskInfo", "hardware", "Shows how healthy your drives are.", "Zeigt, wie gesund Ihre Laufwerke sind."),

    app!("Microsoft.VisualStudioCode", "Visual Studio Code", "developer", "Microsoft's code editor.", "Der Code-Editor von Microsoft."),
    app!("Git.Git", "Git", "developer", "Version control for code.", "Versionsverwaltung für Code."),
    app!("OpenJS.NodeJS.LTS", "Node.js (LTS)", "developer", "JavaScript outside the browser.", "JavaScript außerhalb des Browsers."),
    app!("Python.Python.3.13", "Python 3.13", "developer", "The Python programming language.", "Die Programmiersprache Python."),
    app!("WinSCP.WinSCP", "WinSCP", "developer", "Copies files to and from servers.", "Kopiert Dateien von und zu Servern."),
    app!("PuTTY.PuTTY", "PuTTY", "developer", "SSH and terminal connections to servers.", "SSH- und Terminal-Verbindungen zu Servern."),
];

const MAX_RESULTS: usize = 30;

#[derive(Default)]
pub struct State {
    /// The suggestions, with what a search found before them.
    rows: Vec<Row>,
    /// Those of the chosen category.
    shown: Vec<usize>,
    category: Option<&'static str>,
    installed: NameSet,
    loaded: bool,
    query: String,
    searching: bool,
    run: Option<Run>,
    error: Option<Words>,
    notice: Option<Words>,
}

struct Row {
    id: String,
    name: String,
    /// `None` for one that a search found.
    suggestion: Option<&'static Suggestion>,
    icon: Option<Image>,
    is_installed: bool,
    selected: bool,
    progress: Progress,
}

impl Row {
    fn can_select(&self) -> bool {
        !self.is_installed && self.progress.can_start()
    }

    fn is_picked(&self) -> bool {
        self.selected && self.can_select()
    }

    fn description(&self) -> Option<&'static str> {
        self.suggestion.map(|s| match localization::language() {
            Language::English => s.english,
            Language::German => s.german,
        })
    }
}

struct Run {
    task: Task,
    stop: Cancel,
    position: usize,
}

impl State {
    /// What is known to be installed cannot be ticked.
    fn mark(&mut self, installed: NameSet) {
        for row in &mut self.rows {
            row.is_installed = installed.contains(&row.id);
            row.selected &= !row.is_installed;
        }
        self.installed = installed;
    }

    fn show(&mut self, category: Option<&'static str>) {
        self.category = category;
        let fits = |r: &Row| category.is_none() || r.suggestion.map(|s| s.category) == category;
        self.shown = (0..self.rows.len()).filter(|&i| fits(&self.rows[i])).collect();
    }

    fn find(&mut self, id: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id.eq_ignore_ascii_case(id))
    }
}

pub fn opened(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.app_install;
    if std::mem::replace(&mut state.loaded, true) {
        return;
    }
    if state.rows.is_empty() {
        let row = |s: &'static Suggestion| Row {
            id: s.id.into(),
            name: s.name.into(),
            suggestion: Some(s),
            icon: None,
            is_installed: false,
            selected: false,
            progress: Progress::Waiting,
        };
        state.rows = SUGGESTIONS.iter().map(row).collect();
        state.show(None);
        cx.spawn(logos, |app, _, mut logos| {
            for row in &mut app.pages.app_install.rows {
                row.icon = logos.remove(row.id.as_str());
            }
        });
    }
    let task = app.begin(cx, t("install.activity.reading"), Begin::reading(Tab::Apps));
    cx.spawn(
        move || machine.installed_ids(),
        move |app, cx, installed| {
            app.end(cx, task);
            let state = &mut app.pages.app_install;
            match installed {
                Ok(installed) => state.mark(installed),
                Err(e) => {
                    // Asked again the next time somebody comes here.
                    state.loaded = false;
                    state.error = Some(Box::new(move || tf!("appupdates.checkfailed", &e.message)));
                }
            }
        },
    );
}

fn logos() -> HashMap<&'static str, Image> {
    let _com = ComGuard::mta();
    SUGGESTIONS.iter().filter_map(|s| Some((s.id, Image::decode(s.logo, 64)?))).collect()
}

// -------------------------------------------------------------------- search

fn search(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.app_install;
    let query = state.query.trim().to_string();
    if state.searching || query.chars().count() < 2 {
        return;
    }
    (state.searching, state.error, state.notice) = (true, None, None);
    let task = app.begin(cx, tf!("install.activity.searching", &query), Begin::reading(Tab::Apps));
    let asked = query.clone();
    cx.spawn(
        move || machine.search(&asked),
        move |app, cx, found| {
            app.end(cx, task);
            app.pages.app_install.searching = false;
            show_found(&mut app.pages.app_install, found, query);
        },
    );
}

/// On top, in winget's own order. A program that is there already keeps its row.
fn show_found(state: &mut State, found: Result<Vec<(String, String)>>, query: String) {
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            state.error = Some(Box::new(move || tf!("install.search.failed", &e.message)));
            return;
        }
    };
    if found.is_empty() {
        state.notice = Some(Box::new(move || tf!("install.search.none", &query)));
    }
    // What an earlier search left, unless somebody has picked it.
    state.rows.retain(|r| r.suggestion.is_some() || r.selected || r.progress != Progress::Waiting);
    for (name, id) in found.into_iter().take(MAX_RESULTS).rev() {
        let known = state.rows.iter().position(|r| r.id.eq_ignore_ascii_case(&id));
        let row = known.map(|at| state.rows.remove(at)).unwrap_or_else(|| Row {
            is_installed: state.installed.contains(&id),
            id,
            name,
            suggestion: None,
            icon: None,
            selected: false,
            progress: Progress::Waiting,
        });
        state.rows.insert(0, row);
    }
    state.show(None);
}

// ------------------------------------------------------------------- install

enum Told {
    /// Finding out whether the program of this number has an installer for every user.
    Asking(usize),
    Step(Step),
    Verifying,
}

fn install(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.app_install;
    let queue: Vec<_> = state.rows.iter().filter(|r| r.is_picked()).map(|r| (r.id.clone(), r.name.clone())).collect();
    if queue.is_empty() || state.run.is_some() {
        return;
    }
    (state.error, state.notice) = (None, None);
    let total = queue.len();
    let caption = if total == 1 { t("install.activity.one").into() } else { tf!("install.activity.many", total) };
    let task = app.begin(cx, caption, Begin::reading(Tab::Apps));
    let stop = Cancel::new();
    app.pages.app_install.run = Some(Run { task, stop: stop.clone(), position: 0 });

    let names: Vec<_> = queue.iter().map(|(_, name)| name.clone()).collect();
    cx.spawn_progress(
        move |told| {
            // For every user wherever the program offers that, which is where winget finds it
            // again for every update.
            let mut wanted = Vec::with_capacity(queue.len());
            for (i, (id, _)) in queue.iter().enumerate() {
                if stop.is_cancelled() {
                    return (vec![], None);
                }
                told.send(Told::Asking(i));
                wanted.push(Wanted { id: id.clone(), for_everyone: machine.for_everyone(id).unwrap_or(false) });
            }
            let step = |step| told.send(Told::Step(step));
            let mut progress = programs::run(&*machine, &wanted, INSTALL_PREFIX, &stop, &step);

            told.send(Told::Verifying);
            let installed = machine.installed_ids().ok();
            for (progress, (id, name)) in progress.iter_mut().zip(&queue) {
                // Some installers say they are done and have installed nothing.
                if *progress == Progress::Done && installed.as_ref().is_some_and(|i| !i.contains(id)) {
                    *progress = Progress::Failed(Failure::NotSeen);
                }
                if *progress != Progress::Waiting {
                    let error = progress.failure().map(Failure::words);
                    machine.record(&Entry { id, name, version: "", error, origin: INSTALL_ORIGIN });
                }
            }
            (queue.into_iter().map(|(id, _)| id).zip(progress).collect::<Vec<_>>(), installed)
        },
        move |app, _, told| tell(app, told, &names),
        move |app, cx, (ended, installed)| {
            app.end(cx, task);
            let state = &mut app.pages.app_install;
            state.run = None;
            let done = ended.iter().filter(|(_, p)| p.is_done()).count();
            let failed = ended.iter().filter(|(_, p)| p.failure().is_some()).count();
            for (id, progress) in ended {
                if let Some(row) = state.find(&id) {
                    // What failed stays ticked, to try again.
                    row.selected = !progress.is_done();
                    row.progress = progress;
                }
            }
            if let Some(installed) = installed {
                state.mark(installed);
            }
            if done + failed > 0 {
                state.notice = Some(Box::new(move || match failed {
                    0 => tf!("install.done", done),
                    _ => tf!("install.done.some", done, failed),
                }));
                programs::changed(app, cx);
            }
        },
    );
}

/// Finding out how is the first half of the bar, installing the second.
fn tell(app: &mut App, told: Told, names: &[String]) {
    let state = &mut app.pages.app_install;
    let total = names.len();
    let Some(run) = &mut state.run else { return };
    let task = run.task;
    match told {
        Told::Asking(i) => app.report_progress(task, i, 2 * total, Some(tf!("install.step.how", &names[i]))),
        Told::Step(Step::Asking(_)) => {}
        Told::Step(Step::Started(id)) => {
            run.position += 1;
            let position = run.position;
            let Some(row) = state.find(&id) else { return };
            row.progress = Progress::Working;
            let words = tf!("install.progress", position, total, &row.name);
            app.report_progress(task, total + position - 1, 2 * total, Some(words));
        }
        Told::Step(Step::Finished(id, progress, _)) => {
            if let Some(row) = state.find(&id) {
                row.progress = progress;
            }
        }
        Told::Verifying => app.step(task, t("install.step.verify")),
    }
}

// ------------------------------------------------------------------ the view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.app_install;
    let picked = state.rows.iter().filter(|r| r.is_picked()).count();
    let query = input("install-search", &state.query, t("install.search.hint"), |app, _, text| {
        app.pages.app_install.query = text;
    });
    let query = field().gap(10.0).child(icon(icons::SEARCH, 14.0).color(FAINT)).child(query.on_submit(search).grow());
    let act = match &state.run {
        Some(run) => danger(t("appupdates.stop")).enabled(!run.stop.is_cancelled()).on_click(|app, _| {
            if let Some(run) = &app.pages.app_install.run {
                run.stop.cancel();
            }
        }),
        None => accent(tf!("install.selected", picked)).enabled(picked > 0).on_click(install),
    };
    let look = button(t("install.search")).enabled(!state.searching).on_click(search);
    let tab = |(category, key): (Option<&'static str>, &'static str)| {
        mode_tab(t(key), state.category == category).on_click(move |app, _| app.pages.app_install.show(category))
    };
    let tabs = [(None, "install.cat.all")].into_iter().chain(CATEGORIES.map(|(category, key)| (Some(category), key)));
    let rows = list(
        "app-install",
        state.shown.len(),
        66.0,
        |i| hash(&state.rows[state.shown[i]].id),
        |i| app_row(&state.rows[state.shown[i]]),
    );
    col()
        .gap(10.0)
        .pad_ltrb(4.0, 0.0, 4.0, 4.0)
        .with(state.error.as_ref(), |words| programs::note(Tone::Bad, words()))
        .with(state.notice.as_ref(), |words| programs::note(Tone::Info, words()))
        .child(row().gap(8.0).child(query.grow()).child(look).child(act))
        .child(faint(t("install.how")).wrapped())
        .child(wrap().gap(4.0).each(tabs.map(tab)))
        .child(card().pad_xy(16.0, 10.0).grow().child(rows.grow()))
}

fn app_row(item: &Row) -> El<'_> {
    let id = item.id.clone();
    let tick = check_of(col(), item.is_picked()).label(item.name.as_str()).enabled(item.can_select()).on_click(
        move |app, _| {
            if let Some(row) = app.pages.app_install.find(&id) {
                row.selected = !row.selected;
            }
        },
    );
    let category = item
        .suggestion
        .map_or("install.cat.search", |s| CATEGORIES.iter().find(|(c, _)| *c == s.category).map_or("", |(_, key)| key));
    let words = col()
        .gap(1.0)
        .child(row().gap(8.0).child(text(item.name.as_str()).semibold()).child(faint(t(category))))
        .with(item.description(), |words| muted(words).size(FONT_DETAIL).wrapped())
        .child(faint(item.id.as_str()))
        .with(item.progress.failure(), |f| programs::problem(f.words()));
    let how = match &item.progress {
        Progress::Waiting if item.is_installed => Some((t("install.state.done"), SUCCESS)),
        Progress::Waiting => None,
        Progress::Working => Some((t("install.state.installing"), MUTED)),
        Progress::Done | Progress::NeedsRestart => Some((t("install.state.done"), SUCCESS)),
        Progress::Failed(_) => Some((t("appupdates.state.failed"), DANGER_TEXT)),
    };
    row()
        .gap(12.0)
        .pad_xy(0.0, 5.0)
        .child(tick)
        .child(programs::tile(item.icon.as_ref(), &item.name, 30.0, 28.0))
        .child(words.grow())
        .child(
            row()
                .gap(8.0)
                .min_w(120.0)
                .justify(Align::End)
                .when(item.progress == Progress::Working, || ring(16.0))
                .with(how, |(words, color)| programs::state_text(words, color)),
        )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use nostos_apps::apps::winget_batch;

    use super::super::programs::fake::{Fake, Made, failed};
    use super::*;

    fn a_pc() -> Made {
        Made {
            installed: vec!["Valve.Steam"],
            installs: vec!["Mozilla.Firefox", "Discord.Discord", "7zip.7zip"],
            everyone: vec!["Mozilla.Firefox", "7zip.7zip"],
            search: vec![("Blender", "BlenderFoundation.Blender"), ("VLC media player", "VideoLAN.VLC")],
            ..Default::default()
        }
    }

    fn loaded(made: Made) -> (App, Cx, Fake) {
        let (mut app, mut cx, fake) = App::on_machine(made);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        (app, cx, fake)
    }

    fn pick(app: &mut App, ids: &[&str]) {
        for id in ids {
            app.pages.app_install.find(id).unwrap().selected = true;
        }
    }

    fn row<'a>(app: &'a App, id: &str) -> &'a Row {
        app.pages.app_install.rows.iter().find(|r| r.id == id).unwrap()
    }

    fn shown(app: &App) -> Vec<&str> {
        let state = &app.pages.app_install;
        state.shown.iter().map(|&i| state.rows[i].id.as_str()).collect()
    }

    fn notice(app: &App) -> String {
        app.pages.app_install.notice.as_ref().map(|n| n()).unwrap_or_default()
    }

    #[test]
    fn every_suggestion_is_a_winget_id_once_with_a_category_words_and_a_logo() {
        let mut seen = HashSet::new();
        for s in &SUGGESTIONS {
            assert!(winget_batch::is_package_id(s.id) && seen.insert(s.id.to_lowercase()), "{}", s.id);
            assert!(CATEGORIES.iter().any(|(c, _)| *c == s.category), "{}", s.category);
            assert!(!s.english.is_empty() && !s.german.is_empty(), "{}", s.id);
        }
        assert_eq!(logos().len(), SUGGESTIONS.len());
        let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/apps")).unwrap();
        assert_eq!(files.count(), SUGGESTIONS.len(), "no logo is left over");
    }

    #[test]
    fn what_is_installed_is_marked_and_cannot_be_ticked() {
        let (mut app, _, _) = loaded(a_pc());
        pick(&mut app, &["Valve.Steam"]);
        let steam = row(&app, "Valve.Steam");
        assert!(steam.is_installed && !steam.is_picked());
        assert!(row(&app, "Mozilla.Firefox").can_select() && row(&app, "Mozilla.Firefox").icon.is_some());
    }

    #[test]
    fn each_goes_the_way_winget_can_update_it_later_and_into_history() {
        for (elevated, calls) in [
            (false, ["apart install:Mozilla.Firefox", "install:Discord.Discord"]),
            (true, ["apart install:Discord.Discord", "install:Mozilla.Firefox"]),
        ] {
            let (mut app, mut cx, fake) = loaded(Made { elevated, ..a_pc() });
            pick(&mut app, &["Mozilla.Firefox", "Discord.Discord"]);
            install(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(fake.calls(), calls);
            assert_eq!(notice(&app), "Done: 2 installed.");
            assert!(row(&app, "Mozilla.Firefox").is_installed && !row(&app, "Mozilla.Firefox").is_picked());
            let recorded = ["app-install Mozilla.Firefox Firefox ", "app-install Discord.Discord Discord "];
            assert_eq!(fake.made().recorded, recorded);
        }
    }

    #[test]
    fn what_did_not_arrive_says_why_and_stays_ticked() {
        let made = Made { results: HashMap::from([("7zip.7zip", failed("7zip.7zip", "busy"))]), ..a_pc() };
        let (mut app, mut cx, fake) = loaded(made);
        fake.made().installs = vec!["Mozilla.Firefox"];
        pick(&mut app, &["Mozilla.Firefox", "Discord.Discord", "7zip.7zip"]);
        install(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(notice(&app), "1 installed, 2 failed. The reason is under each one that failed.");
        for (id, why) in [("Discord.Discord", Failure::NotSeen), ("7zip.7zip", Failure::Busy)] {
            assert_eq!(row(&app, id).progress.failure(), Some(&why));
            assert!(row(&app, id).is_picked(), "{id}");
        }
    }

    #[test]
    fn stopped_before_the_first_installer_nothing_runs_and_nothing_is_claimed() {
        let (mut app, mut cx, fake) = loaded(a_pc());
        pick(&mut app, &["Discord.Discord"]);
        // The first question to winget waits until the button has been pressed.
        let made = fake.made();
        install(&mut app, &mut cx);
        app.pages.app_install.run.as_ref().unwrap().stop.cancel();
        drop(made);
        cx.settle(&mut app);
        assert!(fake.calls().is_empty() && notice(&app).is_empty());
        assert!(app.pages.app_install.run.is_none());
    }

    #[test]
    fn a_search_brings_its_results_to_the_top_and_keeps_rows_that_are_there() {
        let (mut app, mut cx, fake) = loaded(a_pc());
        app.pages.app_install.show(Some("browsers"));
        assert!(shown(&app).iter().all(|id| row(&app, id).suggestion.unwrap().category == "browsers"));
        for query in [" b ", "blender "] {
            app.pages.app_install.query = query.into();
            search(&mut app, &mut cx);
            search(&mut app, &mut cx);
            cx.settle(&mut app);
        }
        assert_eq!(fake.calls(), ["search blender"], "two letters at least, and one search at a time");
        assert_eq!(shown(&app)[..2], ["BlenderFoundation.Blender", "VideoLAN.VLC"]);
        assert_eq!(app.pages.app_install.category, None);
        assert_eq!(app.pages.app_install.rows.len(), SUGGESTIONS.len() + 1);
        assert_eq!(row(&app, "VideoLAN.VLC").suggestion.unwrap().category, "media");

        // The next search drops what the last one found, but not what was picked from it.
        for picked in [true, false] {
            app.pages.app_install.find("BlenderFoundation.Blender").unwrap().selected = picked;
            fake.made().search.clear();
            search(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(shown(&app).contains(&"BlenderFoundation.Blender"), picked);
        }
        assert_eq!(notice(&app), "winget has nothing for “blender”.");
    }
}
