use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::messages::answer;
use super::*;
use crate::engine::{Outcome, TweakStatus};
use crate::tweak::*;
use crate::{Timestamp, categories};

fn round_trip<T: Serialize + DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

#[test]
fn a_request_round_trips_with_and_without_a_payload() {
    let change = ChangeRequest {
        tweak_ids: vec!["mmcss.system-responsiveness".into(), "graphics.hags".into()],
        options: Options::from([("priority".into(), "High".into())]),
        target_process_id: Some(4242),
        dry_run: true,
        origin: "test".into(),
        ..Default::default()
    };
    let request = round_trip(&IpcRequest::with_payload(commands::APPLY, &change).unwrap());
    assert_eq!(request.command, "apply");
    assert_eq!(request.payload_as().unwrap(), Some(change));

    let bare = round_trip(&IpcRequest::create(commands::PING));
    assert_eq!(bare.payload_as::<ChangeRequest>().unwrap(), None);
    assert!(!serde_json::to_string(&bare).unwrap().contains("Payload"));
}

#[test]
fn a_request_from_any_client_means_what_it_says() {
    // 0.8.1's own, with what it leaves out.
    let old = r#"{"Id":"1","Command":"apply","Payload":{"TweakIds":["a"],"Options":{},"DryRun":true,"All":false,"Origin":"gui"}}"#;
    // By hand. A dry run missed over its spelling would be a real one.
    let camel = r#"{"id":"1","command":"apply","payload":{"tweakIds":["a"],"options":null,"dryRun":true,"origin":"gui","new":1}}"#;
    for line in [old, camel] {
        let request: IpcRequest = serde_json::from_str(line).unwrap();
        let change: ChangeRequest = request.payload_as().unwrap().unwrap();
        assert_eq!((change.tweak_ids.len(), change.dry_run, change.origin.as_str()), (1, true, "gui"), "{line}");
    }
    let change: ChangeRequest = serde_json::from_str(r#"{"TweakIds":null,"Origin":null}"#).unwrap();
    assert_eq!(change, ChangeRequest::default());
    assert_eq!(serde_json::from_str::<JournalRequest>("{}").unwrap().tail, 30);

    let nonsense: IpcRequest = serde_json::from_str(r#"{"Id":"1","Command":"apply","Payload":[1]}"#).unwrap();
    assert!(nonsense.payload_as::<ApplyProfileRequest>().is_err());
}

#[test]
fn a_response_carries_its_result_or_its_error() {
    let ping =
        PingResult { protocol_version: 5, service_version: "0.1.0".into(), process_id: 99, ..Default::default() };
    let response = round_trip(&IpcResponse::success("abc", &ping));
    assert_eq!((response.id.as_str(), response.ok), ("abc", true));
    assert_eq!(answer::<PingResult>("ping", response).unwrap(), ping);

    let refused = round_trip(&IpcResponse::failure("abc", "unknown tweak id"));
    assert!(!refused.ok && refused.result.is_none());
    assert_eq!(answer::<PingResult>("ping", refused).unwrap_err().message, "unknown tweak id");

    let empty = IpcResponse { result: None, ..IpcResponse::success("abc", &0) };
    assert_eq!(answer::<PingResult>("ping", empty).unwrap_err().message, "'ping' returned no result.");

    // A bare string is as good a result as a record.
    let text = round_trip(&IpcResponse::success("abc", "reverted 2 change(s)"));
    assert_eq!(text.result_as::<String>().unwrap().as_deref(), Some("reverted 2 change(s)"));
}

#[test]
fn a_status_keeps_its_choices_and_reads_the_same_in_0_8_1() {
    let option = |id: &str, recommended| TweakChoiceOption {
        id: id.into(),
        description: format!("The {id} one."),
        recommended,
        ..Default::default()
    };
    let metadata = TweakMetadata {
        id: "power.ultimate-performance".into(),
        category: categories::PERFORMANCE,
        scope: TweakScope::Process,
        risk: Risk::Moderate,
        evidence: Evidence::Measured,
        tags: vec!["windows-update".into()],
        choices: vec![TweakChoice {
            id: "level".into(),
            default_option: "balanced".into(),
            options: vec![option("balanced", true), option("max", false)],
            ..Default::default()
        }],
        ..Default::default()
    };
    let summary = TweakStatusSummary::from(TweakStatus {
        metadata,
        state: TweakState::unknown("needs 22H2"),
        is_managed_by_us: true,
        applicability: Applicability::no_with_key("reason.build", "needs 22H2", &["22H2"]),
    });
    assert_eq!(round_trip(&summary), summary);
    assert!(summary.tweak.needs_target() && summary.tweak.has_tag("Windows-Update"));

    let wire = serde_json::to_value(&summary).unwrap();
    assert_eq!(wire["NotApplicableReasonArgs"], json!(["22H2"]));
    assert_eq!(wire["IsManagedByUs"], true);
    assert_eq!(wire["Tweak"]["Scope"], "Process");
    assert_eq!(wire["Tweak"]["Lifetime"], "Persistent");
    assert_eq!(wire["Tweak"]["Risk"], "Moderate");
    assert_eq!(wire["Tweak"]["RequiresElevation"], true);
    assert_eq!(wire["Tweak"]["Choices"][0]["Options"][0]["Recommended"], true);
    assert_eq!(wire["Tweak"]["Choices"][0]["Options"][1]["Description"], "The max one.");
}

#[test]
fn a_summary_from_an_older_service_gets_what_it_lacks() {
    let old = r#"{"Id":"a","Title":"A","Summary":"","Category":"ping","Scope":"Process","Lifetime":"SessionOnly","Risk":"Safe","Evidence":"Plausible","RequiresReboot":false,"RequiresElevation":true,"Choices":[]}"#;
    let summary: TweakSummary = serde_json::from_str(old).unwrap();
    assert!(summary.needs_target() && summary.tags.is_empty() && !summary.retired);
}

#[test]
fn the_other_messages_use_the_names_the_wire_has_always_had() {
    let when = Timestamp::parse("2026-12-17T22:34:36.5Z").unwrap();
    let change =
        ChangeResult { requires_reboot: true, ..ChangeResult::new("graphics.hags", Outcome::RolledBack, "no") };
    let update = WindowsUpdateInstallResult { kb_article: Some("KB1".into()), hresult: -5, ..Default::default() };
    for (value, expected) in [
        // Names, not numbers: a person can read them, and reordering the enum changes nothing.
        (
            serde_json::to_string(&change).unwrap(),
            r#"{"TweakId":"graphics.hags","Outcome":"RolledBack","Message":"no","RequiresReboot":true}"#,
        ),
        // With a Z, or 0.8.1 takes it for local time.
        (
            serde_json::to_string(&ProgramRun { exe: "STEAM.EXE".into(), last_run_utc: when }).unwrap(),
            r#"{"Exe":"STEAM.EXE","LastRunUtc":"2026-12-17T22:34:36.5Z"}"#,
        ),
        (
            serde_json::to_string(&update).unwrap(),
            r#"{"UpdateId":"","Succeeded":false,"RebootRequired":false,"Message":"","HResult":-5,"NeedsAdministrator":false,"KbArticle":"KB1","ServiceTooOld":false}"#,
        ),
        (
            serde_json::to_string(&StartupSetRequest { id: "x".into(), enabled: true }).unwrap(),
            r#"{"Id":"x","Enabled":true}"#,
        ),
    ] {
        assert_eq!(value, expected);
    }
}

#[test]
fn request_ids_are_unique_so_replies_cannot_be_confused() {
    let ids: std::collections::HashSet<_> = (0..100).map(|_| IpcRequest::create(commands::PING).id).collect();
    assert_eq!(ids.len(), 100);
    assert!(ids.iter().all(|id| id.len() == 32));
}
