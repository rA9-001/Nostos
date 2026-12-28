//! The programs on this PC: what is installed, what it takes up, removing and updating it, and
//! emptying the caches that grow back.
#![cfg(windows)]

pub mod apps;
pub mod backup_probe;
pub mod cleanup;

mod delete;
mod files;
mod processes;
#[cfg(test)]
mod testing;
mod walk;
