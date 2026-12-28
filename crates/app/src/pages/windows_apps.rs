//! Microsoft's own apps, grouped by what removing them costs: each can go, for this account only,
//! and come back from the Store in one click.

use std::collections::HashMap;

use Group::{Choice, Safe, Useful, Xbox};
use nostos_apps::apps::windows_apps::NameSet;
use nostos_apps::apps::winget;
use nostos_core::journal::app_update_journal::{REMOVED_ORIGIN, RESTORED_ORIGIN};
use nostos_core::localization::{self, Language};

use super::programs::{self, Entry, Failure, Words};
use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// Windows' own small tools, worth having back.
    Useful,
    /// Promotions, trials, discontinued apps: nothing in Windows needs them.
    Safe,
    Choice,
    /// Needed by Game Pass, and by the games that sign in with Xbox.
    Xbox,
}

impl Group {
    const ALL: [Self; 4] = [Useful, Safe, Choice, Xbox];

    /// The keys of its heading and of the line below.
    fn keys(self) -> [&'static str; 2] {
        match self {
            Useful => ["winapps.group.useful", "winapps.group.useful.note"],
            Safe => ["winapps.group.safe", "winapps.group.safe.note"],
            Choice => ["winapps.group.choice", "winapps.group.choice.note"],
            Xbox => ["winapps.group.xbox", "winapps.group.xbox.note"],
        }
    }

    /// Only where nobody misses them all at once.
    fn offers_remove_all(self) -> bool {
        matches!(self, Safe | Choice)
    }
}

struct Known {
    package: &'static str,
    name: &'static str,
    group: Group,
    /// The Store's id for it, which its picture is looked up by.
    store: &'static str,
    /// Whether the Store still installs it.
    in_store: bool,
    english: &'static str,
    german: &'static str,
}

const fn known(
    package: &'static str,
    name: &'static str,
    group: Group,
    store: &'static str,
    english: &'static str,
    german: &'static str,
) -> Known {
    Known { package, name, group, store, in_store: true, english, german }
}

const fn gone(
    package: &'static str,
    name: &'static str,
    group: Group,
    store: &'static str,
    english: &'static str,
    german: &'static str,
) -> Known {
    Known { in_store: false, ..known(package, name, group, store, english, german) }
}

