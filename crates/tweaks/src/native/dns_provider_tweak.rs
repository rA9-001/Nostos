use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nostos_core::tweak::{Applicability, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Error, ErrorKind, Result, categories};
use nostos_net::network::dns_servers;
use nostos_sys::registry::{self, HKLM};
use serde::Deserialize;
use serde_json::json;

use super::INTERFACES;
use crate::snapshots::field;

/// Points the PC's Ethernet and Wi-Fi adapters at one public DNS provider.
///
/// The Network page offers it only when it measured that provider answering clearly faster, and
/// never over a DNS server on the home network that is not the router: that one is there on
/// purpose. An adapter connected later keeps its own servers.
pub struct DnsProviderTweak {
    metadata: TweakMetadata,
    v4: &'static str,
    v6: &'static str,
}

const NO_ADAPTER: &str = "no Ethernet or Wi-Fi adapter is connected";

impl DnsProviderTweak {
    fn new(id: &str, name: &str, v4: &'static str, v6: &'static str, extra: &str) -> Self {
        Self {
            metadata: TweakMetadata {
                id: id.into(),
                title: format!("Use {name} DNS"),
                summary: format!(
                    "Sets the DNS servers of your Ethernet and Wi-Fi adapters to {name} ({}). DNS turns a site's name \
                     into its address before anything else can happen, so a faster server makes every new connection \
                     start sooner. {extra}",
                    v4.replace(',', ", ")
                ),
                category: categories::PING,
                tags: vec!["network".into(), "dns".into()],
                ..Default::default()
            },
            v4,
            v6,
        }
    }

    pub fn all() -> [Self; 3] {
        [
            Self::new(
                "network.dns-cloudflare",
                "Cloudflare",
                "1.1.1.1,1.0.0.1",
                "2606:4700:4700::1111,2606:4700:4700::1001",
                "Cloudflare does not keep logs that identify you for more than a day.",
            ),
            Self::new(
                "network.dns-google",
                "Google",
                "8.8.8.8,8.8.4.4",
                "2001:4860:4860::8888,2001:4860:4860::8844",
                "Google keeps temporary logs with your address for a day or two.",
            ),
            Self::new(
                "network.dns-quad9",
                "Quad9",
                "9.9.9.9,149.112.112.112",
                "2620:fe::fe,2620:fe::9",
                "Quad9 blocks sites known to spread malware and keeps no logs of your address.",
            ),
        ]
    }
}

/// What the snapshot has for each adapter: the servers set by hand, empty for "from the router".
#[derive(Deserialize)]
struct Captured {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    v4: Option<String>,
    #[serde(default)]
    v6: Option<String>,
}

/// `{GUID}` of each adapter that is connected.
fn adapters() -> Vec<String> {
    dns_servers::physical_up().into_iter().map(|n| n.id).collect()
}

/// The same for reading, which happens every few seconds and asks several times over: whether each
/// provider fits this PC, and whether it is set. One answer does for all of a round. The lock is
/// held while asking, so that those who come at the same time wait for it.
fn adapters_just_now() -> Vec<String> {
    static LAST: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match &*last {
        Some((at, adapters)) if at.elapsed() < Duration::from_secs(1) => adapters.clone(),
        _ => {
            let adapters = adapters();
            *last = Some((Instant::now(), adapters.clone()));
            adapters
        }
    }
}

/// A journal is data: only addresses go back.
fn addresses(servers: Option<&str>) -> String {
    let is_address = |s: &&str| match s.split_once('%') {
        // A link-local server names its interface.
        Some((address, scope)) => address.parse::<IpAddr>().is_ok() && scope.parse::<u32>().is_ok(),
        None => s.parse::<IpAddr>().is_ok(),
    };
    servers.unwrap_or_default().split(',').map(str::trim).filter(is_address).collect::<Vec<_>>().join(",")
}

impl Tweak for DnsProviderTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        Ok(if adapters_just_now().is_empty() {
            Applicability::no_with_key("notapplicable.noadapter", NO_ADAPTER, &[])
        } else {
            Applicability::APPLICABLE
        })
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let adapters = adapters_just_now();
        if adapters.is_empty() {
            return Ok(TweakState::unknown(NO_ADAPTER));
        }
        let set = adapters.iter().filter(|id| dns_servers::read_static(id, false) == self.v4).count();
        Ok(TweakState::new(set == adapters.len(), format!("{set} of {} adapter(s) use it", adapters.len())))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let adapters: Vec<_> = adapters()
            .into_iter()
            .map(|id| {
                let (v4, v6) = (dns_servers::read_static(&id, false), dns_servers::read_static(&id, true));
                json!({ "id": id, "v4": v4, "v6": v6 })
            })
            .collect();
        Ok(TweakSnapshot::create(&self.metadata.id, json!({ "adapters": adapters })))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        for id in adapters() {
            dns_servers::set(&id, false, self.v4)?;
            dns_servers::set(&id, true, self.v6)?;
            context.log.debug(format!("{}: {id} -> {}", self.metadata.id, self.v4));
        }
        dns_servers::flush_cache();
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let id = &self.metadata.id;
        let captured: Vec<Captured> = field(snapshot, "adapters")?
            .ok_or_else(|| Error::invalid(format!("{id}: snapshot has no 'adapters' array.")))?;

        let mut result = Ok(());
        for adapter in captured {
            let Some(name) = adapter.id else { continue };
            let restored = dns_servers::set(&name, false, &addresses(adapter.v4.as_deref()))
                .and_then(|()| dns_servers::set(&name, true, &addresses(adapter.v6.as_deref())));
            match restored {
                // Not the name of an adapter.
                Err(e) if e.kind == ErrorKind::Invalid && e.code.is_none() => {}
                // Gone since, or never one: 0.8.1 also took the filter drivers on top of an adapter
                // for adapters, and those get a new id now and then.
                Err(_) if !registry::exists(HKLM, &format!(r"{INTERFACES}\{name}")) => {}
                Err(e) => {
                    context.log.error(format!("{id}: could not restore DNS on {name}"), Some(&e));
                    result = result.and(Err(e));
                }
                Ok(()) => {}
            }
        }
        dns_servers::flush_cache();
        // An adapter that has since been removed has nothing left to put back.
        if adapters().is_empty() { Ok(()) } else { result }
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_from_the_journal_go_back() {
        for (given, kept) in [
            ("1.1.1.1,1.0.0.1", "1.1.1.1,1.0.0.1"),
            (" 9.9.9.9 ,, nonsense,2620:fe::fe", "9.9.9.9,2620:fe::fe"),
            ("fe80::1%12,fe80::1%x", "fe80::1%12"),
            ("", ""),
        ] {
            assert_eq!(addresses(Some(given)), kept);
        }
        assert_eq!(addresses(None), "");
    }

    #[test]
    fn a_snapshot_without_adapters_is_refused() {
        let [cloudflare, ..] = DnsProviderTweak::all();
        assert_eq!(cloudflare.metadata.summary.matches("(1.1.1.1, 1.0.0.1)").count(), 1);
        let snapshot = TweakSnapshot::create("network.dns-cloudflare", json!({}));
        assert!(cloudflare.revert(&snapshot, &TweakContext::default()).is_err());
    }
}
