//! The rules behind the System check: what the facts mean for somebody who wants a game to run
//! well. Each is a fact of the machine that can be read without guessing and has a known effect,
//! and most cannot be fixed by software: a BIOS switch, a cable, a second memory stick.

use std::time::Duration;

use nostos_core::localization::{Arg, get};
use nostos_core::text::{contains_ignore_case, strip_prefix_ignore_case};

use super::health_history::{
    BatterySample, DriveSample, HealthHistory, battery_trend, drive_trend, percent_of_new, years,
};
use super::system_facts::*;
use crate::date::DateOnly;
use crate::number::whole;

/// How a check came out. Declared worst first, which is the order the page lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckStatus {
    /// Costing performance now, and fixable.
    Problem,
    /// A trade-off, or something worth a look; not wrong as it stands.
    Consider,
    /// Checked, and nothing to do.
    Good,
    /// Could not be read on this machine.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckActionKind {
    /// Opens a page of Windows' own Settings, or a control panel, by a fixed name.
    OpenSettings,
    /// Opens a web page: a GPU maker's driver download.
    OpenWeb,
    /// Shows the matching row on the Tweaks tab, where it can be changed and undone.
    ShowTweak,
    /// Runs a measurement the page does not take on its own, because it costs time or data.
    RunTest,
    /// Opens another page of Nostos, by its key: the one where the problem is dealt with.
    OpenPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckAction {
    pub kind: CheckActionKind,
    pub target: &'static str,
    /// String-table key for the button.
    pub label_key: &'static str,
}

/// One line on the page. Carries string-table keys and arguments rather than sentences, so the
/// page can be re-read in another language without the machine being read again.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckResult {
    /// The check, "memory.speed". Titles and explanations are keyed by it.
    pub id: String,
    pub status: CheckStatus,
    /// Which of the check's sentences applies, "below".
    pub outcome: String,
    /// Fills that sentence. A text starting with "@" is a string-table key, for a word that has to
    /// be translated; several are joined by " → ". See [`CheckResult::words`].
    pub args: Vec<Arg>,
    pub action: Option<CheckAction>,
}

impl CheckAction {
    pub(crate) const fn new(kind: CheckActionKind, target: &'static str, label_key: &'static str) -> Self {
        Self { kind, target, label_key }
    }

    pub(crate) const fn settings(target: &'static str, label_key: &'static str) -> Self {
        Self::new(CheckActionKind::OpenSettings, target, label_key)
    }

    pub(crate) const fn tweak(target: &'static str, label_key: &'static str) -> Self {
        Self::new(CheckActionKind::ShowTweak, target, label_key)
    }
}

macro_rules! args {
    ($($arg:expr),* $(,)?) => {
        vec![$(nostos_core::localization::Arg::from($arg)),*]
    };
}
pub(crate) use args;

pub const UNREADABLE: &str = "unreadable";

impl CheckResult {
    pub(crate) fn new(id: &str, status: CheckStatus, outcome: &str, args: Vec<Arg>) -> Self {
        Self { id: id.to_string(), status, outcome: outcome.to_string(), args, action: None }
    }

    pub(crate) fn unknown(id: &str) -> Self {
        Self::new(id, CheckStatus::Unknown, UNREADABLE, Vec::new())
    }

    pub(crate) fn with(mut self, action: impl Into<Option<CheckAction>>) -> Self {
        self.action = action.into();
        self
    }

    pub fn title_key(&self) -> String {
        format!("check.{}.title", self.id)
    }

    /// Why the check exists, the same whatever it found.
    pub fn why_key(&self) -> String {
        format!("check.{}.why", self.id)
    }

    pub fn finding_key(&self) -> String {
        if self.outcome == UNREADABLE {
            "check.unreadable".to_string()
        } else {
            format!("check.{}.{}", self.id, self.outcome)
        }
    }

    /// What to do about it. Present for most outcomes that are not Good.
    pub fn fix_key(&self) -> String {
        format!("check.{}.{}.fix", self.id, self.outcome)
    }

    /// The arguments with every "@key" turned into its words in the current language.
    pub fn words(&self) -> Vec<Arg> {
        let word = |part: &str| part.strip_prefix('@').map_or(part, get).to_string();
        let words = |arg: &Arg| match arg {
            Arg::Text(t) if t.starts_with('@') => t.split(" → ").map(word).collect::<Vec<_>>().join(" → ").into(),
            other => other.clone(),
        };
        self.args.iter().map(words).collect()
    }
}