/// A fixed list rather than everything Microsoft signed, because the list is the judgement. What
/// is not on it is not offered, so nothing here can take away part of Windows itself.
#[rustfmt::skip]
const KNOWN: &[Known] = &[
    known("Microsoft.WindowsCalculator", "Calculator", Useful, "9WZDNCRFHVN5", "Windows' calculator.", "Der Rechner von Windows."),
    known("Microsoft.Windows.Photos", "Photos", Useful, "9WZDNCRFJBH4", "Opens pictures when you double-click them.", "Öffnet Bilder per Doppelklick."),
    known("Microsoft.ScreenSketch", "Snipping Tool", Useful, "9MZ95KL8MR0L", "Screenshots with Win+Shift+S.", "Screenshots mit Win+Umschalt+S."),
    known("Microsoft.WindowsTerminal", "Terminal", Useful, "9N0DX20HK701", "The modern command line.", "Die moderne Befehlszeile."),
    known("Microsoft.WindowsNotepad", "Notepad", Useful, "9MSMLRH6LZF3", "Plain text files.", "Einfache Textdateien."),
    known("Microsoft.Paint", "Paint", Useful, "9PCFS5B6T72H", "Simple drawing and image editing.", "Einfaches Zeichnen und Bildbearbeitung."),
    known("Microsoft.WindowsCamera", "Camera", Useful, "9WZDNCRFJBBG", "Photos and video from your webcam.", "Fotos und Videos mit der Webcam."),
    known("Microsoft.WindowsAlarms", "Clock", Useful, "9WZDNCRFJ3PR", "Alarms, timers and a stopwatch.", "Wecker, Timer und Stoppuhr."),
    known("Microsoft.ZuneMusic", "Media Player", Useful, "9WZDNCRFJ3PT", "Plays music and videos.", "Spielt Musik und Videos ab."),
    known("Microsoft.WindowsSoundRecorder", "Sound Recorder", Useful, "9WZDNCRFHWKN", "Records audio from the microphone.", "Nimmt Audio vom Mikrofon auf."),
    known("Microsoft.MicrosoftStickyNotes", "Sticky Notes", Useful, "9NBLGGH4QGHW", "Quick notes on the desktop.", "Schnelle Notizen auf dem Desktop."),

    known("Clipchamp.Clipchamp", "Clipchamp", Safe, "9P1J8S7CCWWT", "Microsoft's video editor, mostly an online service.", "Der Videoeditor von Microsoft, vor allem ein Online-Dienst."),
    known("Microsoft.BingNews", "News", Safe, "9WZDNCRFHVFW", "Microsoft's news feed.", "Der Nachrichten-Feed von Microsoft."),
    known("Microsoft.BingWeather", "Weather", Safe, "9WZDNCRFJ3Q2", "Weather forecasts, also in the browser.", "Wettervorhersage, auch im Browser."),
    gone("Microsoft.Getstarted", "Tips", Safe, "9WZDNCRDTBJJ", "Tips about Windows.", "Tipps zu Windows."),
    known("Microsoft.GetHelp", "Get Help", Safe, "9PKDZBMV1H3T", "Microsoft's support chat.", "Der Support-Chat von Microsoft."),
    gone("Microsoft.MicrosoftSolitaireCollection", "Solitaire", Safe, "9WZDNCRFHWD2", "Card games, with ads.", "Kartenspiele, mit Werbung."),
    known("Microsoft.WindowsFeedbackHub", "Feedback Hub", Safe, "9NBLGGH4R32N", "Sends feedback to Microsoft.", "Schickt Rückmeldungen an Microsoft."),
    gone("Microsoft.WindowsMaps", "Maps", Safe, "9WZDNCRDTBVB", "Offline maps, which Microsoft has discontinued.", "Offline-Karten, die Microsoft eingestellt hat."),
    known("Microsoft.PowerAutomateDesktop", "Power Automate", Safe, "9NFTCH6J7FHV", "Automates tasks; for businesses mostly.", "Automatisiert Abläufe, vor allem für Firmen."),
    known("MicrosoftCorporationII.MicrosoftFamily", "Family Safety", Safe, "9PDJDJS743XF", "Parental controls, also on the web.", "Kinderschutz, auch im Web."),
    known("Microsoft.Windows.DevHome", "Dev Home", Safe, "9N8MHTPHNGVV", "A dashboard for developers, which Microsoft has discontinued.", "Ein Dashboard für Entwickler, das Microsoft eingestellt hat."),
    known("Microsoft.ZuneVideo", "Movies & TV", Safe, "9WZDNCRFJ3P2", "Microsoft's film store; Media Player plays videos too.", "Microsofts Film-Shop; Media Player spielt Videos ebenfalls ab."),
    known("Microsoft.MicrosoftOfficeHub", "Microsoft 365 app", Safe, "9WZDNCRD29V9", "Advertises Microsoft 365. Office itself is not touched.", "Wirbt für Microsoft 365. Office selbst bleibt unberührt."),
    known("Microsoft.BingSearch", "Bing Search", Safe, "9NZBF4GT040C", "Bing results in the Start menu search.", "Bing-Ergebnisse in der Startmenü-Suche."),
    gone("Microsoft.549981C3F5F10", "Cortana", Safe, "9NFFX4SZZ23L", "Microsoft's old assistant, which it has discontinued.", "Microsofts alter Assistent, den es eingestellt hat."),
    gone("Microsoft.People", "People", Safe, "9NBLGGH10PG8", "An address book few use.", "Ein Adressbuch, das kaum jemand nutzt."),

    known("Microsoft.Copilot", "Copilot", Choice, "9NHT9RB2F4HD", "Microsoft's AI assistant.", "Microsofts KI-Assistent."),
    known("Microsoft.OutlookForWindows", "Outlook (new)", Choice, "9NRX63209R7B", "Microsoft's new mail app. Classic Outlook is not touched.", "Die neue Mail-App von Microsoft. Das klassische Outlook bleibt unberührt."),
    known("MSTeams", "Microsoft Teams", Choice, "XP8BT8DW290MPQ", "Chat and meetings, for work or personal use.", "Chat und Besprechungen, beruflich oder privat."),
    known("Microsoft.YourPhone", "Phone Link", Choice, "9NMPJ99VJBWV", "Your phone's messages and photos on the PC.", "Nachrichten und Fotos vom Handy auf dem PC."),
    known("Microsoft.Todos", "To Do", Choice, "9NBLGGH5R558", "Lists and reminders.", "Listen und Erinnerungen."),
    known("MicrosoftCorporationII.QuickAssist", "Quick Assist", Choice, "9P7BP5VNWKX5", "Lets someone help you remotely. Scammers use it too.", "Lässt jemanden aus der Ferne helfen. Auch Betrüger nutzen es."),

    known("Microsoft.GamingApp", "Xbox", Xbox, "9MV0B5HZVK9Z", "Game Pass, and installing Xbox PC games.", "Game Pass und das Installieren von Xbox-PC-Spielen."),
    known("Microsoft.XboxGamingOverlay", "Game Bar", Xbox, "9NZKPSTSNW4P", "Win+G: recording, FPS, Xbox chat.", "Win+G: Aufnahme, FPS, Xbox-Chat."),
    known("Microsoft.XboxIdentityProvider", "Xbox sign-in", Xbox, "9WZDNCRD1HKW", "The Xbox sign-in many PC games use, Minecraft and Forza among them.", "Die Xbox-Anmeldung, die viele PC-Spiele nutzen, darunter Minecraft und Forza."),
];

