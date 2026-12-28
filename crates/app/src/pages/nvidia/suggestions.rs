//! The few driver settings with evidence behind them. What each does, when it helps, what it costs
//! and who says so is in the texts, `nvidia.suggest.<name>.…`.

use std::collections::HashMap;

use nostos_core::tweak::Evidence;
use nostos_games::nvidia::driver_setting_labels as labels;

use crate::kit::*;
use crate::pages::app_made::Said;

/// How far below the refresh rate a frame cap has to be for G-SYNC to stay in range.
const CAP_MARGIN: u32 = 3;
const HIGHEST_CAP: u32 = 1023;

const PRE_RENDERED_FRAMES: u32 = 0x007B_A09E;
const VERTICAL_SYNC: u32 = 0x00A8_79CF;
const VERTICAL_SYNC_ON: u32 = 0x4781_4940;
const GSYNC: u32 = 0x10A8_79CF;
const GSYNC_ALLOWED: u32 = 0;
const FRAME_LIMITER: u32 = 0x1083_5002;
const POWER_MANAGEMENT: u32 = 0x1057_EB71;
const PREFER_MAXIMUM: u32 = 1;

pub struct Suggestion {
    pub name: &'static str,
    pub evidence: Evidence,
    /// Settings and what to set them to; `None` is the frame cap that was typed.
    pub settings: &'static [(u32, Option<u32>)],
    /// Whether it is better not done on the global profile.
    pub warns_on_global: bool,
}

pub const ALL: [Suggestion; 3] = [
    Suggestion {
        name: "lowlatency",
        evidence: Evidence::Measured,
        settings: &[(PRE_RENDERED_FRAMES, Some(1))],
        warns_on_global: false,
    },
    Suggestion {
        name: "gsync",
        evidence: Evidence::Measured,
        settings: &[(VERTICAL_SYNC, Some(VERTICAL_SYNC_ON)), (GSYNC, Some(GSYNC_ALLOWED)), (FRAME_LIMITER, None)],
        warns_on_global: false,
    },
    Suggestion {
        name: "power",
        evidence: Evidence::Plausible,
        settings: &[(POWER_MANAGEMENT, Some(PREFER_MAXIMUM))],
        warns_on_global: true,
    },
];

/// The value in force for a setting, inherited ones and the driver's default included.
pub type InForce = HashMap<u32, Option<u32>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Partly,
    InForce,
}

impl State {
    pub fn name(self) -> &'static str {
        t(match self {
            Self::Off => "nvidia.suggest.state.off",
            Self::Partly => "nvidia.suggest.state.partly",
            Self::InForce => "nvidia.suggest.state.inforce",
        })
    }
}

impl Suggestion {
    pub fn text(&self, what: &str) -> String {
        t(&format!("nvidia.suggest.{}.{what}", self.name)).into()
    }

    pub fn takes_cap(&self) -> bool {
        self.settings.iter().any(|(_, value)| value.is_none())
    }

    /// `hz`: the refresh rate any cap has to be below to count.
    pub fn state(&self, now: &InForce, hz: Option<u32>) -> State {
        let is_met = |(id, wanted): &&(u32, Option<u32>)| match (now.get(id).copied().flatten(), wanted) {
            (value, Some(_)) => value == *wanted,
            (Some(cap), None) => cap > 0 && hz.is_none_or(|hz| cap < hz),
            (None, None) => false,
        };
        match self.settings.iter().filter(is_met).count() {
            0 => State::Off,
            n if n == self.settings.len() => State::InForce,
            _ => State::Partly,
        }
    }

    /// The settings that are not yet what this wants. `cap` for the one that was typed.
    pub fn missing(&self, now: &InForce, cap: Option<u32>) -> Vec<(u32, u32)> {
        let wanted = self.settings.iter().filter_map(|(id, value)| Some((*id, value.or(cap)?)));
        wanted.filter(|(id, value)| now.get(id).copied().flatten() != Some(*value)).collect()
    }

    pub fn now_text(&self, now: &InForce) -> String {
        let one = |(id, _): &(u32, Option<u32>)| {
            let value = now.get(id).copied().flatten().map(|v| labels::describe(*id, v));
            let name = labels::name_of(*id).unwrap_or_default();
            format!("{name} {}", value.as_deref().unwrap_or(t("nvidia.value.unset")))
        };
        tf!("nvidia.suggest.now", self.settings.iter().map(one).collect::<Vec<_>>().join("; "))
    }
}

/// The cap to begin with on a display.
pub fn usual_cap(hz: Option<u32>) -> String {
    hz.filter(|hz| *hz > CAP_MARGIN).map(|hz| (hz - CAP_MARGIN).to_string()).unwrap_or_default()
}

pub fn read_cap(typed: &str, hz: Option<u32>) -> Result<u32, Said> {
    let typed = typed.trim();
    let digits = typed.bytes().all(|b| b.is_ascii_digit());
    let cap = typed.parse().ok().filter(|cap| digits && (1..=HIGHEST_CAP).contains(cap));
    match (cap, hz) {
        (None, _) => Err(Said::error(|| t("nvidia.suggest.badcap").into())),
        (Some(cap), Some(hz)) if cap >= hz => {
            let usual = hz.saturating_sub(CAP_MARGIN);
            Err(Said::error(move || tf!("nvidia.suggest.capabove", cap, hz, usual)))
        }
        (Some(cap), _) => Ok(cap),
    }
}
