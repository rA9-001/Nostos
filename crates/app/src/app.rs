//! Everything the window shows, and what the pages have in common: the tweaks, the connection,
//! the last thing that happened, and reading the machine again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nostos_core::ipc::{JournalLine, ProfileSummary, TweakStatusSummary};
use nostos_core::journal::JsonlJournal;
use nostos_core::localization;
use nostos_core::log::Log;
use nostos_core::settings::AppSettings;
use nostos_core::tweak::Options;
use nostos_core::updates::ReleaseInfo;
use nostos_core::{Result, paths};
use nostos_tweaks::native::{game_changes, nvidia_changes};

use crate::activity::Activity;
use crate::backends::Backend;
use crate::change_summary::ChangeSummary;
use crate::kit::{Cx, t, tf};
use crate::pages;
use crate::startup::StartupStep;
use crate::tweak_row::TweakRow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Home,
    SystemCheck,
    Problems,
    Tweaks,
    Profiles,
    Startup,
    Network,
    Security,
    Privacy,
    Games,
    Nvidia,
    Updates,
    Apps,
    Cleanup,
    History,
}

/// How often the machine is read again while nothing else is going on.
const LIVE_INTERVAL: Duration = Duration::from_secs(5);
const JOURNAL_LINES: usize = 80;

pub struct App {
    /// Whether this is the real program. Without it, as in tests, nothing reads the machine: a
    /// page behaves as if there were nothing to find.
    pub live: bool,
    /// Opened from a warning of the watcher, which means its page.
    pub open_problems: bool,

    /// `None` while connecting, and for good once Nostos has been removed from the PC.
    pub backend: Option<Arc<dyn Backend>>,
    pub detached: bool,
    /// Whether machine-wide changes can be made at all.
    pub machine_scope: bool,
    pub service_ready: bool,
    pub service_needs_repair: bool,
    /// Something about the installation worth a banner.
    pub notice: Option<String>,
    /// While things are being set up, how far they are.
    pub setup: Option<[StartupStep; 4]>,

    pub tab: Tab,
    pub show_settings: bool,
    /// Something that no other change may run beside.
    pub busy: bool,
    pub activity: Activity,
    status: Option<Box<dyn Fn() -> ChangeSummary>>,
    last_updated: Option<Instant>,
    reads: u64,
    shown_read: u64,

    pub settings: AppSettings,
    /// The last change to them could not be written.
    pub settings_unsaved: bool,
    pub update: Option<ReleaseInfo>,
    /// The whole catalog, and what is retired but still applied here.
    pub tweaks: Vec<TweakRow>,
    /// Changes made to NVIDIA profiles and to games that can be undone.
    app_made: usize,
    pub pages: pages::Pages,
}

impl App {
    pub fn new(settings: AppSettings) -> Self {
        Self {
            live: true,
            open_problems: false,
            backend: None,
            detached: false,
            machine_scope: true,
            service_ready: false,
            service_needs_repair: false,
            notice: None,
            setup: None,
            tab: Tab::Home,
            show_settings: false,
            busy: false,
            activity: Activity::default(),
            status: None,
            last_updated: None,
            reads: 0,
            shown_read: 0,
            settings,
            settings_unsaved: false,
            update: None,
            tweaks: Vec::new(),
            app_made: 0,
            pages: Default::default(),
        }
    }

    /// Whether Nostos may keep anything on this PC. Not once it has been removed from it: the
    /// file would be all that is left.
    pub fn may_write(&self) -> bool {
        self.live && !self.detached
    }

    /// What cannot be written still holds until the window closes.
    pub fn save_settings(&mut self) {
        if self.may_write() {
            self.settings_unsaved = !self.settings.save();
        }
    }

    // ---------------------------------------------------------- finding one's way

