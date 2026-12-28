//! Taking Nostos off this PC: first what it changed is put back, then it lets go of its service,
//! and only then is anything deleted.

use std::path::PathBuf;
use std::sync::Arc;

use nostos_core::engine::Outcome;
use nostos_system::removal::system_removal::{RemovalResult, RemovalTargets};

use crate::app::App;
use crate::change_summary::ChangeSummary;
use crate::kit::*;
use crate::startup::system_remover::{SystemRemover, WindowsRemover};

#[derive(Default)]
pub struct State {
    /// Stands in for Windows in tests.
    pub remover: Option<Arc<dyn SystemRemover>>,
    targets: Option<RemovalTargets>,
    /// Leave the changes in place.
    keep_changes: bool,
    stage: Stage,
    /// How many changes were put back.
    undone: Option<usize>,
    /// Why nothing was removed.
    problem: Option<String>,
    outcome: Option<RemovalResult>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Offered,
    /// Asked for once. It takes a second click.
    Armed,
    Undoing,
    Removing,
    Finished,
}

fn remover(app: &App) -> Option<Arc<dyn SystemRemover>> {
    let for_test = app.pages.settings.removal.remover.clone();
    for_test.or_else(|| app.live.then(|| Arc::new(WindowsRemover) as _))
}

/// Finds out what there is to remove.
pub fn prepare(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.settings.removal;
    if state.stage == Stage::Armed {
        state.stage = Stage::Offered;
    }
    look(app, cx);
}

fn look(app: &App, cx: &mut Cx) {
    if let Some(remover) = remover(app).filter(|_| !app.detached) {
        cx.spawn(move || remover.inspect(), |app, _, targets| app.pages.settings.removal.targets = Some(targets));
    }
}

fn arm(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.settings.removal;
    if state.stage == Stage::Offered {
        state.stage = Stage::Armed;
        state.problem = None;
        look(app, cx);
    }
}

fn remove(app: &mut App, cx: &mut Cx) {
    let Some(remover) = remover(app) else { return };
    if app.busy || app.pages.settings.removal.stage != Stage::Armed {
        return;
    }
    app.busy = true;
    let undo = !app.pages.settings.removal.keep_changes && app.outstanding() > 0;
    let Some(backend) = app.backend.clone().filter(|_| undo) else { return take_off(app, cx, remover) };
    app.pages.settings.removal.stage = Stage::Undoing;
    cx.spawn(
        move || backend.revert_all(),
        |app, cx, results| {
            let problem = match &results {
                // The record of a change goes with the program, so one that is still in place
                // could never be put back.
                Ok(results) if results.iter().any(|r| still_in_place(r.outcome)) => {
                    let summary = ChangeSummary::for_many(results, t("activity.everything"));
                    Some(summary.detail.unwrap_or(summary.headline))
                }
                Ok(_) => None,
                Err(e) => Some(e.to_string()),
            };
            let state = &mut app.pages.settings.removal;
            state.undone = results.ok().map(|r| r.iter().filter(|r| !still_in_place(r.outcome)).count());
            state.problem = problem;
            app.after_revert_all(cx, |app, cx| match app.pages.settings.removal.problem {
                Some(_) => {
                    app.busy = false;
                    app.pages.settings.removal.stage = Stage::Offered;
                }
                None => take_off(app, cx, remover),
            });
        },
    );
}

fn still_in_place(outcome: Outcome) -> bool {
    matches!(outcome, Outcome::Failed | Outcome::RolledBack | Outcome::Skipped)
}

fn take_off(app: &mut App, cx: &mut Cx, remover: Arc<dyn SystemRemover>) {
    app.pages.settings.removal.stage = Stage::Removing;
    // Its service cannot be deleted while this program holds on to it.
    app.detach();
    cx.spawn(
        move || remover.remove(),
        |app, _, result| {
            app.busy = false;
            let state = &mut app.pages.settings.removal;
            state.stage = Stage::Finished;
            state.problem = result.problem.clone();
            state.outcome = Some(result);
        },
    );
}

