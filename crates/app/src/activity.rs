//! What the program is working on, for the strip at the top of the window.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::app::{App, Tab};
use crate::kit::Cx;

/// Work that is over sooner than this is never announced: a flash of "working" is noise.
const SHOW_AFTER: Duration = Duration::from_millis(180);
/// And once announced it stays long enough to be read.
const MINIMUM_VISIBLE: Duration = Duration::from_millis(650);

/// Holds back reports that come faster than anybody can read, from however many threads.
pub struct Pace {
    started: Instant,
    /// In milliseconds since then.
    next: AtomicU64,
}

impl Pace {
    const EVERY: Duration = Duration::from_millis(120);

    pub fn start() -> Self {
        Self { started: Instant::now(), next: AtomicU64::new(0) }
    }

    /// Whether it is time for another one. Of several threads that ask at once, one is told so.
    pub fn is_due(&self) -> bool {
        let (now, next) = (self.started.elapsed().as_millis() as u64, self.next.load(Ordering::Relaxed));
        let after = now + Self::EVERY.as_millis() as u64;
        now >= next && self.next.compare_exchange(next, after, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }
}

/// One piece of work, from `App::begin` to `App::end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Task(u64);

#[derive(Clone, Copy)]
pub struct Begin {
    pub show_after: Duration,
    /// Where this can be watched, for the "show" button.
    pub page: Option<Tab>,
    /// Whether the regular re-reading of the machine waits for it.
    pub holds_refresh: bool,
}

impl Default for Begin {
    fn default() -> Self {
        Self { show_after: SHOW_AFTER, page: None, holds_refresh: true }
    }
}

impl Begin {
    /// For reading something for one page, which leaves everything else alone.
    pub fn reading(page: Tab) -> Self {
        Self { page: Some(page), holds_refresh: false, ..Self::default() }
    }

    /// For a change made on one page.
    pub fn on(page: Tab) -> Self {
        Self { page: Some(page), ..Self::default() }
    }
}

struct Entry {
    id: u64,
    caption: String,
    step: Option<String>,
    fraction: Option<f32>,
    page: Option<Tab>,
    holds_refresh: bool,
}

#[derive(Default)]
pub struct Activity {
    entries: Vec<Entry>,
    /// The one that just ended, while it is still being shown.
    last: Option<Entry>,
    shown_at: Option<Instant>,
    next: u64,
}

impl Activity {
    fn current(&self) -> Option<&Entry> {
        self.entries.last().or(self.last.as_ref())
    }

    pub fn is_visible(&self) -> bool {
        self.shown_at.is_some()
    }

    /// Whether anything runs that the regular re-reading would get in the way of.
    pub fn is_running(&self) -> bool {
        self.entries.iter().any(|e| e.holds_refresh)
    }

    pub fn caption(&self) -> Option<&str> {
        self.current().map(|e| e.caption.as_str())
    }

    pub fn step(&self) -> Option<&str> {
        self.current()?.step.as_deref()
    }

    pub fn fraction(&self) -> Option<f32> {
        self.current()?.fraction
    }

    pub fn page(&self) -> Option<Tab> {
        self.current()?.page
    }

    /// How many more things are going on besides the one shown.
    pub fn others(&self) -> usize {
        self.entries.len().saturating_sub(1)
    }

    fn entry(&mut self, task: Task) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == task.0)
    }
}

impl App {
    pub fn begin(&mut self, cx: &mut Cx, caption: impl Into<String>, how: Begin) -> Task {
        let a = &mut self.activity;
        a.next += 1;
        let id = a.next;
        a.entries.push(Entry {
            id,
            caption: caption.into(),
            step: None,
            fraction: None,
            page: how.page,
            holds_refresh: how.holds_refresh,
        });
        if a.entries.len() == 1 && a.shown_at.is_none() {
            cx.after(how.show_after, |app, _| {
                if !app.activity.entries.is_empty() && app.activity.shown_at.is_none() {
                    app.activity.shown_at = Some(Instant::now());
                }
            });
        }
        Task(id)
    }