/// The checks in the order they are listed within a status, most consequential first.
pub const IDS: [&str; 19] = [
    "display.adapter",
    "display.refresh",
    "memory.channels",
    "memory.speed",
    "memory.amount",
    "gpu.link",
    "gpu.driver",
    "power.plan",
    "windows.pagefile",
    "storage.health",
    "storage.wear",
    "backup.files",
    "battery.health",
    "battery.wear",
    "storage.free",
    "storage.games",
    "windows.gamemode",
    "windows.recording",
    "windows.hags",
];

pub fn evaluate(facts: &SystemFacts, today: DateOnly) -> Vec<CheckResult> {
    let gpus = facts.gpus.as_deref();
    let memory = facts.memory.as_ref();
    let (drives, batteries) = (facts.drive_health.as_deref(), facts.batteries.as_deref());
    let (history, windows) = (facts.history.as_ref(), facts.windows.as_ref());

    let mut results = vec![display_adapter(facts)];
    results.extend(refresh(facts.displays.as_deref()));
    results.push(channels(memory));
    results.push(speed(memory));
    results.push(amount(memory));
    results.extend(link(gpus));
    results.extend(driver(gpus, today));
    results.push(power(facts.power.as_ref()));
    results.push(paging_file(memory));
    results.extend(drive_health_checks(drives));
    results.extend(drive_wear_checks(drives, history));
    results.push(backup(facts.backup.as_ref(), today));
    results.extend(battery_checks(batteries));
    results.extend(battery_wear_checks(batteries, history));
    results.push(free_space(facts.drives.as_deref()));
    results.extend(libraries(facts.libraries.as_deref(), facts.drives.as_deref()));
    results.push(game_mode(windows));
    results.push(recording(windows));
    results.push(scheduling(windows));

    // Stable, so the order above survives within each status.
    results.sort_by_key(|r| r.status);
    results
}

// ---------------------------------------------------------------- drive and battery health

const DISKS_SETTINGS: CheckAction = CheckAction::settings("ms-settings:disksandvolumes", "check.action.disks");

/// Each drive's own report on itself. A drive warns before it fails far more often than it fails
/// without warning, and Windows keeps the warning in a place only special tools look.
///
/// Args: the drive's label, life used, temperature, its letters (stable, so an open row stays
/// open across a re-check), hours powered on, and the count the outcome is about.
pub fn drive_health_checks(drives: Option<&[DriveHealth]>) -> Vec<CheckResult> {
    const ID: &str = "storage.health";
    let Some(drives) = drives else { return vec![CheckResult::unknown(ID)] };
    drives.iter().map(|d| drive_health(ID, d)).collect()
}

fn drive_health(id: &str, d: &DriveHealth) -> CheckResult {
    use CheckStatus::*;
    let label = DriveSample::key_of(d);
    if !d.readable {
        return CheckResult::new(id, Unknown, "nodata", args![label, "", "", &d.letters, 0, 0]);
    }

    let some = |n: Option<i64>| n.filter(|&n| n > 0);
    let life = d.life_used_percent.map_or("–".to_string(), |used| format!("{used}%"));
    let temperature = d.temperature_c.map_or("–".to_string(), |t| format!("{t} °C"));
    let hot = if d.is_ssd == Some(false) { 55 } else { 70 };
    let spare =
        d.available_spare_percent.zip(d.spare_threshold_percent).filter(|&(spare, least)| least > 0 && spare < least);
    let used = d.life_used_percent.unwrap_or(0);

    let (status, outcome, count) = if d.failure_predicted == Some(true) || d.critical_warning.is_some_and(|w| w > 0) {
        (Problem, "failing", 0)
    } else if some(d.pending).is_some() || (some(d.media_errors).is_some() && !d.is_nvme) {
        (Problem, "badsectors", d.pending.unwrap_or(0) + d.media_errors.unwrap_or(0))
    } else if let Some((spare, _)) = spare {
        (Problem, "spare", spare.into())
    } else if used >= 100 {
        (Problem, "wornout", used.into())
    } else if used >= 80 {
        (Consider, "worn", used.into())
    } else if let Some(count) = some(d.reallocated) {
        (Consider, "reallocated", count)
    } else if let Some(count) = some(d.media_errors) {
        (Consider, "errors", count)
    } else if let Some(t) = d.temperature_c.filter(|&t| t >= hot) {
        (Consider, "hot", t.into())
    } else {
        (Good, if d.life_used_percent.is_none() { "okdisk" } else { "ok" }, 0)
    };
    let action = (!matches!(outcome, "errors" | "hot" | "ok" | "okdisk")).then_some(DISKS_SETTINGS);
    let hours = d.power_on_hours.unwrap_or(0);
    CheckResult::new(id, status, outcome, args![label, life, temperature, &d.letters, hours, count]).with(action)
}