impl Known {
    fn description(&self) -> &'static str {
        match localization::language() {
            Language::English => self.english,
            Language::German => self.german,
        }
    }
}

#[derive(Default)]
pub struct State {
    /// `None` until they have been looked up the first time.
    installed: Option<NameSet>,
    /// By package.
    icons: HashMap<&'static str, Image>,
    icons_wanted: bool,
    failures: HashMap<&'static str, Failure>,
    running: bool,
    working: Option<&'static str>,
    notice: Option<Words>,
    reads: u64,
}

impl State {
    fn has(&self, app: &Known) -> bool {
        self.installed.as_ref().is_some_and(|names| names.contains(app.package))
    }

    /// Those that could be removed, or brought back, right now.
    fn open_to(&self, remove: bool, group: Option<Group>) -> Vec<&'static Known> {
        let fits = |app: &&Known| {
            group.is_none_or(|g| g == app.group)
                && self.working != Some(app.package)
                && if remove { self.has(app) } else { !self.has(app) && app.in_store }
        };
        KNOWN.iter().filter(fits).collect()
    }
}

/// Every time, because the Store and Settings change this too.
pub fn opened(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.windows_apps;
    state.reads += 1;
    let read = state.reads;
    cx.spawn(
        move || machine.windows_apps(),
        move |app, cx, installed| {
            // A change made meanwhile has read them again since.
            if app.pages.windows_apps.reads == read {
                loaded(app, cx, installed);
            }
        },
    );
}

fn loaded(app: &mut App, cx: &mut Cx, installed: NameSet) {
    let machine = programs::machine(app);
    let state = &mut app.pages.windows_apps;
    state.reads += 1;
    state.installed = Some(installed);
    if std::mem::replace(&mut state.icons_wanted, true) {
        return;
    }
    // The picture inside the installed package, and the Store's for the others.
    let (here, mut missing): (Vec<_>, Vec<_>) = KNOWN.iter().partition(|app| state.has(app));
    cx.spawn_progress(
        move |found| {
            for app in here {
                match machine.logo(app.package) {
                    Some(icon) => found.send((app.package, icon)),
                    None => missing.push(app),
                }
            }
            let ids: Vec<_> = missing.iter().map(|app| app.store.to_string()).collect();
            let logos = machine.store_logos(&ids);
            for app in missing {
                if let Some(icon) = logos.get(app.store) {
                    found.send((app.package, icon.clone()));
                }
            }
        },
        |app, _, (package, icon)| {
            app.pages.windows_apps.icons.insert(package, icon);
        },
        |_, _, ()| {},
    );
}

