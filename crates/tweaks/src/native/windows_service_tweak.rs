use nostos_core::tweak::{
    Applicability, Tweak, TweakChoice, TweakChoiceOption, TweakContext, TweakMetadata, TweakSnapshot, TweakState,
};
use nostos_core::{Error, Result};
use nostos_machine::services::windows_services::{self, ServiceInfo, ServiceStartType};
use serde_json::json;

use crate::declarative::native_tweak_definitions::ServiceTweakDefinition;
use crate::snapshots::field;

/// Moves one Windows service off Automatic start.
///
/// One tweak per service on purpose. A button that rewrites a list of forty is how people end up
/// with broken audio and no idea which of the forty did it.
///
/// The default is Manual, not Disabled. A service on Manual does not start at boot but still starts
/// when something asks for it, so a PC for which the reasoning was wrong simply works. What needs a
/// disabled one fails with an error that names neither the service nor this program.
pub struct WindowsServiceTweak {
    metadata: TweakMetadata,
    service_name: String,
}

impl WindowsServiceTweak {
    /// The choice every service tweak has, so profiles read alike.
    pub const START_TYPE_CHOICE: &str = "start";

    /// Fails for a protected service: that is a mistake in the catalog, and not something for a
    /// user to find out when applying it.
    pub fn new(definition: ServiceTweakDefinition) -> Result<Self> {
        let service_name = definition.service;
        if let Some(reason) = windows_services::protection_reason(&service_name) {
            return Err(Error::invalid(format!(
                "'{service_name}' is on the protected list, so it cannot have a tweak. {reason}"
            )));
        }
        let option = |id: &str, title: &str, description: &str, recommended| TweakChoiceOption {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            recommended,
        };
        let start = TweakChoice {
            id: Self::START_TYPE_CHOICE.into(),
            title: "How the service should start".into(),
            description: format!(
                "Windows starts {service_name} automatically at boot. This is what it should do instead."
            ),
            default_option: "manual".into(),
            options: vec![
                option(
                    "manual",
                    "Manual - only when something asks",
                    "The service no longer starts at boot, but Windows can still start it on demand. If it turns out \
                     something on this machine needs it, that something keeps working -- it just pays the start-up \
                     cost the first time instead of every boot. This is the setting to pick unless you have a \
                     specific reason not to.",
                    true,
                ),
                option(
                    "disabled",
                    "Disabled - never, by anything",
                    "The service cannot start at all. Nothing can start it, including Windows components that need \
                     it, and what they report is a generic failure that names neither the service nor this tool. \
                     Pick this only when Manual has been tried and the service is demonstrably still starting itself.",
                    false,
                ),
            ],
        };
        Ok(Self {
            metadata: TweakMetadata {
                id: definition.id,
                title: definition.title,
                summary: definition.summary,
                category: definition.category,
                risk: definition.risk,
                evidence: definition.evidence,
                tags: definition.tags,
                choices: vec![start],
                ..Default::default()
            },
            service_name,
        })
    }

    fn query(&self) -> Result<Option<ServiceInfo>> {
        windows_services::query(&self.service_name)
    }
}

fn target(context: &TweakContext) -> ServiceStartType {
    match context.get_string(WindowsServiceTweak::START_TYPE_CHOICE) {
        Some(start) if start.eq_ignore_ascii_case("disabled") => ServiceStartType::Disabled,
        _ => ServiceStartType::Manual,
    }
}

impl Tweak for WindowsServiceTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        let name = &self.service_name;
        Ok(match self.query()?.map(|s| s.start_type) {
            // Which services there are depends on the edition and on the features installed.
            None => Applicability::no_with_key(
                "notapplicable.servicemissing",
                format!("'{name}' does not exist on this PC, so there is nothing to change."),
                &[name],
            ),
            Some(start @ (ServiceStartType::Boot | ServiceStartType::System)) => Applicability::no_with_key(
                "notapplicable.servicedriver",
                format!(
                    "'{name}' starts at {start} scope on this machine, which means it is loaded as a driver. \
                     Changing that can leave the machine unbootable."
                ),
                &[name, &start.to_string()],
            ),
            Some(_) => Applicability::APPLICABLE,
        })
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        let name = &self.service_name;
        let Some(info) = self.query()? else {
            return Ok(TweakState::new(false, format!("{name} is not installed")));
        };
        // Disabled is a stricter "not at boot", so it satisfies Manual. Not the other way round.
        let is_applied = info.start_type == target(context) || info.start_type == ServiceStartType::Disabled;
        let start =
            if info.delayed_auto_start { "Automatic (Delayed Start)".into() } else { info.start_type.to_string() };
        let running = if info.is_running { "running" } else { "stopped" };
        Ok(TweakState::new(is_applied, format!("{name} start = {start}, currently {running}")))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let name = &self.service_name;
        let info = self.query()?.ok_or_else(|| Error::other(format!("'{name}' is not registered on this machine.")))?;
        let data = json!({
            "service": name,
            "priorStartType": info.start_type as i32,
            // Windows reports Automatic for "Automatic (Delayed Start)" too. Restoring one for the
            // other would change how the PC boots under the cover of a revert.
            "priorDelayedAutoStart": info.delayed_auto_start,
            "wasRunning": info.is_running,
        });
        Ok(TweakSnapshot::create(&self.metadata.id, data))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        let (id, name, target) = (&self.metadata.id, &self.service_name, target(context));
        windows_services::set_start_type(name, target)?;
        context.log.info(format!("{id}: {name} start type set to {target}"));

        // The start type says nothing about the copy that runs now. Stopping it makes this take
        // effect today; failing to stop it is not a failure to apply.
        let (stopped, detail) = windows_services::try_stop(name)?;
        let message = format!("{id}: {name} {detail}");
        if stopped {
            context.log.info(message)
        } else {
            context.log.warn(message)
        }
        Ok(())
    }

    /// Does not start the service again: that happens at the next boot, which is what its start type
    /// means, and is more than a revert was asked for.
    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let (id, name) = (&self.metadata.id, &self.service_name);
        let prior = field(snapshot, "priorStartType")?
            .and_then(ServiceStartType::from_number)
            .ok_or_else(|| Error::invalid(format!("{id}: snapshot has no usable 'priorStartType'.")))?;
        let delayed = field(snapshot, "priorDelayedAutoStart")?.unwrap_or(false);

        windows_services::set_start_type(name, prior)?;
        if prior == ServiceStartType::Automatic && delayed {
            windows_services::set_delayed_auto_start(name, true)?;
        }
        context.log.info(format!("{id}: {name} start type restored to {prior}"));
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

