//! What a tweak is: one reversible change to the machine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::categories::{self, TweakCategory};
use crate::json::null_default;
use crate::log::Log;
use crate::{Error, Result, Timestamp};

/// Tweak parameters by name, e.g. `{"level": "balanced"}`. Look them up with [`option`]: names
/// compare without case.
pub type Options = BTreeMap<String, String>;

pub fn option<'a>(options: &'a Options, key: &str) -> Option<&'a str> {
    options
        .get(key)
        .or_else(|| options.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
        .map(String::as_str)
}

/// One reversible change to the machine.
///
/// Nothing may be applied that cannot be read, captured, reverted and verified. A tweak that
/// cannot implement `capture` honestly does not belong in the catalog. Several tweaks are read
/// at the same time, from different threads.
pub trait Tweak: Send + Sync {
    fn metadata(&self) -> &TweakMetadata;

    /// Reads the live value. Must never change anything, and must work unelevated where possible.
    fn read(&self, context: &TweakContext) -> Result<TweakState>;

    /// Captures the prior value so `revert` can restore exactly it.
    fn capture(&self, context: &TweakContext) -> Result<TweakSnapshot>;

    fn apply(&self, context: &TweakContext) -> Result<()>;

    /// Restores the captured value. Must be idempotent and tolerate a stale snapshot.
    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()>;

    /// Confirms the change stuck. Windows Update silently resets several of these values.
    fn verify(&self, context: &TweakContext) -> Result<bool>;

    /// Whether this tweak can work on this machine at all.
    fn check_applicability(&self, _context: &TweakContext) -> Result<Applicability> {
        Ok(Applicability::APPLICABLE)
    }
}

/// Whether a tweak can work here, and if not, why.
///
/// The reason is always English, for the log and the command line. The key that translates it
/// travels beside it: these are produced inside a service running as SYSTEM, which has no user
/// and so no language to answer in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applicability {
    pub is_applicable: bool,
    pub reason: Option<String>,
    pub reason_key: Option<String>,
    pub reason_args: Option<Vec<String>>,
}

impl Applicability {
    pub const APPLICABLE: Self = Self { is_applicable: true, reason: None, reason_key: None, reason_args: None };

    /// Not applicable, with English text only.
    pub fn no(reason: impl Into<String>) -> Self {
        Self { is_applicable: false, reason: Some(reason.into()), ..Self::APPLICABLE }
    }

    /// Not applicable, with English text and the key and values that translate it.
    pub fn no_with_key(reason_key: impl Into<String>, reason: impl Into<String>, args: &[&str]) -> Self {
        Self {
            reason_key: Some(reason_key.into()),
            reason_args: Some(args.iter().map(|a| a.to_string()).collect()),
            ..Self::no(reason)
        }
    }
}

/// Everything a tweak needs from the outside world for one operation.
#[derive(Clone, Default)]
pub struct TweakContext {
    pub options: Options,
    /// Target for process-scoped tweaks. Ignored otherwise.
    pub target_process_id: Option<u32>,
    pub target_process_name: Option<String>,
    /// Apply and Revert must change nothing and say what they would do.
    pub dry_run: bool,
    pub log: Log,
}

impl TweakContext {
    pub fn with(&self, options: Options) -> Self {
        Self { options, ..self.clone() }
    }

    pub fn for_process(&self, pid: u32, name: Option<String>) -> Self {
        Self { target_process_id: Some(pid), target_process_name: name, ..self.clone() }
    }

    pub fn get_string(&self, key: &str) -> Option<&str> {
        option(&self.options, key)
    }

    pub fn get_int(&self, key: &str, fallback: i32) -> i32 {
        self.get_string(key).and_then(|v| v.trim().parse().ok()).unwrap_or(fallback)
    }

    pub fn get_bool(&self, key: &str, fallback: bool) -> bool {
        match self.get_string(key).map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("true") => true,
            Some(v) if v.eq_ignore_ascii_case("false") => false,
            _ => fallback,
        }
    }
}

