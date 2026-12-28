//! Problems Windows records itself, read from its event log when the app opens: the record is
//! there whether or not anything of ours was running.
//!
//! All of it is readable by an ordinary account: the Application and System logs, nothing from the
//! Security log. The kinds, each a handful of well-known event ids:
//! - Application Error 1000: a program crashed.
//! - WER-SystemErrorReporting 1001: Windows stopped with a blue screen.
//! - Kernel-Power 41 and EventLog 6008: Windows did not shut down cleanly.
//! - Display 4101: the graphics driver stopped responding and was restarted.
//! - disk 7, 51, 153 and Ntfs 55: a drive could not read or write.
//! - WindowsUpdateClient 20: an update failed to install.

use std::borrow::Cow;
use std::time::Duration;

use nostos_checks::watch::problems::{Problem, problem_kinds};
use nostos_core::Timestamp;
use nostos_sys::wide;
use windows::Win32::System::EventLog::{
    EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
    EvtRenderEventXml,
};
use windows::core::PCWSTR;

pub const WINDOW: Duration = Duration::from_secs(14 * 86_400);

const APPLICATION: &str = "(Provider[@Name='Application Error'] and EventID=1000)";
const SYSTEM: &str = "(\
    (Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001)\
     or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41)\
     or (Provider[@Name='EventLog'] and EventID=6008)\
     or (Provider[@Name='Display'] and EventID=4101)\
     or (Provider[@Name='disk'] and (EventID=7 or EventID=51 or EventID=153))\
     or (Provider[@Name='Ntfs'] and EventID=55)\
     or (Provider[@Name='Microsoft-Windows-WindowsUpdateClient'] and EventID=20))";

/// A log that cannot be read is no problems found.
pub fn read() -> Vec<Problem> {
    let mut xml = String::new();
    std::thread::scope(|s| {
        let system = s.spawn(|| query("System", SYSTEM));
        xml = query("Application", APPLICATION);
        xml.push_str(&system.join().unwrap_or_default());
    });
    parse(&xml)
}

struct Event(EVT_HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

/// The newest 500 events that match, as XML, one after the other.
fn query(log: &str, what: &str) -> String {
    let query = format!("*[System[{what} and TimeCreated[timediff(@SystemTime) <= {}]]]", WINDOW.as_millis());
    let (log, query) = (wide(log), wide(query));
    let mut xml = String::new();
    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
    let Ok(results) = (unsafe { EvtQuery(None, PCWSTR(log.as_ptr()), PCWSTR(query.as_ptr()), flags) }) else {
        return xml;
    };
    let results = Event(results);
    let mut buffer = vec![0u16; 8 * 1024];
    let mut left = 500;
    while left > 0 {
        let mut handles = [0isize; 50];
        let mut got = 0;
        if unsafe { EvtNext(results.0, &mut handles, 10_000, 0, &mut got) }.is_err() {
            break;
        }
        for handle in &handles[..got as usize] {
            render(&Event(EVT_HANDLE(*handle)), &mut buffer, &mut xml);
        }
        left -= got as usize;
    }
    xml
}

fn render(event: &Event, buffer: &mut Vec<u16>, xml: &mut String) {
    let (mut used, mut properties) = (0, 0);
    // A second time only when the buffer was too small, with the size it says it needs.
    for _ in 0..2 {
        let size = size_of_val(&**buffer) as u32;
        let to = Some(buffer.as_mut_ptr().cast());
        let done =
            unsafe { EvtRender(None, event.0, EvtRenderEventXml.0, size, to, &mut used, &mut properties) }.is_ok();
        if done {
            xml.push_str(&nostos_sys::from_wide(buffer));
            return;
        }
        if used <= size {
            return;
        }
        buffer.resize(used as usize / 2 + 1, 0);
    }
}

// ---------------------------------------------------------------- XML

#[derive(Default)]
struct LogEvent<'a> {
    provider: Cow<'a, str>,
    id: String,
    utc: Timestamp,
    /// Every Data value with its name; older providers give none.
    data: Vec<(Option<Cow<'a, str>>, String)>,
}

impl LogEvent<'_> {
    fn named(&self, name: &str) -> Option<&str> {
        let is = |n: &Option<Cow<str>>| n.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(name));
        self.data.iter().find(|(n, _)| is(n)).map(|(_, value)| value.as_str())
    }

    fn unnamed(&self, index: usize) -> Option<&str> {
        self.data.iter().filter(|(n, _)| n.is_none()).nth(index).map(|(_, value)| value.as_str())
    }

    /// Named data on current Windows, a place in the list on older builds.
    fn value(&self, name: &str, index: usize) -> &str {
        self.named(name).or_else(|| self.unnamed(index)).unwrap_or("").trim()
    }
}

