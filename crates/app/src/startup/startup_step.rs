use nostos_ui::theme::Tone;

use crate::kit::t;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepStatus {
    #[default]
    Pending,
    Running,
    Ok,
    /// It was not right, and now it is.
    Fixed,
    Skipped,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepId {
    Data,
    Profiles,
    Service,
    Connect,
}

/// One line of the window shown while things are being set up.
#[derive(Clone, Debug, PartialEq)]
pub struct StartupStep {
    pub id: StepId,
    pub status: StepStatus,
    pub detail: String,
}

impl StartupStep {
    pub fn all() -> [Self; 4] {
        [StepId::Data, StepId::Profiles, StepId::Service, StepId::Connect].map(|id| Self {
            id,
            status: StepStatus::Pending,
            detail: String::new(),
        })
    }

    pub fn title(&self) -> &'static str {
        t(match self.id {
            StepId::Data => "setup.step.data",
            StepId::Profiles => "setup.step.profiles",
            StepId::Service => "setup.step.service",
            StepId::Connect => "setup.step.connect",
        })
    }

    pub fn glyph(&self) -> &'static str {
        match self.status {
            StepStatus::Ok | StepStatus::Fixed => "✓",
            StepStatus::Skipped => "–",
            StepStatus::Failed => "!",
            StepStatus::Pending | StepStatus::Running => "·",
        }
    }

    pub fn tone(&self) -> Tone {
        match self.status {
            StepStatus::Ok | StepStatus::Fixed => Tone::Good,
            StepStatus::Failed => Tone::Bad,
            StepStatus::Running => Tone::Accent,
            StepStatus::Pending | StepStatus::Skipped => Tone::Faint,
        }
    }
}
