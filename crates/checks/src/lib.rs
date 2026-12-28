//! What the facts about a PC mean: the rules behind the System check, Security, Privacy,
//! Network and Watcher pages, and the files the background watcher keeps.
//!
//! Reading a machine can fail in a dozen ways; judging it is arithmetic and cannot. So nothing
//! here touches Windows, and every rule is tested against machines that do not exist.

pub mod date;
mod file;
mod number;
pub mod system_check;
pub mod watch;

#[cfg(test)]
mod test;
