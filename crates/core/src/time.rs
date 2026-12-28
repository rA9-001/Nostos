//! Points in time, in the resolution and the text format the files on disk already use.

use std::fmt;
use std::ops::{Add, Sub};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 100-nanosecond steps per second, the resolution of Windows and of the journal.
pub const TICKS_PER_SECOND: i64 = 10_000_000;
const UNIX_TO_FILETIME: i64 = 11_644_473_600 * TICKS_PER_SECOND;

/// A moment in UTC, in 100 ns ticks since 1970.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);

/// A calendar date and time, with no zone of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Civil {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 100 ns steps within the second.
    pub ticks: u32,
}

/// Minutes to add to UTC for local time at a given moment. This crate has no Windows in it, so
/// the program says how (see `nostos_sys::time::init`); until it does, local time is UTC.
static LOCAL_OFFSET: OnceLock<fn(Timestamp) -> i32> = OnceLock::new();

pub fn set_local_offset(provider: fn(Timestamp) -> i32) {
    let _ = LOCAL_OFFSET.set(provider);
}

impl Timestamp {
    pub fn now() -> Self {
        SystemTime::now().into()
    }

    pub fn from_unix_seconds(s: i64) -> Self {
        Self(s * TICKS_PER_SECOND)
    }

    pub fn unix_seconds(self) -> i64 {
        self.0.div_euclid(TICKS_PER_SECOND)
    }

    pub fn from_filetime(ticks: i64) -> Self {
        Self(ticks - UNIX_TO_FILETIME)
    }

    pub fn to_filetime(self) -> i64 {
        self.0 + UNIX_TO_FILETIME
    }

    pub fn utc(self) -> Civil {
        let days = self.0.div_euclid(86_400 * TICKS_PER_SECOND);
        let rest = self.0.rem_euclid(86_400 * TICKS_PER_SECOND);
        let (year, month, day) = civil_from_days(days);
        let s = (rest / TICKS_PER_SECOND) as u32;
        Civil {
            year,
            month,
            day,
            hour: s / 3600,
            minute: s / 60 % 60,
            second: s % 60,
            ticks: (rest % TICKS_PER_SECOND) as u32,
        }
    }

    pub fn local_offset_minutes(self) -> i32 {
        LOCAL_OFFSET.get().map_or(0, |f| f(self))
    }

    /// The date and time a clock on the wall shows.
    pub fn local(self) -> Civil {
        Self(self.0 + i64::from(self.local_offset_minutes()) * 60 * TICKS_PER_SECOND).utc()
    }

    /// Time since `earlier`, or zero when `earlier` is in the future.
    pub fn since(self, earlier: Self) -> Duration {
        ticks_to_duration((self.0 - earlier.0).max(0))
    }

    /// Accepts every shape the files hold: with or without a fraction, `Z`, an offset or no zone.
    pub fn parse(text: &str) -> Option<Self> {
        let b = text.trim().as_bytes();
        let num = |from: usize, len: usize| -> Option<i64> {
            let part = b.get(from..from + len)?;
            part.iter().try_fold(0i64, |n, c| c.is_ascii_digit().then(|| n * 10 + i64::from(c - b'0')))
        };
        let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
        if b[4] != b'-' || b[7] != b'-' || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
            return None;
        }
        let mut ticks = days_from_civil(y as i32, mo as u32, d as u32) * 86_400 * TICKS_PER_SECOND;
        if b.len() == 10 {
            return Some(Self(ticks));
        }
        let (h, mi) = (num(11, 2)?, num(14, 2)?);
        let mut i = 16;
        let mut s = 0;
        if b.get(i) == Some(&b':') {
            s = num(17, 2)?;
            i = 19;
        }
        ticks += (h * 3600 + mi * 60 + s) * TICKS_PER_SECOND;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let mut scale = TICKS_PER_SECOND / 10;
            while let Some(c) = b.get(i).filter(|c| c.is_ascii_digit()) {
                ticks += i64::from(c - b'0') * scale;
                scale /= 10;
                i += 1;
            }
        }
        match b.get(i) {
            None | Some(b'Z' | b'z') => {}
            Some(sign @ (b'+' | b'-')) => {
                let offset = (num(i + 1, 2)? * 60 + num(i + 4, 2)?) * 60 * TICKS_PER_SECOND;
                ticks -= if *sign == b'+' { offset } else { -offset };
            }
            _ => return None,
        }
        Some(Self(ticks))
    }
}