/// What the tweak touches, which decides who has to be privileged to do it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TweakScope {
    /// Machine-wide state: HKLM, services, power schemes, drivers.
    #[default]
    Machine,
    /// Per-user state: HKCU, per-user shell settings.
    User,
    /// A single live process: priority, affinity, QoS.
    Process,
}

/// Whether a change outlives the boot that made it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TweakLifetime {
    /// Survives a restart. Checked again on every service start.
    #[default]
    Persistent,
    /// Gone on restart or process exit.
    SessionOnly,
}

/// How bad it is if this tweak is wrong for the user's machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Risk {
    /// Reversible, no boot impact, no hardware interaction.
    #[default]
    Safe,
    /// Reversible but user-visible: battery life, background app behaviour.
    Moderate,
    /// Can leave the machine unbootable or headless. A restore point is taken first.
    Risky,
    /// Unproven and potentially destabilising. Hidden behind an explicit opt-in.
    Experimental,
}

/// How much reason there is to believe this tweak does anything. Ordered best first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Evidence {
    /// Frametime deltas measured on real hardware, with the data linked from the docs page.
    Measured,
    /// Documented mechanism, no frametime data. The docs page says how far that goes.
    #[default]
    Plausible,
}

/// Static description of a tweak. Contains no machine state.
#[derive(Clone, Debug, PartialEq)]
pub struct TweakMetadata {
    /// Stable dotted identifier, e.g. "mmcss.system-responsiveness". Never renamed once shipped.
    pub id: String,
    pub title: String,
    pub summary: String,
    /// The outcome this tweak claims to improve: one of the ids in [`categories`]. For text read
    /// from a file use `categories::get(text)?.id`. The registry refuses anything else.
    pub category: &'static str,
    pub scope: TweakScope,
    /// Whether it must be told which program it is about. `None` means "when process-scoped";
    /// `process.persistent-priority` is machine-scoped and still needs one.
    pub takes_target_process: Option<bool>,
    pub lifetime: TweakLifetime,
    pub risk: Risk,
    pub evidence: Evidence,
    pub requires_reboot: bool,
    pub requires_elevation: bool,
    /// Whether the service puts this back when the machine has drifted. False for NVIDIA driver
    /// settings, where drift means a person changed them in the NVIDIA Control Panel on purpose.
    pub reapplies_on_drift: bool,
    /// No longer offered. Kept only so a PC where it is still applied can undo it: never applied,
    /// never re-applied on drift, listed only while applied.
    pub retired: bool,
    pub tags: Vec<String>,
    /// Tweak ids that must not be applied alongside this one.
    pub conflicts_with: Vec<String>,
    /// Settings the user picks between, each explained. Empty for most tweaks.
    pub choices: Vec<TweakChoice>,
}

/// For `..Default::default()`. The id and the category stay empty, which the registry refuses.
impl Default for TweakMetadata {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            summary: String::new(),
            category: "",
            scope: TweakScope::default(),
            takes_target_process: None,
            lifetime: TweakLifetime::default(),
            risk: Risk::default(),
            evidence: Evidence::default(),
            requires_reboot: false,
            requires_elevation: true,
            reapplies_on_drift: true,
            retired: false,
            tags: Vec::new(),
            conflicts_with: Vec::new(),
            choices: Vec::new(),
        }
    }
}

impl TweakMetadata {
    pub fn category_info(&self) -> Option<&'static TweakCategory> {
        categories::find(self.category)
    }

    pub fn takes_target_process(&self) -> bool {
        self.takes_target_process.unwrap_or(self.scope == TweakScope::Process)
    }

    /// Repo-relative docs page. CI fails if this file does not exist.
    pub fn docs_path(&self) -> String {
        format!("docs/tweaks/{}.md", self.id)
    }

    /// The option picked for one declared choice, or its default.
    pub fn resolve_choice(&self, id: &str, selections: &Options) -> Result<&TweakChoiceOption> {
        self.choices
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(id))
            .ok_or_else(|| Error::invalid(format!("'{}' has no setting named '{id}'.", self.id)))?
            .resolve(option(selections, id))
    }
}

