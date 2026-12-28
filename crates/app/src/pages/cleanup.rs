//! Caches and scratch folders that fill up again by themselves: how much each holds, what
//! emptying it costs, and a button.

use std::cell::Cell;
use std::time::{Duration, Instant};

use nostos_apps::cleanup::cleanup::{self, CleanupFinding, CleanupResult};
use nostos_apps::cleanup::cleanup_targets;
use nostos_core::{Cancel, Result};

use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::change_summary::ChangeSummary;
use crate::kit::*;
use crate::texts::admin;

#[derive(Default)]
pub struct State {
    rows: Vec<Row>,
    /// Asked for while there was nothing to measure with yet.
    wanted: bool,
    scanning: bool,
    /// Whether anything has been measured at all.
    known: bool,
}

/// One place that can be emptied.
struct Row {
    finding: CleanupFinding,
    stage: Stage,
}

enum Stage {
    Idle,
    Working,
    Cleaned {
        bytes: i64,
        files: i32,
        skipped: i32,
    },
    Failed(String),
    /// Pressed, and refused before anything was tried: nothing failed, and nothing was touched.
    NeedsAdmin,
}

/// Which of how many, when everything is emptied in one go.
type Place = Option<(usize, usize)>;

impl State {
    fn row_mut(&mut self, id: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.finding.target.id == id)
    }

    fn sum(&self, which: impl Fn(&Row) -> bool) -> i64 {
        self.rows.iter().filter(|r| which(r)).map(|r| r.finding.bytes).sum()
    }

    /// Whether "clean everything" has something to do or to say.
    fn can_clean_any(&self) -> bool {
        !self.scanning && self.rows.iter().any(|r| r.can_clean() || r.is_out_of_reach())
    }
}

impl Row {
    fn can_clean(&self) -> bool {
        self.finding.can_clean() && matches!(self.stage, Stage::Idle | Stage::Failed(_))
    }

    /// Holds something that only a copy running as administrator could take.
    fn is_out_of_reach(&self) -> bool {
        self.finding.needs_admin() && self.finding.has_anything()
    }

    /// Also where pressing it can only say what it needs: a gap where every other row has a
    /// button reads as a fault.
    fn has_button(&self) -> bool {
        self.finding.has_anything() && matches!(self.stage, Stage::Idle | Stage::Failed(_) | Stage::NeedsAdmin)
    }

    /// An emptied row stays to say what it freed.
    fn is_shown(&self) -> bool {
        self.finding.has_anything() || !matches!(self.stage, Stage::Idle)
    }

    /// How many files, and how many were too young: a size that looks too small needs its
    /// explanation beside it.
    fn count_text(&self) -> String {
        let f = &self.finding;
        match (f.files, f.held) {
            _ if f.needs_admin() => t("clean.blocked").into(),
            _ if !f.exists => t("clean.absent").into(),
            (0, _) => t("clean.empty").into(),
            (files, 0) => tf!("clean.files", files),
            (files, held) => tf!("clean.files.held", files, held),
        }
    }

    fn status(&self) -> Option<String> {
        Some(match &self.stage {
            Stage::Idle => return None,
            Stage::Working => t("clean.state.working").into(),
            Stage::Failed(why) => why.clone(),
            Stage::NeedsAdmin => admin::explain().into(),
            Stage::Cleaned { files: 0, skipped: 0, .. } => t("clean.state.cleaned").into(),
            Stage::Cleaned { bytes, files, skipped } => {
                let size = if *bytes > 0 { size_text(*bytes) } else { "0 KB".into() };
                match skipped {
                    0 => tf!("clean.done", size, *files),
                    _ => tf!("clean.done.skipped", size, *files, *skipped),
                }
            }
        })
    }
}

// ----------------------------------------------------------------- measuring

/// Measuring walks several big folders, so it waits until somebody wants to see it.
pub fn opened(app: &mut App, cx: &mut Cx) {
    app.pages.cleanup.wanted = true;
    connected(app, cx);
}

/// For a page that was opened before there was anything to measure with.
pub fn connected(app: &mut App, cx: &mut Cx) {
    if app.pages.cleanup.wanted && !app.pages.cleanup.known {
        scan(app, cx);
    }
}

