use nostos_core::tweak::{
    Applicability, Tweak, TweakChoice, TweakChoiceOption, TweakContext, TweakLifetime, TweakMetadata, TweakScope,
    TweakSnapshot, TweakState,
};
use nostos_core::{Error, Result, categories};
use nostos_machine::services::process_control::{self, ProcessPriorityClass, QosMode};

use crate::retired_tweak::no_longer_offered;
use crate::snapshots::field;

/// Tuned one running process: its priority and its part in EcoQoS. Retired, so what is left is
/// reading and undoing it.
pub struct GameProcessTuningTweak {
    metadata: TweakMetadata,
}

impl Default for GameProcessTuningTweak {
    fn default() -> Self {
        let option = |id: &str, title: &str, description: &str, recommended| TweakChoiceOption {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            recommended,
        };
        Self {
            metadata: TweakMetadata {
                id: "process.game-tuning".into(),
                title: "Prioritise a running game process".into(),
                summary: "Raises the process priority class and opts the process out of EcoQoS, so the scheduler \
                          stops treating it as background-efficiency work."
                    .into(),
                category: categories::PERFORMANCE,
                scope: TweakScope::Process,
                lifetime: TweakLifetime::SessionOnly,
                // Works without for a process the same user started.
                requires_elevation: false,
                tags: ["live", "priority", "qos"].map(Into::into).to_vec(),
                choices: vec![
                    TweakChoice {
                        id: "priority".into(),
                        title: "Scheduling priority".into(),
                        description: "Where the game sits in the scheduler's queue relative to everything else \
                                      running. Higher means it is picked first when threads compete for a core."
                            .into(),
                        default_option: "high".into(),
                        options: vec![
                            option(
                                "abovenormal",
                                "Above normal",
                                "A gentle nudge ahead of ordinary background work. Safe on any machine, including \
                                 ones where you keep working while a game runs.",
                                false,
                            ),
                            option(
                                "high",
                                "High",
                                "Ahead of essentially everything except the system itself. The right pick on a \
                                 machine dedicated to playing, and the usual recommendation.",
                                true,
                            ),
                        ],
                    },
                    TweakChoice {
                        id: "qos".into(),
                        title: "Power throttling".into(),
                        description: "Whether Windows may run the game on efficiency cores and at reduced clocks to \
                                      save power. Modern Windows applies this automatically to processes it judges \
                                      to be background work."
                            .into(),
                        default_option: "high".into(),
                        options: vec![
                            option(
                                "high",
                                "Never throttle",
                                "Opts the process out of EcoQoS entirely, so it keeps full clocks and performance \
                                 cores. What you want on a desktop, and while plugged in.",
                                true,
                            ),
                            option(
                                "system",
                                "Let Windows decide",
                                "Leaves throttling under the system's own control. Sensible on a laptop on battery, \
                                 where an unthrottled game costs runtime and heat.",
                                false,
                            ),
                            option(
                                "efficiency",
                                "Always throttle",
                                "Forces the process onto efficiency cores and reduced clocks. This makes games \
                                 slower, deliberately. Useful only for pinning a background process out of the way.",
                                false,
                            ),
                        ],
                    },
                ],
                ..Default::default()
            },
        }
    }
}

fn desired_priority(context: &TweakContext) -> Result<ProcessPriorityClass> {
    let requested = context.get_string("priority").unwrap_or("high");
    ProcessPriorityClass::parse(requested)
        .ok_or_else(|| Error::invalid(format!("Unknown priority class '{requested}'.")))
}

fn desired_qos(context: &TweakContext) -> QosMode {
    match context.get_string("qos").map(str::to_ascii_lowercase).as_deref() {
        Some("efficiency") => QosMode::Efficiency,
        Some("system" | "systemmanaged") => QosMode::SystemManaged,
        _ => QosMode::HighPerformance,
    }
}

impl Tweak for GameProcessTuningTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        Ok(match context.target_process_id {
            None => Applicability::no_with_key("notapplicable.nopid", "no target process specified", &[]),
            Some(pid) if process_control::is_running(pid) => Applicability::APPLICABLE,
            Some(pid) => Applicability::no_with_key(
                "notapplicable.processgone",
                format!("process {pid} is not running"),
                &[&pid.to_string()],
            ),
        })
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        let pid = context.target_process_id.ok_or_else(|| Error::other("No running program was named."))?;
        let (priority, qos) = (process_control::get_priority(pid)?, process_control::get_qos(pid)?);
        let is_applied = priority == desired_priority(context)? && qos == desired_qos(context);
        Ok(TweakState::new(is_applied, format!("pid {pid}: priority = {priority}, qos = {qos}")))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        no_longer_offered(&self.metadata.id)
    }

    fn apply(&self, _: &TweakContext) -> Result<()> {
        no_longer_offered(&self.metadata.id)
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let id = &self.metadata.id;
        let pid = field(snapshot, "pid")?.ok_or_else(|| Error::invalid(format!("{id}: snapshot has no 'pid'.")))?;

        // The process ending is how this normally ends. A failure here would leave an entry in the
        // journal that can never be reverted.
        if !process_control::is_running(pid) {
            context.log.debug(format!("{id}: pid {pid} already exited; nothing to restore"));
            return Ok(());
        }
        if let Some(priority) = snapshot.data["priority"].as_str().and_then(ProcessPriorityClass::parse) {
            process_control::set_priority(pid, priority)?;
        }
        if let Some(qos) = snapshot.data["qos"].as_str().and_then(QosMode::parse) {
            process_control::set_qos(pid, qos)?;
        }
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_asks_for_a_process_and_a_process_that_has_ended_is_nothing_to_undo() {
        let tweak = GameProcessTuningTweak::default();
        let ask =
            |pid| tweak.check_applicability(&TweakContext { target_process_id: pid, ..Default::default() }).unwrap();
        assert_eq!(ask(None).reason_key.as_deref(), Some("notapplicable.nopid"));
        assert!(ask(Some(std::process::id())).is_applicable);
        // No process has a number that is not a multiple of four.
        assert_eq!(ask(Some(7)).reason_args, Some(vec!["7".into()]));

        let revert = |data| tweak.revert(&TweakSnapshot::create("process.game-tuning", data), &TweakContext::default());
        revert(json!({ "pid": 7, "processName": null, "priority": "Normal", "qos": "SystemManaged" })).unwrap();
        assert!(revert(json!({})).is_err());
    }
}
