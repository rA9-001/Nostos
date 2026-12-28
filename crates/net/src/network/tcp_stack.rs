//! Windows' global TCP settings, read and set the way Windows' own tool does it: netsh.
//!
//! They live in the network store as binary blobs. WMI hands them out too, but as numbers it does
//! not name, and what is read here is written back by name on undo. netsh's labels are translated
//! on a non-English Windows, its values are not (they are the keywords "set" takes), so a line is
//! found by its English label and, failing that, by its place in the list, which has not moved
//! since Windows 8.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use nostos_checks::system_check::network_checks::TcpStackFacts;
use nostos_core::{Error, Result};
use nostos_sys::registry::{HKLM, Key, Value};

/// Values under Tcpip\Parameters that tuning tools wrote for Windows XP. Windows ignores most of
/// them now; the rest pin a window size or packet lifetime Windows would choose better. None
/// exists on a clean install.
pub const LEGACY_VALUE_NAMES: [&str; 6] =
    ["TcpWindowSize", "GlobalMaxTcpWindowSize", "DefaultTTL", "SackOpts", "TcpMaxDupAcks", "EnablePMTUDiscovery"];

pub const PARAMETERS_KEY: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";

static LAST: Mutex<Option<(Instant, TcpStackFacts)>> = Mutex::new(None);

fn last() -> std::sync::MutexGuard<'static, Option<(Instant, TcpStackFacts)>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reused for a few seconds: the Tweaks tab asks once per tweak, and netsh takes a tenth of a
/// second to start. Two callers at once share one read.
pub fn read() -> TcpStackFacts {
    let mut last = last();
    if let Some((at, facts)) = &*last
        && at.elapsed() < Duration::from_secs(5)
    {
        return facts.clone();
    }
    let (global, supplemental) = std::thread::scope(|s| {
        let global = s.spawn(|| netsh(&["int", "tcp", "show", "global"]).1);
        let supplemental = netsh(&["int", "tcp", "show", "supplemental", "template=internet"]).1;
        (global.join().unwrap_or_default(), supplemental)
    });
    let (global, supplemental) = (lines(&global), lines(&supplemental));
    let facts = TcpStackFacts {
        auto_tuning: find(&global, "Receive Window Auto-Tuning Level", 1),
        congestion_provider: find(&supplemental, "Congestion Control Provider", 2),
        rss: match find(&global, "Receive-Side Scaling State", 0).as_deref() {
            Some("enabled") => Some(true),
            Some("disabled") => Some(false),
            _ => None,
        },
        legacy_values: legacy_present(),
    };
    *last = Some((Instant::now(), facts.clone()));
    facts
}

/// Forgets the last read, after a change.
pub fn invalidate() {
    *last() = None;
}

/// The legacy values present now. EnablePMTUDiscovery only counts when it turns discovery off.
pub fn legacy_present() -> Vec<String> {
    let Some(key) = Key::open(HKLM, PARAMETERS_KEY) else { return Vec::new() };
    let counts = |name: &str| match key.get(name) {
        None => false,
        Some(Value::Dword(on)) if name == "EnablePMTUDiscovery" => on == 0,
        Some(_) => true,
    };
    LEGACY_VALUE_NAMES.iter().filter(|name| counts(name)).map(|name| name.to_string()).collect()
}

/// "name : value" pairs, in order, from netsh's table. Lines without a colon are headings.
pub fn lines(output: &str) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|line| {
            let (label, value) = line.rsplit_once(':')?;
            let (label, value) = (label.trim(), value.trim());
            let is_pair = !label.is_empty() && !value.is_empty() && !value.contains(' ');
            is_pair.then(|| (label.to_string(), value.to_lowercase()))
        })
        .collect()
}

/// The value for an English label, or the one at that place when the labels are translated.
pub fn find(lines: &[(String, String)], english_label: &str, position: usize) -> Option<String> {
    if let Some((_, value)) = lines.iter().find(|(label, _)| label.eq_ignore_ascii_case(english_label)) {
        return Some(value.clone());
    }
    // English output that lacks the label means this Windows lacks the setting.
    let english = lines.iter().any(|(label, _)| ["State", "Provider", "Window"].iter().any(|w| label.contains(w)));
    if english { None } else { lines.get(position).map(|(_, value)| value.clone()) }
}

pub fn set_auto_tuning(level: &str) -> Result<()> {
    set(&["int", "tcp", "set", "global", &format!("autotuninglevel={level}")])
}

pub fn set_rss(on: bool) -> Result<()> {
    set(&["int", "tcp", "set", "global", if on { "rss=enabled" } else { "rss=disabled" }])
}

pub fn set_congestion(provider: &str) -> Result<()> {
    set(&["int", "tcp", "set", "supplemental", "template=internet", &format!("congestionprovider={provider}")])
}

fn set(arguments: &[&str]) -> Result<()> {
    let (exit_code, output) = netsh(arguments);
    invalidate();
    if exit_code == 0 {
        return Ok(());
    }
    Err(Error::other(format!("netsh {} failed: {}", arguments.join(" "), output.trim())))
}

fn netsh(arguments: &[&str]) -> (i32, String) {
    match nostos_sys::tool::run("netsh.exe", arguments, Duration::from_secs(10)) {
        Some(result) => (result.exit_code, result.output + &result.error),
        None => (-1, String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: &str = "
TCP Global Parameters
----------------------------------------------
Receive-Side Scaling State          : enabled
Receive Window Auto-Tuning Level    : restricted
Add-On Congestion Control Provider  : default
";
    const GERMAN: &str = "
TCP-globale Parameter
----------------------------------------------
Status der empfangsseitigen Skalierung : disabled
Optimierungsebene der automatischen Optimierung des Empfangsfensters : normal
";

    #[test]
    fn netsh_is_read_by_its_english_labels_and_by_position_when_they_are_translated() {
        for (output, label, position, value) in [
            (ENGLISH, "Receive Window Auto-Tuning Level", 1, Some("restricted")),
            (ENGLISH, "Receive-Side Scaling State", 0, Some("enabled")),
            (ENGLISH, "Something Windows does not have", 0, None),
            (GERMAN, "Receive-Side Scaling State", 0, Some("disabled")),
            (GERMAN, "Receive Window Auto-Tuning Level", 1, Some("normal")),
            ("", "Receive-Side Scaling State", 0, None),
        ] {
            assert_eq!(find(&lines(output), label, position).as_deref(), value, "{label}");
        }
    }

    #[test]
    fn this_windows_tells_its_settings() {
        let facts = read();
        assert!(facts.auto_tuning.is_some() && facts.congestion_provider.is_some() && facts.rss.is_some());
        assert_eq!(read(), facts);
    }
}
