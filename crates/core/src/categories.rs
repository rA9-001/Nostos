//! The fixed buckets a tweak can be filed under. They name what a person notices, not what a
//! Windows subsystem is called, and each one is a claim that can be checked.

use crate::text::contains_ignore_case;
use crate::{Error, Result};

/// Which part of the catalog a category belongs to: "will this help in a match?" and "do I need
/// this part of Windows at all?" are different questions, for different readers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TweakGroup {
    /// A mechanism that reaches the program in front of you: frames, latency, faults.
    Gaming,
    /// Closes a way in. Never about speed, and never a protection turned off.
    Security,
    /// Windows itself. Worth doing, but not because of a game.
    Windows,
}

#[derive(Debug, PartialEq)]
pub struct TweakCategory {
    /// Stable slug used on the wire and in profiles.
    pub id: &'static str,
    pub name: &'static str,
    pub group: TweakGroup,
    /// What filing a tweak here claims about it.
    pub promise: &'static str,
    /// Display order: what a player cares about first comes first.
    pub order: i32,
    /// Other words people use for this outcome, for the search box only.
    pub keywords: &'static [&'static str],
}

impl TweakCategory {
    /// True if a search box entry should surface tweaks in this category.
    pub fn matches(&self, search: &str) -> bool {
        contains_ignore_case(self.id, search)
            || contains_ignore_case(self.name, search)
            || self.keywords.iter().any(|k| contains_ignore_case(k, search))
    }
}

pub const PERFORMANCE: &str = "performance";
pub const INPUT_LAG: &str = "input-lag";
pub const PING: &str = "ping";
pub const STABILITY: &str = "stability";
pub const SECURITY: &str = "security";
pub const INTERRUPTIONS: &str = "interruptions";
pub const TELEMETRY: &str = "telemetry";
pub const STARTUP: &str = "startup";

/// Every category, in display order.
pub static ALL: [TweakCategory; 8] = [
    TweakCategory {
        id: PERFORMANCE,
        name: "Performance",
        group: TweakGroup::Gaming,
        // "FPS", not "framerate": it is what this audience says in both languages.
        promise: "Gives the program in front of you, games above all, the CPU and GPU time Windows was spending \
                  on background work. Expect fewer dips on a busy or modest PC, not more FPS on a fast one.",
        order: 0,
        keywords: &[
            "fps",
            "framerate",
            "frames per second",
            "frame rate",
            "performance",
            "speed",
            "1% lows",
            "hitching",
            "frametime",
            "micro-stutter",
            "stutter",
            "lag spikes",
            "smoothness",
        ],
    },
    TweakCategory {
        id: INPUT_LAG,
        name: "Input Lag & Aim",
        group: TweakGroup::Gaming,
        promise: "Shortens or steadies the path from your mouse and keyboard to the screen, so the same movement \
                  always produces the same result.",
        order: 1,
        keywords: &["mouse", "aim", "responsiveness", "click to photon", "sensitivity", "keyboard", "latency"],
    },
    TweakCategory {
        id: PING,
        name: "Ping",
        group: TweakGroup::Gaming,
        promise: "Cuts round-trip network latency, or stops Windows adding delay of its own to traffic the game \
                  is waiting on.",
        order: 2,
        keywords: &["latency", "netcode", "lag", "network", "packet loss", "rubber-banding"],
    },
    TweakCategory {
        id: STABILITY,
        name: "Crashes & Freezes",
        group: TweakGroup::Gaming,
        promise: "Fixes a specific fault that shows up while playing: driver timeouts, black screens, flicker. \
                  Repairs a broken machine rather than making a working one faster.",
        order: 3,
        keywords: &["crash", "freeze", "flicker", "black screen", "driver timeout", "bluescreen", "tdr"],
    },
    TweakCategory {
        id: SECURITY,
        name: "Security",
        group: TweakGroup::Security,
        promise: "Closes a way into this PC that most people never use, or turns on a protection Windows has and \
                  leaves off. Costs no speed and gains none.",
        order: 4,
        keywords: &[
            "security",
            "hardening",
            "protection",
            "malware",
            "virus",
            "hacker",
            "phishing",
            "smartscreen",
            "defender",
            "remote",
            "password",
            "usb",
        ],
    },
    TweakCategory {
        id: INTERRUPTIONS,
        name: "Interruptions",
        group: TweakGroup::Windows,
        promise: "Stops things appearing over what you are doing, stealing focus, or restarting the machine at a \
                  moment you did not choose.",
        order: 5,
        keywords: &["popup", "toast", "notification", "overlay", "alt-tab", "focus", "windows update"],
    },
    TweakCategory {
        id: TELEMETRY,
        name: "Telemetry & Privacy",
        group: TweakGroup::Windows,
        promise: "Stops Windows collecting, identifying and uploading what you do. Nothing here is about speed, \
                  and none of it is a substitute for the privacy settings Windows already offers.",
        order: 6,
        keywords: &[
            "telemetry",
            "privacy",
            "tracking",
            "diagnostics",
            "data collection",
            "spying",
            "advertising",
            "location",
            "activity history",
        ],
    },
    TweakCategory {
        id: STARTUP,
        name: "Startup & Boot",
        group: TweakGroup::Windows,
        promise: "Shortens the gap between signing in and a machine that is actually ready, by removing work \
                  Windows schedules for itself in those first minutes.",
        order: 7,
        keywords: &[
            "startup",
            "boot",
            "start-up",
            "login",
            "sign-in",
            "prefetch",
            "superfetch",
            "indexing",
            "printer",
            "print spooler",
            "services",
        ],
    },
];

