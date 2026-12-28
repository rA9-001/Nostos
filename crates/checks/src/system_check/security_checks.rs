//! The rules behind the Security page. Nothing here turns a protection off, or suggests it: a
//! finding is either a protection that is off, or a way in that is open.

use super::system_checks::{CheckAction, CheckResult, CheckStatus, args};
use super::system_facts::SystemFacts;
use crate::date::DateOnly;

/// How well this PC is protected, as Windows itself reports it. `None` means "could not be
/// read", never "fine": on a security page the difference is the whole point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SecurityFacts {
    /// Windows Security Center's verdict on the antivirus, whoever made it.
    pub antivirus_ok: Option<bool>,
    /// The same for the firewall.
    pub firewall_ok: Option<bool>,
    /// User Account Control: false lets every program run as administrator.
    pub account_control_on: Option<bool>,
    /// True when UAC is on but set to never ask.
    pub account_control_silent: Option<bool>,
    pub secure_boot_on: Option<bool>,
    /// 0 for no TPM, 1 for 1.2, 2 for 2.0.
    pub tpm_version: Option<i32>,
    /// BitLocker or device encryption on the Windows drive.
    pub system_drive_encrypted: Option<bool>,
    pub remote_desktop_on: Option<bool>,
    /// True when Windows signs in without asking for a password.
    pub automatic_sign_in: Option<bool>,
    /// LSA protection: sign-in secrets kept from other programs.
    pub credential_protection_on: Option<bool>,
}

pub fn evaluate(facts: &SystemFacts, _today: DateOnly) -> Vec<CheckResult> {
    use CheckStatus::{Consider, Good, Problem};
    let unread = SecurityFacts::default();
    let s = facts.security.as_ref().unwrap_or(&unread);
    let memory_integrity = facts.windows.as_ref().and_then(|w| w.memory_integrity_on);
    let security = |target| Some(CheckAction::settings(target, "check.action.security"));
    let tweak = |id| Some(CheckAction::tweak(id, "check.action.tweak"));

    let mut results = vec![
        protection("security.antivirus", s.antivirus_ok, Problem, security("windowsdefender://threat")),
        protection("security.firewall", s.firewall_ok, Problem, security("windowsdefender://network")),
        account_control(s),
        // Told, never flagged. It guards against one thing, somebody walking off with the drive,
        // and costs a recovery key that locks the owner out when it is lost. Somebody who wants
        // it knows; nagging everybody else made a well set up PC look like it was not.
        protection("security.encryption", s.system_drive_encrypted, Good, None),
        protection("security.secureboot", s.secure_boot_on, Consider, None),
        tpm(s.tpm_version),
        protection(
            "security.memoryintegrity",
            memory_integrity,
            Consider,
            Some(CheckAction::settings("windowsdefender://coreisolation", "check.action.coreisolation")),
        ),
        protection("security.lsa", s.credential_protection_on, Consider, tweak("security.lsa-protection")),
        exposure("security.signin", s.automatic_sign_in, None),
        exposure("security.remotedesktop", s.remote_desktop_on, tweak("security.remote-desktop-off")),
    ];
    results.sort_by_key(|r| r.status);
    results
}

/// Something that should be on.
fn protection(id: &str, on: Option<bool>, when_off: CheckStatus, action: Option<CheckAction>) -> CheckResult {
    match on {
        None => CheckResult::unknown(id),
        Some(true) => CheckResult::new(id, CheckStatus::Good, "on", args![]),
        Some(false) => CheckResult::new(id, when_off, "off", args![]).with(action),
    }
}

/// Something that is better off unless it is used: a choice, so never a problem.
fn exposure(id: &str, on: Option<bool>, action: Option<CheckAction>) -> CheckResult {
    match on {
        None => CheckResult::unknown(id),
        Some(false) => CheckResult::new(id, CheckStatus::Good, "off", args![]),
        Some(true) => CheckResult::new(id, CheckStatus::Consider, "on", args![]).with(action),
    }
}

