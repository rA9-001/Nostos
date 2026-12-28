//! What each drive is filled with, and a table of the largest things on it: programs, folders and
//! files in one list, with every folder open to be looked into. All of it from one scan of the
//! drive, made when the view is first opened.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use nostos_apps::apps::disk_scan::DiskTree;
use nostos_apps::apps::storage_map::{StorageEntry, StorageMap, StoragePart, StoragePlace};
use nostos_checks::system_check::system_facts::DriveFacts;
use nostos_checks::system_check::worth_a_look::{LookCandidate, LookKind};
use nostos_core::Cancel;
use nostos_core::localization::date_text;
use nostos_sys::paths;
use nostos_ui::rgb;

use super::apps::{self, AppRow};
use super::programs::{self, Words};
use crate::activity::{Begin, Pace};
use crate::app::{App, Tab};
use crate::kit::*;

/// Rows past this are not what anybody came to see; the last row says how many there are.
const MAX_ROWS: usize = 50;

#[derive(Default)]
pub struct State {
    /// Counts the scans, so an answer to an older one is dropped.
    run: u64,
    /// While a scan is going.
    cancel: Option<Cancel>,
    drives: Vec<Drive>,
    places: Vec<StoragePlace>,
    /// The programs' folders the maps were made with, and whether the list knew all of them.
    programs: Vec<String>,
    programs_complete: bool,
    /// The drive being scanned, and the bytes found on it.
    scanning: Option<(usize, i64)>,

    /// Where the table is: the drive, the part, and each folder gone into.
    root: String,
    part: Option<StoragePart>,
    path: Vec<StorageEntry>,
    rows: Vec<Row>,
    total: i64,

    looks: Vec<LookCandidate>,
    looked: bool,
    asking: Option<Ask>,
    notice: Option<Words>,
}

struct Drive {
    facts: DriveFacts,
    tree: Option<DiskTree>,
    map: Option<StorageMap>,
    /// How much of it each part takes, once mapped.
    parts: [i64; 5],
}

impl Drive {
    fn used(&self) -> i64 {
        (self.facts.total_bytes - self.facts.free_bytes).max(0)
    }

    fn name(&self) -> &str {
        self.facts.root.trim_end_matches('\\')
    }
}

struct Row {
    entry: StorageEntry,
    /// The program this is, when it is one.
    program: Option<String>,
}

/// A question waiting for its answer. These cannot be undone, or are a lot to undo.
enum Ask {
    EmptyBin { root: String, bytes: i64 },
    RecycleAll,
}

// ------------------------------------------------------------------ the scan

/// Scans the first time, and again once programs came or went since.
pub fn opened(app: &mut App, cx: &mut Cx) {
    let state = &app.pages.storage;
    let known = app.pages.apps.are_measured();
    let changed = known && state.programs_complete && state.programs != folders(&app.pages.apps);
    if state.run == 0 || (state.cancel.is_none() && changed) {
        app.pages.storage.notice = None;
        reload(app, cx);
    }
}

fn folders(apps: &apps::State) -> Vec<String> {
    apps.rows().iter().filter_map(|r| r.location.clone()).collect()
}

enum Found {
    Drives(Vec<DriveFacts>),
    Places(Vec<StoragePlace>),
    /// On the drive of this number.
    Bytes(usize, i64),
    Tree(usize, DiskTree),
}

/// Scans every drive again. A scan already going is dropped.
pub fn reload(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.storage;
    if let Some(before) = state.cancel.take() {
        before.cancel();
    }
    let cancel = Cancel::new();
    let shown = std::mem::take(&mut state.root);
    *state = State {
        run: state.run + 1,
        cancel: Some(cancel.clone()),
        root: shown.clone(),
        notice: state.notice.take(),
        ..State::default()
    };
    let run = state.run;
    let machine = programs::machine(app);
    let task = app.begin(cx, t("storage.activity.reading"), Begin::reading(Tab::Apps));

    cx.spawn_progress(
        move |told| {
            // The totals first: they are instant, and give the bars something to show.
            let drives = machine.drives();
            told.send(Found::Drives(drives.clone()));
            told.send(Found::Places(machine.places()));
            // The drive being looked at before the others, so its table does not wait for a backup
            // disk.
            let mut order: Vec<_> = drives.iter().enumerate().collect();
            order.sort_by_key(|(_, d)| if shown.is_empty() { !d.is_system } else { d.root != shown });
            for (i, drive) in order {
                let (bytes, pace) = (AtomicI64::new(0), Pace::start());
                told.send(Found::Bytes(i, 0));
                let found = |more: i64| {
                    let sum = bytes.fetch_add(more, Ordering::Relaxed) + more;
                    if pace.is_due() {
                        told.send(Found::Bytes(i, sum));
                    }
                };
                if let Ok(tree) = machine.scan(drive, &found, &cancel) {
                    told.send(Found::Tree(i, tree));
                }
                if cancel.is_cancelled() {
                    return;
                }
            }
        },
        move |app, cx, found| {
            if app.pages.storage.run != run {
                return;
            }
            let state = &mut app.pages.storage;
            match found {
                Found::Drives(drives) => {
                    let first = drives.iter().find(|d| d.is_system).or(drives.first());
                    if !drives.iter().any(|d| d.root == state.root) {
                        state.root = first.map(|d| d.root.clone()).unwrap_or_default();
                    }
                    let unread = |facts| Drive { facts, tree: None, map: None, parts: [0; 5] };
                    state.drives = drives.into_iter().map(unread).collect();
                }
                Found::Places(places) => state.places = places,
                Found::Bytes(drive, bytes) => {
                    state.scanning = Some((drive, bytes));
                    let drive = &state.drives[drive];
                    let used = drive.used().max(1);
                    let step =
                        tf!("storage.activity.step", drive.name(), size_text(bytes.clamp(1, used)), size_text(used));
                    app.report_fraction(task, bytes as f32 / used as f32, Some(step));
                }
                Found::Tree(drive, tree) => {
                    state.drives[drive].tree = Some(tree);
                    draw_maps(app, cx);
                    look(app, cx);
                }
            }
        },
        move |app, cx, ()| {
            app.end(cx, task);
            if app.pages.storage.run == run {
                app.pages.storage.cancel = None;
                app.pages.storage.scanning = None;
                wait_for_programs(app, cx, run);
                look(app, cx);
            }
        },
    );
}

