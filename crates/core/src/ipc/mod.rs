//! The control pipe between the unelevated programs and the LocalSystem service.
//!
//! Newline-delimited JSON, because the pipe is a privilege boundary into a process that can edit
//! HKLM: the whole protocol has to be readable without tooling. The server half, with its access
//! list, is in the service.

pub mod client;
pub mod commands;
pub mod contract;
pub mod messages;

pub use client::OptimizerClient;
pub use contract::{MAX_REQUEST_BYTES, PIPE_NAME, PROTOCOL_VERSION};
pub use messages::*;

#[cfg(test)]
mod tests;