fn scan(app: &mut App, cx: &mut Cx) {
    let Some(backend) = app.backend.clone().filter(|_| !app.pages.cleanup.scanning) else { return };
    app.pages.cleanup.scanning = true;
    let task = app.begin(cx, t("clean.activity.scan"), Begin::reading(Tab::Cleanup));
    cx.spawn(
        move || backend.scan_cleanup(),
        move |app, cx, found| {
            app.pages.cleanup.scanning = false;
            // A failure leaves the numbers from before: old, but nothing here has changed them.
            if let Ok(found) = found {
                loaded(app, found);
            }
            app.end(cx, task);
        },
    );
}

/// What came of the last time is over with a new look; what is being emptied right now is not.
fn loaded(app: &mut App, found: Vec<CleanupFinding>) {
    let state = &mut app.pages.cleanup;
    let working = |r: &Row| matches!(r.stage, Stage::Working);
    let busy: Vec<_> = state.rows.iter().filter(|r| working(r)).map(|r| r.finding.target.id).collect();
    let stage = |id| if busy.contains(&id) { Stage::Working } else { Stage::Idle };
    state.rows = found.into_iter().map(|finding| Row { stage: stage(finding.target.id), finding }).collect();
    state.known = true;
}

// ------------------------------------------------------------------ emptying

/// Empties one place, then calls `then`.
fn clean(app: &mut App, cx: &mut Cx, id: &'static str, place: Place, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
    let (Some(backend), Some(row)) = (app.backend.clone(), app.pages.cleanup.row_mut(id)) else { return };
    // Said here and not left to the backend, which would refuse too: a refusal that arrives as a
    // result reads as if something had gone wrong.
    if row.finding.needs_admin() {
        row.stage = Stage::NeedsAdmin;
        app.report(|| ChangeSummary::new(admin::status(), None, true));
        return then(app, cx);
    }
    if !row.can_clean() {
        return then(app, cx);
    }
    row.stage = Stage::Working;
    let target = row.finding.target.clone();
    let caption = match place {
        Some((i, of)) => tf!("clean.activity.of", name(id), i, of),
        None => tf!("clean.activity", name(id)),
    };
    let task = app.begin(cx, caption, Begin::on(Tab::Cleanup));
    if let Some((i, of)) = place {
        app.report_progress(task, i - 1, of, None);
    }
    let live = app.live;
    cx.spawn_progress(
        move |progress| {
            // A few files a second are enough to show that it moves.
            let last = Cell::new(None::<Instant>);
            let file = |file: &str| {
                if last.get().is_none_or(|at| at.elapsed() >= Duration::from_millis(120)) {
                    last.set(Some(Instant::now()));
                    progress.send(file.to_string());
                }
            };
            let result = backend.clean(target.id, &file, &Cancel::new());
            // Measured again, and not reckoned from what was supposed to have gone.
            let after = (live && result.is_ok()).then(|| cleanup::measure(&target, cleanup::is_elevated()));
            (result, after)
        },
        move |app, _, file: String| app.step(task, tf!("clean.activity.file", file)),
        move |app, cx, (result, after)| {
            cleaned(app, id, result, after);
            app.end(cx, task);
            then(app, cx);
        },
    );
}

fn cleaned(app: &mut App, id: &str, result: Result<CleanupResult>, after: Option<CleanupFinding>) {
    let Some(row) = app.pages.cleanup.row_mut(id) else { return };
    row.stage = match result {
        Err(e) => Stage::Failed(e.to_string()),
        Ok(r) if r.needs_admin() => Stage::NeedsAdmin,
        Ok(r) => match r.problems.into_iter().next() {
            Some(problem) => Stage::Failed(problem),
            None => Stage::Cleaned { bytes: r.bytes_freed, files: r.files_removed, skipped: r.skipped },
        },
    };
    if let Some(after) = after {
        row.finding = after;
    }
}

/// One after the other: they all wait for the same disk, and one at a time can be followed.
fn clean_all(app: &mut App, cx: &mut Cx) {
    let rows = app.pages.cleanup.rows.iter();
    let ids: Vec<_> = rows.filter(|r| r.can_clean()).map(|r| r.finding.target.id).collect();
    clean_from(app, cx, ids, 0);
}