/// Sorts what the scans found into programs, own files and the rest.
fn draw_maps(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.storage;
    let run = state.run;
    state.programs = folders(&app.pages.apps);
    state.programs_complete = app.pages.apps.are_measured();
    let (programs, places) = (state.programs.clone(), state.places.clone());
    let trees: Vec<_> =
        state.drives.iter().enumerate().filter_map(|(i, d)| Some((i, d.tree.clone()?, d.used().max(1)))).collect();
    cx.spawn(
        move || {
            let map = |(i, tree, used)| {
                let map = StorageMap::new(tree, &programs, &places, used);
                let mut parts = [0; 5];
                map.entries().iter().for_each(|e| parts[e.part as usize] += e.bytes);
                (i, map, parts)
            };
            (trees.into_iter().map(map).collect::<Vec<_>>(), programs)
        },
        move |app, _, (maps, programs)| {
            let state = &mut app.pages.storage;
            if state.run != run || state.programs != programs {
                return;
            }
            for (i, map, parts) in maps {
                (state.drives[i].map, state.drives[i].parts) = (Some(map), parts);
            }
            fill_table(app);
        },
    );
}

/// The list may still be finding the programs' folders. Until it is done they are counted with
/// what they are in, which is better than showing nothing.
fn wait_for_programs(app: &mut App, cx: &mut Cx, run: u64) {
    let state = &app.pages.storage;
    if state.run != run || state.programs_complete {
        return;
    }
    if app.pages.apps.are_measured() {
        draw_maps(app, cx);
    } else {
        cx.after(Duration::from_millis(500), move |app, cx| wait_for_programs(app, cx, run));
    }
}

/// Once the first drive is there rather than beside it: this reads Downloads and the game
/// libraries, and the table should not wait for any of that.
fn look(app: &mut App, cx: &mut Cx) {
    let (machine, run) = (programs::machine(app), app.pages.storage.run);
    if std::mem::replace(&mut app.pages.storage.looked, true) {
        return;
    }
    cx.spawn(
        move || machine.worth_a_look(),
        move |app, _, looks| {
            if app.pages.storage.run == run {
                app.pages.storage.looks = looks;
            }
        },
    );
}

// ----------------------------------------------------------------- the table

fn fill_table(app: &mut App) {
    let apps = &app.pages.apps;
    let state = &mut app.pages.storage;
    (state.rows, state.total) = (Vec::new(), 0);
    let Some(map) = state.drives.iter().find(|d| d.facts.root == state.root).and_then(|d| d.map.as_ref()) else {
        return;
    };
    let entries: Vec<StorageEntry> = match (state.path.last(), state.part) {
        (Some(folder), _) => map.inside(folder),
        (None, part) => map.entries().iter().filter(|e| part.is_none_or(|p| p == e.part)).cloned().collect(),
    };
    state.total = entries.iter().map(|e| e.bytes).sum();

    // The entries that stand for many small things go into one row at the end, with everything
    // past the last row.
    let (gathered, mut single): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| e.items > 0);
    let rest = single.split_off(single.len().min(MAX_ROWS));
    let items = gathered.iter().map(|e| e.items).sum::<i32>() + rest.len() as i32;
    if items > 0 {
        single.push(StorageEntry {
            part: state.part.unwrap_or(StoragePart::Other),
            path: String::new(),
            node: None,
            bytes: gathered.iter().chain(&rest).map(|e| e.bytes).sum(),
            items,
        });
    }

    let by_folder: HashMap<_, _> = if state.path.is_empty() {
        let folder = |r: &AppRow| Some((r.location.as_deref()?.to_lowercase(), r.app.id.clone()));
        apps.rows().iter().rev().filter_map(folder).collect()
    } else {
        HashMap::new()
    };
    let row = |entry: StorageEntry| {
        let is_program = entry.part == StoragePart::Programs;
        let program = is_program.then(|| by_folder.get(&entry.path.to_lowercase()).cloned()).flatten();
        Row { entry, program }
    };
    state.rows = single.into_iter().map(row).collect();
}

fn can_open(entry: &StorageEntry) -> bool {
    entry.node.as_ref().is_some_and(|n| !n.is_file && !n.children.is_empty())
}

fn open_folder(app: &mut App, folder: StorageEntry) {
    if can_open(&folder) {
        app.pages.storage.path.push(folder);
        fill_table(app);
    }
}

fn go_up(app: &mut App, depth: usize) {
    app.pages.storage.path.truncate(depth);
    fill_table(app);
}

/// One part of a drive, or all of it.
fn show_part(app: &mut App, root: &str, part: Option<StoragePart>) {
    let state = &mut app.pages.storage;
    state.root = root.into();
    state.part = part;
    state.path.clear();
    fill_table(app);
}

fn reveal(app: &App, cx: &mut Cx, path: String) {
    let machine = programs::machine(app);
    cx.spawn(move || machine.reveal(&path), |_, _, ()| {});
}

fn name_of(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or_default()
}

fn is_bin(entry: &StorageEntry) -> bool {
    name_of(&entry.path).eq_ignore_ascii_case("$Recycle.Bin")
}

