//! One error type for the whole program. The message is what a person reads; the kind is what
//! code decides on.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Windows refused: a permission, a policy, or a prompt somebody declined.
    Access,
    NotFound,
    /// Files, pipes, the network.
    Io,
    /// The input makes no sense: a bad argument, a torn file, an unknown name.
    Invalid,
    Cancelled,
    Timeout,
    /// The background service is not installed, not running, or refuses the caller.
    Unavailable,
    Other,
}

#[derive(Clone, Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// The operating system's code, when there is one. An HRESULT or a Win32 error.
    pub code: Option<i32>,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), code: None }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }

    pub fn access(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Access, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unavailable, message)
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "The operation was canceled.")
    }

    pub fn with_code(mut self, code: i32) -> Self {
        self.code = Some(code);
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.kind == ErrorKind::Cancelled
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        let kind = match e.kind() {
            K::PermissionDenied => ErrorKind::Access,
            K::NotFound => ErrorKind::NotFound,
            K::TimedOut => ErrorKind::Timeout,
            K::InvalidData | K::InvalidInput => ErrorKind::Invalid,
            _ => ErrorKind::Io,
        };
        Self { kind, message: e.to_string(), code: e.raw_os_error() }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::new(ErrorKind::Invalid, e.to_string())
    }
}