fn clean_from(app: &mut App, cx: &mut Cx, ids: Vec<&'static str>, at: usize) {
    if let Some(&id) = ids.get(at) {
        return clean(app, cx, id, Some((at + 1, ids.len())), move |app, cx| clean_from(app, cx, ids, at + 1));
    }
    // "Everything" has to account for the rows it could not take.
    let mut any = false;
    for row in app.pages.cleanup.rows.iter_mut().filter(|r| r.is_out_of_reach()) {
        row.stage = Stage::NeedsAdmin;
        any = true;
    }
    if any {
        app.report(|| ChangeSummary::new(admin::status(), None, true));
    }
}

// ---------------------------------------------------------------------- view

fn name(id: &str) -> &'static str {
    let key = format!("clean.name.{id}");
    cleanup_targets::all()
        .iter()
        .find(|t| t.id == id)
        .map_or("", |target| nostos_core::localization::get_or(&key, target.id))
}

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.cleanup;
    let small = |words| text(words).size(FONT_DETAIL).wrapped().line_height(19.0);
    let bytes = state.sum(Row::can_clean);
    let out_of_reach = state.sum(|r| r.finding.needs_admin());
    let nothing = state.known && !state.rows.iter().any(Row::is_shown);

    let count = match bytes {
        0 => t("clean.nothing").into(),
        _ => tf!("clean.summary", size_text(bytes)),
    };
    let words = col()
        .gap(4.0)
        .child(
            row()
                .gap(10.0)
                .child(title(t("clean.heading")))
                .when(state.known && !nothing, || chip(count, Tone::Neutral)),
        )
        .child(small(t("clean.blurb").to_string()).color(FAINT))
        .when(out_of_reach > 0, || small(admin::more(&size_text(out_of_reach))).color(WARNING));
    let ready = app.backend.is_some();
    let buttons = row()
        .gap(8.0)
        .child(button(t("clean.scan")).enabled(ready && !state.scanning).on_click(scan))
        .child(danger(t("clean.cleanall")).enabled(ready && state.can_clean_any()).on_click(clean_all));
    let head = row().align(Align::Start).gap(20.0).margin(14.0, 0.0, 14.0, 10.0);

    let body = if nothing {
        empty(icons::CHECK, SUCCESS, t("clean.nothing")).margin(0.0, 70.0, 0.0, 0.0)
    } else {
        let rows = state.rows.iter().filter(|r| r.is_shown()).map(|r| place(app, r));
        scroll("cleanup", col().gap(6.0).margin(14.0, 0.0, 14.0, 4.0).each(rows))
    };
    let never: Vec<_> = cleanup_targets::never_touched()
        .iter()
        .map(|(place, _)| match *place {
            "browser profiles" => t("clean.never.browser"),
            "the Recycle Bin" => t("clean.never.bin"),
            path => path,
        })
        .collect();
    let never = faint(tf!("clean.never", never.join(", "))).size(FONT_LABEL).wrapped().line_height(18.0);
    let notes = inset().gap(4.0).margin(14.0, 10.0, 14.0, 4.0);
    let notes = notes.child(small(t("clean.note.deleted").to_string()).color(MUTED)).child(never);
    let page = panel()
        .pad_ltrb(10.0, 14.0, 10.0, 10.0)
        .child(head.child(readable(words)).child(buttons))
        .when(state.scanning, || muted(t("clean.scanning")).size(FONT_DETAIL).margin(14.0, 0.0, 14.0, 8.0))
        .child(body.grow())
        .child(notes);
    // In a low window the rows would have no room left between what stands above and below them.
    scroll("cleanup-page", page.grow().min_h(520.0))
}