fn empty_bin(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.storage;
    let Some(Ask::EmptyBin { root, bytes }) = state.asking.take() else { return };
    state.notice = None;
    let caption = tf!("storage.bin.emptying", root.trim_end_matches('\\'), size_text(bytes));
    let task = app.begin(cx, caption, Begin::reading(Tab::Apps));
    cx.spawn_progress(
        move |told| {
            let (sum, pace) = (AtomicI64::new(0), Pace::start());
            let gone = |more: i64| {
                let sum = sum.fetch_add(more, Ordering::Relaxed) + more;
                if pace.is_due() {
                    told.send(sum);
                }
            };
            machine.empty_bin(&root, &gone)
        },
        move |app, _, gone: i64| {
            let step = tf!("storage.bin.step", size_text(gone.clamp(1, bytes.max(1))), size_text(bytes));
            app.report_fraction(task, gone as f32 / bytes.max(1) as f32, Some(step));
        },
        move |app, cx, emptied| {
            app.end(cx, task);
            app.pages.storage.notice = Some(Box::new(move || match emptied {
                true => tf!("storage.bin.emptied", size_text(bytes)),
                false => t("storage.bin.failed").into(),
            }));
            // Read again, so the row and the drive's bar say what is there now.
            reload(app, cx);
        },
    );
}

// --------------------------------------------------------------- worth a look

/// What "move all" takes: more than one, or the button on the row is enough.
fn sure(looks: &[LookCandidate]) -> impl Iterator<Item = &LookCandidate> {
    looks.iter().filter(|l| l.goes_to_bin() && l.is_sure())
}

fn bytes_of<'a>(looks: impl Iterator<Item = &'a LookCandidate>) -> i64 {
    looks.map(|l| l.bytes).sum()
}

fn recycle(app: &mut App, cx: &mut Cx, wanted: Vec<LookCandidate>, all: bool) {
    let machine = programs::machine(app);
    let state = &mut app.pages.storage;
    (state.asking, state.notice) = (None, None);
    cx.spawn(
        move || wanted.into_iter().partition::<Vec<_>, _>(|l| machine.recycle(&l.path)),
        move |app, _, (moved, left)| {
            let state = &mut app.pages.storage;
            state.looks.retain(|l| !moved.iter().any(|m| m.path == l.path));
            state.notice = Some(Box::new(move || match (moved.as_slice(), left.as_slice()) {
                ([one], []) if !all => tf!("storage.look.recycled", look_name(one)),
                ([], [one]) if !all => tf!("storage.look.notrecycled", look_name(one)),
                (_, []) => tf!("storage.look.all.done", moved.len(), size_text(bytes_of(moved.iter()))),
                _ => tf!("storage.look.all.partly", moved.len(), moved.len() + left.len()),
            }));
        },
    );
}

/// Steam's own number for a game; other launchers have no link that uninstalls.
fn steam_number(look: &LookCandidate) -> Option<u32> {
    look.id.as_deref().filter(|_| look.kind == LookKind::Game)?.strip_prefix("steam:")?.parse().ok()
}

fn open(app: &App, cx: &mut Cx, target: String, arguments: String) {
    let machine = programs::machine(app);
    cx.spawn(move || machine.open(&target, &arguments), |_, _, ()| {});
}

/// Its "Clean up system files" button covers Windows.old and memory dumps.
fn open_disk_cleanup(app: &mut App, cx: &mut Cx) {
    let system = paths::system32();
    let program = system.join("cleanmgr.exe").to_string_lossy().into_owned();
    let drive = system.to_string_lossy().chars().take(2).collect::<String>();
    open(app, cx, program, format!("/d {drive}"));
}

fn look_name(look: &LookCandidate) -> &str {
    match look.kind {
        LookKind::WindowsOld => t("storage.look.windowsold.name"),
        LookKind::MemoryDump => t("storage.look.memorydump.name"),
        _ => &look.name,
    }
}

fn look_detail(look: &LookCandidate) -> String {
    let when = look.last_used_utc.map(|t| date_text(t.local(), true)).unwrap_or_default();
    let about = look.about.as_deref().unwrap_or_default();
    let key = match look.kind {
        LookKind::Installer => "storage.look.installer",
        LookKind::Duplicate => "storage.look.duplicate",
        LookKind::Installed => "storage.look.installed",
        LookKind::Unpacked => "storage.look.unpacked",
        LookKind::LargeDownload => "storage.look.largedownload",
        LookKind::Game => "storage.look.game",
        LookKind::DriverLeftover => "storage.look.driverleftover",
        LookKind::WindowsOld => "storage.look.windowsold",
        LookKind::MemoryDump => "storage.look.memorydump",
        LookKind::UnusedProgram if about == "ran" => "storage.look.unusedprogram.ran",
        LookKind::UnusedProgram => "storage.look.unusedprogram.before",
    };
    tf!(key, when, about)
}

// ------------------------------------------------------------------- the view

const PARTS: [StoragePart; 5] =
    [StoragePart::Programs, StoragePart::Windows, StoragePart::Personal, StoragePart::ProgramData, StoragePart::Other];
const ALL_COLOR: Color = rgb(0x93A0B8);
const FREE_COLOR: Color = rgb(0x262D3F);

/// Checked for colour blindness, and for contrast on the card. A part keeps its colour on every
/// drive and in every row.
fn part_color(part: StoragePart) -> Color {
    rgb([0x3987E5, 0xD95926, 0x199E70, 0xC98500, 0x66738C][part as usize])
}

fn part_name(part: Option<StoragePart>) -> &'static str {
    t(match part {
        None => "storage.everything",
        Some(StoragePart::Programs) => "storage.part.programs",
        Some(StoragePart::Windows) => "storage.part.windows",
        Some(StoragePart::Personal) => "storage.part.personal",
        Some(StoragePart::ProgramData) => "storage.part.programdata",
        Some(StoragePart::Other) => "storage.part.other",
    })
}

