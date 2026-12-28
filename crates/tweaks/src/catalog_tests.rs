//! The rules the catalog has to obey, checked on the files that ship.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use nostos_checks::date::DateOnly;
use nostos_checks::system_check::network_checks::{
    self, DNS_TWEAKS, DnsTiming, LinkKind, NetworkConnection, NetworkFacts, TcpStackFacts,
};
use nostos_checks::system_check::privacy_checks::{self, PrivacyFacts};
use nostos_checks::system_check::system_checks::{CheckActionKind, CheckResult};
use nostos_checks::system_check::system_facts::SystemFacts;
use nostos_core::localization::{self, Language};
use nostos_core::profiles::{self, TweakProfile};
use nostos_core::tweak::{Options, Risk, Tweak, TweakLifetime, TweakMetadata, TweakScope};
use nostos_core::{categories, id};
use nostos_sys::registry::{Hive, Value};

use crate::catalog_factory::{RETIRED_IDS, create_all, create_registry, everything};
use crate::declarative::catalog_translations;
use crate::declarative::native_tweak_definitions::{load_adapters, load_services};
use crate::declarative::registry_tweak::RegistryTweak;
use crate::declarative::registry_tweak_definition::load_embedded;

static ALL: LazyLock<Vec<Arc<dyn Tweak>>> = LazyLock::new(|| create_all().unwrap());

static REGISTRY: LazyLock<Vec<RegistryTweak>> =
    LazyLock::new(|| load_embedded().unwrap().into_iter().map(RegistryTweak::new).collect());

fn all() -> impl Iterator<Item = &'static TweakMetadata> {
    ALL.iter().map(|t| t.metadata())
}

fn offered(id: &str) -> Option<&'static TweakMetadata> {
    all().find(|m| m.id == id)
}

