/// Bumped on any breaking change. The client refuses to talk to a mismatched service.
pub const PROTOCOL_VERSION: i32 = 5;

pub const PIPE_NAME: &str = "Nostos.control";

/// Hard cap on a single request. A privileged listener must not let an unprivileged caller
/// choose how much memory it allocates.
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;