/// The events in a run of `<Event>` elements with no root. `None` when it is not XML.
fn events(xml: &str) -> Option<Vec<LogEvent<'_>>> {
    let mut found = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    let mut event = LogEvent::default();
    let mut text = String::new();
    let mut rest = xml;
    while let Some((before, after)) = rest.split_once('<') {
        unescape_into(before, &mut text);
        if let Some(comment) = after.strip_prefix("!--") {
            rest = comment.split_once("-->")?.1;
            continue;
        }
        if let Some(raw) = after.strip_prefix("![CDATA[") {
            let (raw, after) = raw.split_once("]]>")?;
            text.push_str(raw);
            rest = after;
            continue;
        }
        let end = end_of_tag(after)?;
        let tag = &after[..end];
        rest = &after[end + 1..];
        if tag.starts_with('?') {
            continue;
        }

        let closed = if let Some(name) = tag.strip_prefix('/') {
            if open.pop()? != name.trim_end() {
                return None;
            }
            name.trim_end()
        } else {
            let (tag, empty) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let (name, attributes) = tag.split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((tag, ""));
            if name.is_empty() {
                return None;
            }
            match (open.as_slice(), local(name)) {
                ([], "Event") => event = LogEvent::default(),
                ([_, parent], "Provider") if local(parent) == "System" => {
                    event.provider = attribute(attributes, "Name").unwrap_or_default();
                }
                ([_, parent], "TimeCreated") if local(parent) == "System" => {
                    let time = attribute(attributes, "SystemTime");
                    event.utc = time.and_then(|t| Timestamp::parse(&t)).unwrap_or_default();
                }
                ([_, ..], "Data") => event.data.push((attribute(attributes, "Name"), String::new())),
                _ => {}
            }
            text.clear();
            if !empty {
                open.push(name);
                continue;
            }
            name
        };

        match (open.as_slice(), local(closed)) {
            ([], "Event") => {
                let event = std::mem::take(&mut event);
                if !event.provider.is_empty() && !event.id.is_empty() && event.utc != Timestamp::default() {
                    found.push(event);
                }
            }
            ([_, parent], "EventID") if local(parent) == "System" => event.id = std::mem::take(&mut text),
            ([_, ..], "Data") => {
                if let Some((_, value)) = event.data.last_mut() {
                    *value = std::mem::take(&mut text);
                }
            }
            _ => {}
        }
        text.clear();
    }
    open.is_empty().then_some(found)
}

/// Where the tag that starts at the beginning ends; a `>` inside quotes does not end it.
fn end_of_tag(text: &str) -> Option<usize> {
    let mut quote = None;
    text.bytes().position(|b| {
        match quote {
            Some(q) if q == b => quote = None,
            None if b == b'"' || b == b'\'' => quote = Some(b),
            _ => {}
        }
        b == b'>' && quote.is_none()
    })
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn attribute<'a>(mut attributes: &'a str, name: &str) -> Option<Cow<'a, str>> {
    loop {
        let (key, after) = attributes.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = after[1..].split_once(quote)?;
        if key.trim() == name {
            if !value.contains('&') {
                return Some(value.into());
            }
            let mut text = String::new();
            unescape_into(value, &mut text);
            return Some(text.into());
        }
        attributes = rest;
    }
}

fn unescape_into(mut text: &str, out: &mut String) {
    while let Some((before, after)) = text.split_once('&') {
        out.push_str(before);
        let Some((name, rest)) = after.split_once(';') else {
            out.push('&');
            text = after;
            continue;
        };
        out.extend(match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
        });
        text = rest;
    }
    out.push_str(text);
}

// ---------------------------------------------------------------- problems

