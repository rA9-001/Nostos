//! How long Windows takes to start, from records Windows itself keeps and any account can read.
//!
//! The System event log says when the kernel started (Kernel-General 12, whose StartTime is the
//! kernel's own clock and not when the log got round to writing it), how it started (Kernel-Boot
//! 27) and when each account signed in (Winlogon 7001). The firmware's time before Windows is in
//! the registry, where Task Manager reads its "Last BIOS time".
//!
//! There is a more detailed boot log, Diagnostics-Performance, but only administrators may read it
//! and recent builds often leave it empty. The time to sign-in includes however long the sign-in
//! screen waited, which is said where it is shown rather than guessed away.

use std::collections::HashSet;
use std::time::Duration;

use nostos_checks::system_check::health_history::BootSample;
use nostos_core::Timestamp;
use nostos_sys::from_pwstr;
use nostos_sys::registry::{self, HKLM};
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::System::EventLog::{
    EVT_HANDLE, EVT_VARIANT, EvtClose, EvtCreateRenderContext, EvtNext, EvtQuery, EvtQueryChannelPath,
    EvtQueryReverseDirection, EvtRender, EvtRenderContextValues, EvtRenderEventValues, EvtVarTypeFileTime,
    EvtVarTypeHexInt32, EvtVarTypeSid, EvtVarTypeString, EvtVarTypeUInt16, EvtVarTypeUInt32,
};
use windows::core::{PWSTR, w};

use super::startup_items;

/// How Windows came up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BootKind {
    /// Everything loaded from scratch.
    #[default]
    Full,
    /// The kernel came back from a hibernation file, so drivers did not start fresh.
    FastStartup,
    /// From hibernation: the session itself was put back.
    Resume,
}

/// One start of Windows.
#[derive(Clone, Debug, PartialEq)]
pub struct BootRecord {
    /// When the kernel started, as Windows recorded it.
    pub windows_start_utc: Timestamp,
    /// When this account signed in afterwards, or `None` when it has not or the log has rolled over.
    pub sign_in_utc: Option<Timestamp>,
    pub kind: BootKind,
}

impl BootRecord {
    /// From Windows starting to this account signing in, including any wait at the sign-in screen.
    pub fn to_sign_in(&self) -> Option<Duration> {
        self.sign_in_utc.map(|at| at.since(self.windows_start_utc))
    }
}

/// The recent starts, newest first, and what the firmware took for the last one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BootTimeline {
    pub boots: Vec<BootRecord>,
    pub firmware_seconds: Option<f64>,
}

impl BootTimeline {
    pub fn last(&self) -> Option<&BootRecord> {
        self.boots.first()
    }
}

/// One of the three records, by what it says.
#[derive(Clone, Debug, PartialEq)]
pub enum BootEvent {
    Start { at: Timestamp },
    Kind { at: Timestamp, kind: BootKind },
    SignIn { at: Timestamp, sid: String },
}

/// The last `count` starts. An unreadable log is an empty timeline.
pub fn read(count: usize) -> BootTimeline {
    let sid = ServiceConfiguration::current_user_sid().ok();
    parse(&query_log(count), sid.as_deref(), firmware_seconds(), count)
}

/// The firmware's time before Windows on the last start. `None` when Windows has none.
pub fn firmware_seconds() -> Option<f64> {
    const POWER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";
    let ms = registry::read_dword(HKLM, POWER, "FwPOSTTime")? as i32;
    (ms > 0).then(|| f64::from(ms) / 1000.0)
}

/// Turns the records, newest first, into starts. How a start was made and the first sign-in of
/// `user_sid` before the next one belong to it.
pub fn parse(
    events: &[BootEvent],
    user_sid: Option<&str>,
    firmware_seconds: Option<f64>,
    count: usize,
) -> BootTimeline {
    let mut starts: Vec<_> =
        events.iter().filter_map(|e| if let BootEvent::Start { at } = e { Some(*at) } else { None }).collect();
    starts.sort_unstable_by(|a, b| b.cmp(a));
    starts.dedup();

    let mut until = Timestamp(i64::MAX);
    let boots = starts.into_iter().take(count).map(|start| {
        // Written a moment after the kernel's start time, give or take a clock being set.
        let slack = Duration::from_secs(5);
        let kind = events.iter().find_map(|e| match e {
            BootEvent::Kind { at, kind } if *at + slack >= start && *at + slack < until => Some(*kind),
            _ => None,
        });
        let sign_ins = events.iter().filter_map(|e| match e {
            BootEvent::SignIn { at, sid }
                if *at >= start && *at < until && user_sid.is_none_or(|me| me.eq_ignore_ascii_case(sid)) =>
            {
                Some(*at)
            }
            _ => None,
        });
        let sign_in_utc = sign_ins.min();
        until = start;
        BootRecord { windows_start_utc: start, sign_in_utc, kind: kind.unwrap_or_default() }
    });
    BootTimeline { boots: boots.collect(), firmware_seconds }
}