fn account_control(s: &SecurityFacts) -> CheckResult {
    const ID: &str = "security.uac";
    let outcome = match (s.account_control_on, s.account_control_silent) {
        (None, _) => return CheckResult::unknown(ID),
        (Some(false), _) => "off",
        (Some(true), Some(true)) => "silent",
        _ => return CheckResult::new(ID, CheckStatus::Good, "on", args![]),
    };
    CheckResult::new(ID, CheckStatus::Problem, outcome, args![])
        .with(CheckAction::settings("UserAccountControlSettings.exe", "check.action.uac"))
}

fn tpm(version: Option<i32>) -> CheckResult {
    const ID: &str = "security.tpm";
    match version {
        None => CheckResult::unknown(ID),
        Some(2..) => CheckResult::new(ID, CheckStatus::Good, "on", args![]),
        Some(1) => CheckResult::new(ID, CheckStatus::Consider, "old", args![]),
        Some(_) => CheckResult::new(ID, CheckStatus::Consider, "off", args![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_check::system_checks::CheckActionKind;
    use crate::system_check::system_facts::WindowsFacts;
    use crate::test::*;

    fn facts(safe: bool) -> SecurityFacts {
        SecurityFacts {
            antivirus_ok: Some(safe),
            firewall_ok: Some(safe),
            account_control_on: Some(safe),
            account_control_silent: Some(false),
            secure_boot_on: Some(safe),
            tpm_version: Some(if safe { 2 } else { 0 }),
            system_drive_encrypted: Some(safe),
            remote_desktop_on: Some(!safe),
            automatic_sign_in: Some(!safe),
            credential_protection_on: Some(safe),
        }
    }

    fn check(security: SecurityFacts, integrity: Option<bool>) -> Vec<CheckResult> {
        let windows = Some(WindowsFacts { memory_integrity_on: integrity, ..Default::default() });
        evaluate(&SystemFacts { security: Some(security), windows, ..Default::default() }, DateOnly::default())
    }

    fn silent() -> SecurityFacts {
        SecurityFacts { account_control_silent: Some(true), tpm_version: Some(1), ..facts(true) }
    }

    #[test]
    fn a_well_protected_pc_has_nothing_to_fix_and_what_could_not_be_read_is_never_fine() {
        assert!(check(facts(true), Some(true)).iter().all(|r| r.status == CheckStatus::Good));
        for results in [evaluate(&SystemFacts::default(), DateOnly::default()), check(SecurityFacts::default(), None)] {
            assert_eq!(results.len(), 10);
            assert!(results.iter().all(|r| r.status == CheckStatus::Unknown));
        }
    }

    #[test]
    fn no_antivirus_firewall_or_account_control_is_a_problem() {
        let results = check(facts(false), Some(false));
        let problems = results.iter().filter(|r| r.status == CheckStatus::Problem);
        assert_eq!(
            problems.map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["security.antivirus", "security.firewall", "security.uac"]
        );
        assert_eq!(results[0].status, CheckStatus::Problem);

        // An unencrypted drive is mentioned and never held against the PC.
        let encryption = only(&results, "security.encryption");
        assert_eq!((encryption.status, encryption.outcome.as_str()), (CheckStatus::Good, "off"));
        assert_eq!(only(&results, "security.memoryintegrity").status, CheckStatus::Consider);
    }

    #[test]
    fn account_control_that_never_asks_is_as_bad_as_none() {
        let results = check(silent(), Some(true));
        let uac = only(&results, "security.uac");
        assert_eq!((uac.status, uac.outcome.as_str()), (CheckStatus::Problem, "silent"));
    }

    #[test]
    fn every_outcome_is_worded_in_both_languages_and_whatever_is_not_fine_says_what_to_do() {
        let results =
            [check(facts(true), Some(true)), check(facts(false), Some(false)), check(silent(), None)].concat();
        assert_reads_well(&results, is_not_fine);
        assert_buttons_work(&results);
        let kinds = [CheckActionKind::OpenSettings, CheckActionKind::ShowTweak];
        assert!(results.iter().filter_map(|r| r.action).all(|a| kinds.contains(&a.kind)));
    }
}