/// Turns Windows' events, in any order and with no root element, into problems, newest first.
pub fn parse(xml: &str) -> Vec<Problem> {
    let events = events(xml).unwrap_or_default();
    let of = |provider: &'static str| events.iter().filter(move |e| e.provider == provider);
    let one = |kind, e: &LogEvent, args: Vec<String>| Problem::new(kind, e.utc, Some(e.utc), args);
    let grouped = |kind, group: &[&LogEvent], args: Vec<String>| {
        let times = || group.iter().map(|e| e.utc);
        Problem {
            count: group.len() as i32,
            ..Problem::new(kind, times().min().unwrap_or_default(), times().max(), args)
        }
    };
    let mut problems = Vec::new();

    // Crashes: per program per day, so a program that crashed twenty times is one line, with the
    // file it crashed in most often that day and its exception code, which is what explains it.
    for ((app, _), group) in groups(of("Application Error"), |e| (e.value("AppName", 0), e.utc.local().date())) {
        if app.is_empty() {
            continue;
        }
        let mut modules = groups(group.iter().copied(), |e| e.value("ModuleName", 3).to_lowercase());
        modules.sort_by_key(|(_, crashes)| std::cmp::Reverse(crashes.len()));
        let usual = modules[0].1[0];
        let args = [app, usual.value("ModuleName", 3), usual.value("ExceptionCode", 6)];
        problems.push(grouped(problem_kinds::APP_CRASH, &group, args.map(String::from).to_vec()));
    }

    let blue_screens: Vec<_> = of("Microsoft-Windows-WER-SystemErrorReporting").collect();
    for e in &blue_screens {
        // "0x0000009f" of "0x0000009f (0x...)".
        let code = e.value("param1", 0).split(' ').next().unwrap_or("");
        problems.push(one(problem_kinds::BLUE_SCREEN, e, vec![code.into()]));
    }

    // Kernel-Power 41 is written on the next start; 6008 says the same thing in other words, and a
    // blue screen explains both, so each incident counts once.
    let near =
        |a: Timestamp, b: Timestamp, minutes: u64| a.since(b).max(b.since(a)) < Duration::from_secs(minutes * 60);
    let mut shutdowns: Vec<_> = of("Microsoft-Windows-Kernel-Power").chain(of("EventLog")).collect();
    shutdowns.sort_by_key(|e| e.utc);
    let mut last: Option<Timestamp> = None;
    for e in shutdowns {
        if last.is_some_and(|last| near(e.utc, last, 10)) {
            continue;
        }
        last = Some(e.utc);
        if blue_screens.iter().any(|b| near(b.utc, e.utc, 15)) || e.named("BugcheckCode").is_some_and(|c| c != "0") {
            continue;
        }
        let forced = e.named("PowerButtonTimestamp").is_some_and(|pressed| pressed != "0");
        problems.push(one(problem_kinds::SHUTDOWN, e, vec![if forced { "button" } else { "" }.into()]));
    }

    for e in of("Display") {
        let driver = e.unnamed(0).or_else(|| e.data.first().map(|(_, value)| value.as_str())).unwrap_or("");
        problems.push(one(problem_kinds::GPU_RESET, e, vec![driver.into()]));
    }

    // Per day, since one bad sector can write hundreds of these.
    for (_, group) in groups(of("disk").chain(of("Ntfs")), |e| e.utc.local().date()) {
        problems.push(grouped(problem_kinds::DISK_ERRORS, &group, Vec::new()));
    }

    for e in of("Microsoft-Windows-WindowsUpdateClient") {
        let args = ["updateTitle", "errorCode"].map(|name| e.named(name).unwrap_or("").to_string());
        problems.push(one(problem_kinds::UPDATE_FAILED, e, args.to_vec()));
    }

    problems.sort_by_key(|p| std::cmp::Reverse(p.start_utc));
    problems
}