/// The part of the catalog with the most room for lasting damage, and the kind nobody traces back:
/// a service turned off in March explains a broken controller in June.
#[cfg(test)]
mod tests {
    use nostos_core::json::from_lenient;

    use super::*;
    use crate::test::with;

    fn build(service: &str) -> Result<WindowsServiceTweak> {
        let json = format!(
            r#"{{ "id": "services.test", "service": "{service}", "title": "", "summary": "", "category": "startup",
                  "evidence": "Plausible" }}"#
        );
        WindowsServiceTweak::new(from_lenient(&json).unwrap())
    }

    #[test]
    fn a_tweak_cannot_be_declared_against_a_protected_service() {
        for service in ["BFE", "Audiosrv", "RpcSs", "ProfSvc", "bfe"] {
            assert!(build(service).err().unwrap().message.contains("protected list"), "{service}");
        }
        for service in ["XboxGipSvc", "XblAuthManager", "Spooler", "bthserv"] {
            assert!(build(service).is_ok(), "{service}");
        }
    }

    #[test]
    fn manual_is_the_default_and_the_recommended_option() {
        let tweak = build("Spooler").unwrap();
        let [start] = &*tweak.metadata().choices else { panic!("one choice") };
        assert_eq!((start.id.as_str(), start.default_option.as_str()), ("start", "manual"));
        assert!(start.find("manual").unwrap().recommended && !start.find("disabled").unwrap().recommended);
        assert_eq!(target(&with(&[])), ServiceStartType::Manual);
        assert_eq!(target(&with(&[("Start", "Disabled")])), ServiceStartType::Disabled);
    }

    /// Which services exist depends on the edition, so "absent" is an answer and not an error.
    #[test]
    fn a_service_that_is_not_installed_is_not_applicable_and_reads_as_off() {
        let tweak = build("NoSuchServiceExistsHere").unwrap();
        let refused = tweak.check_applicability(&with(&[])).unwrap();
        assert!(!refused.is_applicable && refused.reason.unwrap().contains("does not exist"));
        assert_eq!(refused.reason_args, Some(vec!["NoSuchServiceExistsHere".into()]));
        let state = tweak.read(&with(&[])).unwrap();
        assert_eq!(state, TweakState::new(false, "NoSuchServiceExistsHere is not installed"));
        assert!(tweak.capture(&with(&[])).is_err());
    }

    /// Every desktop Windows has a print spooler. This only reads.
    #[test]
    fn a_snapshot_has_the_numbers_the_service_manager_uses() {
        let tweak = build("Spooler").unwrap();
        let info = tweak.query().unwrap().unwrap();
        let data = tweak.capture(&with(&[])).unwrap().data;
        assert_eq!(
            data,
            json!({
                "service": "Spooler",
                "priorStartType": info.start_type as i32,
                "priorDelayedAutoStart": info.delayed_auto_start,
                "wasRunning": info.is_running,
            })
        );
        assert!((2..=4).contains(&data["priorStartType"].as_i64().unwrap()));
        assert!(tweak.read(&with(&[])).unwrap().description.starts_with("Spooler start = "));
    }

    #[test]
    fn a_torn_snapshot_is_refused() {
        for data in [json!({}), json!({ "priorStartType": 9 }), json!({ "priorStartType": "2" })] {
            let snapshot = TweakSnapshot::create("services.test", data);
            let tweak = build("NoSuchServiceExistsHere").unwrap();
            assert!(tweak.revert(&snapshot, &with(&[])).unwrap_err().message.contains("priorStartType"));
        }
    }
}
