use nostos_core::Result;
use nostos_core::tweak::{
    Applicability, Options, Tweak, TweakChoice, TweakChoiceOption, TweakContext, TweakMetadata, TweakScope,
    TweakSnapshot, TweakState, option,
};
use nostos_machine::services::{registry_access, system_info};
use nostos_sys::registry::{Hive, Key};

use super::registry_tweak_definition::{PolicyOverride, RegistryTweakDefinition, RegistryValueSpec};
use crate::snapshots::{capture_values, restore_values};

/// Carries out a [`RegistryTweakDefinition`]. One type for all of them, so every registry tweak is
/// captured, reverted and verified the same way.
pub struct RegistryTweak {
    metadata: TweakMetadata,
    min_build: i32,
    desktop_only: bool,
    pro_only: bool,
    overridden_by: Option<PolicyOverride>,
    /// Written whatever is picked.
    values: Vec<RegistryValueSpec>,
    /// What each option writes on top, in the order of the metadata's choices and their options.
    option_values: Vec<Vec<Vec<RegistryValueSpec>>>,
}

impl RegistryTweak {
    pub fn new(definition: RegistryTweakDefinition) -> Self {
        let (choices, option_values) = definition
            .choices
            .into_iter()
            .map(|c| {
                let (options, values) = c
                    .options
                    .into_iter()
                    .map(|o| {
                        let (id, title, description, recommended) = (o.id, o.title, o.description, o.recommended);
                        (TweakChoiceOption { id, title, description, recommended }, o.values)
                    })
                    .unzip();
                let (id, title, description, default_option) = (c.id, c.title, c.description, c.default);
                (TweakChoice { id, title, description, default_option, options }, values)
            })
            .unzip();
        Self {
            metadata: TweakMetadata {
                id: definition.id,
                title: definition.title,
                summary: definition.summary,
                category: definition.category,
                scope: definition.scope,
                lifetime: definition.lifetime,
                risk: definition.risk,
                evidence: definition.evidence,
                requires_reboot: definition.requires_reboot,
                requires_elevation: definition.requires_elevation.unwrap_or(definition.scope == TweakScope::Machine),
                tags: definition.tags,
                conflicts_with: definition.conflicts_with,
                choices,
                ..Default::default()
            },
            min_build: definition.min_build,
            desktop_only: definition.desktop_only,
            pro_only: definition.pro_only,
            overridden_by: definition.overridden_by,
            values: definition.values,
            option_values,
        }
    }

    /// The option picked for each choice, and what it writes.
    fn selected<'a>(
        &'a self,
        selections: &Options,
    ) -> Result<Vec<(&'a TweakChoice, &'a str, &'a [RegistryValueSpec])>> {
        let choices = self.metadata.choices.iter().zip(&self.option_values);
        choices
            .map(|(choice, values)| {
                let picked = choice.resolve(option(selections, &choice.id))?;
                let values = choice.options.iter().zip(values).find(|(o, _)| o.id == picked.id);
                Ok((choice, picked.title.as_str(), values.map_or(&[][..], |(_, v)| v)))
            })
            .collect()
    }

    /// What is written for these selections: the tweak's own values, then each picked option's.
    pub fn values_for(&self, selections: &Options) -> Result<Vec<&RegistryValueSpec>> {
        let selected = self.selected(selections)?;
        Ok(self.values.iter().chain(selected.into_iter().flat_map(|(_, _, values)| values)).collect())
    }

    /// Everything any selection could write, each value once.
    pub fn all_reachable_values(&self) -> Vec<&RegistryValueSpec> {
        let mut found: Vec<&RegistryValueSpec> = Vec::new();
        for spec in self.values.iter().chain(self.option_values.iter().flatten().flatten()) {
            let (a, same) = (&spec.reference, str::eq_ignore_ascii_case);
            let known = found.iter().map(|s| &s.reference);
            if !known
                .into_iter()
                .any(|b| same(&a.hive, &b.hive) && same(&a.sub_key, &b.sub_key) && same(&a.name, &b.name))
            {
                found.push(spec);
            }
        }
        found
    }
}

