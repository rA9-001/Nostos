//! What drives, batteries and starts of Windows looked like over time. Windows keeps only the
//! present for the first two and a few weeks of the last, so a trend needs a record of its own.

use std::fs::File;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use nostos_core::Timestamp;
use nostos_core::json::null_default;
use nostos_core::time::{TICKS_PER_SECOND, zulu};
use serde::{Deserialize, Serialize};

use super::system_facts::{BatteryHealth, DriveHealth};
use crate::date::DateOnly;
use crate::file;
use crate::number::{tenths, whole};
use crate::watch::problems::keep_last;

/// One drive's own health report on one day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveSample {
    pub day: DateOnly,
    /// The model and letters, "Samsung SSD 980 (C:)": how the same drive is found again.
    pub drive: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub life_used: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_errors: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reallocated: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<i64>,
    pub failing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spare: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spare_threshold: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hours: Option<i64>,
}

/// One battery on one day: what it holds when full, against what it held new.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BatterySample {
    pub day: DateOnly,
    pub battery: String,
    pub full_mwh: i64,
    pub design_mwh: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycles: Option<i32>,
}

/// One start of Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BootSample {
    #[serde(with = "zulu")]
    pub start_utc: Timestamp,
    /// "full", "fast" (Fast Startup) or "resume" (from hibernation).
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware_seconds: Option<f64>,
    /// From Windows starting to sign-in, including any wait at the sign-in screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_sign_in_seconds: Option<f64>,
    /// From sign-in until the PC had settled: what the programs that start with Windows cost.
    /// Only the watcher measures it, since it is the one thing running at sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready_seconds: Option<f64>,
    /// The startup programs that were switched on at the time, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub programs: Option<Vec<String>>,
}

/// Written by the app (when the System check or the Startup page reads) and by the watcher
/// (daily, and once at each sign-in), always through [`HealthHistory::update`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HealthHistory {
    #[serde(deserialize_with = "null_default")]
    pub drives: Vec<DriveSample>,
    #[serde(deserialize_with = "null_default")]
    pub batteries: Vec<BatterySample>,
    #[serde(deserialize_with = "null_default")]
    pub boots: Vec<BootSample>,
}

/// Which way a drive is going, from its history.
#[derive(Clone, Debug, PartialEq)]
pub struct DriveTrend {
    /// Days between the first and last reading compared.
    pub days: i32,
    /// Rated life used at the first reading.
    pub life_from: Option<i32>,
    /// Rated life used now.
    pub life_to: Option<i32>,
    /// At the rate it has been wearing, years until 100%; `None` when it has not measurably worn.
    pub years_left: Option<f64>,
    /// Unreadable sectors that appeared over the period.
    pub new_unreadable: i64,
    /// Sectors replaced with spares over the period.
    pub new_reallocated: i64,
}

/// Which way a battery is going.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryTrend {
    pub days: i32,
    pub percent_from: i32,
    pub percent_to: i32,
    pub points_per_year: Option<f64>,
}

impl DriveSample {
    pub fn key_of(d: &DriveHealth) -> String {
        if d.letters.is_empty() { d.name.clone() } else { format!("{} ({})", d.name, d.letters) }
    }

    pub fn of(d: &DriveHealth, day: DateOnly) -> Self {
        Self {
            day,
            drive: Self::key_of(d),
            life_used: d.life_used_percent,
            media_errors: d.media_errors,
            reallocated: d.reallocated,
            pending: d.pending,
            failing: d.failure_predicted == Some(true) || d.critical_warning.is_some_and(|w| w > 0),
            spare: d.available_spare_percent,
            spare_threshold: d.spare_threshold_percent,
            hours: d.power_on_hours,
        }
    }

    /// Sectors it could not read: pending ones, and media errors.
    pub fn unreadable(&self) -> i64 {
        self.pending.unwrap_or(0) + self.media_errors.unwrap_or(0)
    }

    pub fn spare_low(&self) -> bool {
        matches!((self.spare, self.spare_threshold), (Some(spare), Some(least)) if least > 0 && spare < least)
    }
}

impl BatterySample {
    pub fn key_of(b: &BatteryHealth) -> &str {
        b.name.as_deref().filter(|n| !n.is_empty()).unwrap_or("Battery")
    }

    pub fn of(b: &BatteryHealth, day: DateOnly) -> Self {
        Self {
            day,
            battery: Self::key_of(b).to_string(),
            full_mwh: b.full_charge_milliwatt_hours,
            design_mwh: b.design_milliwatt_hours,
            cycles: b.cycle_count,
        }
    }

    /// Percent of what it held new, at most 100.
    pub fn percent(&self) -> i32 {
        percent_of_new(self.full_mwh, self.design_mwh)
    }
}

pub(super) fn percent_of_new(full: i64, design: i64) -> i32 {
    if design <= 0 { 0 } else { (100.0 * full.min(design) as f64 / design as f64).round_ties_even() as i32 }
}

impl BatteryHealth {
    pub(super) fn is_known(&self) -> bool {
        self.design_milliwatt_hours > 0 && self.full_charge_milliwatt_hours > 0
    }
}

impl HealthHistory {
    pub const FILE_NAME: &str = "health.json";
    /// A little over a year: enough to see wear that moves a percent a season.
    const KEEP_DAYS: i32 = 400;
    const MAX_BOOTS: usize = 200;

    /// Today's reading of each drive that reports its health; a second one today replaces the first.
    pub fn with_drives(mut self, day: DateOnly, drives: &[DriveHealth]) -> Self {
        let today: Vec<_> = drives.iter().filter(|d| d.readable).map(|d| DriveSample::of(d, day)).collect();
        if !today.is_empty() {
            self.drives.retain(|s| {
                s.day >= day.add_days(-Self::KEEP_DAYS) && !(s.day == day && today.iter().any(|t| t.drive == s.drive))
            });
            self.drives.extend(today);
            self.drives.sort_by_key(|s| s.day);
        }
        self
    }

