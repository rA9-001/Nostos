use nostos_checks::system_check::network_checks::TcpStackFacts;
use nostos_core::tweak::{Applicability, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Error, Result, categories};
use nostos_net::network::tcp_stack;
use serde_json::json;

use crate::snapshots::field;

/// One of Windows' global TCP settings, put back to what Windows itself would choose.
///
/// Tuning guides change these the other way: a receive window limited "for stability", receive-side
/// scaling off, a congestion provider picked for Windows 7. netsh keeps no history, so the value
/// before goes into the journal.
pub struct TcpGlobalTweak {
    metadata: TweakMetadata,
    read: fn(&TcpStackFacts) -> Option<&str>,
    set: fn(&str) -> Result<()>,
    target: &'static str,
}

const UNREPORTED: &str = "Windows did not report this TCP setting";

fn metadata(id: &str, title: &str, summary: &str, tags: [&str; 2]) -> TweakMetadata {
    TweakMetadata {
        id: id.into(),
        title: title.into(),
        summary: summary.into(),
        category: categories::PING,
        tags: ["network", "tcp"].into_iter().chain(tags).map(Into::into).collect(),
        ..Default::default()
    }
}

impl TcpGlobalTweak {
    pub fn auto_tuning() -> Self {
        Self {
            metadata: metadata(
                "network.tcp-autotuning-normal",
                "Let Windows size the TCP receive window",
                "Receive window auto-tuning lets one download grow its window to fill a fast line. Old tuning guides \
                 set it to restricted or disabled, which caps a single download at a fraction of the line on \
                 anything faster than a few dozen megabits. Normal is Windows' own setting.",
                ["autotuning", "speed"],
            ),
            read: |facts| facts.auto_tuning.as_deref(),
            set: tcp_stack::set_auto_tuning,
            target: "normal",
        }
    }

    pub fn rss() -> Self {
        Self {
            metadata: metadata(
                "network.rss-on",
                "Spread incoming network traffic over several cores",
                "Receive-side scaling lets the network card hand incoming packets to more than one processor core. \
                 Off, one core does it all, and on a fast line that core becomes the limit. On is Windows' own \
                 setting.",
                ["rss", "cpu"],
            ),
            read: |facts| facts.rss.map(|on| if on { "enabled" } else { "disabled" }),
            set: |value| tcp_stack::set_rss(value == "enabled"),
            target: "enabled",
        }
    }

    pub fn congestion() -> Self {
        Self {
            metadata: metadata(
                "network.congestion-cubic",
                "Use CUBIC for internet connections",
                "How TCP slows down when the line is full. CUBIC has been Windows' choice for a PC since Windows 10. \
                 CTCP and NewReno are what older tools set; BBR2 is experimental in Windows and has known problems \
                 on some builds.",
                ["congestion", "cubic"],
            ),
            read: |facts| facts.congestion_provider.as_deref(),
            set: tcp_stack::set_congestion,
            target: "cubic",
        }
    }

    /// On a PC the congestion provider "default" is CUBIC, so that counts.
    fn is_target(&self, value: &str) -> bool {
        value == self.target || (self.target == "cubic" && value == "default")
    }

    /// Not a value read a few seconds ago, which is good enough for a list.
    fn read_afresh(&self) -> TcpStackFacts {
        tcp_stack::invalidate();
        tcp_stack::read()
    }
}

/// The value before. A journal is data: only a plain netsh keyword goes back on its command line.
fn previous(snapshot: &TweakSnapshot) -> Result<String> {
    let is_keyword = |v: &String| (1..24).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric());
    let value: Option<String> = field(snapshot, "previous")?;
    value
        .filter(is_keyword)
        .ok_or_else(|| Error::invalid(format!("{}: snapshot has no previous value to put back.", snapshot.tweak_id)))
}

impl Tweak for TcpGlobalTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        Ok(match (self.read)(&tcp_stack::read()) {
            Some(_) => Applicability::APPLICABLE,
            None => Applicability::no_with_key("notapplicable.netsh", UNREPORTED, &[]),
        })
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        Ok(match (self.read)(&tcp_stack::read()) {
            Some(value) => TweakState::new(self.is_target(value), format!("set to {value}")),
            None => TweakState::unknown(UNREPORTED),
        })
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let facts = self.read_afresh();
        Ok(TweakSnapshot::create(&self.metadata.id, json!({ "previous": (self.read)(&facts) })))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        (self.set)(self.target)?;
        context.log.debug(format!("{}: set to {}", self.metadata.id, self.target));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, _: &TweakContext) -> Result<()> {
        (self.set)(&previous(snapshot)?)
    }

    fn verify(&self, _: &TweakContext) -> Result<bool> {
        Ok((self.read)(&self.read_afresh()).is_some_and(|value| self.is_target(value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_keyword_from_the_journal_reaches_the_command_line() {
        let read = |value| previous(&TweakSnapshot::create("network.rss-on", json!({ "previous": value })));
        assert_eq!(read(json!("highlyrestricted")).unwrap(), "highlyrestricted");
        for bad in [json!(null), json!(""), json!("normal rss=disabled"), json!("x".repeat(24)), json!(1)] {
            assert!(read(bad).is_err());
        }
    }

    #[test]
    fn windows_own_default_already_counts_as_cubic() {
        assert!(TcpGlobalTweak::congestion().is_target("default") && TcpGlobalTweak::congestion().is_target("cubic"));
        assert!(!TcpGlobalTweak::auto_tuning().is_target("default"));
    }
}
