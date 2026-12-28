//! What a client can ask for. A service from before a command answers "unknown command", which
//! callers turn into a reason or a fallback.

pub const PING: &str = "ping";
pub const STATUS: &str = "status";
pub const APPLY: &str = "apply";
pub const REVERT: &str = "revert";
pub const JOURNAL: &str = "journal";
pub const PROFILES: &str = "profiles";
pub const APPLY_PROFILE: &str = "profile-apply";
/// Switches one startup entry on or off. Machine-wide entries only.
pub const STARTUP_SET: &str = "startup-set";
/// One network repair step that needs administrator rights.
pub const NETWORK_REPAIR: &str = "network-repair";
/// Downloads and installs one Windows update, named by its update id.
pub const WINDOWS_UPDATE_INSTALL: &str = "wu-install";
/// Installs the latest signed release over this installation, with no prompt.
pub const SELF_UPDATE: &str = "self-update";
/// When each program last ran, from the Prefetch folder only an administrator may list.
pub const PROGRAM_RUNS: &str = "program-runs";
