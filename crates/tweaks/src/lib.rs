//! The catalog: every change this program can make, and how each one is read, applied and undone.
//!
//! Almost all of it is data. Registry tweaks, service tweaks and network adapter settings are the
//! JSON files in `catalog/`; what is code calls an API, or reverts to something it has to read
//! first. Adding a tweak should be a JSON object and a docs page.
#![cfg(windows)]

pub mod catalog_factory;
pub mod declarative;
pub mod native;
pub mod retired_tweak;
mod snapshots;

#[cfg(test)]
mod catalog_tests;
#[cfg(test)]
mod test;
