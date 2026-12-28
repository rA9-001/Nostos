//! From the first frame to a connected window with everything on it.

use std::time::Duration;

use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::change_summary::ChangeSummary;
use crate::kit::{Cx, t, tf};
use crate::pages;
use crate::startup::{Bootstrapper, StartupStep, StepStatus, bootstrapper, watch_control};

/// How long the finished list of steps stays when something was put right: long enough to read it.
const LINGER: Duration = Duration::from_millis(1200);

pub fn start(app: &mut App, cx: &mut Cx) {
    app.setup = Some(StartupStep::all());
    pages::opened(app, cx, app.tab);
    pages::nvidia::probe(app);
    connect(app, cx, false);
}

/// Prepares the installation and connects. `again` is somebody asking for the service to be set
/// up or repaired after the start.
pub fn connect(app: &mut App, cx: &mut Cx, again: bool) {
    if app.busy {
        return;
    }
    app.busy = true;
    app.setup = Some(StartupStep::all());
    let (caption, patience) = match again {
        true => (t("activity.settingupservice"), Begin::default()),
        false => (t("activity.reading"), Begin { show_after: Duration::from_millis(700), ..Begin::default() }),
    };
    let task = app.begin(cx, caption, patience);
    if again {
        // Its pipe goes with it, so that the service can be stopped and replaced.
        app.backend = None;
    }

    cx.spawn_progress(
        move |progress| {
            if again && let Err(e) = bootstrapper::clear_decline() {
                return Err(e);
            }
            let report = |step: StartupStep| progress.send(step);
            let mut result = Bootstrapper { force_service_setup: again, report: &report }.run();
            if !again && result.notice.is_none() {
                result.notice = bootstrapper::environment_warning();
            }
            Ok(result)
        },
        |app, _, step| {
            if let Some(steps) = &mut app.setup
                && let Some(line) = steps.iter_mut().find(|s| s.id == step.id)
            {
                *line = step;
            }
        },
        move |app, cx, result| {
            let connected = result.and_then(|r| {
                app.service_ready = r.service_ready;
                app.service_needs_repair = r.service_needs_repair;
                app.notice = r.notice;
                r.backend
            });
            match connected {
                Ok(backend) => {
                    app.machine_scope = backend.can_apply_machine_scope();
                    app.backend = Some(backend);
                }
                Err(e) => {
                    app.setup = None;
                    app.say_problem(tf!("status.couldnotstart", e.to_string()));
                    return app.finish(cx, task);
                }
            }
            for row in &mut app.tweaks {
                row.machine_scope = app.machine_scope;
            }
            if again { service_set_up(app, cx, task) } else { connected_first(app, cx, task) }
        },
    );
}

fn service_set_up(app: &mut App, cx: &mut Cx, task: crate::activity::Task) {
    app.setup = None;
    let key = if app.service_ready { "status.service.running" } else { "status.service.without" };
    app.reload(cx, true, move |app, cx, result| {
        match result {
            Ok(()) => app.report(move || ChangeSummary::new(t(key), None, false)),
            Err(e) => app.say_problem(e.to_string()),
        }
        app.finish(cx, task);
    });
}

fn connected_first(app: &mut App, cx: &mut Cx, task: crate::activity::Task) {
    let put_right = app.setup.iter().flatten().any(|s| s.status == StepStatus::Fixed);
    if put_right {
        cx.after(LINGER, |app, _| app.setup = None);
    }
    pages::startup::reload(app, cx);
    pages::apps::reload(app, cx, false);
    pages::cleanup::connected(app, cx);
    if app.open_problems {
        app.open(cx, Tab::Problems);
    }
    app.reload(cx, true, move |app, cx, result| {
        if !put_right {
            app.setup = None;
        }
        match result {
            Ok(()) => {
                let count = app.tweaks.len();
                app.report(move || ChangeSummary::new(tf!("activity.loaded", count), None, false));
            }
            Err(e) => app.say_problem(tf!("status.couldnotstart", e.to_string())),
        }
        app.finish(cx, task);
        app.stay_up_to_date(cx);
        if app.live && app.settings.watch_enabled() {
            cx.spawn(
                || {
                    watch_control::sync_language();
                    watch_control::refresh();
                },
                |_, _, ()| {},
            );
        }
        app.check_at_launch(cx);
    });
}
