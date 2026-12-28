//! The safety gate used on real machines: before a batch with anything risky or in need of a
//! restart, it takes a System Restore point. A deliberately passive net. A change this program
//! makes stays until somebody undoes it; the restore point is for the PC that will not come back
//! far enough for that.

use nostos_core::log::Log;
use nostos_core::safety::{SafetyClearance, SafetyGate};
use nostos_core::tweak::{Risk, TweakMetadata, TweakScope};
use nostos_core::{Cancel, Error, Result};
use nostos_sys::WinResult;
use nostos_sys::com::{self, ComGuard};
use windows::Win32::System::Com::{CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WbemLocator,
};
use windows::core::{BSTR, PCWSTR, w};

pub struct SystemRestoreSafetyGate {
    log: Log,
}

impl SystemRestoreSafetyGate {
    pub fn new(log: Log) -> Self {
        Self { log }
    }
}

impl SafetyGate for SystemRestoreSafetyGate {
    fn before_batch(&self, batch: &[&TweakMetadata], cancel: &Cancel) -> Result<SafetyClearance> {
        if !needs_restore_point(batch) {
            return Ok(SafetyClearance::ALLOW);
        }
        let description = format!("Before {} Nostos change(s)", batch.len());
        match create_restore_point(&description, cancel) {
            Ok(()) => {
                self.log.info(format!("created System Restore point: {description}"));
                Ok(SafetyClearance::ALLOW)
            }
            Err(e) => {
                self.log.warn(format!("could not create a restore point: {}", e.message));
                Ok(SafetyClearance::refuse(
                    "could not create a System Restore point, and this batch contains a risky or reboot-requiring \
                     change. Enable System Protection on the system drive and try again.",
                ))
            }
        }
    }
}

fn needs_restore_point(batch: &[&TweakMetadata]) -> bool {
    batch.iter().any(|m| m.scope == TweakScope::Machine && (m.risk >= Risk::Risky || m.requires_reboot))
}

/// What Checkpoint-Computer does, without starting PowerShell for it. Windows makes at most one
/// point in 24 hours and says yes to the rest: the recent one is still a way back.
fn create_restore_point(description: &str, cancel: &Cancel) -> Result<()> {
    cancel.check()?;
    match SystemRestore::connect()?.call(w!("CreateRestorePoint"), &restore_point(description), cancel)? {
        0 => Ok(()),
        code => Err(nostos_sys::win32_error(code as u32)),
    }
}

type Arguments = [(PCWSTR, VARIANT)];

fn restore_point(description: &str) -> [(PCWSTR, VARIANT); 3] {
    const MODIFY_SETTINGS: i32 = 12;
    const BEGIN_SYSTEM_CHANGE: i32 = 100;
    [
        (w!("Description"), VARIANT::from(description)),
        (w!("RestorePointType"), VARIANT::from(MODIFY_SETTINGS)),
        (w!("EventType"), VARIANT::from(BEGIN_SYSTEM_CHANGE)),
    ]
}

/// WMI's SystemRestore class. The interfaces go before COM does.
struct SystemRestore {
    services: IWbemServices,
    _com: ComGuard,
}

impl SystemRestore {
    const CLASS: &str = "SystemRestore";

    fn connect() -> Result<Self> {
        const AUTHN_WINNT: u32 = 10;
        const AUTHZ_NONE: u32 = 0;
        let com = ComGuard::mta();
        let locator: IWbemLocator = com::create(&WbemLocator)?;
        let none = BSTR::new();
        let (level, identity) = (RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE);
        unsafe {
            let services =
                locator.ConnectServer(&BSTR::from(r"root\default"), &none, &none, &none, 0, &none, None).win()?;
            // The provider works as whoever calls it.
            CoSetProxyBlanket(&services, AUTHN_WINNT, AUTHZ_NONE, PCWSTR::null(), level, identity, None, EOAC_NONE)
                .win()?;
            Ok(Self { services, _com: com })
        }
    }