impl Civil {
    pub fn date(self) -> (i32, u32, u32) {
        (self.year, self.month, self.day)
    }

    /// Days since 1970-01-01, for counting days between two dates.
    pub fn day_number(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// 0 = Sunday, as in .NET's DayOfWeek.
    pub fn weekday(self) -> u32 {
        (self.day_number() + 4).rem_euclid(7) as u32
    }

    /// Reads this as a UTC date and time.
    pub fn as_utc(self) -> Timestamp {
        let s = i64::from(self.hour * 3600 + self.minute * 60 + self.second);
        Timestamp((self.day_number() * 86_400 + s) * TICKS_PER_SECOND + i64::from(self.ticks))
    }
}

pub fn ticks_to_duration(ticks: i64) -> Duration {
    Duration::from_nanos(ticks.max(0) as u64 * 100)
}

pub fn duration_to_ticks(d: Duration) -> i64 {
    (d.as_nanos() / 100) as i64
}

// Howard Hinnant's calendar algorithms.
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((i64::from(m) + 9) % 12) + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

impl From<SystemTime> for Timestamp {
    fn from(t: SystemTime) -> Self {
        match t.duration_since(UNIX_EPOCH) {
            Ok(d) => Self(duration_to_ticks(d)),
            Err(e) => Self(-duration_to_ticks(e.duration())),
        }
    }
}

impl Add<Duration> for Timestamp {
    type Output = Self;
    fn add(self, d: Duration) -> Self {
        Self(self.0 + duration_to_ticks(d))
    }
}

impl Sub<Duration> for Timestamp {
    type Output = Self;
    fn sub(self, d: Duration) -> Self {
        Self(self.0 - duration_to_ticks(d))
    }
}

/// `2026-12-17T22:34:36.1234567+00:00`, the form the journal has always been written in.
impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = self.utc();
        write!(f, "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", c.year, c.month, c.day, c.hour, c.minute, c.second)?;
        if c.ticks != 0 {
            f.write_str(format!(".{:07}", c.ticks).trim_end_matches('0'))?;
        }
        f.write_str("+00:00")
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("'{text}' is not a date")))
    }
}

/// For `#[serde(with = "nostos_core::time::zulu")]`: fields that were a C# `DateTime` are written
/// with a `Z`. An offset, even +00:00, would make 0.8.1 turn them into local time.
pub mod zulu {
    use super::*;

    pub fn serialize<S: Serializer>(t: &Timestamp, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&t.to_string().replace("+00:00", "Z"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Timestamp, D::Error> {
        Timestamp::deserialize(d)
    }

    /// The same for an `Option<Timestamp>`. Add `default` and `skip_serializing_if` as needed.
    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(t: &Option<Timestamp>, s: S) -> Result<S::Ok, S::Error> {
            match t {
                Some(t) => zulu::serialize(t, s),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Timestamp>, D::Error> {
            Option::deserialize(d)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_times_round_trip() {
        let t = Timestamp::parse("2026-12-17T22:34:36.1234567+00:00").unwrap();
        assert_eq!(t.to_string(), "2026-12-17T22:34:36.1234567+00:00");
        assert_eq!(Timestamp::parse("2026-12-18T00:34:36.1234567+02:00"), Some(t));
        assert_eq!(Timestamp::parse("2026-12-17T22:34:36Z").unwrap().to_string(), "2026-12-17T22:34:36+00:00");
        assert_eq!(Timestamp::parse("nonsense"), None);
    }

    #[test]
    fn calendar_arithmetic_holds() {
        let c = Timestamp::parse("2024-02-29T12:00:00Z").unwrap().utc();
        assert_eq!((c.date(), c.weekday()), ((2024, 2, 29), 4));
        assert_eq!(c.as_utc().utc(), c);
        assert_eq!(Timestamp(-1).utc().date(), (1969, 12, 31));
    }
}
