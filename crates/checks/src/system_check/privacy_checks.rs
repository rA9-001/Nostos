//! The rules behind the Privacy page: who has used the camera, microphone and location, from the
//! record Windows keeps for Settings, and the settings that send data to Microsoft, apps or
//! websites.

use nostos_core::Timestamp;

use super::system_checks::{CheckAction, CheckResult, CheckStatus, args};
use super::system_facts::SystemFacts;
use crate::date::DateOnly;

/// One app's use of the camera, microphone or location, as Windows recorded it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppAccess {
    /// A Store app's name, or a program's file name.
    pub app: String,
    /// When it last started using it; `None` when never.
    pub last_used_utc: Option<Timestamp>,
    /// True while it is using it now.
    pub in_use: bool,
}

/// What the Privacy page judges. `None` always means "could not be read", never "off".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrivacyFacts {
    pub camera: Option<Vec<AppAccess>>,
    pub microphone: Option<Vec<AppAccess>>,
    pub location: Option<Vec<AppAccess>>,
    pub advertising_id_on: Option<bool>,
    pub activity_history_on: Option<bool>,
    /// 0 security (Enterprise only), 1 required, 3 optional.
    pub diagnostic_level: Option<i32>,
    pub tailored_experiences_on: Option<bool>,
    pub suggestions_on: Option<bool>,
    pub online_speech_on: Option<bool>,
    pub typing_data_on: Option<bool>,
    pub website_language_on: Option<bool>,
    pub feedback_requests_on: Option<bool>,
}

/// How far back "recently" reaches for the camera, microphone and location.
const RECENT_DAYS: i32 = 30;

pub fn evaluate(facts: &SystemFacts, today: DateOnly) -> Vec<CheckResult> {
    let unread = PrivacyFacts::default();
    let p = facts.privacy.as_ref().unwrap_or(&unread);
    let since = today.add_days(-RECENT_DAYS).start_utc();

    let mut results = vec![
        access("privacy.camera", p.camera.as_deref(), since, "ms-settings:privacy-webcam"),
        access("privacy.microphone", p.microphone.as_deref(), since, "ms-settings:privacy-microphone"),
        access("privacy.location", p.location.as_deref(), since, "ms-settings:privacy-location"),
        diagnostics(p.diagnostic_level),
        sharing("privacy.tailored", p.tailored_experiences_on, "privacy.tailored-experiences-off"),
        sharing("privacy.advertising", p.advertising_id_on, "privacy.advertising-id-off"),
        sharing("privacy.activity", p.activity_history_on, "privacy.activity-history-off"),
        sharing("privacy.suggestions", p.suggestions_on, "shell.suggestions-off"),
        sharing("privacy.speech", p.online_speech_on, "privacy.online-speech-off"),
        sharing("privacy.typing", p.typing_data_on, "privacy.typing-data-off"),
        sharing("privacy.language", p.website_language_on, "privacy.website-language-off"),
        sharing("privacy.feedback", p.feedback_requests_on, "privacy.feedback-requests-off"),
    ];
    results.sort_by_key(|r| r.status);
    results
}

/// The apps' names, each once, in the order they come.
fn names<'a>(apps: impl Iterator<Item = &'a AppAccess>) -> Vec<&'a str> {
    let mut names = Vec::new();
    for a in apps {
        if !names.contains(&a.app.as_str()) {
            names.push(&a.app);
        }
    }
    names
}

/// Who used it recently. Args: how many apps, their names (most recent first), when the most
/// recent one last did. Information, never a judgement, except that something using it right now
/// is worth a look.
fn access(id: &str, apps: Option<&[AppAccess]>, since: Timestamp, settings: &'static str) -> CheckResult {
    let Some(apps) = apps else { return CheckResult::unknown(id) };
    let action = CheckAction::settings(settings, "check.action.privacysettings");

    let now = names(apps.iter().filter(|a| a.in_use));
    if !now.is_empty() {
        return CheckResult::new(id, CheckStatus::Consider, "now", args![now.len(), now.join(", "), ""]).with(action);
    }

    let mut recent: Vec<_> = apps.iter().filter(|a| a.last_used_utc >= Some(since)).collect();
    recent.sort_by_key(|a| std::cmp::Reverse(a.last_used_utc));
    let Some(last) = recent.first().and_then(|a| a.last_used_utc) else {
        return CheckResult::new(id, CheckStatus::Good, "none", args![0, "", ""]).with(action);
    };
    let names = names(recent.into_iter());
    let mut list = names[..names.len().min(6)].join(", ");
    if names.len() > 6 {
        list += &format!(" +{}", names.len() - 6);
    }
    CheckResult::new(id, CheckStatus::Good, "used", args![names.len(), list, last]).with(action)
}