fn repository(path: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn page(id: &str) -> String {
    let path = repository(&format!("docs/tweaks/{id}.md"));
    fs::read_to_string(&path).unwrap_or_else(|_| panic!("there is no docs/tweaks/{id}.md"))
}

#[test]
fn ids_are_unique_dotted_slugs_and_every_tweak_says_what_it_does() {
    let mut seen = HashMap::new();
    for tweak in everything().unwrap() {
        let m = tweak.metadata();
        let words: Vec<_> = m.id.split('.').collect();
        let slug = |w: &&str| !w.is_empty() && w.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        assert!(words.len() >= 2 && words.iter().all(slug) && !words[0].contains('-'), "{}", m.id);
        assert!(!m.title.trim().is_empty() && !m.summary.trim().is_empty(), "{}", m.id);
        assert!(seen.insert(m.id.clone(), ()).is_none(), "{} is there twice", m.id);
    }
    assert!(!ALL.is_empty());
}

#[test]
fn every_category_and_so_every_group_has_a_tweak() {
    for category in &categories::ALL {
        assert!(all().any(|m| m.category == category.id), "nothing is filed under {}", category.id);
    }
}

/// The page is where the rating, the category and the group are defended, so it has to name them.
#[test]
fn every_tweak_has_a_docs_page_that_states_what_it_claims() {
    for m in all() {
        let text = page(&m.id);
        let lower = text.to_lowercase();
        for claim in [&format!("{:?}", m.evidence), categories::name_of(m.category)] {
            assert!(lower.contains(&claim.to_lowercase()), "docs/tweaks/{}.md does not mention {claim}", m.id);
        }
        let group = format!("**Group:** {}", categories::name_of_group(categories::group_of(m.category)));
        assert!(text.contains(&group), "docs/tweaks/{}.md does not say {group}", m.id);
    }
    for definition in load_embedded().unwrap().iter().filter(|d| d.pro_only && offered(&d.id).is_some()) {
        let id = &definition.id;
        assert!(page(id).contains("Home"), "docs/tweaks/{id}.md does not say that Home ignores it");
    }
}

fn shipped() -> Vec<TweakProfile> {
    let profiles = profiles::load_directory(&repository("profiles")).unwrap();
    assert!(!profiles.is_empty());
    profiles
}

/// One click must not be able to leave a PC without a display.
#[test]
fn a_profile_names_only_what_exists_and_nothing_risky() {
    for profile in shipped() {
        for entry in &profile.tweaks {
            let place = format!("{}/{}", profile.name, entry.tweak_id);
            let m = offered(&entry.tweak_id).unwrap_or_else(|| panic!("{place} is not in the catalog"));
            assert!(m.risk < Risk::Risky, "{place} is {:?}", m.risk);
            for (choice, option) in &entry.options {
                let choice = m.choices.iter().find(|c| c.id.eq_ignore_ascii_case(choice));
                assert!(choice.is_some_and(|c| c.find(option).is_some()), "{place}: no option {option}");
            }
        }
    }
}

/// Its card says so in those words.
#[test]
fn the_recommended_profile_is_safe_and_needs_no_restart() {
    let recommended = shipped().into_iter().find(|p| p.name == "recommended").unwrap();
    for entry in &recommended.tweaks {
        let m = offered(&entry.tweak_id).unwrap();
        assert!(m.risk == Risk::Safe && !m.requires_reboot, "{}", m.id);
    }
}

/// The catalog turns protections on, never off.
#[test]
fn no_tweak_switches_a_protection_off() {
    const FORBIDDEN: [&str; 9] = [
        "disableantispyware",
        "disablerealtimemonitoring",
        "enablelua",
        "consentpromptbehavioradmin",
        "featuresettingsoverride",
        "hypervisorenforcedcodeintegrity",
        "enablevirtualizationbasedsecurity",
        "disablenxshowui",
        "moveimages",
    ];
    for definition in load_embedded().unwrap() {
        let options = definition.choices.iter().flat_map(|c| &c.options).flat_map(|o| &o.values);
        for spec in definition.values.iter().chain(options) {
            let (name, key) = (spec.reference.name.to_lowercase(), spec.reference.sub_key.to_lowercase());
            assert!(!FORBIDDEN.iter().any(|f| name == *f || key.contains(f)), "{}", spec.reference);
            if ["enablesmartscreen", "puaprotection", "runasppl"].contains(&name.as_str()) {
                assert_ne!(spec.value, Value::Dword(0), "{}", spec.reference);
            }
        }
    }
}

#[test]
fn what_a_tweak_says_about_itself_does_not_contradict_itself() {
    for m in all() {
        assert!(m.scope != TweakScope::Machine || m.requires_elevation, "{} is machine-wide", m.id);
        // What is gone after a restart cannot need one to take effect.
        assert!(m.lifetime != TweakLifetime::SessionOnly || !m.requires_reboot, "{}", m.id);
        // Whether it went wrong shows only when the PC is back, so the rating is the warning.
        assert!(!m.requires_reboot || m.risk >= Risk::Moderate, "{} needs a restart", m.id);
        for other in &m.conflicts_with {
            assert!(offered(other).is_some(), "{} conflicts with {other}, which does not exist", m.id);
        }
    }
}

#[test]
fn a_registry_entry_writes_something_and_a_user_one_only_for_the_user() {
    for tweak in REGISTRY.iter() {
        let id = &tweak.metadata().id;
        assert!(!tweak.all_reachable_values().is_empty(), "{id} changes nothing");
        for spec in tweak.all_reachable_values() {
            assert!(Hive::parse(&spec.reference.hive).is_ok() && !spec.reference.sub_key.trim().is_empty(), "{id}");
            let user = tweak.metadata().scope == TweakScope::User;
            assert!(!user || spec.reference.hive.eq_ignore_ascii_case("HKCU"), "{id} is for the user");
        }
    }
}

#[test]
fn every_choice_is_one_and_says_what_each_option_costs() {
    for m in all() {
        for choice in &m.choices {
            let place = format!("{}/{}", m.id, choice.id);
            assert!(choice.options.len() >= 2, "{place} is no choice");
            assert!(choice.find(&choice.default_option).is_some(), "{place}: the default does not exist");
            assert!(choice.options.iter().filter(|o| o.recommended).count() <= 1, "{place} recommends two");
            for (i, option) in choice.options.iter().enumerate() {
                let twice = choice.options[..i].iter().any(|o| o.id.eq_ignore_ascii_case(&option.id));
                assert!(!twice && !option.title.trim().is_empty(), "{place}/{}", option.id);
                assert!(option.description.len() >= 40, "{place}/{} needs a real description", option.id);
            }
        }
    }
}

#[test]
fn every_option_writes_the_values_it_declares() {
    for (tweak, definition) in REGISTRY.iter().zip(load_embedded().unwrap()) {
        for choice in &definition.choices {
            for option in &choice.options {
                let picked = Options::from_iter([(choice.id.clone(), option.id.clone())]);
                let written = tweak.values_for(&picked).unwrap();
                for value in &option.values {
                    assert!(written.contains(&value), "{}/{}/{}", definition.id, choice.id, option.id);
                }
            }
        }
    }
}

#[test]
fn a_retired_tweak_is_not_offered_and_can_still_be_found_and_undone() {
    let registry = create_registry().unwrap();
    assert_eq!((registry.all().len(), registry.retired().len()), (ALL.len(), RETIRED_IDS.len()));
    for id in RETIRED_IDS {
        assert!(offered(id).is_none(), "{id}");
        // The definition is what undoes it. Deleting it strands every PC that applied it.
        assert!(registry.find(id).is_some_and(|t| t.metadata().retired), "{id} has no definition any more");
    }
    let driver = format!("nvidia:{}:1057EB71", id::new_id());
    assert_eq!(registry.find(&driver).unwrap().metadata().id, driver);
}

#[test]
fn service_and_adapter_tweaks_are_what_their_files_say() {
    let everything = everything().unwrap();
    let find = |id: &str| everything.iter().map(|t| t.metadata()).find(|m| m.id == id).unwrap();
    for definition in load_services().unwrap() {
        let m = find(&definition.id);
        assert!(m.id.starts_with("services.") && m.tags.iter().any(|t| t == "service"), "{}", m.id);
        assert!(m.scope == TweakScope::Machine && m.requires_elevation && m.risk >= Risk::Moderate, "{}", m.id);
        assert_eq!(m.choices[0].default_option, "manual");
    }
    for definition in load_adapters().unwrap() {
        assert!(!definition.keywords.is_empty() && find(&definition.id).requires_reboot, "{}", definition.id);
        // The key is made from the id, so a rename would lose the translation without a word.
        let key = format!("notapplicable.{}", definition.id);
        assert!(localization::keys(Language::English).any(|k| k == key), "en.json has no {key}");
    }
}

#[test]
fn the_german_text_belongs_to_tweaks_choices_and_options_that_exist() {
    let everything = everything().unwrap();
    for (id, translation) in catalog_translations::all(Language::German) {
        let m = everything.iter().map(|t| t.metadata()).find(|m| m.id == *id);
        let m = m.unwrap_or_else(|| panic!("de.json translates {id}, which does not exist"));
        for (choice_id, choice) in &translation.choices {
            let real = m.choices.iter().find(|c| c.id == *choice_id);
            let real = real.unwrap_or_else(|| panic!("de.json: {id} has no choice {choice_id}"));
            for option in choice.options.keys() {
                assert!(real.options.iter().any(|o| o.id == *option), "de.json: {id}/{choice_id} has no {option}");
            }
        }
    }
}

/// German players say FPS and Frametime.
#[test]
fn german_keeps_the_borrowed_terms() {
    let text = include_str!("../catalog/de.json").to_lowercase();
    for translated in ["Bilder pro Sekunde", "Bildrate", "Bildzeit"] {
        assert!(!text.contains(&translated.to_lowercase()), "de.json says {translated}");
    }
}

fn targets(results: Vec<CheckResult>) -> Vec<&'static str> {
    let actions = results.into_iter().filter_map(|r| r.action);
    actions.filter(|a| a.kind == CheckActionKind::ShowTweak).map(|a| a.target).collect()
}

