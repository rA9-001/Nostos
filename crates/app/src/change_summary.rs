//! What just happened, in one line and an optional second one.

use nostos_core::engine::Outcome;
use nostos_core::ipc::ChangeResult;
use nostos_core::localization;

use crate::kit::{t, tf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeSummary {
    pub headline: String,
    pub detail: Option<String>,
    pub is_problem: bool,
}

impl ChangeSummary {
    pub fn new(headline: impl Into<String>, detail: Option<String>, is_problem: bool) -> Self {
        Self { headline: headline.into(), detail, is_problem }
    }

    pub fn for_one(result: &ChangeResult, title: &str) -> Self {
        let (key, detail, problem) = match result.outcome {
            Outcome::Applied if result.requires_reboot => ("applied", Some("summary.applied.reboot"), false),
            Outcome::Applied => ("applied", Some("summary.applied.undoable"), false),
            Outcome::AlreadyApplied => ("alreadyset", Some("summary.alreadyset.detail"), false),
            Outcome::Reverted => ("undone", Some("summary.undone.detail"), false),
            Outcome::NothingToRevert => ("nothingtoundo", Some("summary.nothingtoundo.detail"), false),
            Outcome::Skipped => ("skipped", None, false),
            Outcome::RolledBack => ("rolledback", Some("summary.rolledback.detail"), true),
            Outcome::Unverified => ("unverified", Some("summary.unverified.detail"), true),
            Outcome::Failed => ("failed", None, true),
        };
        let detail = detail.map(|k| t(k).to_string()).or_else(|| sentence(&result.message));
        Self::new(tf!(&format!("summary.{key}"), title), detail, problem)
    }

    /// One result by its own name, several under `what`.
    pub fn of(results: &[ChangeResult], what: &str) -> Self {
        match results {
            [one] => Self::for_one(one, what),
            _ => Self::for_many(results, what),
        }
    }

    pub fn for_many(results: &[ChangeResult], what: &str) -> Self {
        if results.is_empty() {
            return Self::new(tf!("summary.nothingtodo", what), Some(t("summary.nothingtodo.detail").into()), false);
        }
        let count = |wanted: &[Outcome]| results.iter().filter(|r| wanted.contains(&r.outcome)).count() as i64;
        let changed = count(&[Outcome::Applied, Outcome::Reverted]);
        let already = count(&[Outcome::AlreadyApplied, Outcome::NothingToRevert]);
        let skipped = count(&[Outcome::Skipped]);
        let is_problem =
            |r: &&ChangeResult| matches!(r.outcome, Outcome::Failed | Outcome::RolledBack | Outcome::Unverified);
        let problems = results.iter().filter(is_problem).count() as i64;

        let headline = if changed == 0 {
            tf!("summary.nochanges", what)
        } else {
            tf!("summary.changesmade", localization::plural("summary.count.change", changed), what)
        };
        let mut notes = Vec::new();
        if already > 0 {
            notes.push(tf!("summary.note.already", already));
        }
        if skipped > 0 {
            notes.push(tf!("summary.note.skipped", skipped));
        }
        if let Some(first) = results.iter().find(is_problem) {
            let how_many = localization::plural("summary.count.problem", problems);
            notes.push(tf!("summary.note.problems", how_many, first.message.as_str()));
        }
        if results.iter().any(|r| r.requires_reboot) {
            notes.push(t("summary.note.reboot").into());
        }
        let detail = if notes.is_empty() { Some(t("summary.alldone").into()) } else { sentence(&notes.join("; ")) };
        Self::new(headline, detail, problems > 0)
    }
}

/// Starts with a capital and ends with a full stop: the engine writes fragments.
fn sentence(text: &str) -> Option<String> {
    let text = text.trim();
    let mut rest = text.chars();
    let first = rest.next()?;
    let end = if text.ends_with('.') { "" } else { "." };
    Some(first.to_uppercase().chain(rest).collect::<String>() + end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(outcome: Outcome, message: &str) -> ChangeResult {
        ChangeResult::new("a", outcome, message)
    }

    #[test]
    fn one_result_is_told_by_name() {
        let reboot = ChangeResult { requires_reboot: true, ..result(Outcome::Applied, "") };
        assert_eq!(ChangeSummary::for_one(&reboot, "X").detail.as_deref(), Some(t("summary.applied.reboot")));
        let failed = ChangeSummary::for_one(&result(Outcome::Failed, "access denied"), "X");
        assert_eq!((failed.detail.as_deref(), failed.is_problem), (Some("Access denied."), true));
        assert_eq!(ChangeSummary::for_one(&result(Outcome::Skipped, " "), "X").detail, None);
        for outcome in [
            Outcome::Applied,
            Outcome::AlreadyApplied,
            Outcome::Reverted,
            Outcome::NothingToRevert,
            Outcome::Skipped,
            Outcome::RolledBack,
            Outcome::Unverified,
            Outcome::Failed,
        ] {
            let s = ChangeSummary::for_one(&result(outcome, "why"), "Hibernation");
            assert!(s.headline.contains("Hibernation") && !s.headline.starts_with("summary."), "{s:?}");
            assert!(!s.detail.unwrap().starts_with("summary."));
        }
    }

    #[test]
    fn many_results_are_counted_and_the_first_problem_is_quoted() {
        let results = [
            result(Outcome::Applied, ""),
            result(Outcome::Reverted, ""),
            result(Outcome::AlreadyApplied, ""),
            result(Outcome::Failed, "the disk is full"),
            result(Outcome::RolledBack, "something else"),
        ];
        let s = ChangeSummary::for_many(&results, "Recommended");
        assert!(s.is_problem && s.headline.contains('2') && s.headline.contains("Recommended"), "{s:?}");
        let detail = s.detail.unwrap();
        assert!(detail.contains("the disk is full") && !detail.contains("something else"), "{detail}");
        assert!(!ChangeSummary::for_many(&[], "Recommended").is_problem);
    }
}
