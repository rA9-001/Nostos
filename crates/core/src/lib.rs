//! The engine, the journal, the profiles and the safety rules.
//!
//! No Windows dependency, on purpose: the logic that decides what happens to somebody's machine
//! must be readable and testable without a Windows SDK. CI builds and tests this crate on Linux.

pub mod base64;
pub mod cancel;
pub mod categories;
pub mod engine;
pub mod error;
pub mod id;
pub mod ipc;
pub mod journal;
pub mod json;
pub mod localization;
pub mod log;
pub mod paths;
pub mod profiles;
pub mod safety;
pub mod settings;
pub mod text;
pub mod time;
pub mod tweak;
pub mod updates;
pub mod zip;

#[cfg(test)]
mod test;

pub use cancel::Cancel;
pub use error::{Error, ErrorKind, Result};
pub use time::Timestamp;