    pub fn open(&mut self, cx: &mut Cx, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            pages::opened(self, cx, tab);
        }
    }

    /// Opens the tweaks page with only this one on it.
    pub fn show_tweak(&mut self, cx: &mut Cx, id: &str) {
        pages::tweaks::show_only(self, cx, id);
        self.open(cx, Tab::Tweaks);
    }

    pub fn tweak(&self, id: &str) -> Option<&TweakRow> {
        self.tweaks.iter().find(|t| t.is(id))
    }

    pub fn tweak_mut(&mut self, id: &str) -> Option<&mut TweakRow> {
        self.tweaks.iter_mut().find(|t| t.is(id))
    }

    // ----------------------------------------------------- what has just happened

    /// Made again every time it is shown, so it follows the language.
    pub fn report(&mut self, summary: impl Fn() -> ChangeSummary + 'static) {
        self.status = Some(Box::new(summary));
    }

    pub fn say(&mut self, words: impl Into<String>) {
        let summary = ChangeSummary::new(words, None, false);
        self.report(move || summary.clone());
    }

    pub fn say_problem(&mut self, words: impl Into<String>) {
        let summary = ChangeSummary::new(words, None, true);
        self.report(move || summary.clone());
    }

    pub fn status(&self) -> Option<ChangeSummary> {
        self.status.as_ref().map(|s| s())
    }

    /// How many changes could be undone.
    pub fn outstanding(&self) -> usize {
        if self.detached { 0 } else { self.tweaks.iter().filter(|t| t.is_managed()).count() + self.app_made }
    }

    pub fn last_updated_text(&self) -> String {
        let Some(at) = self.last_updated else { return t("activity.updated.never").into() };
        match at.elapsed().as_secs() {
            0..3 => t("activity.updated.live").into(),
            s @ 3..60 => tf!("activity.updated.seconds", s as i64),
            s @ 60..3600 => tf!("activity.updated.minutes", s as i64 / 60),
            _ => t("activity.updated.stale").into(),
        }
    }

    // -------------------------------------------------- reading the machine again

    /// Reads every tweak, and with `history` also what was done and the profiles. Then calls
    /// `then`, whether it worked or not.
    pub fn reload(&mut self, cx: &mut Cx, history: bool, then: impl FnOnce(&mut Self, &mut Cx, Result<()>) + 'static) {
        let Some(backend) = self.backend.clone() else { return then(self, cx, Ok(())) };
        let custom = self.tweaks.iter().filter(|t| !t.uses_default_choices());
        let custom: Vec<_> = custom.map(|t| (t.id().to_string(), t.options())).collect();
        let live = self.live;
        self.reads += 1;
        let read = self.reads;
        cx.spawn(
            move || Snapshot::read(&*backend, custom, history, live),
            move |app, cx, snapshot| {
                let result = snapshot.map(|snapshot| {
                    if app.detached {
                        return;
                    }
                    if let Some(history) = snapshot.history {
                        app.show_history(history.log);
                        pages::profiles::loaded(app, history.profiles);
                    }
                    // One that started earlier and took longer says nothing new about the tweaks.
                    if read > app.shown_read {
                        app.shown_read = read;
                        app.show(snapshot.statuses, &snapshot.custom);
                    }
                });
                then(app, cx, result);
            },
        );
    }

    fn show(&mut self, statuses: Vec<TweakStatusSummary>, custom: &[(String, Options)]) {
        let mut old = std::mem::take(&mut self.tweaks);
        self.tweaks.reserve(statuses.len());
        for status in statuses {
            // They come in the same order nearly every time.
            let at = old.iter().position(|t| t.is(&status.tweak.id));
            let Some(mut row) = at.map(|i| old.remove(i)) else {
                self.tweaks.push(TweakRow::new(status, self.machine_scope));
                continue;
            };
            // An option picked while this was being read: this answers for the one before.
            let read_with = custom.iter().find(|(id, _)| row.is(id)).map(|(_, options)| options);
            let still_fits = match read_with {
                Some(options) => *options == row.options(),
                None => row.uses_default_choices(),
            };
            if still_fits {
                row.status = status;
            }
            self.tweaks.push(row);
        }
        self.last_updated = Some(Instant::now());
    }

    fn show_history(&mut self, log: JournalEnd) {
        self.app_made = log.app_made;
        pages::history::loaded(self, log.lines);
    }

    /// What was done, and how much of it can be undone. For a change that touches no tweak.
    pub fn reload_history(&mut self, cx: &mut Cx) {
        let Some(backend) = self.backend.clone() else { return };
        let live = self.live;
        cx.spawn(
            move || JournalEnd::read(&*backend, live),
            |app, _, log| {
                if let Ok(log) = log {
                    app.show_history(log);
                }
            },
        );
    }

    /// Reads one tweak with the options picked for it.
    pub fn refresh_tweak(&mut self, cx: &mut Cx, id: &str) {
        let (Some(backend), Some(row)) = (self.backend.clone(), self.tweak(id)) else { return };
        let (id, options) = (row.id().to_string(), row.options());
        cx.spawn(
            move || (backend.status_of(&id, &options), id, options),
            |app, _, (status, id, options)| match status {
                Ok(status) => {
                    if let (Some(row), Some(status)) = (app.tweak_mut(&id), status)
                        && row.options() == options
                    {
                        row.status = status;
                    }
                }
                Err(e) => app.say_problem(e.to_string()),
            },
        );
    }

    /// Starts reading the tweaks every few seconds, so a change made elsewhere shows up here.
    pub fn stay_up_to_date(&mut self, cx: &mut Cx) {
        cx.after(LIVE_INTERVAL, |app, cx| {
            if app.detached {
                return;
            }
            let in_the_way = app.busy || app.activity.is_running() || app.tweaks.iter().any(|t| t.busy);
            if in_the_way || cx.is_minimised() {
                app.stay_up_to_date(cx);
            } else {
                // A failure is not worth a word: the next look is seconds away.
                app.reload(cx, false, |app, cx, _| app.stay_up_to_date(cx));
            }
        });
    }

    /// Whether the numbers on screen are kept current.
    pub fn is_live(&self) -> bool {
        self.last_updated.is_some() && !self.detached
    }

    // ------------------------------------------------------------------- language

    pub fn set_language(&mut self, language: nostos_core::localization::Language) {
        localization::set_language(language);
        self.settings.language = Some(language);
        self.save_settings();
    }
}