    pub fn with_batteries(mut self, day: DateOnly, batteries: &[BatteryHealth]) -> Self {
        let today: Vec<_> = batteries.iter().filter(|b| b.is_known()).map(|b| BatterySample::of(b, day)).collect();
        if !today.is_empty() {
            self.batteries.retain(|s| {
                s.day >= day.add_days(-Self::KEEP_DAYS)
                    && !(s.day == day && today.iter().any(|t| t.battery == s.battery))
            });
            self.batteries.extend(today);
            self.batteries.sort_by_key(|s| s.day);
        }
        self
    }

    /// Starts read from Windows' log, merged with those already kept. A start already kept keeps
    /// what only the watcher knows (how long until the PC was ready, which programs ran).
    pub fn with_boots(mut self, boots: impl IntoIterator<Item = BootSample>) -> Self {
        const SAME: i64 = 60 * TICKS_PER_SECOND;
        for mut boot in boots {
            match self.boots.iter_mut().find(|b| (b.start_utc.0 - boot.start_utc.0).abs() < SAME) {
                Some(kept) => {
                    boot.ready_seconds = boot.ready_seconds.or(kept.ready_seconds);
                    boot.programs = boot.programs.or_else(|| kept.programs.take());
                    boot.to_sign_in_seconds = boot.to_sign_in_seconds.or(kept.to_sign_in_seconds);
                    boot.firmware_seconds = boot.firmware_seconds.or(kept.firmware_seconds);
                    *kept = boot;
                }
                None => self.boots.push(boot),
            }
        }
        self.boots.sort_by_key(|b| b.start_utc);
        keep_last(&mut self.boots, Self::MAX_BOOTS);
        self
    }

    /// Empty when the file is missing, torn or unreadable.
    pub fn read(path: &Path) -> Self {
        file::read(path)
    }

    /// Reads, changes and writes the file, one process at a time, so that neither the app nor the
    /// watcher loses the other's samples. Nothing is written when nothing changed.
    pub fn update(path: &Path, change: impl FnOnce(Self) -> Self) -> Self {
        let _lock = lock(path);
        let before = Self::read(path);
        let after = change(before.clone());
        if after != before {
            file::write(path, &after, false);
        }
        after
    }
}

/// Holds `health.json.lock` until dropped. Gives up after five seconds, or when it cannot be
/// written: a lost sample is better than no answer.
fn lock(path: &Path) -> Option<File> {
    let lock = File::create(file::beside(path, ".lock")).ok()?;
    let until = Instant::now() + Duration::from_secs(5);
    while lock.try_lock().is_err() {
        if Instant::now() >= until {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
    Some(lock)
}

/// Less history than this says nothing about a rate: one percent of wear is a step, not a trend.
const MIN_DAYS: i32 = 30;

/// The first and last of `samples`, and the days between them, once there are enough.
fn span<'a, T>(samples: impl Iterator<Item = &'a T> + Clone, day: fn(&T) -> DateOnly) -> Option<(&'a T, &'a T, i32)> {
    let first = samples.clone().min_by_key(|s| day(s))?;
    let last = samples.max_by_key(|s| day(s))?;
    let days = day(last).day_number() - day(first).day_number();
    (days >= MIN_DAYS).then_some((first, last, days))
}

/// The trend over everything kept for one drive, or `None` with less than a month of it.
pub fn drive_trend<'a>(samples: impl Iterator<Item = &'a DriveSample> + Clone) -> Option<DriveTrend> {
    let (first, last, days) = span(samples, |s| s.day)?;
    let years_left = match (first.life_used, last.life_used) {
        (Some(from), Some(to)) if to > from => {
            let per_day = f64::from(to - from) / f64::from(days);
            Some((f64::from(100 - to) / per_day / 365.25).max(0.0))
        }
        _ => None,
    };
    Some(DriveTrend {
        days,
        life_from: first.life_used,
        life_to: last.life_used,
        years_left,
        new_unreadable: (last.unreadable() - first.unreadable()).max(0),
        new_reallocated: (last.reallocated.unwrap_or(0) - first.reallocated.unwrap_or(0)).max(0),
    })
}

/// The battery's trend, or `None` with less than a month of history.
pub fn battery_trend<'a>(samples: impl Iterator<Item = &'a BatterySample> + Clone) -> Option<BatteryTrend> {
    let (first, last, days) = span(samples, |s| s.day)?;
    let (from, to) = (first.percent(), last.percent());
    Some(BatteryTrend {
        days,
        percent_from: from,
        percent_to: to,
        points_per_year: (from > to).then(|| f64::from(from - to) * 365.25 / f64::from(days)),
    })
}

/// What got worse between two readings of the same drive, in the order that matters most. Wear
/// and temperature are not on the list: they move slowly, or back and forth, and are no reason
/// to interrupt anyone.
pub fn worse(before: &DriveSample, now: &DriveSample) -> Option<&'static str> {
    if now.failing && !before.failing {
        Some("failing")
    } else if now.unreadable() > before.unreadable() {
        Some("damage")
    } else if now.spare_low() && !before.spare_low() {
        Some("spare")
    } else if now.reallocated.unwrap_or(0) > before.reallocated.unwrap_or(0) {
        Some("reallocated")
    } else {
        None
    }
}

/// "3.5" years, rounded the way people say it: whole years past five, halves below.
pub fn years(years: f64) -> String {
    if years >= 5.0 { whole(years) } else { tenths((years * 2.0).round_ties_even() / 2.0) }
}

#[cfg(test)]
mod tests;