// ------------------------------------------------------------------- wording

fn changes_text(outstanding: usize) -> String {
    match outstanding {
        1 => t("removal.revert.one").into(),
        many => tf!("removal.revert.many", many),
    }
}

/// Everything that will go, a line each.
fn plan(targets: &RemovalTargets, outstanding: usize) -> Vec<String> {
    let shown = |path: &PathBuf| path.display().to_string();
    let mut lines = Vec::new();
    if outstanding > 0 {
        lines.push(changes_text(outstanding) + t("removal.warning.unlessuntick"));
    }
    if targets.service_installed {
        lines.push(t("removal.plan.service").into());
    }
    lines.push(tf!("removal.plan.dataroot", shown(&targets.data_root)));
    if let Some(cache) = &targets.local_state {
        lines.push(tf!("removal.plan.cache", shown(cache)));
    }
    lines.push(match targets.delete_by_hand().as_slice() {
        [one] => tf!("removal.plan.byhand.one", shown(one)),
        many => {
            let names: Vec<_> = many.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy()).collect();
            let names = names.join(t("removal.plan.and"));
            tf!("removal.plan.byhand.many", names, shown(&targets.install_directory))
        }
    });
    lines
}

fn status(state: &State) -> Option<&'static str> {
    let done = state.outcome.as_ref().is_some_and(|o| o.completed);
    match state.stage {
        Stage::Offered | Stage::Armed => None,
        Stage::Undoing => Some("removal.status.reverting"),
        Stage::Removing => Some("removal.status.removing"),
        Stage::Finished if state.problem.is_some() => Some("removal.status.failed"),
        Stage::Finished if done => Some("removal.status.done"),
        Stage::Finished => Some("removal.status.partial"),
    }
}

/// What has been done so far.
fn steps(state: &State) -> Vec<String> {
    let undone = state.undone.map(|n| match n {
        1 => t("removal.status.undone.one").into(),
        many => tf!("removal.status.undone.many", many),
    });
    undone.into_iter().chain(state.outcome.iter().flat_map(|o| o.done.iter().cloned())).collect()
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.settings.removal;
    let outstanding = app.outstanding();
    let before = matches!(state.stage, Stage::Offered | Stage::Armed);
    let bullet = |line: String| {
        let point = stack().w(4.0).h(4.0).radius(2.0).bg(DANGER).margin(0.0, 8.0, 12.0, 0.0);
        row().align(Align::Start).child(point).child(muted(line).wrapped().grow())
    };
    let step = |line: String| {
        let tick = icon(icons::CHECK, 11.0).color(SUCCESS).margin(0.0, 5.0, 11.0, 0.0);
        row().align(Align::Start).child(tick).child(text(line).wrapped().grow())
    };
    let undo = || {
        let tick = check(changes_text(outstanding), !state.keep_changes);
        tick.on_click(|app, _| app.pages.settings.removal.keep_changes = !app.pages.settings.removal.keep_changes)
    };
    let steps = steps(state);
    let look = card().pad(18.0).gap(14.0).bg(DANGER_TINT).border(DANGER_STROKE);
    look.child(title(t("removal.title")).color(DANGER_TEXT))
        .child(muted(t("removal.intro")).wrapped())
        .with(state.targets.as_ref().filter(|_| before), |targets| {
            col().gap(6.0).each(plan(targets, outstanding).into_iter().map(bullet))
        })
        .when(before && outstanding > 0, undo)
        .child(faint(t("removal.restorepoints")).wrapped())
        .when(state.stage == Stage::Offered, || {
            let button = danger(t("removal.button")).enabled(!app.busy && state.targets.is_some());
            button.align_self(Align::Start).on_click(arm)
        })
        .when(state.stage == Stage::Armed, || confirmation(app))
        .when(matches!(state.stage, Stage::Undoing | Stage::Removing), || progress(None).h(3.0))
        .with(status(state), |key| text(t(key)).semibold().wrapped())
        .when(!steps.is_empty(), || col().gap(6.0).each(steps.into_iter().map(step)))
        .with(state.problem.as_deref(), |words| text(words).wrapped().color(DANGER_TEXT))
        .with(state.outcome.as_ref(), outcome)
}