/// One after the other: Windows and the Store each do only one at a time anyway.
fn run(app: &mut App, cx: &mut Cx, queue: Vec<&'static Known>, remove: bool) {
    let machine = programs::machine(app);
    let state = &mut app.pages.windows_apps;
    if queue.is_empty() || state.running {
        return;
    }
    state.running = true;
    state.notice = None;
    let total = queue.len();
    let caption = if remove { "winapps.activity.remove" } else { "winapps.activity.restore" };
    let task = app.begin(cx, tf!(caption, total), Begin::reading(Tab::Apps));
    cx.spawn_progress(
        move |told| {
            let mut failed = 0;
            for (i, app) in queue.into_iter().enumerate() {
                told.send((i, app, None));
                let failure = if remove {
                    machine.remove_windows_app(app.package).map(Failure::Said)
                } else {
                    match machine.update(&format!("{}{}", winget::STORE_PREFIX, app.store)) {
                        Ok(r) if r.succeeded() => None,
                        Ok(r) => Some(Failure::of(r.message.as_deref(), r.exit_code)),
                        Err(e) => Some(Failure::Said(e.to_string())),
                    }
                };
                failed += usize::from(failure.is_some());
                machine.record(&Entry {
                    id: app.package,
                    name: app.name,
                    version: "",
                    error: failure.as_ref().map(Failure::words),
                    origin: if remove { REMOVED_ORIGIN } else { RESTORED_ORIGIN },
                });
                told.send((i, app, Some((failure, machine.windows_apps()))));
            }
            failed
        },
        move |app, _, (i, known, ended)| {
            let state = &mut app.pages.windows_apps;
            state.reads += 1;
            state.failures.remove(known.package);
            let Some((failure, installed)) = ended else {
                state.working = Some(known.package);
                let step = if remove { "winapps.step.remove" } else { "winapps.step.restore" };
                app.report_progress(task, i, total, Some(tf!(step, i + 1, total, known.name)));
                return;
            };
            state.working = None;
            state.installed = Some(installed);
            state.failures.extend(failure.map(|f| (known.package, f)));
        },
        move |app, cx, failed| {
            let state = &mut app.pages.windows_apps;
            state.running = false;
            state.notice = Some(Box::new(move || match (failed, remove) {
                (0, true) => tf!("winapps.done.removed", total),
                (0, false) => tf!("winapps.done.restored", total),
                _ => tf!("winapps.done.some", total - failed, failed),
            }));
            app.end(cx, task);
            programs::changed(app, cx);
        },
    );
}

// --------------------------------------------------------------------- the view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.windows_apps;
    let page = col().gap(10.0).pad_ltrb(4.0, 0.0, 4.0, 4.0);
    if state.installed.is_none() {
        return page.child(blurb());
    }
    let here = KNOWN.iter().filter(|app| state.has(app)).count();
    let away = state.open_to(false, None).len();
    let summary = text(tf!("winapps.summary", here, KNOWN.len(), KNOWN.len() - here)).semibold().wrapped();
    let all = || run_button(state, accent(tf!("winapps.restoreeverything", away)), None, false);
    let head = col()
        .gap(8.0)
        .with(state.notice.as_ref(), |words| programs::note(Tone::Info, words()))
        .child(row().gap(16.0).child(summary.grow()).when(away > 0, all))
        .child(blurb());
    let groups = col().gap(18.0).pad_ltrb(0.0, 0.0, 10.0, 4.0).each(Group::ALL.map(|g| group(state, g)));
    page.child(head).child(scroll("windows-apps", groups).grow())
}

fn blurb<'a>() -> El<'a> {
    faint(t("winapps.blurb")).wrapped()
}

/// Everything in a group, or everything there is.
fn run_button<'a>(state: &State, button: El<'a>, group: Option<Group>, remove: bool) -> El<'a> {
    button.enabled(!state.running).on_click(move |app, cx| {
        let queue = app.pages.windows_apps.open_to(remove, group);
        run(app, cx, queue, remove);
    })
}