fn part_explained(part: Option<StoragePart>) -> &'static str {
    t(match part {
        None => "storage.everything.what",
        Some(StoragePart::Programs) => "storage.part.programs.what",
        Some(StoragePart::Windows) => "storage.part.windows.what",
        Some(StoragePart::Personal) => "storage.part.personal.what",
        Some(StoragePart::ProgramData) => "storage.part.programdata.what",
        Some(StoragePart::Other) => "storage.part.other.what",
    })
}

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.storage;
    let page = col()
        .pad_ltrb(14.0, 0.0, 14.0, 4.0)
        .gap(12.0)
        .each(state.drives.iter().map(|d| drive_card(state, d)))
        .when(!state.looks.is_empty(), || looks_card(state))
        .with(state.scanning, |(drive, bytes)| scan_line(&state.drives[drive], bytes))
        .when(!state.rows.is_empty(), || steps(state))
        .with(state.notice.as_ref(), |words| programs::note(Tone::Info, words()))
        .with(state.asking.as_ref(), |ask| question(state, ask))
        .when(!state.rows.is_empty(), || table(app));
    scroll("storage", page)
}

fn drive_card<'a>(state: &State, drive: &'a Drive) -> El<'a> {
    let facts = &drive.facts;
    let kind = match facts.is_hard_disk {
        Some(true) => t("storage.kind.hdd"),
        Some(false) => t("storage.kind.ssd"),
        None => "",
    };
    let total = facts.total_bytes.max(1) as f64;
    let used = (100.0 * drive.used() as f64 / total).round() as i64;
    let free = tf!("storage.free", size_text(facts.free_bytes), size_text(facts.total_bytes));
    let tip = |name: &str, bytes: i64| {
        let share = (1000.0 * bytes as f64 / total).round() / 10.0;
        format!("{name}: {} ({share} %)", size_text(bytes))
    };

    let mut blocks: Vec<(Color, String, i64)> = match drive.map {
        Some(_) => {
            let parts = PARTS
                .map(|p| (part_color(p), tip(part_name(Some(p)), drive.parts[p as usize]), drive.parts[p as usize]));
            parts.into_iter().filter(|b| b.2 > 0).collect()
        }
        None => vec![(ALL_COLOR, tip(part_name(None), drive.used()), drive.used())],
    };
    // The whole bar in words, for a screen reader.
    let parts = blocks.iter().map(|b| b.1.as_str()).collect::<Vec<_>>().join(", ");
    let described = format!("{} {free}. {parts}", drive.name());
    blocks.push((FREE_COLOR, tip(t("storage.part.free"), facts.free_bytes), facts.free_bytes));
    let blocks = blocks.into_iter().map(|(color, tip, bytes)| {
        stack().h(28.0).radius(4.0).bg(color).tip(tip).grow_by((bytes as f64 / total) as f32)
    });

    let head = row()
        .gap(10.0)
        .child(title(drive.name()))
        .child(faint(kind).grow())
        .child(muted(tf!("storage.used", used)))
        .child(text(free).semibold());
    let bar = row().h(28.0).gap(2.0).label(described).each(blocks);
    let shown = facts.root == state.root;
    let figure = |part: Option<StoragePart>| {
        let bytes = part.map_or(drive.used(), |p| drive.parts[p as usize]);
        figure(part, bytes, shown && state.part == part, facts.root.clone())
    };
    let figures = [None]
        .into_iter()
        .chain(PARTS.map(Some).into_iter().filter(|p| p.is_some_and(|p| drive.parts[p as usize] > 0)));
    card()
        .pad_ltrb(9.0, 16.0, 14.0, 12.0)
        .gap(12.0)
        .child(col().gap(12.0).margin(11.0, 0.0, 6.0, 0.0).child(head).child(bar))
        .when(drive.map.is_some(), || wrap().gap(6.0).each(figures.map(figure)))
}

/// A part of the drive, as a figure that can be pressed to see only that.
fn figure<'a>(part: Option<StoragePart>, bytes: i64, shown: bool, root: String) -> El<'a> {
    let p = Paint::default();
    let paint = if shown { p.bg(SURFACE_INSET).border(STROKE_STRONG) } else { p };
    let words = col().child(title(size_text(bytes))).child(muted(part_name(part)));
    let color = part.map_or(ALL_COLOR, part_color);
    row()
        .gap(10.0)
        .paint(paint)
        .hover(if shown { paint } else { p.bg(SURFACE_HOVER) })
        .radius(CORNER_CONTROL)
        .pad_xy(11.0, 8.0)
        .role(Role::Tab(shown))
        .tip(part_explained(part))
        .child(stack().w(5.0).radius(3.0).bg(color).align_self(Align::Stretch))
        .child(words)
        .on_click(move |app, _| show_part(app, &root, part))
}

fn scan_line(drive: &Drive, bytes: i64) -> El<'_> {
    let used = drive.used().max(1);
    let words = tf!("storage.scanning", drive.name(), size_text(bytes.max(1)), size_text(used));
    col()
        .gap(8.0)
        .margin(2.0, 4.0, 0.0, 6.0)
        .child(muted(words).wrapped())
        .child(progress(Some(bytes as f32 / used as f32)))
}

fn small(button: El<'_>) -> El<'_> {
    button.pad_xy(10.0, 5.0).size(FONT_DETAIL)
}

fn looks_card(state: &State) -> El<'_> {
    let looks = &state.looks;
    let many = sure(looks).count();
    let all = || {
        let words = tf!("storage.look.all", many, size_text(bytes_of(sure(looks))));
        small(button(words)).on_click(|app, _| app.pages.storage.asking = Some(Ask::RecycleAll))
    };
    let head = row()
        .gap(12.0)
        .child(section(t("storage.look.title")).tip(t("storage.look.why")).grow())
        .child(text(tf!("storage.look.summary", size_text(bytes_of(looks.iter())))).semibold())
        .when(many > 1, all);
    card()
        .pad_ltrb(20.0, 14.0, 14.0, 10.0)
        .gap(6.0)
        .child(head)
        .child(muted(t("storage.look.blurb")).size(FONT_DETAIL).wrapped())
        .each(looks.iter().map(look_row))
}