/// A laptop battery against itself when new. Below about 80% the running time people notice has
/// gone; below half it is the reason the laptop dies in a meeting. Nothing for a desktop.
///
/// Args: label, percent of new, Wh now, Wh new (stable), charge cycles.
pub fn battery_checks(batteries: Option<&[BatteryHealth]>) -> Vec<CheckResult> {
    const ID: &str = "battery.health";
    let wh = |mwh: i64| (mwh as f64 / 100.0).round_ties_even() / 10.0;
    batteries
        .unwrap_or_default()
        .iter()
        .map(|b| {
            if !b.is_known() {
                return CheckResult::unknown(ID);
            }
            let (full, design) = (b.full_charge_milliwatt_hours, b.design_milliwatt_hours);
            let percent = percent_of_new(full, design);
            let (status, outcome) = match percent {
                ..50 => (CheckStatus::Problem, "poor"),
                50..80 => (CheckStatus::Consider, "worn"),
                _ => (CheckStatus::Good, "ok"),
            };
            let cycles = b.cycle_count.unwrap_or(0);
            CheckResult::new(
                ID,
                status,
                outcome,
                args![BatterySample::key_of(b), percent, wh(full), wh(design), cycles],
            )
        })
        .collect()
}

/// Which way each drive is going, from the readings kept day by day. One reading says how a
/// drive is; only a series says whether it is getting worse, and that decides between "keep an
/// eye on it" and "back it up tonight". No row while the trend has nothing to say.
///
/// Args: label, days compared, life used then, the drive's key (stable), life used now, years
/// left at this rate, and the count the outcome is about.
pub fn drive_wear_checks(drives: Option<&[DriveHealth]>, history: Option<&HealthHistory>) -> Vec<CheckResult> {
    const ID: &str = "storage.wear";
    let (Some(drives), Some(history)) = (drives, history) else { return Vec::new() };
    let row = |d: &DriveHealth| {
        let key = DriveSample::key_of(d);
        let t = drive_trend(history.drives.iter().filter(|s| s.drive == key))?;
        let (status, outcome, count, action) = if t.new_unreadable > 0 {
            (CheckStatus::Problem, "damage", t.new_unreadable, Some(DISKS_SETTINGS))
        } else if t.new_reallocated > 0 {
            (CheckStatus::Consider, "reallocating", t.new_reallocated, Some(DISKS_SETTINGS))
        } else if t.years_left? < 1.0 {
            (CheckStatus::Consider, "fast", 0, None)
        } else {
            (CheckStatus::Good, "rate", 0, None)
        };
        let left = t.years_left.map(years).unwrap_or_default();
        let args = args![&key, t.days, t.life_from.unwrap_or(0), &key, t.life_to.unwrap_or(0), left, count];
        Some(CheckResult::new(ID, status, outcome, args).with(action))
    };
    drives.iter().filter(|d| d.readable).filter_map(row).collect()
}

/// Points of capacity a year past which wear is faster than age alone explains.
const FAST_BATTERY_WEAR: f64 = 15.0;

/// How fast a laptop battery is losing capacity. Five to ten points a year is ordinary; much
/// faster usually means it sits at 100% on the charger, which most laptops can stop.
///
/// Args: label, days compared, percent then, the battery's key (stable), percent now, points
/// lost a year.
pub fn battery_wear_checks(batteries: Option<&[BatteryHealth]>, history: Option<&HealthHistory>) -> Vec<CheckResult> {
    const ID: &str = "battery.wear";
    let (Some(batteries), Some(history)) = (batteries, history) else { return Vec::new() };
    let row = |b: &BatteryHealth| {
        let key = BatterySample::key_of(b);
        let t = battery_trend(history.batteries.iter().filter(|s| s.battery == key))?;
        let per_year = t.points_per_year?;
        let (status, outcome) =
            if per_year >= FAST_BATTERY_WEAR { (CheckStatus::Consider, "fast") } else { (CheckStatus::Good, "normal") };
        Some(CheckResult::new(
            ID,
            status,
            outcome,
            args![key, t.days, t.percent_from, key, t.percent_to, whole(per_year)],
        ))
    };
    batteries.iter().filter(|b| b.is_known()).filter_map(row).collect()
}

/// File History, Windows' own copy to a drive of your choosing: local, no account, no cloud. The
/// shell folder is its control panel.
const FILE_HISTORY_PANEL: &str = "shell:::{F6B6E965-E9B2-444B-9286-10C9152EDBC5}";
const FILE_HISTORY: CheckAction = CheckAction::settings(FILE_HISTORY_PANEL, "check.action.filehistory");
const BACKUP_SETTINGS: CheckAction = CheckAction::settings("ms-settings:backup", "check.action.backup");