/// Optional diagnostic data is the setting that sends the most; required is the floor on Home and Pro.
fn diagnostics(level: Option<i32>) -> CheckResult {
    const ID: &str = "privacy.diagnostics";
    match level {
        None => CheckResult::unknown(ID),
        Some(2..) => CheckResult::new(ID, CheckStatus::Consider, "optional", args![])
            .with(CheckAction::tweak("privacy.telemetry-policy", "check.action.turnoff")),
        Some(_) => CheckResult::new(ID, CheckStatus::Good, "required", args![]),
    }
}

/// Something that shares what you do: worth considering when on, fine when off.
fn sharing(id: &str, on: Option<bool>, tweak: &'static str) -> CheckResult {
    match on {
        None => CheckResult::unknown(id),
        Some(false) => CheckResult::new(id, CheckStatus::Good, "off", args![]),
        Some(true) => CheckResult::new(id, CheckStatus::Consider, "on", args![])
            .with(CheckAction::tweak(tweak, "check.action.turnoff")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_check::system_checks::CheckActionKind;
    use crate::test::*;

    fn check(privacy: PrivacyFacts) -> Vec<CheckResult> {
        evaluate(&SystemFacts { privacy: Some(privacy), ..Default::default() }, DateOnly::new(2026, 12, 16))
    }

    fn facts(on: bool) -> PrivacyFacts {
        PrivacyFacts {
            camera: Some(vec![]),
            microphone: Some(vec![]),
            location: Some(vec![]),
            advertising_id_on: Some(on),
            activity_history_on: Some(on),
            diagnostic_level: Some(if on { 3 } else { 1 }),
            tailored_experiences_on: Some(on),
            suggestions_on: Some(on),
            online_speech_on: Some(on),
            typing_data_on: Some(on),
            website_language_on: Some(on),
            feedback_requests_on: Some(on),
        }
    }

    fn sharing() -> PrivacyFacts {
        let used = |app: &str, day: &str, in_use| AppAccess { app: app.into(), last_used_utc: Some(at(day)), in_use };
        PrivacyFacts {
            camera: Some(vec![used("Discord", "2026-12-08", true)]),
            microphone: Some(vec![
                used("Old", "2026-09-08", false),
                used("Discord", "2026-12-07", false),
                used("OBS Studio", "2026-12-08", false),
            ]),
            ..facts(true)
        }
    }

    #[test]
    fn a_private_pc_is_fine_everywhere_and_what_could_not_be_read_is_unknown() {
        assert!(check(facts(false)).iter().all(|r| r.status == CheckStatus::Good));
        let unread = evaluate(&SystemFacts::default(), DateOnly::default());
        assert_eq!(unread.len(), 12);
        assert!(unread.iter().all(|r| r.status == CheckStatus::Unknown));
    }

    #[test]
    fn each_sharing_setting_that_is_on_offers_the_tweak_that_turns_it_off() {
        for r in check(facts(true)).iter().filter(|r| r.action.is_none_or(|a| a.kind != CheckActionKind::OpenSettings))
        {
            let action = r.action.unwrap();
            assert_eq!(r.status, CheckStatus::Consider, "{}", r.id);
            assert_eq!((action.kind, action.label_key), (CheckActionKind::ShowTweak, "check.action.turnoff"));
        }
    }

    #[test]
    fn recent_use_is_information_and_use_right_now_is_worth_a_look() {
        let results = check(sharing());
        let (camera, microphone) = (only(&results, "privacy.camera"), only(&results, "privacy.microphone"));
        assert_eq!((camera.outcome.as_str(), camera.status), ("now", CheckStatus::Consider));
        assert_eq!(text(&camera.args[1]), "Discord");
        assert_eq!((microphone.outcome.as_str(), microphone.status), ("used", CheckStatus::Good));
        assert_eq!(microphone.args, args![2, "OBS Studio, Discord", at("2026-12-08")]);
        assert_eq!(only(&results, "privacy.location").outcome, "none");
    }

    #[test]
    fn every_outcome_is_worded_in_both_languages_and_whatever_is_not_fine_says_what_to_do() {
        let results = [check(facts(false)), check(sharing())].concat();
        assert_reads_well(&results, is_not_fine);
        assert_buttons_work(&results);
    }
}