fn look_row(look: &LookCandidate) -> El<'_> {
    let name = look_name(look);
    let words = col().child(text(name).tip(look.path.as_str())).child(faint(look_detail(look)).wrapped());
    let act = |label: &str| small(button(label.to_string())).min_w(180.0).label(format!("{label}: {name}"));
    let action = if look.goes_to_bin() {
        let look = look.clone();
        Some(act(t("storage.look.recycle")).on_click(move |app, cx| recycle(app, cx, vec![look.clone()], false)))
    } else if look.needs_windows_cleanup() {
        Some(act(t("storage.look.diskcleanup")).tip(t("storage.look.diskcleanup.tip")).on_click(open_disk_cleanup))
    } else if let Some(number) = steam_number(look) {
        let link = format!("steam://uninstall/{number}");
        Some(act(t("storage.look.uninstall")).on_click(move |app, cx| open(app, cx, link.clone(), String::new())))
    } else if let (LookKind::UnusedProgram, Some(id)) = (look.kind, look.id.clone()) {
        Some(act(t("storage.look.showapp")).on_click(move |app, cx| apps::show_app(app, cx, &id)))
    } else {
        None
    };
    let show = || {
        let path = look.path.clone();
        let label = t("storage.reveal");
        let button = small(ghost(label)).label(format!("{label}: {name}"));
        button.on_click(move |app, cx| reveal(app, cx, path.clone()))
    };
    row()
        .gap(12.0)
        .pad_xy(0.0, 4.0)
        .key(&look.path)
        .child(words.grow())
        .child(text(size_text(look.bytes)).semibold().w(90.0).text_align(Align::End))
        .child(row().gap(6.0).when(look.kind != LookKind::UnusedProgram, show).with(action, |a| a))
}

/// Asked here rather than in a dialog, above the table it is about.
fn question<'a>(state: &State, ask: &Ask) -> El<'a> {
    let cancel = || ghost(t("storage.bin.cancel")).on_click(|app, _| app.pages.storage.asking = None);
    let ask_row = |tone, words: El<'a>, yes: El<'a>| -> El<'a> {
        let words = words.wrapped().grow();
        banner(tone).margin(0.0, 0.0, 0.0, 0.0).gap(14.0).child(words).child(yes).child(cancel())
    };
    match ask {
        Ask::EmptyBin { root, bytes } => ask_row(
            Tone::Warn,
            muted(tf!("storage.bin.question", size_text(*bytes), root.trim_end_matches('\\'))),
            danger(t("storage.bin.confirm")).on_click(empty_bin),
        ),
        Ask::RecycleAll => ask_row(
            Tone::Info,
            {
                let looks = &state.looks;
                muted(tf!("storage.look.all.question", sure(looks).count(), size_text(bytes_of(sure(looks)))))
            },
            button(t("storage.look.all.confirm")).on_click(|app, cx| {
                let wanted = sure(&app.pages.storage.looks).cloned().collect();
                recycle(app, cx, wanted, true);
            }),
        ),
    }
}

fn steps(state: &State) -> El<'_> {
    let drive = state.root.trim_end_matches('\\');
    let first = format!("{drive}  ·  {}", part_name(state.part));
    let folders = state.path.iter().map(|f| name_of(&f.path).to_string());
    let last = state.path.len();
    let step = |(depth, name): (usize, String)| {
        let name = text(name).size(FONT_LEAD);
        let step = if depth == last {
            name.semibold()
        } else {
            let hover = Paint::default().fg(TEXT);
            row().color(ACCENT_BRIGHT).hover(hover).semibold().child(name).on_click(move |app, _| go_up(app, depth))
        };
        let arrow = || text("›").size(FONT_LEAD).color(FAINT).margin(9.0, 0.0, 9.0, 0.0);
        row().when(depth > 0, arrow).child(step)
    };
    let steps = wrap().each([first].into_iter().chain(folders).enumerate().map(step));
    row().margin(2.0, 6.0, 14.0, 0.0).child(steps.grow()).child(text(size_text(state.total)).size(FONT_LEAD).semibold())
}

const COLUMNS: [f32; 4] = [150.0, 66.0, 84.0, 150.0];

fn table(app: &App) -> El<'_> {
    let state = &app.pages.storage;
    let [bar, share, size, buttons] = COLUMNS;
    let head = row()
        .gap(14.0)
        .margin(14.0, 2.0, 14.0, 8.0)
        .child(faint(t("storage.column.name")).grow())
        .child(col().w(bar))
        .child(faint(t("storage.column.share")).w(share).text_align(Align::End))
        .child(faint(t("storage.column.size")).w(size).text_align(Align::End))
        .child(col().w(buttons));
    let total = state.drives.iter().find(|d| d.facts.root == state.root).map_or(0, |d| d.facts.total_bytes);
    let largest = state.rows.first().map_or(0, |r| r.entry.bytes);
    let rows = state.rows.iter().map(|row| {
        let program = row.program.as_deref().and_then(|id| app.pages.apps.row(id));
        col().child(stack().h(1.0).bg(STROKE_SOFT)).child(table_row(&row.entry, program, largest, total))
    });
    card().pad_xy(6.0, 8.0).child(head).each(rows)
}

