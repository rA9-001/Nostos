//! Making changes, one tweak or many at a time, and saying what came of it.

use std::sync::Arc;

use nostos_core::Result;
use nostos_core::ipc::ChangeResult;

use crate::activity::{Begin, Task};
use crate::app::App;
use crate::backends::Backend;
use crate::change_summary::ChangeSummary;
use crate::kit::{Cx, t, tf};
use crate::pages;
use crate::texts::admin;

/// What can be done with one tweak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Apply,
    /// Says what applying it would do, and does nothing.
    DryRun,
    Revert,
}

impl App {
    /// Switches a tweak the other way.
    pub fn toggle_tweak(&mut self, cx: &mut Cx, id: &str) {
        if let Some(row) = self.tweak(id) {
            let change = if row.shows_as_applied() { Change::Revert } else { Change::Apply };
            self.change_tweak(cx, id, change);
        }
    }

    pub fn change_tweak(&mut self, cx: &mut Cx, id: &str, change: Change) {
        self.change_tweak_then(cx, id, change, |_, _| {});
    }

    /// Calls `then` once everything has been read again, and also when there was nothing to do.
    pub fn change_tweak_then(
        &mut self,
        cx: &mut Cx,
        id: &str,
        change: Change,
        then: impl FnOnce(&mut App, &mut Cx) + 'static,
    ) {
        let backend = self.backend.clone();
        let (Some(backend), Some(row)) = (backend, self.tweak_mut(id).filter(|row| !row.busy)) else {
            return then(self, cx);
        };
        if row.needs_admin() {
            let note = row.admin_note();
            self.report(move || ChangeSummary::new(admin::status(), Some(note.clone()), true));
            return then(self, cx);
        }
        row.busy = true;
        let (id, title, options) = (row.id().to_string(), row.title().to_string(), row.options());
        let caption = match change {
            Change::Apply => "activity.applying",
            Change::DryRun => "activity.dryrun",
            Change::Revert => "activity.reverting.one",
        };
        let task = self.begin(cx, tf!(caption, title.as_str()), Begin::default());
        let asked = id.clone();
        cx.spawn(
            move || match change {
                Change::Revert => backend.revert(&asked),
                _ => backend.apply(&asked, &options, change == Change::DryRun),
            },
            move |app, cx, results| {
                let done = move |app: &mut App, cx: &mut Cx| {
                    if let Some(row) = app.tweak_mut(&id) {
                        row.busy = false;
                    }
                    app.end(cx, task);
                    then(app, cx);
                };
                match results {
                    Ok(results) => {
                        app.report(move || ChangeSummary::of(&results, &title));
                        app.describe(task, t("activity.confirming"));
                        app.reload_or_say(cx, done);
                    }
                    Err(e) => {
                        app.say_problem(e.to_string());
                        done(app, cx);
                    }
                }
            },
        );
    }

    /// Reads everything again after a change, and only says something when that fails.
    pub fn reload_or_say(&mut self, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
        self.reload(cx, true, |app, cx, result| {
            if let Err(e) = result {
                app.say_problem(e.to_string());
            }
            then(app, cx);
        });
    }

    /// Work that nothing else may run beside: `work` in the background, `then` with what came of
    /// it, and `busy` until `App::finish`.
    pub fn run_alone<T: Send + 'static>(
        &mut self,
        cx: &mut Cx,
        caption: String,
        work: impl FnOnce(&Arc<dyn Backend>) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut App, &mut Cx, Task, T) + 'static,
    ) {
        let Some(backend) = self.backend.clone().filter(|_| !self.busy) else { return };
        self.busy = true;
        let task = self.begin(cx, caption, Begin::default());
        cx.spawn(
            move || work(&backend),
            move |app, cx, result| match result {
                Ok(value) => then(app, cx, task, value),
                Err(e) => {
                    app.say_problem(e.to_string());
                    app.finish(cx, task);
                }
            },
        );
    }

    pub fn finish(&mut self, cx: &mut Cx, task: Task) {
        self.busy = false;
        self.end(cx, task);
    }

    pub fn refresh(&mut self, cx: &mut Cx) {
        if self.busy || self.detached {
            return;
        }
        self.busy = true;
        let task = self.begin(cx, t("activity.checking"), Begin::default());
        self.reload(cx, true, move |app, cx, result| {
            match result {
                Ok(()) => app.report(|| ChangeSummary::new(t("status.refreshed"), None, false)),
                Err(e) => app.say_problem(e.to_string()),
            }
            app.finish(cx, task);
        });
    }

    pub fn can_revert_all(&self) -> bool {
        !self.busy && !self.detached && self.outstanding() > 0
    }

    pub fn revert_all(&mut self, cx: &mut Cx) {
        if !self.can_revert_all() {
            return;
        }
        let caption = tf!("activity.reverting", self.outstanding());
        self.run_alone(
            cx,
            caption,
            |b| b.revert_all(),
            |app, cx, task, results| {
                app.report(move || summary_of_everything(&results));
                app.after_revert_all(cx, move |app, cx| app.finish(cx, task));
            },
        );
    }

    /// Everything that shows a value which was just put back.
    pub fn after_revert_all(&mut self, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
        self.reload_or_say(cx, |app, cx| {
            pages::nvidia::reverted(app, cx);
            pages::games::reverted(app, cx);
            then(app, cx);
        });
    }

    /// Lets go of the background service for good: Nostos has just been taken off this PC.
    pub fn detach(&mut self) {
        self.detached = true;
        self.backend = None;
    }
}

fn summary_of_everything(results: &[ChangeResult]) -> ChangeSummary {
    if results.is_empty() {
        let detail = Some(t("activity.nothing.detail").into());
        return ChangeSummary::new(t("activity.nothing.title"), detail, false);
    }
    ChangeSummary::for_many(results, t("activity.everything"))
}