    /// The filled in parameters of a method, or `None` for one without any.
    fn input(&self, method: PCWSTR, arguments: &Arguments) -> Result<Option<IWbemClassObject>> {
        unsafe {
            let (mut class, mut signature, mut result) = (None, None, None);
            let no_flags = WBEM_GENERIC_FLAG_TYPE(0);
            self.services.GetObject(&BSTR::from(Self::CLASS), no_flags, None, Some(&mut class), None).win()?;
            let class: IWbemClassObject = class.ok_or_else(unavailable)?;
            class.GetMethod(method, 0, &mut signature, &mut result).win()?;
            let Some(signature) = signature else { return Ok(None) };
            let input = signature.SpawnInstance(0).win()?;
            for (name, value) in arguments {
                input.Put(*name, 0, value, 0).win()?;
            }
            Ok(Some(input))
        }
    }

    /// Runs a method and gives its return value.
    fn call(&self, method: PCWSTR, arguments: &Arguments, cancel: &Cancel) -> Result<i32> {
        let input = self.input(method, arguments)?;
        unsafe {
            let (class, method) = (BSTR::from(Self::CLASS), BSTR::from_wide(method.as_wide()));
            let mut running = None;
            let at_once = WBEM_FLAG_RETURN_IMMEDIATELY;
            self.services.ExecMethod(&class, &method, at_once, None, input.as_ref(), None, Some(&mut running)).win()?;
            let running = running.ok_or_else(unavailable)?;
            // A restore point can take minutes, so this looks up now and then.
            let output = loop {
                match running.GetResultObject(500) {
                    Ok(output) => break output,
                    // Not there yet: a success without an object.
                    Err(e) if e.code().is_ok() => cancel.check()?,
                    Err(e) => return Err(nostos_sys::win_error(e)),
                }
            };
            let mut code = VARIANT::default();
            output.Get(w!("ReturnValue"), 0, &mut code, None, None).win()?;
            i32::try_from(&code).win()
        }
    }
}

fn unavailable() -> Error {
    Error::other("System Restore is not available on this PC.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_risky_or_restarting_change_to_the_machine_needs_a_restore_point() {
        let with = |scope, risk, requires_reboot| TweakMetadata { scope, risk, requires_reboot, ..Default::default() };
        for (metadata, needed) in [
            (with(TweakScope::Machine, Risk::Safe, false), false),
            (with(TweakScope::Machine, Risk::Moderate, false), false),
            (with(TweakScope::Machine, Risk::Risky, false), true),
            (with(TweakScope::Machine, Risk::Safe, true), true),
            (with(TweakScope::User, Risk::Risky, true), false),
        ] {
            assert_eq!(needs_restore_point(&[&metadata]), needed, "{metadata:?}");
        }
        assert!(!needs_restore_point(&[]));
    }

    #[test]
    fn a_harmless_batch_passes_without_anything_being_asked_of_windows() {
        let gate = SystemRestoreSafetyGate::new(Log::default());
        assert_eq!(gate.before_batch(&[&TweakMetadata::default()], &Cancel::new()).unwrap(), SafetyClearance::ALLOW);
    }

    /// Fills in the call without making it: a test must not leave a restore point behind.
    #[test]
    #[ignore = "asks WMI on this PC, which some editions of Windows cannot answer"]
    fn the_restore_point_is_described_the_way_windows_wants_it() {
        let restore = SystemRestore::connect().unwrap();
        let input = restore.input(w!("CreateRestorePoint"), &restore_point("Before 2")).unwrap();
        let text = unsafe { input.unwrap().GetObjectText(0) }.unwrap().to_string();
        for part in ["Description = \"Before 2\";", "RestorePointType = 12;", "EventType = 100;"] {
            assert!(text.contains(part), "{text}");
        }
    }

    /// The one method that only reads. It still needs administrator rights, and says so.
    #[test]
    #[ignore = "asks System Restore on this PC"]
    fn system_restore_answers() {
        println!("{:?}", SystemRestore::connect().unwrap().call(w!("GetLastRestoreStatus"), &[], &Cancel::new()));
    }
}
