use nostos_core::tweak::{
    Applicability, Evidence, Risk, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState,
};
use nostos_core::{Error, Result, categories};
use nostos_machine::services::power_schemes::{self, ULTIMATE_PERFORMANCE};
use nostos_machine::services::system_info;
use serde_json::json;
use windows::core::GUID;

use crate::snapshots::field;

/// Switches to the Ultimate Performance power plan, which Windows hides. Unhiding it leaves a plan
/// behind that a revert has to remove, and its GUID is not always the template's.
pub struct UltimatePerformanceTweak {
    metadata: TweakMetadata,
}

impl Default for UltimatePerformanceTweak {
    fn default() -> Self {
        Self {
            metadata: TweakMetadata {
                id: "power.ultimate-performance".into(),
                title: "Use the Ultimate Performance power scheme".into(),
                summary: "High Performance with core parking and idle latency-tolerance disabled. Removes the ramp-up \
                          delay when a frame needs a parked core, at the cost of idle power draw."
                    .into(),
                category: categories::PERFORMANCE,
                risk: Risk::Moderate,
                evidence: Evidence::Measured,
                tags: ["power", "core-parking", "latency"].map(Into::into).to_vec(),
                ..Default::default()
            },
        }
    }
}

/// The plan that was active, and the copies of Ultimate Performance there already were. Snapshots
/// from before those were recorded have none, and then nothing is deleted: an extra entry in the
/// power menu is untidy, deleting somebody's own plan is worse.
fn before(snapshot: &TweakSnapshot) -> Result<(GUID, Option<Vec<GUID>>)> {
    let unusable = |name| Error::invalid(format!("{}: snapshot has no usable '{name}'.", snapshot.tweak_id));
    let parse = |text: &String| power_schemes::parse(text);
    let prior = field(snapshot, "priorScheme")?.as_ref().and_then(parse).ok_or_else(|| unusable("priorScheme"))?;
    let copies: Option<Vec<String>> = field(snapshot, "copiesBefore")?;
    let copies =
        copies.map(|c| c.iter().map(parse).collect::<Option<Vec<_>>>().ok_or_else(|| unusable("copiesBefore")));
    Ok((prior, copies.transpose()?))
}

impl Tweak for UltimatePerformanceTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        if system_info::has_battery() && !context.get_bool("allowOnBattery", false) {
            return Ok(Applicability::no_with_key(
                "notapplicable.ultimatebattery",
                "this machine has a battery, and Ultimate Performance is a straight battery-life regression.",
                &[],
            ));
        }
        // The template is asked about first: it is the cheaper question, and nearly always enough.
        if !power_schemes::has_template(ULTIMATE_PERFORMANCE)
            && power_schemes::copies_of(ULTIMATE_PERFORMANCE).is_empty()
        {
            return Ok(Applicability::no_with_key(
                "notapplicable.ultimatemissing",
                "this Windows does not include the Ultimate Performance power plan",
                &[],
            ));
        }
        Ok(Applicability::APPLICABLE)
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let active = power_schemes::get_active()?;
        let (name, id) = (power_schemes::get_friendly_name(active), power_schemes::text(active));
        let is_applied = power_schemes::is_copy_of(active, ULTIMATE_PERFORMANCE);
        Ok(TweakState::new(is_applied, format!("active scheme = {name} ({id})")))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let active = power_schemes::get_active()?;
        let copies = power_schemes::copies_of(ULTIMATE_PERFORMANCE);
        let data = json!({
            "priorScheme": power_schemes::text(active),
            "priorSchemeName": power_schemes::get_friendly_name(active),
            // So a revert deletes the copy this made and never one the user did.
            "copiesBefore": copies.into_iter().map(power_schemes::text).collect::<Vec<_>>(),
        });
        Ok(TweakSnapshot::create(&self.metadata.id, data))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        let scheme = power_schemes::ensure_available(ULTIMATE_PERFORMANCE)?;
        power_schemes::set_active(scheme)?;
        context.log.info(format!("{}: activated {}", self.metadata.id, power_schemes::get_friendly_name(scheme)));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let id = &self.metadata.id;
        let (mut prior, kept) = before(snapshot)?;
        if !power_schemes::exists(prior) {
            // Balanced is the one plan sure to be there, and leaving Ultimate Performance on is worse.
            let gone = power_schemes::text(prior);
            context.log.warn(format!("{id}: prior scheme {gone} no longer exists, falling back to Balanced"));
            prior = power_schemes::BALANCED;
        }
        power_schemes::set_active(prior)?;

        if let Some(kept) = kept {
            for made in power_schemes::copies_of(ULTIMATE_PERFORMANCE).into_iter().filter(|g| !kept.contains(g)) {
                // Not fatal: the PC is already back on its own plan.
                if let Err(e) = power_schemes::delete(made) {
                    context.log.warn(format!("{id}: could not remove the unhidden scheme: {e}"));
                }
            }
        }
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_torn_snapshot_is_refused_and_one_without_the_copies_deletes_none() {
        let balanced = power_schemes::text(power_schemes::BALANCED);
        let read = |data| before(&TweakSnapshot::create("power.ultimate-performance", data));
        for data in [
            json!({}),
            json!({ "priorScheme": "nonsense" }),
            json!({ "priorScheme": balanced, "copiesBefore": ["nonsense"] }),
            json!({ "priorScheme": balanced, "copiesBefore": 3 }),
        ] {
            assert!(read(data).is_err());
        }
        assert_eq!(read(json!({ "priorScheme": balanced })).unwrap(), (power_schemes::BALANCED, None));
        let both = read(json!({ "priorScheme": balanced, "priorSchemeName": "Balanced", "copiesBefore": [balanced] }));
        assert_eq!(both.unwrap(), (power_schemes::BALANCED, Some(vec![power_schemes::BALANCED])));
    }
}