/// The three folders whose loss people feel, in the order they are named.
pub const BACKUP_FOLDERS: [&str; 3] = ["Desktop", "Documents", "Pictures"];

/// File History that has not written anything for this long has stopped, usually because its
/// drive is unplugged.
const BACKUP_STALE: Duration = Duration::from_secs(14 * 86_400);

/// Whether anything keeps a copy of the user's own files. Every drive warning on this page ends
/// in "back it up", and a drive can fail without warning.
///
/// Args: what backs up (names, or the folders missing), the date of the last copy, "", "backup".
pub fn backup(backup: Option<&BackupFacts>, today: DateOnly) -> CheckResult {
    const ID: &str = "backup.files";
    let Some(b) = backup else { return CheckResult::unknown(ID) };

    let row = |status, outcome, what: String, when: Arg| {
        CheckResult::new(ID, status, outcome, vec![what.into(), when, "".into(), "backup".into()])
    };
    let missing: Vec<_> =
        BACKUP_FOLDERS.into_iter().filter(|f| !b.one_drive_folders.iter().any(|o| o.eq_ignore_ascii_case(f))).collect();
    let last = b.file_history_last_utc.map_or(Arg::from(""), Arg::from);
    let fresh = b.file_history && b.file_history_last_utc.is_none_or(|last| last > today.start_utc() - BACKUP_STALE);

    if missing.is_empty() {
        row(CheckStatus::Good, "onedrive", String::new(), "".into())
    } else if fresh {
        row(CheckStatus::Good, "filehistory", String::new(), last)
    } else if !b.backup_apps.is_empty() {
        row(CheckStatus::Good, "app", b.backup_apps.join(", "), "".into())
    } else if !b.one_drive_folders.is_empty() {
        row(CheckStatus::Consider, "partial", missing.join(", "), "".into()).with(BACKUP_SETTINGS)
    } else if b.file_history {
        row(CheckStatus::Consider, "stale", String::new(), last).with(FILE_HISTORY)
    } else {
        row(CheckStatus::Problem, "none", String::new(), "".into()).with(FILE_HISTORY)
    }
}

// ---------------------------------------------------------------- display

const DISPLAY_SETTINGS: CheckAction = CheckAction::settings("ms-settings:display-advanced", "check.action.display");

/// The monitor plugged into the motherboard while a graphics card sits unused: the most
/// expensive mistake on this page, and an easy one, since the ports are next to each other.
///
/// Not judged on a machine with a battery: a laptop with two GPUs drives its screen from the
/// integrated one by design and hands frames across.
fn display_adapter(facts: &SystemFacts) -> CheckResult {
    const ID: &str = "display.adapter";
    let displays = facts.displays.as_deref().unwrap_or_default();
    let Some(primary) = displays.iter().find(|d| d.is_primary).or(displays.first()) else {
        return CheckResult::unknown(ID);
    };

    let gpus = facts.gpus.as_deref().unwrap_or_default();
    if let Some(basic) = gpus.iter().find(|g| is_basic_driver(&g.name)) {
        return CheckResult::new(ID, CheckStatus::Problem, "basic", args![]).with(driver_page(&basic.instance_id));
    }

    let laptop = facts.power.as_ref().is_some_and(|p| p.has_battery);
    if !laptop
        && is_integrated(&primary.adapter_name, &primary.adapter_device_id)
        && let Some(card) = gpus.iter().find(|g| is_discrete(&g.name, &g.instance_id))
    {
        return CheckResult::new(ID, CheckStatus::Problem, "integrated", args![&primary.adapter_name, &card.name]);
    }
    CheckResult::new(ID, CheckStatus::Good, "connected", args![&primary.adapter_name])
}

/// A display running below the fastest rate it offers at its resolution. Windows sets a new
/// monitor to 60 Hz more often than not, and nothing ever says so.
///
/// A difference of one is not a difference: 59 and 60 are the same NTSC-derived rate reported
/// two ways.
fn refresh(displays: Option<&[DisplayFacts]>) -> Vec<CheckResult> {
    const ID: &str = "display.refresh";
    let displays = displays.unwrap_or_default();
    if displays.is_empty() {
        return vec![CheckResult::unknown(ID)];
    }

    let several = displays.len() > 1;
    let row = |d: &DisplayFacts| {
        let which = if several { display_number(&d.name) } else { "" };
        let args = args![d.current_hz, d.max_hz, format!("{}×{}", d.width, d.height), which];
        if d.max_hz > d.current_hz + 1 {
            CheckResult::new(ID, CheckStatus::Problem, if several { "low.n" } else { "low" }, args)
                .with(DISPLAY_SETTINGS)
        } else {
            CheckResult::new(ID, CheckStatus::Good, if several { "max.n" } else { "max" }, args)
        }
    };
    let (primary, others): (Vec<_>, Vec<_>) = displays.iter().partition(|d| d.is_primary);
    primary.into_iter().chain(others).map(row).collect()
}