/// Grouped by a key, in the order each key first came up.
fn groups<'a, 'x: 'a, K: PartialEq>(
    events: impl Iterator<Item = &'a LogEvent<'x>>,
    key: impl Fn(&'a LogEvent<'x>) -> K,
) -> Vec<(K, Vec<&'a LogEvent<'x>>)> {
    let mut groups: Vec<(K, Vec<_>)> = Vec::new();
    for e in events {
        let key = key(e);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(e),
            None => groups.push((key, vec![e])),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(provider: &str, id: u32, time: &str, data: &str) -> String {
        format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/>\
             <EventID>{id}</EventID><TimeCreated SystemTime='{time}'/></System><EventData>{data}</EventData></Event>"
        )
    }

    fn crash(app: &str, time: &str) -> String {
        event(
            "Application Error",
            1000,
            time,
            &format!("<Data Name='AppName'>{app}</Data><Data Name='AppVersion'>1.0</Data>"),
        )
    }

    fn power_loss(time: &str, button: &str, bugcheck: &str) -> String {
        let data =
            format!("<Data Name='BugcheckCode'>{bugcheck}</Data><Data Name='PowerButtonTimestamp'>{button}</Data>");
        event("Microsoft-Windows-Kernel-Power", 41, time, &data)
    }

    fn of<'a>(problems: &'a [Problem], kind: &str) -> &'a Problem {
        let mut found = problems.iter().filter(|p| p.kind == kind);
        let first = found.next().unwrap();
        assert!(found.next().is_none(), "more than one {kind}");
        first
    }

    #[test]
    fn crashes_are_grouped_per_program_per_day() {
        let problems = parse(
            &[
                crash("game.exe", "2026-12-10T20:00:00Z"),
                crash("game.exe", "2026-12-10T21:30:00Z"),
                crash("other.exe", "2026-12-10T21:00:00Z"),
                crash("game.exe", "2026-12-12T09:00:00Z"),
            ]
            .concat(),
        );
        let found: Vec<_> = problems.iter().map(|p| (p.arg(0), p.count)).collect();
        assert_eq!(found, [("game.exe", 1), ("other.exe", 1), ("game.exe", 2)]);
        assert_eq!(problems[2].end_utc, Timestamp::parse("2026-12-10T21:30:00Z"));
    }

    #[test]
    fn a_crash_names_the_file_it_happened_in_most_often_that_day() {
        let of = |module: &str, code: &str| {
            let data = format!(
                "<Data Name='AppName'>a.exe</Data><Data Name='ModuleName'>{module}</Data><Data Name='ExceptionCode'>{code}</Data>"
            );
            event("Application Error", 1000, "2026-12-10T12:00:00Z", &data)
        };
        let problems = parse(&[of("x.dll", "1"), of("Driver.dll", "c0000005"), of("driver.dll", "2")].concat());
        assert_eq!(problems[0].args, ["a.exe", "Driver.dll", "c0000005"]);

        // Older builds of Windows give the same values without names.
        let old = "<Data>b.exe</Data><Data>1</Data><Data>2</Data><Data>m.dll</Data><Data>3</Data><Data>4</Data><Data>c0000409</Data>";
        assert_eq!(
            parse(&event("Application Error", 1000, "2026-12-10T12:00:00Z", old))[0].args,
            ["b.exe", "m.dll", "c0000409"]
        );
    }

    #[test]
    fn one_unexpected_shutdown_is_one_problem_however_many_records_say_so() {
        let problems = parse(
            &(power_loss("2026-12-14T01:19:53Z", "134416847671991124", "0")
                + &event("EventLog", 6008, "2026-12-14T01:19:58Z", "<Data>01:10</Data>")),
        );
        assert_eq!(problems.len(), 1);
        assert_eq!((problems[0].kind.as_str(), problems[0].arg(0)), (problem_kinds::SHUTDOWN, "button"));
    }

    #[test]
    fn a_blue_screen_explains_its_own_shutdown_and_carries_its_stop_code() {
        let problems = parse(
            &(event(
                "Microsoft-Windows-WER-SystemErrorReporting",
                1001,
                "2026-12-11T10:02:00Z",
                "<Data Name='param1'>0x0000009f (0x0000000000000003, 0xffff)</Data>",
            ) + &power_loss("2026-12-11T10:01:30Z", "0", "159")),
        );
        assert_eq!(problems.len(), 1);
        assert_eq!((problems[0].kind.as_str(), problems[0].arg(0)), (problem_kinds::BLUE_SCREEN, "0x0000009f"));
    }

    #[test]
    fn driver_resets_disk_errors_and_failed_updates_are_each_found() {
        let problems = parse(
            &[
                event("Display", 4101, "2026-12-09T18:00:00Z", "<Data>nvldd<!-- > --><![CDATA[mkm]]></Data><Data/>"),
                event("disk", 7, "2026-12-09T18:05:00Z", r"<Data>\Device\Harddisk1\DR1</Data>"),
                event("disk", 153, "2026-12-09T18:06:00Z", r"<Data>\Device\Harddisk1\DR1</Data>"),
                event(
                    "Microsoft-Windows-WindowsUpdateClient",
                    20,
                    "2026-12-08T03:00:00Z",
                    "<Data Name='errorCode'>0x80070005</Data><Data Name='updateTitle'>Cumulative &amp; Update &#75;B5050000</Data>",
                ),
            ]
            .concat(),
        );
        assert_eq!(of(&problems, problem_kinds::GPU_RESET).arg(0), "nvlddmkm");
        assert_eq!(of(&problems, problem_kinds::DISK_ERRORS).count, 2);
        assert_eq!(of(&problems, problem_kinds::UPDATE_FAILED).args, ["Cumulative & Update KB5050000", "0x80070005"]);
    }

    #[test]
    fn nothing_readable_is_no_problems() {
        let torn = &crash("game.exe", "2026-12-10T20:00:00Z")[..200];
        for xml in ["", "not xml <", "<Event>", "</Event>", "<Event><System></Event></System>", "<>", torn] {
            assert_eq!(parse(xml), [], "{xml}");
        }
    }

    #[test]
    fn this_pcs_log_can_be_read() {
        read();
    }
}