fn group(state: &State, group: Group) -> El<'_> {
    let [heading, note] = group.keys().map(t);
    let words = col().gap(2.0).child(text(heading).size(FONT_LEAD).semibold()).child(muted(note).wrapped());
    let removable = if group.offers_remove_all() { state.open_to(true, Some(group)).len() } else { 0 };
    let restorable = state.open_to(false, Some(group)).len();
    let remove = || run_button(state, danger(tf!("winapps.removeall", removable)), Some(group), true);
    let restore = || run_button(state, button(tf!("winapps.restoreall", restorable)), Some(group), false);
    let head = row()
        .gap(16.0)
        .pad_xy(6.0, 0.0)
        .child(words.grow())
        .child(row().gap(8.0).when(removable > 0, remove).when(restorable > 0, restore));
    let rows = KNOWN.iter().filter(move |app| app.group == group).map(|app| app_row(state, app));
    col().gap(8.0).child(head).child(col().gap(4.0).each(rows))
}

fn app_row<'a>(state: &'a State, app: &'static Known) -> El<'a> {
    let (here, working) = (state.has(app), state.working == Some(app.package));
    let words = col()
        .gap(1.0)
        .child(text(app.name).semibold())
        .child(muted(app.description()).size(FONT_DETAIL).wrapped())
        .with(state.failures.get(app.package), |f| programs::problem(f.words()));
    let status = match (working, here) {
        (true, _) => "winapps.working",
        (_, true) => "winapps.installed",
        _ => "winapps.removed",
    };
    let status = row()
        .gap(8.0)
        .when(working, || ring(16.0))
        .child(programs::state_text(t(status), if here { SUCCESS } else { MUTED }));
    let change = |button: El<'a>, remove| {
        let button = compact(button).label(format!("{}: {}", app.name, t(change_key(remove))));
        button.enabled(!state.running).on_click(move |a, cx| run(a, cx, vec![app], remove))
    };
    let end = row().min_w(130.0).justify(Align::End);
    let end = match here {
        _ if working => end,
        true => end.child(change(danger(t(change_key(true))), true)),
        false if app.in_store => end.child(change(button(t(change_key(false))), false)),
        false => end.child(faint(t("winapps.notinstore"))),
    };
    card().pad_xy(14.0, 9.0).key(app.package).child(
        row()
            .gap(12.0)
            .child(programs::tile(state.icons.get(app.package), app.name, 32.0, 28.0))
            .child(words.grow())
            .child(status)
            .child(end),
    )
}

fn change_key(remove: bool) -> &'static str {
    if remove { "winapps.remove" } else { "winapps.restore" }
}

#[cfg(test)]
mod tests {
    use super::super::programs::fake::{Fake, Made, failed};
    use super::*;

    const CALCULATOR: &str = "Microsoft.WindowsCalculator";

    fn with(windows_apps: &[&'static str], made: Made) -> (App, Cx, Fake) {
        let made = Made { windows_apps: windows_apps.to_vec(), ..made };
        let (mut app, mut cx, fake) = App::on_machine(made);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        fake.calls();
        (app, cx, fake)
    }

    fn known(package: &str) -> &'static Known {
        KNOWN.iter().find(|a| a.package == package).unwrap()
    }

    fn notice(app: &App) -> String {
        app.pages.windows_apps.notice.as_ref().unwrap()()
    }

    #[test]
    fn every_app_is_listed_once_and_described_in_both_languages() {
        let mut seen = std::collections::HashSet::new();
        for app in KNOWN {
            assert!(seen.insert(app.package) && seen.insert(app.store), "{} twice", app.package);
            assert!(app.english.ends_with('.') && app.german.ends_with('.'), "{}", app.package);
            assert!(app.package.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'), "{}", app.package);
            assert!(app.store.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()), "{}", app.store);
        }
        for app in KNOWN.iter().filter(|a| a.package.contains("Xbox") || a.package.contains("Gaming")) {
            assert!(app.group == Xbox && !app.group.offers_remove_all(), "games sign in through {}", app.package);
        }
    }