/// `\\.\DISPLAY2` -> "2": Windows' own number for it, the one Settings shows.
fn display_number(name: &str) -> &str {
    let digits = &name[name.trim_end_matches(|c: char| c.is_ascii_digit()).len()..];
    if digits.is_empty() { name } else { digits }
}

// ---------------------------------------------------------------- memory

fn installed(memory: Option<&MemoryFacts>) -> Vec<&MemoryModule> {
    memory.map(|m| m.modules.iter().filter(|m| m.size_bytes > 0).collect()).unwrap_or_default()
}

/// One memory module, which on a desktop means one channel: half the memory bandwidth the
/// processor was built for. Soldered LPDDR is wired across several channels whatever the module
/// count says.
fn channels(memory: Option<&MemoryFacts>) -> CheckResult {
    const ID: &str = "memory.channels";
    match installed(memory).as_slice() {
        [] => CheckResult::unknown(ID),
        all if all.iter().any(|m| is_low_power(m.kind)) => {
            CheckResult::new(ID, CheckStatus::Good, "soldered", args![kind_name(all[0].kind)])
        }
        [only] => CheckResult::new(ID, CheckStatus::Problem, "single", args![gigabytes(only.size_bytes)]),
        all => CheckResult::new(ID, CheckStatus::Good, "multi", args![all.len()]),
    }
}

/// Memory running below the speed it is sold at.
///
/// Memory sold as DDR4-3600 starts at a standard speed such as 2133 until its profile (XMP, EXPO
/// or DOCP) is switched on in the BIOS. The firmware's own "speed" usually reports what the
/// module is running at, not what it was sold as, so the rated speed is also read from the part
/// number, which for most kits spells it out.
fn speed(memory: Option<&MemoryFacts>) -> CheckResult {
    const ID: &str = "memory.speed";
    let modules = installed(memory);
    let speeds = modules.iter().map(|m| if m.configured_mts > 0 { m.configured_mts } else { m.speed_mts });
    let Some(running) = speeds.filter(|&s| s > 0).min() else { return CheckResult::unknown(ID) };

    let kind = modules[0].kind;
    let name = kind_name(kind);
    if is_low_power(kind) {
        return CheckResult::new(ID, CheckStatus::Good, "rated", args![running, name]);
    }

    let from_part = modules.iter().filter_map(|m| rated_speed_from_part_number(m.part_number.as_deref()?)).max();
    let rated = modules.iter().map(|m| m.speed_mts).chain(from_part).max().unwrap_or(0);
    if f64::from(rated) > f64::from(running) * 1.02 {
        CheckResult::new(ID, CheckStatus::Problem, "below", args![running, rated, name])
    } else if from_part.is_none() && jedec_base(kind).is_some_and(|standard| running <= standard) {
        CheckResult::new(ID, CheckStatus::Consider, "standard", args![running, name])
    } else {
        CheckResult::new(ID, CheckStatus::Good, "rated", args![running, name])
    }
}

fn amount(memory: Option<&MemoryFacts>) -> CheckResult {
    const ID: &str = "memory.amount";
    let installed: i64 = installed(memory).iter().map(|m| m.size_bytes).sum();
    let bytes = if installed > 0 { installed } else { memory.map_or(0, |m| m.total_physical_bytes) };
    if bytes <= 0 {
        return CheckResult::unknown(ID);
    }
    let gigabytes = gigabytes(bytes);
    let (status, outcome) = match gigabytes {
        ..8 => (CheckStatus::Problem, "low"),
        8..16 => (CheckStatus::Consider, "some"),
        _ => (CheckStatus::Good, "enough"),
    };
    CheckResult::new(ID, status, outcome, args![gigabytes])
}

fn paging_file(memory: Option<&MemoryFacts>) -> CheckResult {
    const ID: &str = "windows.pagefile";
    match memory.and_then(|m| m.has_paging_file) {
        None => CheckResult::unknown(ID),
        Some(false) => CheckResult::new(ID, CheckStatus::Problem, "off", args![])
            .with(CheckAction::settings("SystemPropertiesPerformance.exe", "check.action.pagefile")),
        Some(true) => CheckResult::new(ID, CheckStatus::Good, "on", args![]),
    }
}