/// Everything one look at the machine brings back.
struct Snapshot {
    statuses: Vec<TweakStatusSummary>,
    /// Tweaks that were read with other options than their usual ones.
    custom: Vec<(String, Options)>,
    history: Option<History>,
}

struct History {
    log: JournalEnd,
    profiles: Vec<ProfileSummary>,
}

/// The end of the journal.
struct JournalEnd {
    lines: Vec<JournalLine>,
    app_made: usize,
}

impl Snapshot {
    fn read(backend: &dyn Backend, custom: Vec<(String, Options)>, history: bool, live: bool) -> Result<Self> {
        let mut statuses = backend.status()?;
        for (id, options) in &custom {
            if let Some(status) = statuses.iter_mut().find(|s| s.tweak.id.eq_ignore_ascii_case(id))
                && let Ok(Some(read)) = backend.status_of(id, options)
            {
                *status = read;
            }
        }
        let history = match history {
            true => Some(History { log: JournalEnd::read(backend, live)?, profiles: backend.profiles()? }),
            false => None,
        };
        Ok(Self { statuses, custom, history })
    }
}

impl JournalEnd {
    fn read(backend: &dyn Backend, live: bool) -> Result<Self> {
        Ok(Self { lines: backend.journal(JOURNAL_LINES)?, app_made: if live { count_app_made() } else { 0 } })
    }
}

/// Outstanding changes the tweaks do not count: this program makes them itself, and the service
/// knows nothing of them.
fn count_app_made() -> usize {
    let journal = JsonlJournal::new(paths::journal_path(), Log::default());
    let Ok(outstanding) = nostos_core::journal::Journal::get_outstanding(&journal) else { return 0 };
    outstanding.iter().filter(|(id, _)| nvidia_changes::owns(id) || game_changes::owns(id)).count()
}

#[cfg(test)]
mod tests {
    use nostos_core::engine::Outcome;
    use nostos_core::ipc::ChangeResult;

    use super::*;
    use crate::changes::Change;
    use crate::testing::{choice, tweak};