fn table_row<'a>(entry: &'a StorageEntry, program: Option<&'a AppRow>, largest: i64, total: i64) -> El<'a> {
    let [bar, share, size, buttons] = COLUMNS;
    let color = part_color(entry.part);
    let is_file = entry.node.as_ref().is_some_and(|n| n.is_file);
    let picture = match program.and_then(|p| p.icon.as_ref()) {
        Some(icon) => image(icon, 26.0, 26.0),
        None => icon(if is_file { icons::FILE } else { icons::FOLDER }, 20.0).color(color),
    };
    let detail: &str = match (entry.path.is_empty(), entry.items) {
        (false, _) => &entry.path,
        (_, 0) => t("storage.row.unread.what"),
        _ => t("storage.row.small.what"),
    };
    let name = row_name(entry, program);
    let words = col().gap(1.0).child(text(name.clone()).semibold()).child(faint(detail).tip(detail));
    let what = row().gap(13.0).child(row().w(26.0).h(26.0).justify(Align::Center).child(picture)).child(words.grow());

    let fraction = if largest > 0 { entry.bytes as f32 / largest as f32 } else { 0.0 };
    let percent = if total > 0 { 100.0 * entry.bytes as f64 / total as f64 } else { 0.0 };
    let empty = || {
        let (root, bytes) = (entry.path.chars().take(3).collect::<String>(), entry.bytes);
        small(danger(t("storage.bin.empty"))).on_click(move |app, _| {
            app.pages.storage.asking = Some(Ask::EmptyBin { root: root.clone(), bytes });
        })
    };
    let show = || {
        let path = entry.path.clone();
        let label = t("storage.reveal");
        let glyph = icon(icons::FOLDER, 16.0).color(MUTED);
        let button = button_of(Look::Ghost, glyph).pad_xy(8.0, 6.0).tip(label).label(format!("{label}: {name}"));
        button.on_click(move |app, cx| reveal(app, cx, path.clone()))
    };
    let opens = can_open(entry);
    let end = row()
        .gap(6.0)
        .w(buttons)
        .justify(Align::End)
        .when(program.is_none() && is_bin(entry), empty)
        .with(program, |p| {
            let id = p.app.id.clone();
            small(button(t("storage.manage"))).on_click(move |app, cx| apps::show_app(app, cx, &id))
        })
        .when(!entry.path.is_empty(), show)
        .child(muted(if opens { "›" } else { "" }).size(FONT_LEAD).w(12.0));

    let line = row()
        .gap(14.0)
        .hover(Paint::default().bg(SURFACE_HOVER))
        .radius(8.0)
        .pad_xy(14.0, 9.0)
        .margin(0.0, 1.0, 0.0, 1.0)
        .key(&entry.path)
        .child(what.grow())
        // Its length against the largest row; its colour is the part it belongs to.
        .child(progress(Some(fraction)).color(color).w(bar).h(8.0).tip(part_name(Some(entry.part))))
        .child(muted(format!("{percent:.1} %")).w(share).text_align(Align::End))
        .child(text(size_text(entry.bytes)).semibold().w(size).text_align(Align::End))
        .child(end);
    if !opens {
        return line;
    }
    let folder = entry.clone();
    line.label(name.clone()).on_click(move |app, _| open_folder(app, folder.clone()))
}

/// Names for what nobody should have to look up. The path stays under them.
fn row_name(entry: &StorageEntry, program: Option<&AppRow>) -> String {
    if let Some(program) = program {
        return program.app.name.clone();
    }
    if entry.items > 0 {
        return tf!("storage.row.small", entry.items);
    }
    let name = name_of(&entry.path);
    let key = match name.to_ascii_lowercase().as_str() {
        "" => "storage.row.unread",
        "pagefile.sys" => "storage.row.pagefile",
        "hiberfil.sys" => "storage.row.hiberfil",
        "swapfile.sys" => "storage.row.swapfile",
        "$recycle.bin" => "storage.row.recyclebin",
        "temp" if is_temp_folder(&entry.path) => "storage.row.temp",
        _ => return name.into(),
    };
    t(key).into()
}