/// One setting on a tweak where several values are all defensible, and which one is right
/// depends on the machine. Every option says what it costs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TweakChoice {
    /// Key this choice is passed under, e.g. "level". Stable once shipped: profiles store it.
    pub id: String,
    pub title: String,
    pub description: String,
    /// Id of the option used when the user has not chosen one.
    pub default_option: String,
    #[serde(deserialize_with = "null_default")]
    pub options: Vec<TweakChoiceOption>,
}

impl TweakChoice {
    /// The option for a selection, or the default when there is none. An unknown selection is an
    /// error: quietly applying something else is what this program exists to avoid.
    pub fn resolve(&self, selected: Option<&str>) -> Result<&TweakChoiceOption> {
        match selected.filter(|s| !s.trim().is_empty()) {
            None => self.find(&self.default_option).ok_or_else(|| {
                Error::other(format!(
                    "Choice '{}' has no option named '{}' to use as its default.",
                    self.id, self.default_option
                ))
            }),
            Some(selected) => self.find(selected).ok_or_else(|| {
                let valid: Vec<_> = self.options.iter().map(|o| o.id.as_str()).collect();
                Error::invalid(format!(
                    "'{selected}' is not a valid setting for '{}'. Valid: {}.",
                    self.id,
                    valid.join(", ")
                ))
            }),
        }
    }

    pub fn find(&self, id: &str) -> Option<&TweakChoiceOption> {
        self.options.iter().find(|o| o.id.eq_ignore_ascii_case(id))
    }
}

/// One selectable value of a [`TweakChoice`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TweakChoiceOption {
    /// Stable identifier, e.g. "balanced". Stored in profiles; never renamed.
    pub id: String,
    /// Label including the concrete value where one exists, e.g. "Balanced — 10%".
    pub title: String,
    /// What this option does and what it costs, for someone deciding.
    pub description: String,
    /// The option most people should take. At most one per choice.
    pub recommended: bool,
}

/// The live value of a tweak on this machine, read fresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TweakState {
    /// True when the machine already matches what Apply would do.
    pub is_applied: bool,
    /// The current value for a person, e.g. "SystemResponsiveness = 20 (Windows default)".
    pub description: String,
}

impl TweakState {
    pub fn new(is_applied: bool, description: impl Into<String>) -> Self {
        Self { is_applied, description: description.into() }
    }

    pub fn unknown(why: impl Into<String>) -> Self {
        Self::new(false, why)
    }
}

/// The prior value of everything a tweak is about to touch, captured immediately before Apply.
///
/// Revert restores this, never a hardcoded "Windows default": that assumption is what makes
/// other optimizers break machines whose maker shipped a different value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TweakSnapshot {
    pub tweak_id: String,
    pub captured_utc: Timestamp,
    /// Tweak-defined, opaque to the engine.
    pub data: Value,
}

impl TweakSnapshot {
    pub fn create(tweak_id: impl Into<String>, data: Value) -> Self {
        Self { tweak_id: tweak_id.into(), captured_utc: Timestamp::now(), data }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_found_whatever_their_case() {
        let context = TweakContext {
            options: Options::from([("Level".into(), "max".into()), ("force".into(), "True".into())]),
            ..Default::default()
        };
        assert_eq!(context.get_string("level"), Some("max"));
        assert!(context.get_bool("FORCE", false));
        assert_eq!(context.get_int("level", 7), 7);
        assert!(context.with(Options::new()).get_string("level").is_none());
    }

    #[test]
    fn an_unknown_selection_is_refused_and_a_missing_one_takes_the_default() {
        let option = |id: &str| TweakChoiceOption { id: id.into(), ..Default::default() };
        let choice = TweakChoice {
            id: "level".into(),
            default_option: "balanced".into(),
            options: vec![option("balanced"), option("max")],
            ..Default::default()
        };
        assert_eq!(choice.resolve(None).unwrap().id, "balanced");
        assert_eq!(choice.resolve(Some(" ")).unwrap().id, "balanced");
        assert_eq!(choice.resolve(Some("MAX")).unwrap().id, "max");
        let refused = choice.resolve(Some("gone")).unwrap_err().message;
        assert_eq!(refused, "'gone' is not a valid setting for 'level'. Valid: balanced, max.");
    }
}