/// The categories in one group, in display order.
pub fn in_group(group: TweakGroup) -> impl Iterator<Item = &'static TweakCategory> {
    ALL.iter().filter(move |c| c.group == group)
}

pub fn name_of_group(group: TweakGroup) -> &'static str {
    match group {
        TweakGroup::Gaming => "Performance & Gaming",
        TweakGroup::Security => "Security",
        TweakGroup::Windows => "Windows",
    }
}

/// One line saying what the group is for, printed under its heading.
pub fn description_of_group(group: TweakGroup) -> &'static str {
    match group {
        TweakGroup::Gaming => "Changes with a mechanism that makes programs, and games above all, run better.",
        TweakGroup::Security => "Changes that make this PC harder to get into.",
        TweakGroup::Windows => "Changes to how Windows behaves: quieter, leaner, more private.",
    }
}

pub fn find(id: &str) -> Option<&'static TweakCategory> {
    ALL.iter().find(|c| c.id.eq_ignore_ascii_case(id))
}

/// Looks a category up, failing loudly: a typo would otherwise show up as a plausible extra
/// bucket holding one tweak, which nobody would question.
pub fn get(id: &str) -> Result<&'static TweakCategory> {
    find(id).ok_or_else(|| {
        let known: Vec<_> = ALL.iter().map(|c| c.id).collect();
        Error::invalid(format!(
            "Unknown tweak category '{id}'. Categories are a closed set: {}. See docs/architecture.md for what \
             each one promises.",
            known.join(", ")
        ))
    })
}

/// Display label, falling back to the id so an unknown category still renders.
pub fn name_of(id: &str) -> &str {
    find(id).map_or(id, |c| c.name)
}

/// Sort key. Unknown categories sort last.
pub fn order_of(id: &str) -> i32 {
    find(id).map_or(i32::MAX, |c| c.order)
}

pub fn group_of(id: &str) -> TweakGroup {
    find(id).map_or(TweakGroup::Windows, |c| c.group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_a_closed_set_in_display_order() {
        assert!(ALL.is_sorted_by_key(|c| (c.group, c.order)));
        assert_eq!(get("PING").unwrap().id, PING);
        assert!(get("shell").unwrap_err().message.contains("closed set: performance, input-lag"));
        assert_eq!((name_of("shell"), order_of("shell"), group_of("shell")), ("shell", i32::MAX, TweakGroup::Windows));
        assert!(find(STABILITY).unwrap().matches("Blue"));
        assert!(!find(STABILITY).unwrap().matches("mouse"));
        assert_eq!(in_group(TweakGroup::Gaming).count(), 4);
    }
}
