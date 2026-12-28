//! Finds where a connection that is down broke, and tries what can be done about it from here,
//! mildest first.

use std::time::Duration;

use nostos_checks::system_check::network_checks;
use nostos_checks::system_check::problem_checks::RepairReport;
use nostos_checks::watch::problems::{NetLayer, NetSample};
use nostos_core::engine::Outcome;
use nostos_core::ipc::NetworkRepairResult;
use nostos_core::tweak::Options;
use nostos_core::{Error, Timestamp};
use nostos_net::network::dns_probe;
use nostos_net::network::network_repair::RepairStep;
use nostos_net::watch::watch_probe;

use crate::backends::Backend;

pub const SWITCH_DNS: &str = "SwitchDns";

/// How often a step is given time to help, and how much each time.
const LOOKS: usize = 6;
const SETTLE: Duration = Duration::from_secs(5);

/// Takes up to a minute, so on a worker thread. `say` gets the key of each step as it begins.
pub fn run(backend: Option<&dyn Backend>, say: &dyn Fn(String)) -> RepairReport {
    let nobody = || Err(Error::other("not connected"));
    let run = |step: &str, adapter: &str| {
        let asked = backend.map_or_else(nobody, |b| b.repair_network(step, Some(adapter).filter(|a| !a.is_empty())));
        asked.unwrap_or_default()
    };
    let apply = |tweak: &str| {
        let results = backend.and_then(|b| b.apply(tweak, &Options::default(), false).ok()).unwrap_or_default();
        !results.is_empty() && results.iter().all(|r| matches!(r.outcome, Outcome::Applied | Outcome::AlreadyApplied))
    };
    Repair {
        look: &|| watch_probe::network(Timestamp::now()),
        run: &run,
        fastest_dns: &fastest_dns,
        apply: &apply,
        settle: SETTLE,
    }
    .run(say)
}

/// The tweak for the public DNS server that answers fastest from here.
fn fastest_dns() -> Option<&'static str> {
    dns_probe::benchmark(&[], Duration::from_secs(1))
        .into_iter()
        .filter(|t| t.answered * 2 >= t.asked)
        .filter_map(|t| Some((t.median_ms?, network_checks::dns_tweak(&t.provider)?)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, tweak)| tweak)
}

struct Repair<'a> {
    look: &'a dyn Fn() -> NetSample,
    /// A step, for the network card of that name.
    run: &'a dyn Fn(&str, &str) -> NetworkRepairResult,
    fastest_dns: &'a dyn Fn() -> Option<&'static str>,
    /// Applies a tweak; whether it is applied now.
    apply: &'a dyn Fn(&str) -> bool,
    settle: Duration,
}