/// Common rated speeds, so a number in a part number is only read as a speed when it is one: a
/// capacity or a batch code must not be mistaken for it.
const KNOWN_SPEEDS: [i32; 39] = [
    1600, 1866, 2133, 2400, 2666, 2667, 2800, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3800, 3866, 4000, 4133, 4266,
    4400, 4600, 4800, 5000, 5200, 5600, 6000, 6200, 6400, 6600, 6800, 7000, 7200, 7400, 7600, 7800, 8000, 8200, 8400,
    8800,
];

/// 3600 from "F4-3600C16-8GVKC", nothing from "M378A1K43CB2-CTD".
fn rated_speed_from_part_number(part: &str) -> Option<i32> {
    part.split(|c: char| !c.is_ascii_digit())
        .filter(|run| run.len() == 4)
        .filter_map(|run| run.parse().ok())
        .filter(|speed| KNOWN_SPEEDS.contains(speed))
        .max()
}

/// The highest speed a module of this kind usually runs at without its profile.
fn jedec_base(kind: i32) -> Option<i32> {
    match kind {
        0x18 => Some(1600), // DDR3
        0x1A => Some(2666), // DDR4
        0x22 => Some(4800), // DDR5
        _ => None,
    }
}

fn is_low_power(kind: i32) -> bool {
    matches!(kind, 0x1B..=0x1E | 0x23)
}

fn kind_name(kind: i32) -> &'static str {
    match kind {
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "",
    }
}

const GIGABYTE: i64 = 1 << 30;

fn gigabytes(bytes: i64) -> i32 {
    (bytes as f64 / GIGABYTE as f64).round_ties_even() as i32
}

// ---------------------------------------------------------------- graphics card

fn cards(gpus: &[GpuFacts]) -> impl Iterator<Item = &GpuFacts> {
    gpus.iter().filter(|g| is_discrete(&g.name, &g.instance_id))
}

/// A card running on fewer PCI Express lanes than it has: the wrong slot, or a slot sharing lanes
/// with an M.2 drive.
///
/// The generation is reported but never judged: a card at idle drops to a lower one to save
/// power, and the reading is taken at idle. Lanes are not dropped the same way.
fn link(gpus: Option<&[GpuFacts]>) -> Vec<CheckResult> {
    const ID: &str = "gpu.link";
    let Some(gpus) = gpus else { return vec![CheckResult::unknown(ID)] };
    let row = |g: &GpuFacts| {
        let (width, max) = (g.link_width.filter(|&w| w > 0)?, g.max_link_width.filter(|&w| w > 0)?);
        let speed = generation(g.link_speed);
        Some(if width < max {
            CheckResult::new(ID, CheckStatus::Problem, "narrow", args![&g.name, width, max])
        } else if g.link_speed.zip(g.max_link_speed).is_some_and(|(now, most)| now < most) {
            CheckResult::new(ID, CheckStatus::Good, "idle", args![&g.name, width, speed, generation(g.max_link_speed)])
        } else {
            CheckResult::new(ID, CheckStatus::Good, "full", args![&g.name, width, speed])
        })
    };
    cards(gpus).filter_map(row).collect()
}

/// PCIe link speed code to the generation people know it by: 3 -> "3.0".
fn generation(code: Option<i32>) -> String {
    code.filter(|c| (1..=6).contains(c)).map_or("?".to_string(), |c| format!("{c}.0"))
}

/// A graphics driver more than a year old. New games are tuned for in new drivers; but a working
/// older driver is not a fault, so this is a suggestion rather than a problem.
fn driver(gpus: Option<&[GpuFacts]>, today: DateOnly) -> Vec<CheckResult> {
    const ID: &str = "gpu.driver";
    let Some(gpus) = gpus else { return vec![CheckResult::unknown(ID)] };
    let row = |g: &GpuFacts| {
        let date = g.driver_date?;
        let (now, then) = (today.civil(), date.civil());
        let months = (now.year - then.year) * 12 + now.month as i32 - then.month as i32;
        let mut args = args![&g.name, g.driver_version.as_deref().unwrap_or_default(), date.to_string()];
        Some(if months > 12 {
            args.push(months.into());
            CheckResult::new(ID, CheckStatus::Consider, "old", args).with(driver_page(&g.instance_id))
        } else {
            CheckResult::new(ID, CheckStatus::Good, "recent", args)
        })
    };
    cards(gpus).filter_map(row).collect()
}

/// The maker's driver download page, chosen by the PCI vendor id.
fn driver_page(instance_id: &str) -> Option<CheckAction> {
    let page = match vendor(instance_id)? {
        Vendor::Nvidia => "https://www.nvidia.com/en-us/drivers/",
        Vendor::Amd => "https://www.amd.com/en/support/download/drivers.html",
        Vendor::Intel => "https://www.intel.com/content/www/us/en/download-center/home.html",
    };
    Some(CheckAction::new(CheckActionKind::OpenWeb, page, "check.action.driver"))
}