#[test]
fn every_tweak_another_page_offers_is_in_the_catalog() {
    let today = DateOnly::new(2026, 12, 16);
    let sharing = PrivacyFacts {
        advertising_id_on: Some(true),
        activity_history_on: Some(true),
        diagnostic_level: Some(3),
        tailored_experiences_on: Some(true),
        suggestions_on: Some(true),
        online_speech_on: Some(true),
        typing_data_on: Some(true),
        website_language_on: Some(true),
        feedback_requests_on: Some(true),
        ..Default::default()
    };
    let privacy =
        targets(privacy_checks::evaluate(&SystemFacts { privacy: Some(sharing), ..Default::default() }, today));
    assert_eq!(privacy.len(), 9);

    let router = "192.168.2.1".to_string();
    let answers = |provider: &str, address: &str, median_ms| DnsTiming {
        provider: provider.into(),
        address: address.into(),
        is_current: provider == "current",
        median_ms: Some(median_ms),
        answered: 20,
        asked: 20,
    };
    let broken = NetworkFacts {
        connection: Some(NetworkConnection {
            name: "Ethernet".into(),
            description: "Realtek".into(),
            kind: LinkKind::Wired,
            link_mbps: 1000,
            mtu: 1500,
            gateway: Some(router.clone()),
            dns_servers: vec![router.clone()],
            power_saving_on: Some(true),
            ..Default::default()
        }),
        tcp: Some(TcpStackFacts {
            auto_tuning: Some("disabled".into()),
            congestion_provider: Some("ctcp".into()),
            rss: Some(false),
            legacy_values: vec!["DefaultTTL".into()],
        }),
        dns: Some(vec![
            answers("current", &router, 80.0),
            answers("cloudflare", "1.1.1.1", 11.0),
            answers("google", "8.8.8.8", 30.0),
            answers("quad9", "9.9.9.9", 30.0),
        ]),
        ..Default::default()
    };
    let network =
        targets(network_checks::evaluate(&SystemFacts { network: Some(broken), ..Default::default() }, today));
    assert_eq!(network.len(), 6);

    let elsewhere = [
        "shell.game-mode",
        "gamedvr.user-capture-off",
        "graphics.hags",
        "security.lsa-protection",
        "security.remote-desktop-off",
    ];
    let dns = DNS_TWEAKS.iter().map(|(_, tweak)| *tweak);
    for id in privacy.into_iter().chain(network).chain(elsewhere).chain(dns) {
        assert!(offered(id).is_some(), "{id}");
    }
}