    #[test]
    fn a_change_is_sent_with_its_options_told_and_read_back() {
        let mut deep = tweak("a");
        deep.tweak.choices = vec![choice("level", &["basic", "deep"])];
        let (mut app, mut cx, fake) = App::with_tweaks(vec![deep.clone(), tweak("b")]);
        app.tweak_mut("a").unwrap().chosen[0] = 1;
        deep.is_applied = true;
        deep.is_managed_by_us = true;
        fake.made().by_option = vec![("a:deep".into(), deep)];

        app.toggle_tweak(&mut cx, "A");
        assert!(app.tweak("a").unwrap().busy);
        app.toggle_tweak(&mut cx, "a");
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["apply a level=deep", "status", "status a level=deep"]);
        let row = app.tweak("a").unwrap();
        assert!(!row.busy && row.shows_as_applied(), "the other options would have said it is off");
        assert_eq!(app.outstanding(), 1);
        assert_eq!(app.status().unwrap().headline, tf!("summary.applied", "Title of a"));
        assert!(!app.activity.is_running());

        app.toggle_tweak(&mut cx, "a");
        cx.settle(&mut app);
        assert!(fake.made().calls.contains(&"revert a".to_string()));
    }

    #[test]
    fn an_answer_for_options_no_longer_picked_is_passed_over() {
        let mut row = tweak("a");
        row.tweak.choices = vec![choice("level", &["basic", "deep"])];
        let (mut app, mut cx, fake) = App::with_tweaks(vec![row.clone()]);
        row.is_applied = true;
        fake.made().statuses = vec![row];
        app.reload(&mut cx, false, |_, _, _| {});
        app.refresh_tweak(&mut cx, "a");
        app.tweak_mut("a").unwrap().chosen[0] = 1;
        cx.settle(&mut app);
        assert!(!app.tweak("a").unwrap().status.is_applied);
        app.tweak_mut("a").unwrap().chosen[0] = 0;
        app.refresh_tweak(&mut cx, "a");
        cx.settle(&mut app);
        assert!(app.tweak("a").unwrap().status.is_applied);
    }

    #[test]
    fn without_rights_nothing_is_tried_and_the_reason_is_given() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a")]);
        app.tweak_mut("a").unwrap().machine_scope = false;
        app.change_tweak(&mut cx, "a", Change::Apply);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());
        assert!(app.status().unwrap().is_problem);
    }

    #[test]
    fn a_failure_is_told_and_leaves_nothing_busy() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a")]);
        fake.made().failure = Some("the pipe broke".into());
        app.change_tweak(&mut cx, "a", Change::Apply);
        app.refresh(&mut cx);
        cx.settle(&mut app);
        assert_eq!(app.status(), Some(ChangeSummary::new("the pipe broke", None, true)));
        assert!(!app.busy && !app.tweaks[0].busy && !app.activity.is_running());
        assert_eq!(app.tweaks.len(), 1, "what was read before stays");
    }

    #[test]
    fn everything_is_undone_once_and_only_when_there_is_something() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a")]);
        app.revert_all(&mut cx);
        assert!(!app.busy);
        app.tweaks[0].status.is_managed_by_us = true;
        app.revert_all(&mut cx);
        app.revert_all(&mut cx);
        assert!(app.busy);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["revert all", "status"]);
        assert_eq!(app.status().unwrap().headline, t("activity.nothing.title"));
        assert!(!app.busy);
    }

    #[test]
    fn rows_keep_their_state_as_the_catalog_changes() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a"), tweak("b"), tweak("c")]);
        app.tweak_mut("b").unwrap().busy = true;
        fake.made().statuses = vec![tweak("c"), tweak("b"), tweak("d")];
        app.reload(&mut cx, false, |_, _, _| {});
        cx.settle(&mut app);
        let got: Vec<_> = app.tweaks.iter().map(|t| (t.id(), t.busy)).collect();
        assert_eq!(got, [("c", false), ("b", true), ("d", false)]);
    }

    #[test]
    fn the_regular_look_waits_for_work_and_ends_with_the_program() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("a")]);
        app.stay_up_to_date(&mut cx);
        app.busy = true;
        cx.fire_timers(&mut app);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());
        app.busy = false;
        cx.fire_timers(&mut app);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["status"]);
        app.detach();
        cx.fire_timers(&mut app);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["status"]);
        assert_eq!(app.outstanding(), 0);
    }

    #[test]
    fn a_summary_follows_the_language() {
        let mut app = App::for_test();
        let result = ChangeResult::new("a", Outcome::Applied, "ok");
        app.report(move || ChangeSummary::for_one(&result, "X"));
        assert_eq!(app.status().unwrap().headline, tf!("summary.applied", "X"));
    }
}