enum Vendor {
    Nvidia,
    Amd,
    Intel,
}

fn vendor(device_id: &str) -> Option<Vendor> {
    let id = device_id.to_ascii_uppercase();
    match id.split_once("VEN_")?.1.get(..4)? {
        "10DE" => Some(Vendor::Nvidia),
        "1002" => Some(Vendor::Amd),
        "8086" => Some(Vendor::Intel),
        _ => None,
    }
}

/// A graphics card rather than graphics built into the processor.
///
/// Every NVIDIA adapter is one. An AMD adapter is integrated when it is named the way the Ryzen
/// ones are, and a card otherwise. An Intel adapter is a card only when it is an Arc with a model
/// number: the Core Ultra processors' own graphics are also called Arc, without one.
pub fn is_discrete(name: &str, device_id: &str) -> bool {
    match vendor(device_id) {
        Some(Vendor::Nvidia) => !is_basic_driver(name),
        Some(Vendor::Amd) => !is_basic_driver(name) && !is_amd_integrated(name),
        Some(Vendor::Intel) => is_intel_card(name),
        None => false,
    }
}

pub fn is_integrated(name: &str, device_id: &str) -> bool {
    match vendor(device_id) {
        Some(Vendor::Intel) => !is_intel_card(name),
        Some(Vendor::Amd) => is_amd_integrated(name),
        _ => false,
    }
}

pub fn is_basic_driver(name: &str) -> bool {
    contains_ignore_case(name, "Basic Display") || contains_ignore_case(name, "Basic Render")
}

/// What follows each `needle` in `text`.
fn after<'a>(text: &'a str, needle: &'a str) -> impl Iterator<Item = &'a str> {
    text.match_indices(needle).map(|(at, _)| &text[at + needle.len()..])
}

/// How many digits `text` starts with.
fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// "AMD Radeon(TM) Graphics", "Radeon(TM) 780M", "Radeon Vega 8 Graphics".
fn is_amd_integrated(name: &str) -> bool {
    let name = name.to_lowercase();
    ["radeon graphics", "radeon(tm) graphics", "radeon vega"].iter().any(|part| name.contains(part))
        || after(&name, "radeon(tm) ").any(|rest| digits(rest) == 3 && rest[3..].starts_with('m'))
        || after(&name, "vega ").any(|rest| digits(rest) > 0 && rest[digits(rest)..].starts_with(" graphics"))
}

/// "Intel(R) Arc(TM) A770 Graphics", "Arc B580".
fn is_intel_card(name: &str) -> bool {
    let name = name.to_lowercase();
    let model = |rest: &str| rest.starts_with(['a', 'b']) && digits(&rest[1..]) >= 3;
    after(&name, "arc ").any(model) || after(&name, "arc(tm) ").any(model)
}

// ---------------------------------------------------------------- power

/// a1841308-3541-4fab-bc81-f71556f20b4a
const POWER_SAVER: u128 = 0xa1841308_3541_4fab_bc81_f71556f20b4a;

fn power(power: Option<&PowerFacts>) -> CheckResult {
    const ID: &str = "power.plan";
    const SETTINGS: CheckAction = CheckAction::settings("ms-settings:powersleep", "check.action.power");
    let Some(p) = power else { return CheckResult::unknown(ID) };
    if p.active_scheme == POWER_SAVER {
        CheckResult::new(ID, CheckStatus::Problem, "saver", args![&p.scheme_name]).with(SETTINGS)
    } else if p.on_battery {
        CheckResult::new(ID, CheckStatus::Consider, "battery", args![&p.scheme_name]).with(SETTINGS)
    } else {
        CheckResult::new(ID, CheckStatus::Good, "plan", args![&p.scheme_name])
    }
}

// ---------------------------------------------------------------- storage