#[test]
fn the_network_fixes_put_back_what_windows_ships_with() {
    let fixes = ["tcp-autotuning-normal", "rss-on", "congestion-cubic", "legacy-tcp-cleanup"];
    let fixes = fixes.map(|f| format!("network.{f}"));
    let dns = DNS_TWEAKS.map(|(_, tweak)| tweak.to_string());
    for m in fixes.iter().chain(&dns).map(|id| offered(id).unwrap()) {
        assert_eq!(m.risk, if m.requires_reboot { Risk::Moderate } else { Risk::Safe }, "{}", m.id);
        assert!(m.requires_elevation && m.scope == TweakScope::Machine, "{}", m.id);
    }
}

/// The tag is what puts a tweak on the Updates page.
#[test]
fn everything_about_windows_update_is_on_its_page() {
    let mut tagged = all().filter(|m| m.id.starts_with("update.") || m.id == "stability.driver-search-off").peekable();
    assert!(tagged.peek().is_some());
    for m in tagged {
        assert!(m.tags.iter().any(|t| t == "windows-update"), "{}", m.id);
    }
}

/// Apply both, undo one, and the other is undone with it while its row still says it is on.
#[test]
fn no_two_update_tweaks_write_the_same_registry_value() {
    let mut owners = HashMap::new();
    for tweak in REGISTRY.iter().filter(|t| t.metadata().tags.iter().any(|t| t == "windows-update")) {
        for spec in tweak.all_reachable_values() {
            let id = &tweak.metadata().id;
            let first = *owners.entry(spec.reference.to_string().to_lowercase()).or_insert(id);
            assert_eq!(first, id, "both write {}", spec.reference);
        }
    }
}
