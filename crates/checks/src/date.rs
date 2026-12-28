//! Calendar days.

use std::fmt;

use nostos_core::Timestamp;
use nostos_core::time::{Civil, TICKS_PER_SECOND, days_from_civil};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const TICKS_PER_DAY: i64 = 86_400 * TICKS_PER_SECOND;

/// A day with no time and no zone, as days since 1970-01-01. Written as `2026-12-17`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateOnly(i32);

impl DateOnly {
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        Self(days_from_civil(year, month, day) as i32)
    }

    /// Today by the clock on the wall.
    pub fn today() -> Self {
        Timestamp::now().local().into()
    }

    pub fn day_number(self) -> i32 {
        self.0
    }

    pub fn add_days(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    pub fn civil(self) -> Civil {
        self.start_utc().utc()
    }

    /// Midnight at the start of this day, in UTC.
    pub fn start_utc(self) -> Timestamp {
        Timestamp(i64::from(self.0) * TICKS_PER_DAY)
    }

    /// The moment this day began on the wall clock.
    pub fn start_local(self) -> Timestamp {
        let at = |offset: i32| Timestamp(self.start_utc().0 - i64::from(offset) * 60 * TICKS_PER_SECOND);
        // The offset depends on the moment and the moment on the offset; asking twice settles
        // it, also on the day the clocks change.
        at(at(self.start_utc().local_offset_minutes()).local_offset_minutes())
    }
}

impl From<Civil> for DateOnly {
    fn from(c: Civil) -> Self {
        Self(c.day_number() as i32)
    }
}

impl fmt::Display for DateOnly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = self.civil();
        write!(f, "{:04}-{:02}-{:02}", c.year, c.month, c.day)
    }
}

impl Serialize for DateOnly {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DateOnly {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Timestamp::deserialize(d).map(|t| t.utc().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_written_and_read_as_the_files_have_them() {
        let day = DateOnly::new(2026, 12, 17);
        assert_eq!(serde_json::to_string(&day).unwrap(), "\"2026-12-17\"");
        assert_eq!(serde_json::from_str::<DateOnly>("\"2026-12-17\"").unwrap(), day);
        assert_eq!(day.add_days(-400).to_string(), "2025-11-12");
        assert_eq!(DateOnly::from(day.start_utc().utc()), day);
    }
}