fn confirmation(app: &App) -> El<'_> {
    let keeps = app.pages.settings.removal.keep_changes && app.outstanding() > 0;
    let warning = if keeps { "removal.warning.keeping" } else { "removal.warning.reverting" };
    let cancel = ghost(t("removal.cancel"));
    let buttons = row()
        .gap(8.0)
        .child(danger(t("removal.confirm")).enabled(!app.busy).on_click(remove))
        .child(cancel.on_click(|app, _| app.pages.settings.removal.stage = Stage::Offered));
    col().gap(12.0).child(inset().child(text(t(warning)).wrapped())).child(buttons)
}

fn outcome(result: &RemovalResult) -> El<'_> {
    let place = |key: &str, i: usize, path: &PathBuf| {
        select_text(&format!("{key}{i}"), path.display().to_string()).mono().size(FONT_DETAIL)
    };
    let stuck = result.leftovers.iter().enumerate().map(|(i, p)| place("leftover", i, p).color(WARNING_TEXT));
    let by_hand = result.delete_by_hand.iter().enumerate().map(|(i, p)| place("by-hand", i, p));
    col()
        .gap(14.0)
        .when(!result.leftovers.is_empty(), || col().gap(6.0).child(section(t("removal.leftovers"))).each(stuck))
        // After a problem most of it is still here.
        .when(result.problem.is_none() && !result.delete_by_hand.is_empty(), || {
            let list = inset().child(col().gap(4.0).each(by_hand));
            col().gap(10.0).child(muted(t("removal.outcome")).wrapped()).child(list)
        })
        .child(accent(t("removal.close")).align_self(Align::Start).on_click(|_, cx| cx.close()))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nostos_core::ipc::ChangeResult;

    use super::*;
    use crate::testing::{FakeBackend, tweak};

    #[derive(Default)]
    struct FakeRemover {
        result: RemovalResult,
        calls: Mutex<Vec<&'static str>>,
    }

    fn targets() -> RemovalTargets {
        RemovalTargets {
            service_installed: true,
            data_root: r"C:\ProgramData\Nostos".into(),
            is_portable: false,
            beside_installed: false,
            local_state: None,
            install_directory: r"C:\Games\Nostos".into(),
            executable_path: r"C:\Games\Nostos\Nostos.exe".into(),
            single_file: false,
            helper: None,
        }
    }

    impl SystemRemover for FakeRemover {
        fn inspect(&self) -> RemovalTargets {
            targets()
        }

        fn remove(&self) -> RemovalResult {
            self.calls.lock().unwrap().push("remove");
            self.result.clone()
        }
    }

    /// The settings of a PC where Nostos changed `changes` things.
    fn opened(changes: usize, result: RemovalResult) -> (App, Cx, FakeBackend, Arc<FakeRemover>) {
        let changed = |i| nostos_core::ipc::TweakStatusSummary { is_managed_by_us: true, ..tweak(&format!("t{i}")) };
        let (mut app, mut cx, fake) = App::with_tweaks((0..changes).map(changed).collect());
        let remover = Arc::new(FakeRemover { result, ..Default::default() });
        app.pages.settings.removal.remover = Some(remover.clone());
        crate::shell::open_settings(&mut app, &mut cx);
        cx.settle(&mut app);
        (app, cx, fake, remover)
    }

    fn completed() -> RemovalResult {
        RemovalResult {
            completed: true,
            done: vec!["Deleted it".into()],
            delete_by_hand: vec![r"C:\Games\Nostos".into()],
            ..Default::default()
        }
    }

    fn state(app: &App) -> &State {
        &app.pages.settings.removal
    }

    #[test]
    fn the_plan_names_everything_that_will_go() {
        let lines = plan(&targets(), 4);
        assert_eq!(lines[0], tf!("removal.revert.many", 4) + t("removal.warning.unlessuntick"));
        assert_eq!(lines[1], t("removal.plan.service"));
        assert_eq!(lines[2], tf!("removal.plan.dataroot", r"C:\ProgramData\Nostos"));
        assert_eq!(lines[3], tf!("removal.plan.byhand.one", r"C:\Games\Nostos"));

        let portable = RemovalTargets {
            service_installed: false,
            is_portable: true,
            single_file: true,
            data_root: r"C:\Games\Nostos\data".into(),
            ..targets()
        };
        let lines = plan(&portable, 0);
        assert_eq!(lines.len(), 2, "nothing to put back and no service");
        let both = format!("Nostos.exe{}data", t("removal.plan.and"));
        assert_eq!(lines[1], tf!("removal.plan.byhand.many", both, r"C:\Games\Nostos"));
    }

    #[test]
    fn it_takes_two_clicks_and_can_be_called_off() {
        let (mut app, mut cx, fake, remover) = opened(1, completed());
        remove(&mut app, &mut cx);
        arm(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(state(&app).stage, Stage::Armed);
        crate::shell::open_settings(&mut app, &mut cx);
        assert_eq!(state(&app).stage, Stage::Offered, "closing the dialog calls it off");
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty() && remover.calls.lock().unwrap().is_empty());
        assert!(!app.detached);
    }

    #[test]
    fn changes_are_undone_before_anything_is_let_go_or_deleted() {
        let (mut app, mut cx, fake, remover) = opened(3, completed());
        fake.made().results = (0..3).map(|i| ChangeResult::new(format!("t{i}"), Outcome::Reverted, "ok")).collect();
        arm(&mut app, &mut cx);
        remove(&mut app, &mut cx);
        assert_eq!((state(&app).stage, app.detached), (Stage::Undoing, false));
        assert!(app.busy && remover.calls.lock().unwrap().is_empty());
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["revert all", "status"]);
        assert_eq!(*remover.calls.lock().unwrap(), ["remove"]);
        assert!(app.detached && !app.busy);
        assert_eq!(status(state(&app)), Some("removal.status.done"));
        assert_eq!(steps(state(&app)), [tf!("removal.status.undone.many", 3), "Deleted it".into()]);
        remove(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(remover.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn unticking_the_box_keeps_the_changes() {
        let (mut app, mut cx, fake, remover) = opened(1, completed());
        app.pages.settings.removal.keep_changes = true;
        arm(&mut app, &mut cx);
        remove(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());
        assert_eq!(*remover.calls.lock().unwrap(), ["remove"]);
    }

    #[test]
    fn nothing_is_deleted_while_a_change_could_not_be_undone() {
        let (mut app, mut cx, fake, remover) = opened(1, completed());
        let mut attempt = |app: &mut App| {
            arm(app, &mut cx);
            remove(app, &mut cx);
            cx.settle(app);
            assert_eq!((state(app).stage, app.busy, app.detached), (Stage::Offered, false, false));
            state(app).problem.clone().unwrap()
        };
        fake.made().results = vec![ChangeResult::new("t0", Outcome::Failed, "access denied")];
        assert!(attempt(&mut app).to_lowercase().contains("access denied"));
        fake.made().failure = Some("the pipe broke".into());
        assert_eq!(attempt(&mut app), "the pipe broke");
        assert!(remover.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn what_stopped_it_and_what_would_not_go_is_told() {
        let declined = RemovalResult { problem: Some("declined".into()), ..Default::default() };
        let stuck = RemovalResult { completed: false, leftovers: vec![r"C:\x.log".into()], ..completed() };
        for (result, expected) in [(declined, "removal.status.failed"), (stuck, "removal.status.partial")] {
            let (mut app, mut cx, _, _) = opened(0, result.clone());
            arm(&mut app, &mut cx);
            remove(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(status(state(&app)), Some(expected));
            assert_eq!(state(&app).problem, result.problem);
        }
    }
}