/// The starts as the history keeps them. The firmware's time is known for the last one only, and
/// `programs`, what starts with Windows now, is given to it alone.
pub fn samples(timeline: &BootTimeline, programs: Option<Vec<String>>) -> Vec<BootSample> {
    let mut samples: Vec<_> = timeline
        .boots
        .iter()
        .map(|boot| BootSample {
            start_utc: boot.windows_start_utc,
            kind: match boot.kind {
                BootKind::Full => "full",
                BootKind::FastStartup => "fast",
                BootKind::Resume => "resume",
            }
            .into(),
            to_sign_in_seconds: boot.to_sign_in().filter(|t| !t.is_zero()).map(|t| t.as_secs_f64()),
            ..Default::default()
        })
        .collect();
    if let Some(last) = samples.first_mut() {
        last.firmware_seconds = timeline.firmware_seconds;
        last.programs = programs;
    }
    samples
}

/// The names of what is set to start from the registry and the Startup folders: what the history
/// compares.
pub fn startup_programs() -> Vec<String> {
    let mut seen = HashSet::new();
    let on = startup_items::list(false).into_iter().filter(|i| i.is_enabled).map(|i| i.name);
    on.filter(|name| seen.insert(name.clone())).collect()
}

struct Event(EVT_HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

/// Newest first, until the starts asked for are complete. That takes one more than asked for:
/// what belongs to a start can stand on either side of it in the log.
fn query_log(count: usize) -> Vec<BootEvent> {
    let query = w!(
        "*[System[(Provider[@Name='Microsoft-Windows-Kernel-General'] and EventID=12) or (Provider[@Name='Microsoft-Windows-Kernel-Boot'] and EventID=27) or (Provider[@Name='Microsoft-Windows-Winlogon'] and EventID=7001)]]"
    );
    let paths = [
        w!("Event/System/EventID"),
        w!("Event/System/TimeCreated/@SystemTime"),
        w!("Event/EventData/Data[@Name='StartTime']"),
        w!("Event/EventData/Data[@Name='BootType']"),
        w!("Event/EventData/Data[@Name='UserSid']"),
    ];
    let mut found = Vec::new();
    unsafe {
        let direction = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
        let Ok(results) = EvtQuery(None, w!("System"), query, direction).map(Event) else { return found };
        let Ok(values) = EvtCreateRenderContext(Some(&paths), EvtRenderContextValues.0).map(Event) else {
            return found;
        };

        let mut starts = 0;
        // Someone who locks and unlocks all day has many sign-ins to a start, but not without end.
        while found.len() < count * 50 {
            let mut batch = [0isize; 16];
            let mut returned = 0;
            if EvtNext(results.0, &mut batch, 10_000, 0, &mut returned).is_err() {
                break;
            }
            let batch: Vec<_> = batch[..returned as usize].iter().map(|h| Event(EVT_HANDLE(*h))).collect();
            for event in batch.iter().filter_map(|event| render(&values, event)) {
                starts += usize::from(matches!(event, BootEvent::Start { .. }));
                found.push(event);
            }
            if starts > count {
                break;
            }
        }
    }
    found
}

unsafe fn render(values: &Event, event: &Event) -> Option<BootEvent> {
    // Five values and the texts and SIDs they point at, in one buffer aligned for them.
    let mut buffer = [0u64; 256];
    let (mut used, mut count) = (0, 0);
    let size = size_of_val(&buffer) as u32;
    unsafe {
        let target = Some(buffer.as_mut_ptr().cast());
        EvtRender(Some(values.0), event.0, EvtRenderEventValues.0, size, target, &mut used, &mut count).ok()?;
        let values = std::slice::from_raw_parts(buffer.as_ptr().cast::<EVT_VARIANT>(), count as usize);
        let [id, created, start_time, boot_type, user] = values else { return None };
        let at = time(created)?;
        Some(match number(id)? {
            12 => BootEvent::Start { at: time(start_time).unwrap_or(at) },
            27 => BootEvent::Kind {
                at,
                kind: match number(boot_type) {
                    Some(1) => BootKind::FastStartup,
                    Some(2) => BootKind::Resume,
                    _ => BootKind::Full,
                },
            },
            7001 => BootEvent::SignIn { at, sid: sid(user).unwrap_or_default() },
            _ => return None,
        })
    }
}

unsafe fn text(value: &EVT_VARIANT) -> Option<String> {
    (value.Type == EvtVarTypeString.0 as u32)
        .then(|| unsafe { from_pwstr(PWSTR(value.Anonymous.StringVal.0.cast_mut())) })
}

unsafe fn time(value: &EVT_VARIANT) -> Option<Timestamp> {
    if value.Type == EvtVarTypeFileTime.0 as u32 {
        return Some(Timestamp::from_filetime(unsafe { value.Anonymous.FileTimeVal } as i64));
    }
    Timestamp::parse(&unsafe { text(value) }?)
}

unsafe fn number(value: &EVT_VARIANT) -> Option<u32> {
    let kind = value.Type as i32;
    unsafe {
        if kind == EvtVarTypeUInt16.0 {
            Some(value.Anonymous.UInt16Val.into())
        } else if kind == EvtVarTypeUInt32.0 || kind == EvtVarTypeHexInt32.0 {
            Some(value.Anonymous.UInt32Val)
        } else {
            let text = text(value)?;
            text.strip_prefix("0x").map_or_else(|| text.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok())
        }
    }
}

unsafe fn sid(value: &EVT_VARIANT) -> Option<String> {
    if value.Type != EvtVarTypeSid.0 as u32 {
        return unsafe { text(value) };
    }
    let mut text = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(value.Anonymous.SidVal, &mut text).ok()?;
        let sid = from_pwstr(text);
        LocalFree(Some(HLOCAL(text.0.cast())));
        Some(sid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "S-1-5-21-1-2-3-1001";

    fn at(text: &str) -> Timestamp {
        Timestamp::parse(text).unwrap()
    }

    #[test]
    fn each_start_gets_its_kind_and_this_accounts_first_sign_in() {
        let sign_in = |time: &str, sid: &str| BootEvent::SignIn { at: at(time), sid: sid.into() };
        let events = [
            sign_in("2026-12-16T13:00:00Z", ME),
            sign_in("2026-12-16T11:01:49.0Z", ME),
            sign_in("2026-12-16T11:01:45.0Z", "S-1-5-21-someone-else"),
            BootEvent::Kind { at: at("2026-12-16T11:01:32.9Z"), kind: BootKind::FastStartup },
            BootEvent::Start { at: at("2026-12-16T11:01:32.5Z") },
            BootEvent::Start { at: at("2026-12-15T11:54:49.5Z") },
            BootEvent::Kind { at: at("2026-12-15T11:54:49.4Z"), kind: BootKind::Resume },
            BootEvent::Start { at: at("2026-12-14T11:54:49.5Z") },
        ];
        let timeline = parse(&events, Some(ME), Some(9.079), 10);

        assert_eq!(timeline.boots.len(), 3);
        let last = timeline.last().unwrap();
        assert_eq!(last.windows_start_utc, at("2026-12-16T11:01:32.5Z"));
        assert_eq!(last.kind, BootKind::FastStartup);
        assert_eq!(last.to_sign_in(), Some(Duration::from_millis(16_500)));
        assert_eq!((timeline.boots[1].kind, timeline.boots[1].sign_in_utc), (BootKind::Resume, None));
        assert_eq!(timeline.boots[2].kind, BootKind::Full);
        assert_eq!(parse(&events, Some(ME), None, 1).boots, timeline.boots[..1]);
        // Without knowing who asks, the first sign-in of anybody counts.
        assert_eq!(parse(&events, None, None, 1).boots[0].sign_in_utc, Some(at("2026-12-16T11:01:45.0Z")));

        let samples = samples(&timeline, Some(vec!["Steam".into()]));
        assert_eq!(samples.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(), ["fast", "resume", "full"]);
        assert_eq!((samples[0].firmware_seconds, samples[0].to_sign_in_seconds), (Some(9.079), Some(16.5)));
        assert_eq!(samples[0].programs.as_deref(), Some(&["Steam".to_string()][..]));
        assert_eq!((samples[1].firmware_seconds, &samples[1].programs), (None, &None));
    }

    #[test]
    fn no_records_is_an_empty_timeline() {
        assert_eq!(parse(&[], Some(ME), None, 10), BootTimeline::default());
    }

    #[test]
    fn the_real_records_are_in_order() {
        let boots = read(10).boots;
        assert!(boots.is_sorted_by(|a, b| a.windows_start_utc > b.windows_start_utc));
        assert!(boots.iter().all(|b| b.sign_in_utc.is_none_or(|s| s >= b.windows_start_utc)));
    }

    /// Windows' own tool must have the same starts. It takes a while, so this is run by hand.
    #[test]
    #[ignore = "compares with wevtutil.exe on this PC"]
    fn the_starts_are_those_wevtutil_gives() {
        let query = "*[System[Provider[@Name='Microsoft-Windows-Kernel-General'] and EventID=12]]";
        let args = ["qe", "System", &format!("/q:{query}"), "/c:10", "/rd:true", "/f:xml"];
        let xml = nostos_sys::tool::run_default("wevtutil.exe", &args).unwrap().output;
        let mut expected: Vec<_> =
            xml.split("<Data Name='StartTime'>").skip(1).map(|p| at(p.split('<').next().unwrap())).collect();
        expected.dedup();
        let started = std::time::Instant::now();
        let found: Vec<_> = read(10).boots.iter().map(|b| b.windows_start_utc).collect();
        println!("{} starts in {:?}", found.len(), started.elapsed());
        assert_eq!(found[..expected.len()], expected);
    }
}
