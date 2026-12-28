use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::{RawValue, to_raw_value};

use crate::engine::{Outcome, TweakOperationResult, TweakStatus};
use crate::id::new_id;
use crate::journal::JournalEntry;
use crate::json::null_default;
use crate::profiles::TweakProfile;
use crate::time::zulu;
use crate::tweak::{Evidence, Options, Risk, TweakChoice, TweakLifetime, TweakMetadata, TweakScope};
use crate::{Error, Result, Timestamp};

// Property names are PascalCase on the wire. 0.8.1 reads requests whatever their case, and a
// field missed over its spelling would turn a dry run into a real one, so requests also accept
// the usual camelCase.

/// The payload stays as text until the command says what it is.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct IpcRequest {
    #[serde(alias = "id")]
    pub id: String,
    #[serde(alias = "command")]
    pub command: String,
    #[serde(alias = "payload", default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Box<RawValue>>,
}

impl IpcRequest {
    pub fn create(command: &str) -> Self {
        Self { id: new_id(), command: command.into(), payload: None }
    }

    pub fn with_payload(command: &str, payload: &(impl Serialize + ?Sized)) -> Result<Self> {
        Ok(Self { payload: Some(to_raw_value(payload)?), ..Self::create(command) })
    }

    /// `None` when the request carries no payload.
    pub fn payload_as<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        parse(self.payload.as_deref())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct IpcResponse {
    pub id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<RawValue>>,
}

impl IpcResponse {
    pub fn success(id: &str, result: &(impl Serialize + ?Sized)) -> Self {
        match to_raw_value(result) {
            Ok(result) => Self { id: id.into(), ok: true, error: None, result: Some(result) },
            Err(e) => Self::failure(id, e.to_string()),
        }
    }

    pub fn failure(id: &str, error: impl Into<String>) -> Self {
        Self { id: id.into(), ok: false, error: Some(error.into()), result: None }
    }

    pub fn result_as<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        parse(self.result.as_deref())
    }
}

fn parse<T: DeserializeOwned>(json: Option<&RawValue>) -> Result<Option<T>> {
    Ok(json.map(|json| serde_json::from_str(json.get())).transpose()?)
}

// ------------------------------------------------------------------ payloads

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PingResult {
    pub protocol_version: i32,
    pub service_version: String,
    pub process_id: u32,
    pub catalog_size: usize,
    pub outstanding_changes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ChangeRequest {
    /// Tweaks to act on. Ignored when `all` is set on a revert.
    #[serde(alias = "tweakIds", deserialize_with = "null_default")]
    pub tweak_ids: Vec<String>,
    #[serde(alias = "options", deserialize_with = "null_default")]
    pub options: Options,
    /// Required for process-scoped tweaks.
    #[serde(alias = "targetProcessId", skip_serializing_if = "Option::is_none")]
    pub target_process_id: Option<u32>,
    #[serde(alias = "targetProcessName", skip_serializing_if = "Option::is_none")]
    pub target_process_name: Option<String>,
    #[serde(alias = "dryRun")]
    pub dry_run: bool,
    #[serde(alias = "all")]
    pub all: bool,
    /// Where the change came from, recorded in the journal.
    #[serde(alias = "origin", deserialize_with = "or_ipc")]
    pub origin: String,
}

impl Default for ChangeRequest {
    fn default() -> Self {
        Self {
            tweak_ids: Vec::new(),
            options: Options::new(),
            target_process_id: None,
            target_process_name: None,
            dry_run: false,
            all: false,
            origin: "ipc".into(),
        }
    }
}

fn or_ipc<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(|| "ipc".into()))
}

/// A [`TweakOperationResult`] without its error, which never crosses the pipe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ChangeResult {
    pub tweak_id: String,
    pub outcome: Outcome,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub requires_reboot: bool,
}

impl ChangeResult {
    pub fn new(tweak_id: impl Into<String>, outcome: Outcome, message: impl Into<String>) -> Self {
        Self { tweak_id: tweak_id.into(), outcome, message: message.into(), requires_reboot: false }
    }
}

