//! Local time, including daylight saving on the date in question, and how this PC writes it.

use nostos_core::time::Civil;
use nostos_core::{Timestamp, localization};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx};
use windows::core::PCWSTR;

/// Call once at the start of `main`, before anything shows a date.
pub fn init() {
    nostos_core::time::set_local_offset(offset_minutes);
    localization::set_regional_dates(regional);
}

/// The short date or the time, as set under "Region" in Windows.
fn regional(when: Civil, format: &str) -> Option<String> {
    let when = SYSTEMTIME {
        wYear: when.year as u16,
        wMonth: when.month as u16,
        wDay: when.day as u16,
        wHour: when.hour as u16,
        wMinute: when.minute as u16,
        ..Default::default()
    };
    let mut text = [0u16; 80];
    // Without a locale's name it is the user's own.
    let length = unsafe {
        match format {
            "d" => GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&when), None, Some(&mut text), None),
            _ => GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&when), None, Some(&mut text)),
        }
    };
    (length > 1).then(|| String::from_utf16_lossy(&text[..length as usize - 1]))
}

pub fn to_filetime(t: Timestamp) -> FILETIME {
    let v = t.to_filetime() as u64;
    FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 }
}

pub fn from_filetime(t: FILETIME) -> Timestamp {
    Timestamp::from_filetime((i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime))
}

fn offset_minutes(t: Timestamp) -> i32 {
    let whole = Timestamp::from_unix_seconds(t.unix_seconds());
    let (mut utc, mut local, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        if FileTimeToSystemTime(&to_filetime(whole), &mut utc).is_err()
            || !SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local).is_ok()
            || SystemTimeToFileTime(&local, &mut out).is_err()
        {
            return 0;
        }
    }
    ((from_filetime(out).unix_seconds() - whole.unix_seconds()) / 60) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_are_written_the_way_windows_does() {
        let when = Timestamp::parse("2026-12-07T09:05:03Z").unwrap().utc();
        let (date, time) = (regional(when, "d").unwrap(), regional(when, "t").unwrap());
        assert!(date.contains("26") && date.contains('7') && !date.contains('\0'), "{date}");
        assert!(time.contains("05") && !time.contains("03"), "{time}");
        assert_eq!(regional(Civil { month: 13, ..when }, "d"), None);
    }
}