impl Repair<'_> {
    fn run(&self, say: &dyn Fn(String)) -> RepairReport {
        say("problem.step.check".into());
        let mut sample = (self.look)();
        let Some(found) = sample.down else {
            return RepairReport {
                found: None,
                steps: vec![("check".into(), true)],
                fixed: true,
                ..Default::default()
            };
        };
        let mut report = RepairReport { found: Some(found), ..Default::default() };
        let step = |step: RepairStep, report: &mut RepairReport, sample: &mut NetSample| {
            let name = step.name();
            say(format!("problem.step.{name}"));
            let result = (self.run)(name, &sample.adapter);
            report.needs_administrator |= result.needs_administrator;
            report.steps.push((name.into(), result.ok));
            result.ok && self.has_helped(found, sample)
        };
        match found {
            NetLayer::Address => {
                let _ = step(RepairStep::RenewAddress, &mut report, &mut sample)
                    || step(RepairStep::RestartAdapter, &mut report, &mut sample);
            }
            NetLayer::Router => {
                step(RepairStep::RestartAdapter, &mut report, &mut sample);
            }
            NetLayer::Dns => {
                if !step(RepairStep::FlushDns, &mut report, &mut sample)
                    && let Some(tweak) = (self.fastest_dns)()
                {
                    say(format!("problem.step.{SWITCH_DNS}"));
                    report.steps.push((SWITCH_DNS.into(), (self.apply)(tweak)));
                    sample = (self.look)();
                }
            }
            // No cable, or a fault beyond the router: nothing on this PC to repair.
            NetLayer::Adapter | NetLayer::Internet => {}
        }
        report.fixed = sample.down.is_none();
        report
    }

    /// Waits for a step to take effect. Over early when the connection breaks further out than it
    /// did: this step has done its part then.
    fn has_helped(&self, found: NetLayer, sample: &mut NetSample) -> bool {
        for _ in 0..LOOKS {
            std::thread::sleep(self.settle);
            *sample = (self.look)();
            match sample.down {
                None => return true,
                Some(layer) if layer > found => return false,
                _ => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// Runs a repair on a connection that is down where `layers` say, one per look and the last
    /// one for good. Returns the report with the steps and tweaks it asked for.
    fn repair(layers: &[Option<NetLayer>], answer: NetworkRepairResult) -> (RepairReport, Vec<String>) {
        let (looks, asked) = (Cell::new(0), RefCell::new(Vec::new()));
        let look = || {
            let down = layers[looks.get().min(layers.len() - 1)];
            looks.set(looks.get() + 1);
            NetSample { down, adapter: "Ethernet".into(), ..Default::default() }
        };
        let run = |step: &str, adapter: &str| {
            asked.borrow_mut().push(format!("{step} {adapter}"));
            answer.clone()
        };
        let apply = |tweak: &str| {
            asked.borrow_mut().push(tweak.into());
            true
        };
        let fastest_dns = || Some("network.dns-cloudflare");
        let steps = Repair { look: &look, run: &run, fastest_dns: &fastest_dns, apply: &apply, settle: Duration::ZERO };
        let report = steps.run(&|_| {});
        (report, asked.into_inner())
    }

    fn ok() -> NetworkRepairResult {
        NetworkRepairResult { ok: true, ..Default::default() }
    }

    #[test]
    fn a_working_connection_is_left_alone() {
        let (report, asked) = repair(&[None], ok());
        assert_eq!((report.found, report.fixed), (None, true));
        assert!(asked.is_empty());
    }

    #[test]
    fn without_an_address_the_router_is_asked_and_then_the_card_restarted() {
        let (report, asked) = repair(&[Some(NetLayer::Address), None], ok());
        assert_eq!((report.found, report.fixed), (Some(NetLayer::Address), true));
        assert_eq!(asked, ["RenewAddress Ethernet"]);

        let mut looks = vec![Some(NetLayer::Address); LOOKS + 2];
        looks.push(None);
        let (report, asked) = repair(&looks, ok());
        assert!(report.fixed);
        assert_eq!(asked, ["RenewAddress Ethernet", "RestartAdapter Ethernet"]);
    }

    #[test]
    fn names_that_do_not_resolve_get_a_faster_server_when_clearing_the_cache_did_not_help() {
        let mut looks = vec![Some(NetLayer::Dns); LOOKS + 1];
        looks.push(None);
        let (report, asked) = repair(&looks, ok());
        assert!(report.fixed);
        assert_eq!(asked, ["FlushDns Ethernet", "network.dns-cloudflare"]);
        assert_eq!(report.steps, [("FlushDns".to_string(), true), (SWITCH_DNS.to_string(), true)]);
    }

    #[test]
    fn what_is_not_this_pcs_fault_is_only_named() {
        for layer in [NetLayer::Adapter, NetLayer::Internet] {
            let (report, asked) = repair(&[Some(layer)], ok());
            assert_eq!((report.found, report.fixed), (Some(layer), false));
            assert!(asked.is_empty());
        }
        // Once the router answers again, restarting the card has done what it can.
        let (report, asked) = repair(&[Some(NetLayer::Router), Some(NetLayer::Internet)], ok());
        assert!(!report.fixed);
        assert_eq!(asked.len(), 1);
    }

    #[test]
    fn a_step_refused_for_want_of_rights_is_reported_as_that() {
        let refused = NetworkRepairResult { needs_administrator: true, ..Default::default() };
        let (report, asked) = repair(&[Some(NetLayer::Router)], refused);
        assert_eq!((report.fixed, report.needs_administrator), (false, true));
        assert_eq!(asked, ["RestartAdapter Ethernet"]);
    }
}
