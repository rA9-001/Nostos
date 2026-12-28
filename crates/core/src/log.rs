//! A minimal logging seam. No framework: a message and a level is all this program needs.

use std::sync::Arc;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

pub trait LogSink: Send + Sync {
    fn log(&self, level: LogLevel, message: &str, error: Option<&Error>);
}

struct Null;

impl LogSink for Null {
    fn log(&self, _: LogLevel, _: &str, _: Option<&Error>) {}
}

/// Where messages go. Cheap to clone and share between threads.
#[derive(Clone)]
pub struct Log(Arc<dyn LogSink>);

impl Default for Log {
    fn default() -> Self {
        Self(Arc::new(Null))
    }
}

impl Log {
    pub fn new(sink: impl LogSink + 'static) -> Self {
        Self(Arc::new(sink))
    }

    pub fn debug(&self, message: impl AsRef<str>) {
        self.0.log(LogLevel::Debug, message.as_ref(), None);
    }

    pub fn info(&self, message: impl AsRef<str>) {
        self.0.log(LogLevel::Info, message.as_ref(), None);
    }

    pub fn warn(&self, message: impl AsRef<str>) {
        self.0.log(LogLevel::Warn, message.as_ref(), None);
    }

    pub fn error(&self, message: impl AsRef<str>, error: Option<&Error>) {
        self.0.log(LogLevel::Error, message.as_ref(), error);
    }
}
