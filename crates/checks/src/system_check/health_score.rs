//! One number for how this PC is doing, from 0 to 100, for the welcome page.
//!
//! It is the sum of what the System check, Security and the Watcher already found, and no page
//! takes off more than its cap. So it moves only when something on those pages changes, and
//! fixing what they list is the way to raise it.

pub const PROBLEM_WEIGHT: i32 = 12;
pub const CONSIDER_WEIGHT: i32 = 4;
pub const PAGE_CAP: i32 = 45;

/// What happened lately counts for less than what is wrong now: it cannot be undone, only watched.
pub const WATCHER_CAP: i32 = 25;

/// How one page judged this PC: what to fix, and what is worth a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthPage {
    pub problems: i32,
    pub considers: i32,
    /// The most this page can take off the score, so one page cannot sink it alone.
    pub cap: i32,
}

impl HealthPage {
    pub fn new(problems: i32, considers: i32) -> Self {
        Self { problems, considers, cap: PAGE_CAP }
    }
}

/// Rows that do not count: hardware a program cannot change, and preferences that are fine either
/// way. A score that drops for them only says "buy a new PC" or "agree with us".
const NOT_SCORED: [&str; 8] = [
    "memory.channels",
    "memory.amount",
    "gpu.link",
    "storage.games",
    "windows.gamemode",
    "windows.recording",
    "windows.hags",
    "power.plan",
];

/// Watcher rows the System check already scores: low space is its storage row, a drive getting
/// worse its wear row, and space found weekly is a suggestion, not a fault.
const SCORED_ELSEWHERE: [&str; 3] = ["problem.disk.low", "problem.drive.worse", "problem.space.found"];

/// Whether a row of a page counts towards the score.
pub fn counts(id: &str) -> bool {
    !NOT_SCORED.contains(&id) && !SCORED_ELSEWHERE.contains(&id)
}

pub fn from(pages: &[HealthPage]) -> i32 {
    let lost: i32 = pages.iter().map(|p| p.cap.min(p.problems * PROBLEM_WEIGHT + p.considers * CONSIDER_WEIGHT)).sum();
    (100 - lost).clamp(0, 100)
}

/// "good", "fair" or "poor": the word beside the number.
pub fn grade(score: i32) -> &'static str {
    match score {
        85.. => "good",
        60.. => "fair",
        _ => "poor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_check::system_checks::IDS;

    #[test]
    fn a_clean_pc_scores_100_and_each_page_can_only_take_off_its_share() {
        let page = HealthPage::new;
        assert_eq!(from(&[page(0, 0); 3]), 100);
        assert_eq!(from(&[page(1, 1)]), 100 - 12 - 4);
        assert_eq!(from(&[page(20, 0)]), 100 - PAGE_CAP);
        assert_eq!(from(&[HealthPage { cap: WATCHER_CAP, ..page(20, 0) }]), 100 - WATCHER_CAP);
        assert_eq!(from(&[page(20, 0); 3]), 0);
    }

    #[test]
    fn the_score_ignores_hardware_preferences_and_what_another_page_already_counts() {
        for (id, expected) in [
            ("memory.channels", false),
            ("windows.gamemode", false),
            ("problem.disk.low", false),
            ("storage.free", true),
            ("problem.app.crash", true),
        ] {
            assert_eq!(counts(id), expected, "{id}");
        }
        assert!(NOT_SCORED.iter().all(|id| IDS.contains(id)));
    }

    #[test]
    fn the_word_beside_the_number() {
        for (score, word) in [(100, "good"), (85, "good"), (84, "fair"), (60, "fair"), (59, "poor")] {
            assert_eq!(grade(score), word);
        }
    }
}
