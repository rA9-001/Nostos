//! What the games page and the NVIDIA page share. Their changes stand for no tweak of the catalog:
//! this program makes them itself, and each page tells what came of them.

use nostos_core::Result;
use nostos_core::engine::Outcome;
use nostos_core::ipc::ChangeResult;
use nostos_core::journal::{Journal, JsonlJournal, Outstanding};
use nostos_core::log::Log;
use nostos_core::paths;

use crate::kit::*;

/// The last thing a page has to say. Built when it is drawn, so it follows the language.
pub struct Said {
    pub is_error: bool,
    words: Box<dyn Fn() -> String>,
}

impl Said {
    pub fn error(words: impl Fn() -> String + 'static) -> Self {
        Self { is_error: true, words: Box::new(words) }
    }

    pub fn notice(words: impl Fn() -> String + 'static) -> Self {
        Self { is_error: false, words: Box::new(words) }
    }

    /// Fixed words, from Windows or the driver.
    pub fn failure(words: impl ToString) -> Self {
        let words = words.to_string();
        Self::error(move || words.clone())
    }

    pub fn words(&self) -> String {
        (self.words)()
    }

    pub fn view<'a>(&self) -> El<'a> {
        let tone = if self.is_error { Tone::Bad } else { Tone::Info };
        let words = text(self.words()).wrapped().color(banner_text(tone)).grow();
        banner(tone).margin(14.0, 0.0, 14.0, 12.0).child(words)
    }
}

/// What became of one or several changes, the last of which decides. `Err`: what to say when it is
/// not in place. `nothing`: the key of the words for no answer at all.
pub fn check(
    results: Result<Vec<ChangeResult>>,
    nothing: &'static str,
) -> std::result::Result<Vec<ChangeResult>, Said> {
    let results = results.map_err(Said::failure)?;
    match results.last() {
        None => Err(Said::error(move || t(nothing).into())),
        Some(last) if stops(last.outcome) => Err(Said::failure(&last.message)),
        Some(_) => Ok(results),
    }
}

/// Whether a change ended in a way that nothing should be built on.
pub fn stops(outcome: Outcome) -> bool {
    matches!(outcome, Outcome::Failed | Outcome::RolledBack | Outcome::Skipped | Outcome::Unverified)
}

/// Everything that can still be undone. Nothing when the journal cannot be read.
pub fn outstanding() -> Outstanding {
    JsonlJournal::new(paths::journal_path(), Log::default()).get_outstanding().unwrap_or_default()
}