impl Tweak for RegistryTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        if self.min_build > system_info::build() {
            let (needed, build) = (self.min_build.to_string(), system_info::build().to_string());
            return Ok(Applicability::no_with_key(
                "notapplicable.minbuild",
                format!("needs Windows build {needed} or later (this machine is {build})"),
                &[&needed, &build],
            ));
        }
        if self.desktop_only && system_info::has_battery() {
            return Ok(Applicability::no_with_key(
                "notapplicable.battery",
                "this tweak trades battery life for performance and is disabled on battery-powered machines",
                &[],
            ));
        }
        if self.pro_only && system_info::is_home_edition() {
            let edition = system_info::edition();
            return Ok(Applicability::no_with_key(
                "notapplicable.proonly",
                format!(
                    "this is a Windows Update for Business policy, and Windows Home ignores it. Setting it here would \
                     look like it worked (this machine is {edition})."
                ),
                &[&edition],
            ));
        }
        if let Some(policy) = &self.overridden_by
            && policy.is_in_force()?
        {
            return Ok(Applicability::no_with_key(
                "notapplicable.policy",
                format!("Already taken care of by a policy on this PC ({}).", policy.describe),
                &[&policy.describe],
            ));
        }
        Ok(Applicability::APPLICABLE)
    }

    /// Applied means "as the picked option would have it", not "as some option would".
    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        let mut all_match = true;
        let mut description = String::new();
        // Values of one key stand together, so each key is opened once.
        let mut open: Option<(&str, &str, Option<Key>)> = None;
        for spec in self.values_for(&context.options)? {
            let (hive, path, name) = (&*spec.reference.hive, &*spec.reference.sub_key, &*spec.reference.name);
            if !matches!(open, Some((h, p, _)) if h == hive && p == path) {
                open = Some((hive, path, Key::try_open(Hive::parse(hive)?, path)?));
            }
            let current = match &open {
                Some((.., Some(key))) => key.try_get(name)?,
                _ => None,
            };

            // Compared as the journal has it and shown as a person reads it: those differ for masks.
            let wanted = registry_access::encode(&spec.value);
            all_match &= current.as_ref().is_some_and(|c| registry_access::encode(c).eq_ignore_ascii_case(&wanted));

            if !description.is_empty() {
                description.push_str("; ");
            }
            description.push_str(if name.is_empty() { "(default)" } else { name });
            description.push_str(" = ");
            description.push_str(&current.as_ref().map_or_else(|| "(not set)".into(), registry_access::describe));
        }

        let picked: Vec<_> =
            self.selected(&context.options)?.iter().map(|(c, option, _)| format!("{}: {option}", c.title)).collect();
        if !picked.is_empty() {
            description.push_str(&format!(" [{}]", picked.join(", ")));
        }
        Ok(TweakState::new(all_match, description))
    }

    /// Everything any option could write, not only the picked one: applying Balanced and then
    /// Aggressive would otherwise leave the first one's values out of the only snapshot there is.
    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        capture_values(&self.metadata.id, self.all_reachable_values().into_iter().map(|v| &v.reference))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        for RegistryValueSpec { reference, value } in self.values_for(&context.options)? {
            registry_access::write(reference, value)?;
            context.log.debug(format!("{}: set {reference} = {}", self.metadata.id, registry_access::describe(value)));
        }
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        restore_values(snapshot, context, |_| true)
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use nostos_core::json::from_lenient;
    use nostos_core::tweak::{Evidence, Risk, TweakLifetime};
    use nostos_sys::registry::Value;
    use serde_json::json;

    use super::*;
    use crate::test::{TestKey, with};

    /// One entry with the required fields only, plus `extra` ones.
    fn tweak(extra: &str) -> RegistryTweak {
        RegistryTweak::new(parse(extra).unwrap())
    }

    fn parse(extra: &str) -> Result<RegistryTweakDefinition> {
        let values = if extra.contains("\"values\"") {
            ""
        } else {
            r#", "values": [{ "hive": "HKCU", "key": "Software\\NostosTests", "name": "V", "value": "1" }]"#
        };
        from_lenient(&format!(
            r#"{{
                // Comments and trailing commas are fine.
                "id": "test.minimal", "title": "Minimal", "summary": "Only the required fields.",
                "category": "performance", "risk": "Safe", "evidence": "Plausible" {values} {extra},
            }}"#
        ))
    }

    #[test]
    fn what_an_entry_does_not_say_gets_the_documented_default() {
        let t = tweak("");
        let m = t.metadata();
        assert_eq!((m.scope, m.lifetime), (TweakScope::Machine, TweakLifetime::Persistent));
        assert_eq!((m.risk, m.evidence), (Risk::Safe, Evidence::Plausible));
        assert!(m.requires_elevation && !m.requires_reboot && !m.retired && m.reapplies_on_drift);
        assert!(m.tags.is_empty() && m.conflicts_with.is_empty() && m.choices.is_empty());
        assert_eq!(t.values[0].value, Value::Dword(1));
        assert!(!t.pro_only && !t.desktop_only && t.overridden_by.is_none());
        assert!(t.check_applicability(&with(&[])).unwrap().is_applicable);

        assert!(!tweak(r#", "scope": "User""#).metadata().requires_elevation);
        let no_name = tweak(r#", "values": [{ "hive": "HKCU", "key": "Software", "value": "0x10" }]"#);
        assert_eq!((no_name.values[0].reference.name.as_str(), &no_name.values[0].value), ("", &Value::Dword(16)));
    }

    #[test]
    fn an_entry_with_a_gap_or_a_typo_refuses_to_load() {
        let entry = |risk: &str, category: &str, more: &str| {
            let json = format!(
                r#"{{ "id": "x.y", "title": "", "summary": "", {risk} "evidence": "Measured", "category": "{category}", "values": [] {more} }}"#
            );
            from_lenient::<RegistryTweakDefinition>(&json)
        };
        assert!(entry(r#""risk": "Safe","#, "ping", "").is_ok());
        assert!(entry("", "ping", "").unwrap_err().message.contains("risk"));
        assert!(entry(r#""risk": "Safe","#, "ping", r#", "requireReboot": true"#).is_err());
        assert!(entry(r#""risk": "Safe","#, "cpu", "").unwrap_err().message.contains("Unknown tweak category"));
        assert!(parse(r#", "values": [{ "hive": "HKCU", "key": "x", "value": "ten" }]"#).is_err());
    }

    const LEVELS: &str = r#", "values": [{ "hive": "HKCU", "key": "KEY", "name": "Common", "value": "0xFFFFFFFF" }],
        "choices": [{ "id": "level", "title": "Level", "description": "", "default": "balanced", "options": [
            { "id": "balanced", "title": "Balanced", "description": "", "values": [
                { "hive": "HKCU", "key": "KEY", "name": "Share", "value": "10" } ] },
            { "id": "max", "title": "Max", "description": "", "recommended": true, "values": [
                { "hive": "hkcu", "key": "KEY", "name": "SHARE", "value": "0" },
                { "hive": "HKCU", "key": "KEY", "name": "Text", "kind": "String", "value": "High" } ] },
            { "id": "none", "title": "Leave it", "description": "" } ] }]"#;

    #[test]
    fn a_change_is_captured_applied_and_undone_to_exactly_what_was_there() {
        let key = TestKey::new();
        let t = tweak(&LEVELS.replace("KEY", &key.escaped()));
        let (balanced, max) = (with(&[]), with(&[("LEVEL", "Max")]));
        key.set("share", 20);

        let before = t.read(&balanced).unwrap();
        assert_eq!(before, TweakState::new(false, "Common = (not set); Share = 20 [Level: Balanced]"));

        let snapshot = t.capture(&balanced).unwrap();
        let captured = |name: &str, existed: bool, kind: &str, value: serde_json::Value| json!({ "hive": "HKCU", "subKey": key.path, "name": name, "existed": existed, "kind": kind, "value": value });
        // The shape 0.8.1 writes, and every value any option could write.
        assert_eq!(
            snapshot.data,
            json!({ "values": [
                captured("Common", false, "Unknown", json!(null)),
                captured("Share", true, "DWord", json!("20")),
                captured("Text", false, "Unknown", json!(null)),
            ] })
        );

        t.apply(&balanced).unwrap();
        assert!(t.verify(&balanced).unwrap() && !t.verify(&max).unwrap());
        t.apply(&max).unwrap();
        assert!(t.verify(&max).unwrap() && !t.verify(&balanced).unwrap());
        assert!(t.verify(&with(&[("level", "none")])).unwrap());
        let shown = t.read(&max).unwrap().description;
        assert_eq!(shown, "Common = 0xFFFFFFFF; SHARE = 0; Text = High [Level: Max]");

        t.revert(&snapshot, &max).unwrap();
        assert_eq!(t.read(&balanced).unwrap(), before);
        assert_eq!((key.dword("Share"), key.dword("Common"), key.dword("Text")), (Some(20), None, None));
        t.revert(&snapshot, &max).unwrap();

        assert!(t.read(&with(&[("level", "gone")])).is_err());
    }

    #[test]
    fn a_newer_windows_is_asked_for_with_both_builds() {
        let refused = tweak(r#", "minBuild": 999999"#).check_applicability(&with(&[])).unwrap();
        assert_eq!(refused.reason_key.as_deref(), Some("notapplicable.minbuild"));
        assert_eq!(refused.reason_args, Some(vec!["999999".into(), system_info::build().to_string()]));
    }

    /// Home takes the value, gives it back on a read, and never looks at it.
    #[test]
    fn a_business_policy_is_offered_exactly_where_windows_reads_it() {
        let answer = tweak(r#", "proOnly": true"#).check_applicability(&with(&[])).unwrap();
        assert_eq!(answer.is_applicable, !system_info::is_home_edition());
        if !answer.is_applicable {
            assert_eq!(answer.reason_key.as_deref(), Some("notapplicable.proonly"));
            assert_eq!(answer.reason_args, Some(vec![system_info::edition()]));
        }
    }

    #[test]
    fn a_setting_a_policy_has_taken_over_is_not_offered() {
        let key = TestKey::new();
        let governed = |when: &str| {
            tweak(&format!(
                r#", "overriddenBy": {{ "hive": "HKCU", "key": "{}", "name": "Governed", {when} "describe": "Some Policy > Some Setting" }}"#,
                key.escaped()
            ))
        };
        let (on_zero, on_any) = (governed(r#""whenValue": "0","#), governed(""));
        let ask = |t: &RegistryTweak| t.check_applicability(&with(&[])).unwrap();

        assert!(ask(&on_zero).is_applicable && ask(&on_any).is_applicable);
        // One value takes the setting away, the other allows it.
        key.set("Governed", 1);
        assert!(ask(&on_zero).is_applicable && !ask(&on_any).is_applicable);
        key.set("Governed", 0);
        let refused = ask(&on_zero);
        assert!(
            !refused.is_applicable
                && refused.reason.unwrap().contains("policy on this PC (Some Policy > Some Setting)")
        );
        assert_eq!(refused.reason_key.as_deref(), Some("notapplicable.policy"));
        assert_eq!(refused.reason_args, Some(vec!["Some Policy > Some Setting".into()]));
    }
}