fn is_temp_folder(path: &str) -> bool {
    // Windows often gives this folder by its short name, and the scan never does.
    let Ok(temp) = std::fs::canonicalize(std::env::temp_dir()) else { return false };
    path.to_lowercase() == temp.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use nostos_apps::apps::disk_scan::DiskNode;
    use nostos_core::Timestamp;

    use super::super::programs::fake::{Fake, Made};
    use super::*;

    const GB: i64 = 1 << 30;

    fn file(name: &str, gigabytes: i64) -> Arc<DiskNode> {
        let bytes = gigabytes * GB;
        Arc::new(DiskNode { name: name.into(), bytes, is_file: true, children: vec![], small_items: 0, small_bytes: 0 })
    }

    /// A folder with these in it, and so many small things that come to `small` gigabytes.
    fn with_small<const N: usize>(name: &str, items: i32, small: i64, inside: [Arc<DiskNode>; N]) -> Arc<DiskNode> {
        let mut children = inside.to_vec();
        children.sort_by_key(|c| std::cmp::Reverse(c.bytes));
        let bytes = children.iter().map(|c| c.bytes).sum::<i64>() + small * GB;
        let small_bytes = small * GB;
        Arc::new(DiskNode { name: name.into(), bytes, is_file: false, children, small_items: items, small_bytes })
    }

    fn folder<const N: usize>(name: &str, inside: [Arc<DiskNode>; N]) -> Arc<DiskNode> {
        with_small(name, 0, 0, inside)
    }

    fn drive_c() -> Arc<DiskNode> {
        let game =
            folder("steamapps", [folder("common", [folder("Game", [file("game.pak", 120)])]), file("cache.bin", 2)]);
        let documents = folder("Documents", [file("thesis.docx", 1), folder("Old game", [file("old.exe", 9)])]);
        let chat = folder("Chat", [file("chat.exe", 4)]);
        let local = with_small("Local", 30, 1, [folder("Docker", [file("disk.vhdx", 60)]), chat]);
        let app_data = folder("AppData", [local, folder("Roaming", [folder("Editor", [file("cache", 20)])])]);
        let videos = folder("Videos", [folder("Holiday", [file("beach.mp4", 70)]), file("clip.mp4", 10)]);
        let me = folder("me", [videos, documents, app_data, folder("Projects", [file("big.iso", 25)])]);
        folder(
            r"C:\",
            [
                folder("Windows", [folder("WinSxS", [file("a.dll", 20)]), folder("System32", [file("b.dll", 15)])]),
                file("pagefile.sys", 10),
                folder(
                    "Program Files",
                    [folder("Steam", [game, file("steam.dll", 3)]), folder("Unregistered", [file("tool.exe", 5)])],
                ),
                folder("Users", [me, folder("other", [file("x", 5)])]),
                with_small("Stuff", 500, 2, [file("backup.zip", 18)]),
            ],
        )
    }

    fn look(kind: LookKind, name: &str, gigabytes: i64, id: Option<&str>, about: Option<&str>) -> LookCandidate {
        LookCandidate {
            kind,
            name: name.into(),
            path: format!(r"C:\Users\me\Downloads\{name}"),
            bytes: gigabytes * GB,
            last_used_utc: Timestamp::parse("2026-03-07T12:00:00Z"),
            id: id.map(Into::into),
            about: about.map(Into::into),
        }
    }

    pub fn a_pc() -> Made {
        use StoragePart::*;
        let place = |part, path, open| StoragePlace::new(part, path, open);
        Made {
            drives: vec![DriveFacts {
                root: r"C:\".into(),
                is_hard_disk: Some(false),
                total_bytes: 1000 * GB,
                free_bytes: 590 * GB,
                is_system: true,
            }],
            places: vec![
                place(Windows, r"C:\Windows", 1),
                place(Windows, r"C:\pagefile.sys", 0),
                place(Personal, r"C:\Users\me\Videos", 0),
                place(Personal, r"C:\Users\me\Documents", 0),
                place(ProgramData, r"C:\Users\me\AppData", 2),
                place(Other, r"C:\Program Files", 1),
                place(Other, r"C:\Users", 1),
                place(Other, r"C:\Users\me", 1),
            ],
            trees: HashMap::from([(r"C:\", drive_c())]),
            looks: vec![
                look(LookKind::Game, "Old Game", 60, Some("steam:440"), None),
                look(LookKind::Duplicate, "a (1).exe", 3, None, Some("a.exe")),
                look(LookKind::Installed, "app-setup.exe", 1, None, Some("App")),
                look(LookKind::LargeDownload, "big.iso", 5, None, None),
                look(LookKind::MemoryDump, "MEMORY.DMP", 2, None, None),
                look(LookKind::UnusedProgram, "The Game", 120, Some("machine:The Game"), Some("ran")),
            ],
            ..Default::default()
        }
    }

    pub fn programs() -> apps::State {
        apps::State::with_programs(&[
            ("Steam", r"C:\Program Files\Steam"),
            ("The Game", r"C:\Program Files\Steam\steamapps\common\Game"),
            ("Old Game", r"C:\Users\me\Documents\Old game"),
            ("Chat", r"C:\Users\me\AppData\Local\Chat"),
            ("Elsewhere", r"D:\Elsewhere"),
        ])
    }

    fn loaded() -> (App, Cx, Fake) {
        let (mut app, mut cx, fake) = App::on_machine(a_pc());
        app.pages.apps = programs();
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        fake.calls();
        (app, cx, fake)
    }

    /// The names in the table with their gigabytes.
    fn rows(app: &App) -> Vec<(String, i64)> {
        let name = |r: &Row| row_name(&r.entry, r.program.as_deref().and_then(|id| app.pages.apps.row(id)));
        app.pages.storage.rows.iter().map(|r| (name(r), r.entry.bytes / GB)).collect()
    }

    fn open_named(app: &mut App, name: &str) {
        let at = rows(app).iter().position(|(n, _)| n == name).unwrap();
        open_folder(app, app.pages.storage.rows[at].entry.clone());
    }

    fn row(name: &str, gigabytes: i64) -> (String, i64) {
        (name.into(), gigabytes)
    }

    #[test]
    fn every_byte_is_in_one_row_largest_first_and_programs_go_by_their_name() {
        let (app, _, _) = loaded();
        assert_eq!(
            rows(&app),
            [
                row("The Game", 120),
                row("Videos", 80),
                row("Docker", 60),
                row("Projects", 25),
                row("Stuff", 20),
                row("WinSxS", 20),
                row("Editor", 20),
                row("System32", 15),
                row("Paging file", 10),
                row("Could not be read", 10),
                row("Old Game", 9),
                row("Steam", 5),
                row("Unregistered", 5),
                row("other", 5),
                row("Chat", 4),
                row("thesis.docx", 1),
                row("30 smaller items", 1),
            ]
        );
        let state = &app.pages.storage;
        assert_eq!(state.total, 410 * GB);
        assert_eq!(state.drives[0].parts.map(|b| b / GB), [138, 45, 81, 81, 65]);
        assert!(state.cancel.is_none() && state.scanning.is_none());
    }

    #[test]
    fn a_part_filters_the_table_and_a_folder_opens_with_a_way_back() {
        let (mut app, _, _) = loaded();
        show_part(&mut app, r"C:\", Some(StoragePart::Personal));
        assert_eq!(rows(&app), [row("Videos", 80), row("thesis.docx", 1)]);
        open_named(&mut app, "Videos");
        assert_eq!(rows(&app), [row("Holiday", 70), row("clip.mp4", 10)]);
        open_named(&mut app, "Holiday");
        open_named(&mut app, "beach.mp4");
        assert_eq!(app.pages.storage.path.len(), 2, "a file does not open");
        go_up(&mut app, 1);
        assert_eq!(rows(&app)[0], row("Holiday", 70));
        go_up(&mut app, 0);
        assert_eq!(rows(&app)[0], row("Videos", 80));

        // Inside a program its rows come to its own size, without the game that lives in it.
        show_part(&mut app, r"C:\", None);
        open_named(&mut app, "Steam");
        assert_eq!(rows(&app), [row("steam.dll", 3), row("steamapps", 2)]);
        assert_eq!(app.pages.storage.total, 5 * GB);

        show_part(&mut app, r"C:\", Some(StoragePart::ProgramData));
        let last = &app.pages.storage.rows.last().unwrap().entry;
        assert!(last.items == 30 && !can_open(last) && last.path.is_empty());
    }

    #[test]
    fn past_fifty_rows_the_rest_share_the_last_one() {
        let mut made = a_pc();
        let many: Vec<_> = (1..=60).map(|i| file(&format!("{i}.bin"), i)).rev().collect();
        let bytes = many.iter().map(|f| f.bytes).sum();
        let top = DiskNode { name: "C".into(), bytes, is_file: false, children: many, small_items: 5, small_bytes: 0 };
        made.trees = HashMap::from([(r"C:\", Arc::new(top))]);
        made.drives[0].free_bytes = made.drives[0].total_bytes - bytes;
        let (mut app, mut cx, _) = App::on_machine(made);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        let rows = rows(&app);
        assert_eq!((rows.len(), &rows[0], &rows[50]), (51, &row("60.bin", 60), &row("10 smaller items", 55)));
    }

    #[test]
    fn it_is_scanned_once_and_again_only_when_programs_came_or_went() {
        let (mut app, mut cx, fake) = loaded();
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(fake.calls().is_empty());

        app.pages.apps = apps::State::with_programs(&[("Steam", r"C:\Program Files\Steam")]);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(fake.calls(), ["drives"]);
        assert_eq!(rows(&app)[0], row("Steam", 125));
    }

    #[test]
    fn folders_the_list_finds_later_are_sorted_in_without_another_scan() {
        let (mut app, mut cx, fake) = App::on_machine(a_pc());
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(app.pages.storage.drives[0].parts[0], 0);
        app.pages.apps = programs();
        cx.fire_timers(&mut app);
        cx.settle(&mut app);
        assert_eq!(app.pages.storage.drives[0].parts[0], 138 * GB);
        assert_eq!(fake.calls(), ["drives"]);
    }

    #[test]
    fn a_newer_scan_takes_over_and_a_drive_that_fails_holds_nothing_up() {
        let mut made = a_pc();
        let second = DriveFacts { root: r"D:\".into(), is_system: false, ..made.drives[0].clone() };
        made.drives.insert(0, second);
        let (mut app, mut cx, _) = App::on_machine(made);
        app.pages.apps = programs();
        opened(&mut app, &mut cx);
        let first = app.pages.storage.cancel.clone().unwrap();
        reload(&mut app, &mut cx);
        assert!(first.is_cancelled());
        cx.settle(&mut app);
        let state = &app.pages.storage;
        assert_eq!(state.root, r"C:\", "the system drive first");
        assert!(state.drives[0].map.is_none() && state.drives[1].map.is_some());
        assert!(state.cancel.is_none() && !app.activity.is_running());
    }

    #[test]
    fn the_recycle_bin_is_emptied_only_after_saying_what_that_costs() {
        let (mut app, mut cx, fake) = loaded();
        let bin = |path: &str| StorageEntry { path: path.into(), ..app.pages.storage.rows[0].entry.clone() };
        assert!(is_bin(&bin(r"C:\$RECYCLE.BIN")) && !is_bin(&bin(r"C:\Bin")));
        assert_eq!(row_name(&bin(r"C:\$Recycle.Bin"), None), "Recycle Bin");

        empty_bin(&mut app, &mut cx);
        assert!(fake.calls().is_empty(), "nobody was asked");
        for (stays, says) in [
            (false, "Recycle Bin emptied: 38 GB freed."),
            (
                true,
                "The Recycle Bin could not be emptied. Something in it may be in use; try again, or empty it from the desktop.",
            ),
        ] {
            fake.made().bin_stays = stays;
            app.pages.storage.asking = Some(Ask::EmptyBin { root: r"C:\".into(), bytes: 38 * GB });
            empty_bin(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(fake.calls(), [r"empty C:\", "drives"], "and what is there now is read again");
            assert_eq!(app.pages.storage.notice.as_ref().unwrap()(), says);
        }
    }

    #[test]
    fn worth_a_look_takes_only_what_is_sure_when_it_takes_all() {
        let (mut app, mut cx, fake) = loaded();
        let names = |app: &App| app.pages.storage.looks.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        let all: Vec<_> = sure(&app.pages.storage.looks).cloned().collect();
        fake.made().cannot_recycle = vec![r"C:\Users\me\Downloads\app-setup.exe"];
        recycle(&mut app, &mut cx, all, true);
        cx.settle(&mut app);
        let path = |name: &str| format!(r"recycle C:\Users\me\Downloads\{name}");
        assert_eq!(fake.calls(), [path("a (1).exe"), path("app-setup.exe")]);
        assert_eq!(names(&app), ["Old Game", "app-setup.exe", "big.iso", "MEMORY.DMP", "The Game"]);
        let says = |app: &App| app.pages.storage.notice.as_ref().unwrap()();
        assert_eq!(says(&app), "1 of 2 items went to the Recycle Bin; the others may be in use.");

        let one = app.pages.storage.looks[2].clone();
        recycle(&mut app, &mut cx, vec![one], false);
        cx.settle(&mut app);
        assert_eq!(says(&app), "big.iso is in the Recycle Bin. Empty the bin to get the space back.");
    }

    #[test]
    fn each_look_says_what_is_known_about_it() {
        let details: Vec<_> = a_pc().looks.iter().map(look_detail).collect();
        assert_eq!(details[0], "Steam game, last played 7 March 2026");
        assert_eq!(details[1], "A second copy of a.exe in Downloads");
        assert_eq!(details[5], "Program, last opened 7 March 2026");
        assert_eq!(steam_number(&look(LookKind::Game, "", 1, Some("steam:440"), None)), Some(440));
        for id in ["epic:440", "steam:440/../x", "steam:-1", "440"] {
            assert_eq!(steam_number(&look(LookKind::Game, "", 1, Some(id), None)), None, "{id}");
        }
    }
}