/// The Windows drive nearly full: updates, the paging file and shader caches all want room on it.
///
/// Judged in gigabytes, not as a percentage: 9% of a 2 TB drive is 180 GB. A large game's update
/// can want tens of gigabytes to unpack into, which is where the second threshold comes from.
fn free_space(drives: Option<&[DriveFacts]>) -> CheckResult {
    const ID: &str = "storage.free";
    let Some(system) = drives.unwrap_or_default().iter().find(|d| d.is_system).filter(|d| d.total_bytes > 0) else {
        return CheckResult::unknown(ID);
    };
    let percent = (100.0 * system.free_bytes as f64 / system.total_bytes as f64).round_ties_even() as i32;
    let (status, outcome) = if system.free_bytes < 20 * GIGABYTE {
        (CheckStatus::Problem, "low")
    } else if system.free_bytes < 50 * GIGABYTE || percent < 5 {
        (CheckStatus::Consider, "tight")
    } else {
        (CheckStatus::Good, "ok")
    };
    let action = (status != CheckStatus::Good)
        .then_some(CheckAction::settings("ms-settings:storagesense", "check.action.storage"));
    CheckResult::new(ID, status, outcome, args![gigabytes(system.free_bytes), percent, &system.root]).with(action)
}

/// A game library on a hard disk: long loading screens, and stutter in games that stream their
/// world from disk as you move through it.
fn libraries(libraries: Option<&[GameLibrary]>, drives: Option<&[DriveFacts]>) -> Option<CheckResult> {
    const ID: &str = "storage.games";
    let (Some(libraries), Some(drives)) = (libraries, drives) else { return Some(CheckResult::unknown(ID)) };

    let with_games: Vec<_> = libraries.iter().filter(|l| l.games > 0).collect();
    if with_games.is_empty() {
        return None;
    }
    let on_hard_disk =
        |l: &GameLibrary| drives.iter().find(|d| strip_prefix_ignore_case(&l.path, &d.root).is_some())?.is_hard_disk;
    let games = |list: &[&GameLibrary]| list.iter().map(|l| l.games).sum::<i32>();

    let slow: Vec<_> = with_games.iter().copied().filter(|l| on_hard_disk(l) == Some(true)).collect();
    Some(if !slow.is_empty() {
        let list: Vec<_> = slow.iter().map(|l| format!("{} ({}, {})", l.path, l.launcher, l.games)).collect();
        CheckResult::new(ID, CheckStatus::Consider, "hdd", args![list.join(", "), games(&slow)])
    } else if with_games.iter().all(|l| on_hard_disk(l).is_none()) {
        CheckResult::unknown(ID)
    } else {
        CheckResult::new(ID, CheckStatus::Good, "ssd", args![with_games.len(), games(&with_games)])
    })
}

// ---------------------------------------------------------------- Windows settings

/// On or off, with the tweak that changes it where it is not as it should be.
fn setting(id: &str, on: Option<bool>, wanted: bool, tweak: &'static str) -> CheckResult {
    let Some(on) = on else { return CheckResult::unknown(id) };
    let outcome = if on { "on" } else { "off" };
    if on == wanted {
        CheckResult::new(id, CheckStatus::Good, outcome, args![])
    } else {
        CheckResult::new(id, CheckStatus::Consider, outcome, args![])
            .with(CheckAction::tweak(tweak, "check.action.tweak"))
    }
}

fn game_mode(windows: Option<&WindowsFacts>) -> CheckResult {
    setting("windows.gamemode", windows.and_then(|w| w.game_mode_on), true, "shell.game-mode")
}

/// Background recording: the Xbox Game Bar keeping the last few minutes of every game, all the
/// time, on the GPU's video encoder and the disk. Worth having if you use it.
fn recording(windows: Option<&WindowsFacts>) -> CheckResult {
    setting("windows.recording", windows.and_then(|w| w.background_recording_on), false, "gamedvr.user-capture-off")
}

fn scheduling(windows: Option<&WindowsFacts>) -> CheckResult {
    const ID: &str = "windows.hags";
    match windows {
        Some(w) if w.hardware_scheduling_on.is_none() => CheckResult::new(ID, CheckStatus::Unknown, "unset", args![])
            .with(CheckAction::settings("ms-settings:display-advancedgraphics", "check.action.graphics")),
        _ => setting(ID, windows.and_then(|w| w.hardware_scheduling_on), true, "graphics.hags"),
    }
}

/// Every target an action may open. A result carries its target as data, and only these are ever
/// started: the page cannot be talked into launching anything else.
pub const ALLOWED_SETTINGS: [&str; 16] = [
    "ms-settings:display-advanced",
    "ms-settings:display-advancedgraphics",
    "ms-settings:powersleep",
    "ms-settings:storagesense",
    "ms-settings:backup",
    FILE_HISTORY_PANEL,
    "ms-settings:disksandvolumes",
    "ms-settings:privacy-webcam",
    "ms-settings:privacy-microphone",
    "ms-settings:privacy-location",
    "ms-settings:privacy",
    "windowsdefender://coreisolation",
    "windowsdefender://network",
    "windowsdefender://threat",
    "UserAccountControlSettings.exe",
    "SystemPropertiesPerformance.exe",
];

#[cfg(test)]
mod tests;