    pub fn describe(&mut self, task: Task, caption: impl Into<String>) {
        if let Some(e) = self.activity.entry(task) {
            e.caption = caption.into();
        }
    }

    pub fn step(&mut self, task: Task, step: impl Into<String>) {
        if let Some(e) = self.activity.entry(task) {
            e.step = Some(step.into());
        }
    }

    pub fn report_progress(&mut self, task: Task, done: usize, total: usize, step: Option<String>) {
        if let Some(e) = self.activity.entry(task) {
            e.fraction = (total > 0).then(|| (done as f32 / total as f32).clamp(0.0, 1.0));
            e.step = step;
        }
    }

    pub fn report_fraction(&mut self, task: Task, fraction: f32, step: Option<String>) {
        if let Some(e) = self.activity.entry(task) {
            e.fraction = Some(fraction.clamp(0.0, 1.0));
            e.step = step;
        }
    }

    pub fn end(&mut self, cx: &mut Cx, task: Task) {
        let a = &mut self.activity;
        let Some(at) = a.entries.iter().position(|e| e.id == task.0) else { return };
        let mut entry = a.entries.remove(at);
        let Some(shown_at) = a.shown_at.filter(|_| a.entries.is_empty()) else { return };
        entry.fraction = entry.fraction.map(|_| 1.0);
        a.last = Some(entry);
        cx.after(MINIMUM_VISIBLE.saturating_sub(shown_at.elapsed()), |app, _| {
            if app.activity.entries.is_empty() {
                app.activity.last = None;
                app.activity.shown_at = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (App, Cx) {
        (App::for_test(), Cx::default())
    }

    #[test]
    fn of_many_reports_at_once_one_gets_through() {
        let pace = Pace::start();
        let due = |_| std::thread::scope(|s| s.spawn(|| (0..1000).filter(|_| pace.is_due()).count()).join().unwrap());
        assert_eq!((0..4).map(due).sum::<usize>(), 1);
        std::thread::sleep(Pace::EVERY);
        assert!(pace.is_due());
    }

    #[test]
    fn quick_work_is_never_shown() {
        let (mut app, mut cx) = app();
        let task = app.begin(&mut cx, "quick", Begin::default());
        app.end(&mut cx, task);
        cx.fire_timers(&mut app);
        assert!(!app.activity.is_visible());
        assert_eq!(app.activity.caption(), None);
    }

    #[test]
    fn slow_work_shows_the_newest_of_several_and_finishes_full() {
        let (mut app, mut cx) = app();
        let first = app.begin(&mut cx, "first", Begin::default());
        cx.fire_timers(&mut app);
        assert!(app.activity.is_visible());
        let second = app.begin(&mut cx, "second", Begin::reading(Tab::Apps));
        app.report_progress(second, 1, 4, Some("a file".into()));
        let a = &app.activity;
        assert_eq!((a.caption(), a.step(), a.fraction(), a.others()), (Some("second"), Some("a file"), Some(0.25), 1));
        assert!(a.is_running());

        app.end(&mut cx, first);
        assert!(!app.activity.is_running(), "reading a page holds nothing up");
        app.end(&mut cx, second);
        assert_eq!(app.activity.fraction(), Some(1.0));
        assert!(app.activity.is_visible());
        cx.fire_timers(&mut app);
        assert!(!app.activity.is_visible());
    }

    #[test]
    fn work_that_starts_while_the_last_is_still_shown_takes_its_place() {
        let (mut app, mut cx) = app();
        let first = app.begin(&mut cx, "first", Begin::default());
        cx.fire_timers(&mut app);
        app.end(&mut cx, first);
        app.begin(&mut cx, "next", Begin::default());
        cx.fire_timers(&mut app);
        assert!(app.activity.is_visible());
        assert_eq!(app.activity.caption(), Some("next"));
    }
}