impl From<TweakOperationResult> for ChangeResult {
    fn from(r: TweakOperationResult) -> Self {
        Self { tweak_id: r.tweak_id, outcome: r.outcome, message: r.message, requires_reboot: r.requires_reboot }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TweakSummary {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub category: String,
    pub scope: TweakScope,
    pub lifetime: TweakLifetime,
    pub risk: Risk,
    pub evidence: Evidence,
    pub requires_reboot: bool,
    pub requires_elevation: bool,
    pub choices: Vec<TweakChoice>,
    /// Whether to offer a process picker. Missing from a service built before the field existed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub takes_target_process: Option<bool>,
    /// For grouping by something other than category: the Windows Update tab is drawn from the
    /// "windows-update" tag.
    #[serde(deserialize_with = "null_default")]
    pub tags: Vec<String>,
    /// No longer offered, listed only because this PC still has it applied.
    pub retired: bool,
}

impl TweakSummary {
    /// True when this tweak has to be told which program it is about.
    pub fn needs_target(&self) -> bool {
        self.takes_target_process.unwrap_or(self.scope == TweakScope::Process)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }
}

impl From<TweakMetadata> for TweakSummary {
    fn from(m: TweakMetadata) -> Self {
        Self {
            takes_target_process: Some(m.takes_target_process()),
            id: m.id,
            title: m.title,
            summary: m.summary,
            category: m.category.into(),
            scope: m.scope,
            lifetime: m.lifetime,
            risk: m.risk,
            evidence: m.evidence,
            requires_reboot: m.requires_reboot,
            requires_elevation: m.requires_elevation,
            choices: m.choices,
            tags: m.tags,
            retired: m.retired,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TweakStatusSummary {
    pub tweak: TweakSummary,
    pub is_applied: bool,
    pub is_managed_by_us: bool,
    pub state_description: String,
    pub is_applicable: bool,
    /// In English, with the key and the values that translate it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason_args: Option<Vec<String>>,
}

impl From<TweakStatus> for TweakStatusSummary {
    fn from(s: TweakStatus) -> Self {
        Self {
            tweak: s.metadata.into(),
            is_applied: s.state.is_applied,
            is_managed_by_us: s.is_managed_by_us,
            state_description: s.state.description,
            is_applicable: s.applicability.is_applicable,
            not_applicable_reason: s.applicability.reason,
            not_applicable_reason_key: s.applicability.reason_key,
            not_applicable_reason_args: s.applicability.reason_args,
        }
    }
}

/// One thing that runs when you sign in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct StartupEntry {
    /// Stable identifier, e.g. `user-run:Steam`. What `startup-set` names.
    pub id: String,
    pub name: String,
    pub source: String,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    pub is_enabled: bool,
    pub location: String,
    /// True when switching it affects every account, and so needs the service.
    pub is_machine_wide: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StartupSetRequest {
    #[serde(alias = "id")]
    pub id: String,
    #[serde(alias = "enabled", default)]
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct StartupSetResult {
    pub id: String,
    /// False when the entry was not found or the write was refused.
    pub ok: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NetworkRepairRequest {
    /// RenewAddress, RestartAdapter or ResetWinsock.
    #[serde(alias = "step")]
    pub step: String,
    /// Windows' name for the network adapter it applies to.
    #[serde(alias = "adapter", default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NetworkRepairResult {
    pub step: String,
    pub ok: bool,
    pub message: String,
    pub needs_administrator: bool,
}

/// One program the Prefetch folder remembers: its file name ("STEAM.EXE") and when it last ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProgramRun {
    pub exe: String,
    #[serde(with = "zulu")]
    pub last_run_utc: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct JournalRequest {
    #[serde(alias = "tail")]
    pub tail: i32,
}

impl Default for JournalRequest {
    fn default() -> Self {
        Self { tail: 30 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct JournalLine {
    pub timestamp_utc: Timestamp,
    pub tweak_id: String,
    pub action: String,
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl From<JournalEntry> for JournalLine {
    fn from(e: JournalEntry) -> Self {
        Self {
            timestamp_utc: e.timestamp_utc,
            tweak_id: e.tweak_id,
            action: e.action.to_string(),
            origin: e.origin,
            detail: e.detail,
            error: e.error,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ProfileSummary {
    pub name: String,
    pub description: String,
    pub tweak_count: usize,
    /// What it would apply, in the profile's order. A service from before the field sends none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tweak_ids: Option<Vec<String>>,
}

impl From<TweakProfile> for ProfileSummary {
    fn from(p: TweakProfile) -> Self {
        Self {
            name: p.name,
            description: p.description,
            tweak_count: p.tweaks.len(),
            tweak_ids: Some(p.tweaks.into_iter().map(|t| t.tweak_id).collect()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ApplyProfileRequest {
    #[serde(alias = "name")]
    pub name: String,
    #[serde(alias = "dryRun", default)]
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WindowsUpdateInstallRequest {
    /// Windows Update's own id, a GUID. The service searches for the update itself rather than
    /// taking any description of it from the caller.
    #[serde(alias = "updateId")]
    pub update_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct WindowsUpdateInstallResult {
    pub update_id: String,
    /// Windows Update reports the install succeeded, with or without warnings.
    pub succeeded: bool,
    pub reboot_required: bool,
    /// What happened, in English.
    pub message: String,
    /// Windows Update's result code, 0 when it succeeded.
    #[serde(rename = "HResult")]
    pub hresult: i32,
    /// It failed only because the caller was not elevated.
    pub needs_administrator: bool,
    /// The update's title, when it was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// "KB5048685", when the update has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kb_article: Option<String>,
    /// Set by the app, never sent by a service: the service does not know the command.
    pub service_too_old: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SelfUpdateRequest {
    /// The release the app was offered, "0.5.0". The service looks the release up itself: the
    /// caller names a version, never a file or an address.
    #[serde(alias = "version")]
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct SelfUpdateResult {
    /// The release is verified and unpacked and the swap has begun. The service stops for it and
    /// comes back as the new version; the answer arrives before that.
    pub started: bool,
    pub message: String,
    /// Set by the app, never sent by a service, which then does it behind a prompt.
    pub service_too_old: bool,
}

/// The answer of a command, or the error the service gave for it.
pub(super) fn answer<T: DeserializeOwned>(command: &str, response: IpcResponse) -> Result<T> {
    if !response.ok {
        return Err(Error::other(response.error.unwrap_or_else(|| format!("'{command}' failed."))));
    }
    response.result_as()?.ok_or_else(|| Error::other(format!("'{command}' returned no result.")))
}
