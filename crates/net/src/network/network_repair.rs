//! Carries out one repair step. Which step to take, and whether it worked, is decided by the
//! caller, which measures before and after.
//!
//! Only Windows' own tools are used, with fixed arguments. The adapter is checked against the ones
//! that exist and never passed through unchecked.

use std::time::Duration;

use super::{dns_servers, network_interface};

/// The repairs, mildest first: what a technician would try at that point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairStep {
    /// Forget every remembered DNS answer. Needs no rights.
    FlushDns,
    /// Ask the router for an address again (ipconfig /renew).
    RenewAddress,
    /// Switch the network card off and on, as unplugging the cable would.
    RestartAdapter,
    /// Reset Windows' network socket catalog (netsh winsock reset). Needs a restart.
    ResetWinsock,
}

impl RepairStep {
    const ALL: [Self; 4] = [Self::FlushDns, Self::RenewAddress, Self::RestartAdapter, Self::ResetWinsock];

    /// The name the pipe carries.
    pub fn name(self) -> &'static str {
        match self {
            Self::FlushDns => "FlushDns",
            Self::RenewAddress => "RenewAddress",
            Self::RestartAdapter => "RestartAdapter",
            Self::ResetWinsock => "ResetWinsock",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.name() == name)
    }
}

/// Whether a step needs administrator rights, and so the service.
pub fn needs_elevation(step: RepairStep) -> bool {
    step != RepairStep::FlushDns
}

/// Whether it worked, and what to tell about it.
pub fn run(step: RepairStep, adapter: Option<&str>) -> (bool, String) {
    let no_adapter = || (false, "no such network adapter".to_string());
    match step {
        RepairStep::FlushDns => {
            dns_servers::flush_cache();
            (true, "DNS cache cleared".into())
        }
        RepairStep::RenewAddress => match known(adapter) {
            Some(name) => tool("ipconfig.exe", &["/renew", &name], 60),
            None => no_adapter(),
        },
        RepairStep::RestartAdapter => match known(adapter) {
            Some(name) => restart(&name),
            None => no_adapter(),
        },
        RepairStep::ResetWinsock => match tool("netsh.exe", &["winsock", "reset"], 30) {
            (true, _) => (true, "network sockets reset; takes effect after a restart".into()),
            failed => failed,
        },
    }
}

fn restart(name: &str) -> (bool, String) {
    let switch = |state: &str| {
        tool("netsh.exe", &["interface", "set", "interface", &format!("name={name}"), &format!("admin={state}")], 20)
    };
    let off = switch("disabled");
    if !off.0 {
        return off;
    }
    std::thread::sleep(Duration::from_secs(3));

    // Switching it back on is tried until it works: an adapter left off is the one outcome worse
    // than the problem this was meant to fix.
    let mut reason = String::new();
    for _ in 0..3 {
        match switch("enabled") {
            (true, _) => return (true, format!("{name} restarted")),
            (false, message) => reason = message,
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    (false, format!("{name} was switched off and could not be switched on again: {reason}"))
}

/// The adapter's name as Windows has it, if there is one by that name.
fn known(adapter: Option<&str>) -> Option<String> {
    let adapter = adapter.filter(|a| !a.trim().is_empty())?.to_lowercase();
    network_interface::all().into_iter().map(|n| n.name).find(|name| name.to_lowercase() == adapter)
}

fn tool(exe: &str, arguments: &[&str], seconds: u64) -> (bool, String) {
    let Some(result) = nostos_sys::tool::run(exe, arguments, Duration::from_secs(seconds)) else {
        return (false, format!("{exe} did not start"));
    };
    if result.exit_code == -1 {
        return (false, format!("{exe} did not finish"));
    }
    let text = (result.output + &result.error).trim().to_string();
    if result.exit_code != 0 && text.is_empty() {
        return (false, format!("{exe} failed ({})", result.exit_code));
    }
    (result.exit_code == 0, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_travel_by_name_and_only_the_mildest_needs_no_administrator() {
        for step in RepairStep::ALL {
            assert_eq!(RepairStep::parse(step.name()), Some(step));
            assert_eq!(needs_elevation(step), step != RepairStep::FlushDns);
        }
        assert_eq!(RepairStep::parse("Format"), None);
    }

    #[test]
    fn an_adapter_that_does_not_exist_is_never_handed_to_a_tool() {
        for adapter in [None, Some(" "), Some("no such adapter\" admin=disabled")] {
            for step in [RepairStep::RenewAddress, RepairStep::RestartAdapter] {
                assert_eq!(run(step, adapter), (false, "no such network adapter".into()));
            }
        }
    }
}
