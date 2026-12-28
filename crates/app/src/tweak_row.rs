//! One tweak as the window knows it: what the machine says about it, and which of its options
//! are picked. The tweaks page, the profiles, the updates page and the home page all show these.

use std::borrow::Cow;

use nostos_core::categories;
use nostos_core::ipc::TweakStatusSummary;
use nostos_core::localization;
use nostos_core::text::contains_ignore_case;
use nostos_core::tweak::{Evidence, Options, Risk, TweakLifetime};
use nostos_ui::theme::Tone;

use crate::texts::{admin, catalog};

pub struct TweakRow {
    pub status: TweakStatusSummary,
    /// Which option of each choice is picked, in the order of the choices.
    pub chosen: Vec<usize>,
    /// A change to it is being made.
    pub busy: bool,
    /// Whether this program can make machine-wide changes.
    pub machine_scope: bool,
}

impl TweakRow {
    pub fn new(status: TweakStatusSummary, machine_scope: bool) -> Self {
        let default = |c: &nostos_core::tweak::TweakChoice| {
            c.options.iter().position(|o| o.id.eq_ignore_ascii_case(&c.default_option)).unwrap_or(0)
        };
        let chosen = status.tweak.choices.iter().map(default).collect();
        Self { status, chosen, busy: false, machine_scope }
    }

    pub fn id(&self) -> &str {
        &self.status.tweak.id
    }

    pub fn is(&self, id: &str) -> bool {
        self.id().eq_ignore_ascii_case(id)
    }

    /// The options to read it or apply it with.
    pub fn options(&self) -> Options {
        let choices = self.status.tweak.choices.iter().zip(&self.chosen);
        choices.filter_map(|(c, &i)| Some((c.id.clone(), c.options.get(i)?.id.clone()))).collect()
    }

    pub fn uses_default_choices(&self) -> bool {
        let mut choices = self.status.tweak.choices.iter().zip(&self.chosen);
        choices.all(|(c, &i)| c.options.get(i).is_none_or(|o| o.id.eq_ignore_ascii_case(&c.default_option)))
    }

    pub fn title(&self) -> &str {
        catalog::tweak_title(self.id(), &self.status.tweak.title)
    }

    pub fn summary(&self) -> &str {
        catalog::tweak_summary(self.id(), &self.status.tweak.summary)
    }

    pub fn category(&self) -> &str {
        &self.status.tweak.category
    }

    pub fn category_name(&self) -> &str {
        catalog::category_name(self.category())
    }

    pub fn risk(&self) -> Risk {
        self.status.tweak.risk
    }

    pub fn risk_tone(&self) -> Tone {
        risk_tone(self.risk())
    }

    pub fn evidence_tone(&self) -> Tone {
        match self.status.tweak.evidence {
            Evidence::Measured => Tone::Good,
            Evidence::Plausible => Tone::Neutral,
        }
    }

    pub fn needs_admin(&self) -> bool {
        self.status.tweak.requires_elevation && !self.machine_scope
    }

    pub fn admin_note(&self) -> String {
        if self.needs_admin() { admin::explain_machine_wide() } else { String::new() }
    }

    pub fn is_managed(&self) -> bool {
        self.status.is_managed_by_us
    }

    pub fn is_retired(&self) -> bool {
        self.status.tweak.retired
    }

    pub fn is_applicable(&self) -> bool {
        self.status.is_applicable
    }

    pub fn why_not_applicable(&self) -> Option<Cow<'_, str>> {
        let s = &self.status;
        match &s.not_applicable_reason_key {
            Some(key) => {
                let english = s.not_applicable_reason.as_deref().unwrap_or(key);
                Some(localization::translate_with(key, english, s.not_applicable_reason_args.as_deref()).into())
            }
            None => s.not_applicable_reason.as_deref().map(Cow::Borrowed),
        }
    }

    /// Category, reach, and what else there is to know before switching it.
    pub fn facets(&self) -> String {
        let mut parts = vec![self.category_name(), catalog::scope(self.status.tweak.scope)];
        if self.status.tweak.lifetime == TweakLifetime::SessionOnly {
            parts.push(localization::get_or("facet.sessiononly", "session only"));
        }
        if self.status.tweak.requires_reboot {
            parts.push(localization::get_or("facet.reboot", "needs reboot"));
        }
        parts.join("  ·  ")
    }

    /// Switched on, and able to do anything here: what cannot work is never shown as on.
    pub fn shows_as_applied(&self) -> bool {
        self.status.is_applicable && self.status.is_applied
    }

    pub fn is_windows_update(&self) -> bool {
        self.status.tweak.has_tag("windows-update")
    }

    pub fn is_interactive(&self) -> bool {
        !self.busy && self.is_applicable()
    }

    pub fn matches(&self, search: &str) -> bool {
        search.trim().is_empty()
            || contains_ignore_case(self.id(), search)
            || contains_ignore_case(self.title(), search)
            || contains_ignore_case(self.summary(), search)
            || match categories::find(self.category()) {
                Some(category) => category.matches(search),
                None => contains_ignore_case(self.category(), search),
            }
    }
}

pub fn risk_tone(risk: Risk) -> Tone {
    match risk {
        Risk::Safe => Tone::Good,
        Risk::Moderate => Tone::Warn,
        Risk::Risky | Risk::Experimental => Tone::Bad,
    }
}