    #[test]
    fn what_is_here_can_go_and_what_is_not_can_come_back_if_the_store_has_it() {
        let (app, _, _) = with(&["microsoft.windowscalculator", "Microsoft.BingNews"], Made::default());
        let state = &app.pages.windows_apps;
        assert!(state.has(known(CALCULATOR)), "whatever the case");
        let names = |remove, group| state.open_to(remove, group).iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(true, None), ["Calculator", "News"]);
        assert_eq!(names(true, Some(Safe)), ["News"]);
        assert!(!names(false, None).contains(&"Solitaire"), "not in the Store any more");
        assert_eq!(names(false, Some(Xbox)), ["Xbox", "Game Bar", "Xbox sign-in"]);
    }

    #[test]
    fn pictures_come_from_the_package_or_the_store_and_only_once() {
        let made = Made { windows_apps: vec![CALCULATOR], ..Default::default() };
        let (mut app, mut cx, fake) = App::on_machine(made);
        for expected in [vec![format!("logo {CALCULATOR}"), format!("store logos {}", KNOWN.len() - 1)], vec![]] {
            opened(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(fake.calls(), expected);
        }
        assert!(app.pages.windows_apps.icons.contains_key(CALCULATOR));
    }

    #[test]
    fn removing_and_bringing_back_say_how_it_went_and_go_into_history() {
        let (mut app, mut cx, fake) = with(&[CALCULATOR, "Microsoft.BingNews", "Microsoft.GetHelp"], Made::default());
        let queue = app.pages.windows_apps.open_to(true, Some(Safe));
        run(&mut app, &mut cx, queue, true);
        assert!(app.pages.windows_apps.running);
        run(&mut app, &mut cx, vec![known(CALCULATOR)], true);
        cx.settle(&mut app);
        assert_eq!(fake.calls(), ["remove Microsoft.BingNews", "remove Microsoft.GetHelp"], "one run at a time");
        assert_eq!(notice(&app), "Done: 2 removed. Each can come back with Get it back.");
        assert!(!app.pages.windows_apps.has(known("Microsoft.BingNews")));
        assert_eq!(fake.made().recorded[0], "windows-app-removed Microsoft.BingNews News ");

        run(&mut app, &mut cx, vec![known("Microsoft.BingNews")], false);
        cx.settle(&mut app);
        assert_eq!(fake.calls(), ["store:9WZDNCRFHVFW"]);
        assert_eq!(fake.made().recorded[2], "windows-app-restored Microsoft.BingNews News ");
    }

    #[test]
    fn what_did_not_work_is_said_under_that_app_and_the_rest_goes_on() {
        let made = Made {
            stubborn: vec!["Microsoft.BingNews"],
            results: HashMap::from([("9WZDNCRFHVN5", failed("9WZDNCRFHVN5", "busy"))]),
            ..Default::default()
        };
        let (mut app, mut cx, fake) = with(&["Microsoft.BingNews", "Microsoft.GetHelp"], made);
        let queue = app.pages.windows_apps.open_to(true, Some(Safe));
        run(&mut app, &mut cx, queue, true);
        cx.settle(&mut app);
        assert_eq!(notice(&app), "1 done, 1 did not work. The reason is under each one.");
        let failures = &app.pages.windows_apps.failures;
        assert_eq!(failures["Microsoft.BingNews"].words(), "Windows said no");
        assert!(fake.made().recorded[0].ends_with("- Windows said no"));

        run(&mut app, &mut cx, vec![known(CALCULATOR)], false);
        cx.settle(&mut app);
        assert_eq!(app.pages.windows_apps.failures[CALCULATOR], Failure::Busy);

        // Tried again, the old reason is gone.
        fake.made().stubborn.clear();
        run(&mut app, &mut cx, vec![known("Microsoft.BingNews")], true);
        cx.settle(&mut app);
        assert!(!app.pages.windows_apps.failures.contains_key("Microsoft.BingNews"));
    }

    #[test]
    fn a_slow_look_does_not_undo_what_a_removal_showed() {
        let (mut app, mut cx, _) = with(&[CALCULATOR], Made::default());
        opened(&mut app, &mut cx);
        // Newer than that look, whatever order they answer in.
        loaded(&mut app, &mut cx, NameSet::default());
        cx.settle(&mut app);
        assert!(!app.pages.windows_apps.has(known(CALCULATOR)));
    }
}
