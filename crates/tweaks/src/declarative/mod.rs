//! The part of the catalog that is data. The files are compiled in, so whatever a program says the
//! catalog is, is what it will do.
//!
//! They are edited by hand: comments and trailing commas are fine. A misspelt field or one that is
//! missing is an error, and a test loads them all.

pub mod catalog_translations;
pub mod native_tweak_definitions;
pub mod registry_tweak;
pub mod registry_tweak_definition;

use nostos_core::categories;
use serde::{Deserialize, Deserializer, de};

/// The id of a category that exists. The name keeps serde from reading the lifetime as "borrowed
/// from the file".
pub type CategoryId = &'static str;

fn category<'de, D: Deserializer<'de>>(d: D) -> Result<CategoryId, D::Error> {
    categories::get(&String::deserialize(d)?).map(|c| c.id).map_err(de::Error::custom)
}