fn place<'a>(app: &App, r: &'a Row) -> El<'a> {
    let target = &r.finding.target;
    let id = target.id;
    let group = t(match target.group {
        cleanup_targets::CleanupGroup::Temp => "clean.group.temp",
        cleanup_targets::CleanupGroup::Shaders => "clean.group.shaders",
        cleanup_targets::CleanupGroup::Launchers => "clean.group.launchers",
        cleanup_targets::CleanupGroup::Windows => "clean.group.windows",
        cleanup_targets::CleanupGroup::Diagnostics => "clean.group.diagnostics",
    });
    let cost = nostos_core::localization::get_or(&format!("clean.cost.{id}"), "").to_string();
    let words = col()
        .gap(3.0)
        .grow()
        .child(
            row()
                .gap(8.0)
                .child(text(name(id)).semibold())
                .child(chip(group, Tone::Neutral))
                .when(r.finding.needs_admin(), || chip(admin::badge(), Tone::Warn)),
        )
        .child(faint(cost).wrapped().line_height(19.0))
        .child(select_text(&format!("clean/{id}"), target.path.as_str()).mono().size(FONT_LABEL).color(FAINT))
        .with(r.status(), |status| muted(status).size(FONT_DETAIL).wrapped().margin(0.0, 2.0, 0.0, 0.0));
    let size = col()
        .gap(2.0)
        .align(Align::End)
        .min_w(138.0)
        .child(text(size_text(r.finding.bytes)).semibold())
        .child(faint(r.count_text()).size(FONT_LABEL));
    let action = col().min_w(98.0).align(Align::End);
    let action = if matches!(r.stage, Stage::Working) {
        action.align(Align::Center).child(ring(18.0))
    } else {
        action.when(r.has_button(), || {
            danger(t("clean.clean"))
                .enabled(app.backend.is_some())
                .on_click(move |app, cx| clean(app, cx, id, None, |_, _| {}))
        })
    };
    row()
        .key(id)
        .bg(SURFACE_FLAT)
        .border(STROKE)
        .radius(8.0)
        .pad_xy(12.0, 10.0)
        .gap(14.0)
        .opacity(if matches!(r.stage, Stage::Cleaned { .. }) { 0.45 } else { 1.0 })
        .child(words)
        .child(size)
        .child(action)
}

#[cfg(test)]
mod tests {
    use nostos_apps::cleanup::cleanup::CleanupBlock;

    use super::*;
    use crate::testing::FakeBackend;

    const MB: i64 = 1024 * 1024;

    fn finding(id: &str, bytes: i64) -> CleanupFinding {
        let target = cleanup_targets::all().iter().find(|t| t.id == id).unwrap().clone();
        let files = if bytes > 0 { 80 } else { 0 };
        CleanupFinding { target, bytes, files, held: 0, blocked: CleanupBlock::None, exists: true }
    }

    fn out_of_reach(id: &str, bytes: i64) -> CleanupFinding {
        CleanupFinding { blocked: CleanupBlock::NeedsAdmin, ..finding(id, bytes) }
    }

    /// The page, opened on a PC with these.
    fn page(found: Vec<CleanupFinding>) -> (App, Cx, FakeBackend) {
        let (mut app, mut cx, fake) = App::with_tweaks(Vec::new());
        fake.made().cleanup = found;
        app.open(&mut cx, Tab::Cleanup);
        cx.settle(&mut app);
        assert_eq!(std::mem::take(&mut fake.made().calls), ["scan"]);
        (app, cx, fake)
    }

    fn row<'a>(app: &'a App, id: &str) -> &'a Row {
        app.pages.cleanup.rows.iter().find(|r| r.finding.target.id == id).unwrap()
    }

    fn press(app: &mut App, cx: &mut Cx, id: &'static str) {
        clean(app, cx, id, None, |_, _| {});
        cx.settle(app);
    }

    #[test]
    fn a_page_opened_too_early_is_measured_once_there_is_a_backend() {
        let (mut app, mut cx, fake) = App::with_tweaks(Vec::new());
        let backend = app.backend.take();
        connected(&mut app, &mut cx);
        app.open(&mut cx, Tab::Cleanup);
        cx.settle(&mut app);
        app.backend = backend;
        connected(&mut app, &mut cx);
        // Coming back while it is being measured, and after.
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["scan"]);
    }

    #[test]
    fn nobody_waits_for_a_page_that_was_never_opened() {
        let (mut app, mut cx, fake) = App::with_tweaks(Vec::new());
        connected(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());
    }

    #[test]
    fn the_total_counts_only_what_can_be_emptied() {
        let (app, ..) = page(vec![finding("shaders.nvidia-dx", MB), out_of_reach("temp.windows", 500 * MB)]);
        let state = &app.pages.cleanup;
        assert_eq!(state.sum(Row::can_clean), MB);
        assert_eq!(state.sum(|r| r.finding.needs_admin()), 500 * MB);
        assert!(state.can_clean_any());
        // Only what is out of reach is left: the button is still there, to say what it needs.
        let (app, ..) = page(vec![out_of_reach("temp.windows", MB)]);
        assert!(app.pages.cleanup.can_clean_any() && row(&app, "temp.windows").has_button());
        let (app, ..) = page(vec![finding("shaders.nvidia-dx", 0)]);
        assert!(!app.pages.cleanup.can_clean_any() && !row(&app, "shaders.nvidia-dx").is_shown());
    }

    #[test]
    fn one_row_is_emptied_and_no_other() {
        let (mut app, mut cx, fake) = page(vec![finding("shaders.nvidia-dx", MB), finding("launcher.discord", MB)]);
        let freed = CleanupResult {
            id: "shaders.nvidia-dx".into(),
            bytes_freed: 4096 * MB,
            files_removed: 80,
            ..Default::default()
        };
        fake.made().cleaned = vec![freed];
        clean(&mut app, &mut cx, "shaders.nvidia-dx", None, |_, _| {});
        press(&mut app, &mut cx, "shaders.nvidia-dx");
        assert_eq!(fake.made().calls, ["clean shaders.nvidia-dx"]);
        let said = row(&app, "shaders.nvidia-dx").status().unwrap();
        assert!(said.contains("4 GB") && said.contains("80"), "{said}");
        assert!(row(&app, "launcher.discord").status().is_none());
    }

    #[test]
    fn what_needs_an_administrator_is_said_and_not_tried() {
        let (mut app, mut cx, fake) = page(vec![out_of_reach("temp.windows", MB)]);
        press(&mut app, &mut cx, "temp.windows");
        assert!(fake.made().calls.is_empty());
        let row = row(&app, "temp.windows");
        assert_eq!(row.status().as_deref(), Some(admin::explain()));
        assert!(row.has_button() && app.status().is_some_and(|s| s.is_problem));
    }

    #[test]
    fn emptying_everything_accounts_for_what_it_could_not_take() {
        let (mut app, mut cx, fake) = page(vec![
            finding("shaders.nvidia-dx", MB),
            out_of_reach("temp.windows", MB),
            finding("temp.user", 0),
            finding("launcher.discord", MB),
        ]);
        clean_all(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["clean shaders.nvidia-dx", "clean launcher.discord"]);
        assert!(matches!(row(&app, "temp.windows").stage, Stage::NeedsAdmin));
    }

    #[test]
    fn a_row_that_could_not_be_emptied_says_why_and_can_be_tried_again() {
        let (mut app, mut cx, fake) = page(vec![finding("shaders.nvidia-dx", MB)]);
        fake.made().failure = Some("the folder is locked".into());
        press(&mut app, &mut cx, "shaders.nvidia-dx");
        let row = row(&app, "shaders.nvidia-dx");
        assert_eq!(row.status().as_deref(), Some("the folder is locked"));
        assert!(row.can_clean() && row.has_button());
    }

    #[test]
    fn a_new_look_forgets_what_came_of_the_last_one() {
        let (mut app, mut cx, fake) = page(vec![finding("shaders.nvidia-dx", MB)]);
        press(&mut app, &mut cx, "shaders.nvidia-dx");
        assert!(!row(&app, "shaders.nvidia-dx").has_button());
        scan(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(row(&app, "shaders.nvidia-dx").has_button());
        // One that fails leaves the numbers alone.
        fake.made().failure = Some("no".into());
        scan(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(row(&app, "shaders.nvidia-dx").has_button() && !app.pages.cleanup.scanning);
    }

    #[test]
    fn every_place_has_a_name_and_a_price() {
        for target in cleanup_targets::all() {
            assert_ne!(name(target.id), target.id);
            assert!(
                nostos_core::localization::get(&format!("clean.cost.{}", target.id))
                    != format!("clean.cost.{}", target.id)
            );
        }
    }
}
