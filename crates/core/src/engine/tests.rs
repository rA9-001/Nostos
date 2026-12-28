//! The engine's ordering guarantees, tested on a tweak that lives in memory: capture before
//! change, roll back on failure, revert to what was captured.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::journal::{Journal, JsonlJournal};
use crate::log::Log;
use crate::safety::{PrivilegeCheck, SafetyClearance, SafetyGate};
use crate::test::TempDir;
use crate::tweak::{Evidence, Options, Risk, Tweak, TweakContext, TweakLifetime, TweakScope, TweakSnapshot, option};
use crate::{Cancel, Error, Result, categories};

struct FakeTweak {
    metadata: TweakMetadata,
    /// Stands in for the registry value, power scheme or process property.
    value: Mutex<String>,
    fail_apply: bool,
    fail_revert: bool,
    fail_read: bool,
    read_takes: Duration,
    verifies: bool,
    applicability: Applicability,
    applied: AtomicUsize,
    reverted: AtomicUsize,
}

fn meta(id: &str) -> TweakMetadata {
    TweakMetadata {
        id: id.into(),
        title: id.into(),
        category: categories::PERFORMANCE,
        evidence: Evidence::Measured,
        requires_elevation: false,
        ..Default::default()
    }
}

impl FakeTweak {
    fn new(id: &str) -> Self {
        Self::with(meta(id))
    }

    fn with(metadata: TweakMetadata) -> Self {
        Self {
            metadata,
            value: Mutex::new("original".into()),
            fail_apply: false,
            fail_revert: false,
            fail_read: false,
            read_takes: Duration::ZERO,
            verifies: true,
            applicability: Applicability::APPLICABLE,
            applied: AtomicUsize::new(0),
            reverted: AtomicUsize::new(0),
        }
    }

    fn value(&self) -> String {
        self.value.lock().unwrap().clone()
    }

    fn set(&self, value: &str) {
        *self.value.lock().unwrap() = value.into();
    }

    fn is_as_wanted(&self, context: &TweakContext) -> bool {
        self.value() == wanted(context)
    }
}

/// What applying sets: the "level" option, or a default.
fn wanted(context: &TweakContext) -> &str {
    option(&context.options, "level").unwrap_or("tweaked")
}

impl Tweak for FakeTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        std::thread::sleep(self.read_takes);
        if self.fail_read {
            return Err(Error::access("no entry"));
        }
        Ok(TweakState::new(self.is_as_wanted(context), format!("value = {}", self.value())))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        Ok(TweakSnapshot::create(&self.metadata.id, json!({ "prior": self.value() })))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        self.applied.fetch_add(1, Ordering::Relaxed);
        if self.fail_apply {
            // Change first, then fail: half-applied is what the rollback exists for.
            self.set("half-applied");
            return Err(Error::other("apply blew up"));
        }
        self.set(wanted(context));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, _: &TweakContext) -> Result<()> {
        self.reverted.fetch_add(1, Ordering::Relaxed);
        if self.fail_revert {
            return Err(Error::other("revert blew up"));
        }
        self.set(snapshot.data["prior"].as_str().unwrap());
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.verifies && self.is_as_wanted(context))
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        Ok(self.applicability.clone())
    }
}

/// An engine over a journal in a folder of its own.
struct Bench {
    dir: TempDir,
    context: TweakContext,
    cancel: Cancel,
}

impl Bench {
    fn new() -> Self {
        Self { dir: TempDir::new(), context: TweakContext::default(), cancel: Cancel::new() }
    }

    fn journal_path(&self) -> PathBuf {
        self.dir.path().join("journal.jsonl")
    }

    fn journal(&self) -> Arc<JsonlJournal> {
        Arc::new(JsonlJournal::new(self.journal_path(), Log::default()))
    }

    fn engine(&self, tweaks: &[&Arc<FakeTweak>]) -> TweakEngine {
        let tweaks = tweaks.iter().map(|t| Arc::clone(t) as Arc<dyn Tweak>).collect();
        self.engine_over(TweakRegistry::new(tweaks).unwrap())
    }

    fn engine_over(&self, registry: TweakRegistry) -> TweakEngine {
        TweakEngine::new(registry, self.journal())
    }

    fn apply(&self, engine: &TweakEngine, id: &str) -> TweakOperationResult {
        engine.apply(id, &self.context, "test", &self.cancel).unwrap()
    }

    fn apply_many(&self, engine: &TweakEngine, ids: &[&str]) -> (Vec<TweakOperationResult>, Vec<BatchProgress>) {
        let selections: Vec<_> = ids.iter().map(|id| TweakSelection::new(*id)).collect();
        let reports = RefCell::new(Vec::new());
        let report = |p| reports.borrow_mut().push(p);
        let results = engine.apply_many(&selections, &self.context, "test", Some(&report), &self.cancel).unwrap();
        (results, reports.into_inner())
    }

    fn revert(&self, engine: &TweakEngine, id: &str) -> TweakOperationResult {
        engine.revert(id, &self.context, "test").unwrap()
    }

    fn is_outstanding(&self, id: &str) -> bool {
        self.journal().get_outstanding().unwrap().contains(id)
    }
}

fn outcomes(results: &[TweakOperationResult]) -> Vec<(&str, Outcome)> {
    results.iter().map(|r| (r.tweak_id.as_str(), r.outcome)).collect()
}

#[test]
fn apply_journals_the_prior_value_and_revert_restores_exactly_it() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("test.tweak"));
    // Not Windows' default: the case that breaks programs which "restore defaults".
    tweak.set("oem-custom-value");
    let engine = bench.engine(&[&tweak]);

    let applied = bench.apply(&engine, "test.tweak");
    assert_eq!((applied.outcome, applied.message.as_str()), (Outcome::Applied, "value = tweaked"));
    assert_eq!(tweak.value(), "tweaked");
    let outstanding = bench.journal().get_outstanding().unwrap();
    assert_eq!(outstanding.get("TEST.tweak").unwrap().data["prior"], "oem-custom-value");

    let reverted = bench.revert(&engine, "test.tweak");
    assert_eq!(reverted.outcome, Outcome::Reverted);
    assert!(reverted.message.starts_with("restored value captured 20") && reverted.message.ends_with('Z'));
    assert_eq!(tweak.value(), "oem-custom-value");
    assert_eq!(bench.revert(&engine, "test.tweak").outcome, Outcome::NothingToRevert);
}

#[test]
fn a_failed_apply_is_rolled_back() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak { fail_apply: true, ..FakeTweak::new("test.tweak") });
    let result = bench.apply(&bench.engine(&[&tweak]), "test.tweak");

    assert_eq!(result.outcome, Outcome::RolledBack);
    assert!(!result.is_success() && !result.changed_something());
    assert_eq!((tweak.value().as_str(), tweak.reverted.load(Ordering::Relaxed)), ("original", 1));
    assert!(!bench.is_outstanding("test.tweak"));
}

#[test]
fn a_failed_rollback_is_reported_honestly_and_keeps_the_prior_value() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak { fail_apply: true, fail_revert: true, ..FakeTweak::new("test.tweak") });
    let result = bench.apply(&bench.engine(&[&tweak]), "test.tweak");

    assert_eq!(result.outcome, Outcome::Failed);
    assert!(result.message.contains("rollback failed: revert blew up"));
    assert!(bench.is_outstanding("test.tweak"));
}

#[test]
fn applying_twice_still_reverts_to_the_original_value() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("test.tweak"));
    let engine = bench.engine(&[&tweak]);
    bench.apply(&engine, "test.tweak");
    tweak.set("drifted");
    bench.apply(&engine, "test.tweak");
    bench.revert(&engine, "test.tweak");
    assert_eq!(tweak.value(), "original");
}

#[test]
fn what_is_already_applied_is_left_alone_unless_forced() {
    let mut bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("test.tweak"));
    tweak.set("tweaked");
    let engine = bench.engine(&[&tweak]);
    assert_eq!(bench.apply(&engine, "test.tweak").outcome, Outcome::AlreadyApplied);
    assert_eq!(tweak.applied.load(Ordering::Relaxed), 0);

    bench.context.options.insert("force".into(), "true".into());
    assert_eq!(bench.apply(&engine, "test.tweak").outcome, Outcome::Applied);
}

#[test]
fn a_dry_run_changes_nothing_and_writes_nothing() {
    let mut bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("test.tweak"));
    let engine = bench.engine(&[&tweak]);
    bench.context.dry_run = true;
    let result = bench.apply(&engine, "test.tweak");
    assert_eq!((result.outcome, result.message.as_str()), (Outcome::Skipped, "dry run: would change value = original"));
    assert_eq!(tweak.value(), "original");
    assert!(!bench.journal_path().exists());

    bench.context.dry_run = false;
    bench.apply(&engine, "test.tweak");
    bench.context.dry_run = true;
    assert_eq!(bench.revert(&engine, "test.tweak").outcome, Outcome::Skipped);
    assert_eq!(tweak.value(), "tweaked");
}

#[test]
fn an_unverified_change_stays_revertible() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak { verifies: false, ..FakeTweak::new("test.tweak") });
    assert_eq!(bench.apply(&bench.engine(&[&tweak]), "test.tweak").outcome, Outcome::Unverified);
    assert!(bench.is_outstanding("test.tweak"));
}

#[test]
fn what_cannot_be_done_here_is_skipped_with_the_reason() {
    struct NotElevated;
    impl PrivilegeCheck for NotElevated {
        fn is_elevated(&self) -> bool {
            false
        }
    }
    let bench = Bench::new();
    let plain = Arc::new(FakeTweak::new("plain"));
    let elevated = Arc::new(FakeTweak::with(TweakMetadata { requires_elevation: true, ..meta("elevated") }));
    let process = Arc::new(FakeTweak::with(TweakMetadata { scope: TweakScope::Process, ..meta("process") }));
    let elsewhere =
        Arc::new(FakeTweak { applicability: Applicability::no("needs Windows 11"), ..FakeTweak::new("elsewhere") });
    let engine = bench.engine(&[&plain, &elevated, &process, &elsewhere]).with_privileges(NotElevated);

    let (results, _) = bench.apply_many(&engine, &["plain", "elevated", "process", "elsewhere", "unknown"]);
    assert_eq!(
        outcomes(&results),
        [
            ("unknown", Outcome::Failed),
            ("plain", Outcome::Applied),
            ("elevated", Outcome::Skipped),
            ("process", Outcome::Skipped),
            ("elsewhere", Outcome::Skipped),
        ]
    );
    assert_eq!(results[4].message, "needs Windows 11");
    assert_eq!(elevated.applied.load(Ordering::Relaxed), 0);
}

#[test]
fn a_batch_says_where_it_has_got_to_and_stops_on_what_failed() {
    let bench = Bench::new();
    let first = Arc::new(FakeTweak::new("first"));
    let second = Arc::new(FakeTweak { fail_apply: true, ..FakeTweak::new("second") });
    let (_, reports) = bench.apply_many(&bench.engine(&[&first, &second]), &["first", "second"]);

    let seen: Vec<_> = reports.iter().map(|r| (r.index, r.total, r.tweak_id.as_str(), r.outcome)).collect();
    assert_eq!(
        seen,
        [
            (1, 2, "first", None),
            (1, 2, "first", Some(Outcome::Applied)),
            (2, 2, "second", None),
            (2, 2, "second", Some(Outcome::RolledBack)),
        ]
    );
}

#[test]
fn a_batch_refused_as_a_whole_touches_and_reports_nothing() {
    struct Refuse;
    impl SafetyGate for Refuse {
        fn before_batch(&self, batch: &[&TweakMetadata], _: &Cancel) -> Result<SafetyClearance> {
            Ok(SafetyClearance::refuse(format!("not these {}", batch.len())))
        }
    }
    let bench = Bench::new();
    let conflicts_with = vec!["SECOND".into()];
    let first = Arc::new(FakeTweak::with(TweakMetadata { conflicts_with, ..meta("first") }));
    let (second, third) = (Arc::new(FakeTweak::new("second")), Arc::new(FakeTweak::new("third")));
    let engine = bench.engine(&[&first, &second, &third]).with_gate(Refuse);

    for (ids, why) in [
        (["first", "second"], "'first' conflicts with 'SECOND'; the batch was not applied"),
        (["second", "third"], "not these 2"),
    ] {
        let (results, reports) = bench.apply_many(&engine, &ids);
        assert_eq!(outcomes(&results), ids.map(|id| (id, Outcome::Skipped)));
        assert!(results.iter().all(|r| r.message == why));
        assert!(reports.is_empty());
    }
    assert!([first, second, third].iter().all(|t| t.value() == "original"));
}

#[test]
fn revert_all_undoes_everything_newest_first() {
    let bench = Bench::new();
    let tweaks = ["a", "b", "c", "d"].map(|id| Arc::new(FakeTweak::new(id)));
    let engine = bench.engine(&tweaks.each_ref());
    bench.apply_many(&engine, &["a", "b", "c"]);
    // Taking one out and adding another must not put the new one in the old one's place.
    bench.revert(&engine, "a");
    bench.apply(&engine, "d");

    let results = engine.revert_all(&bench.context, "test", None, &bench.cancel).unwrap();
    assert_eq!(outcomes(&results), ["d", "c", "b"].map(|id| (id, Outcome::Reverted)));
    assert!(tweaks.iter().all(|t| t.value() == "original"));
}

#[test]
fn revert_all_can_leave_some_changes_to_another_process() {
    let bench = Bench::new();
    let (mine, theirs) = (Arc::new(FakeTweak::new("catalog.tweak")), Arc::new(FakeTweak::new("dyn:setting")));
    let engine = bench.engine(&[&mine, &theirs]);
    bench.apply_many(&engine, &["catalog.tweak", "dyn:setting"]);

    let include = |id: &str| !id.starts_with("dyn:");
    let results = engine.revert_all(&bench.context, "test", Some(&include), &bench.cancel).unwrap();
    assert_eq!(outcomes(&results), [("catalog.tweak", Outcome::Reverted)]);
    // Left alone means still outstanding, not forgotten.
    assert_eq!(theirs.value(), "tweaked");
    assert!(bench.is_outstanding("dyn:setting"));
}

#[test]
fn a_tweak_this_build_does_not_know_is_not_forgotten() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("gone.tweak"));
    bench.apply(&bench.engine(&[&tweak]), "gone.tweak");

    let result = bench.revert(&bench.engine(&[]), "gone.tweak");
    assert_eq!(result.outcome, Outcome::Failed);
    assert!(result.message.contains("its prior value is preserved in"));
    assert!(bench.is_outstanding("gone.tweak"));
}

#[test]
fn reconcile_puts_back_only_what_drifted_on_its_own() {
    let bench = Bench::new();
    let drifted = Arc::new(FakeTweak::new("drifted"));
    let steady = Arc::new(FakeTweak::new("steady"));
    // Gone with the process it was about.
    let session = TweakMetadata { lifetime: TweakLifetime::SessionOnly, ..meta("session") };
    // Changed in the NVIDIA Control Panel, by the person who owns the machine.
    let chosen = TweakMetadata { reapplies_on_drift: false, ..meta("chosen") };
    let (session, chosen) = (Arc::new(FakeTweak::with(session)), Arc::new(FakeTweak::with(chosen)));
    let engine = bench.engine(&[&drifted, &steady, &session, &chosen]);
    bench.apply_many(&engine, &["drifted", "steady", "session", "chosen"]);
    for tweak in [&drifted, &session, &chosen] {
        tweak.set("reset");
    }

    let results = engine.reconcile(&bench.context, None, &bench.cancel).unwrap();
    assert_eq!(outcomes(&results), [("drifted", Outcome::Applied)]);
    assert_eq!([&drifted, &session, &chosen].map(|t| t.value()), ["tweaked", "reset", "reset"]);
    assert_eq!(bench.journal().read_last(1).unwrap()[0].origin, "reconcile");
    assert!(engine.reconcile(&bench.context, None, &bench.cancel).unwrap().is_empty());
}

#[test]
fn reconcile_keeps_the_choice_that_was_made() {
    let bench = Bench::new();
    let tweak = Arc::new(FakeTweak::new("choice"));
    let engine = bench.engine(&[&tweak]);
    let apply = |level: &str| {
        let options = Options::from([("level".into(), level.into())]);
        let selection = [TweakSelection::with_options("choice", options)];
        engine.apply_many(&selection, &bench.context, "test", None, &bench.cancel).unwrap()
    };
    apply("low");
    apply("max");
    // Not the default, and not drift either.
    assert!(engine.reconcile(&bench.context, None, &bench.cancel).unwrap().is_empty());
    assert_eq!(tweak.value(), "max");

    tweak.set("reset");
    assert_eq!(engine.reconcile(&bench.context, None, &bench.cancel).unwrap().len(), 1);
    assert_eq!(tweak.value(), "max");
}

#[test]
fn status_lists_the_catalog_in_order_even_when_a_read_fails() {
    let bench = Bench::new();
    let mut tweaks: Vec<_> = (0..40).map(|i| FakeTweak::new(&format!("t{i:02}"))).collect();
    tweaks[7].fail_read = true;
    // Enough for others to be asked to help with the rest.
    tweaks[2].read_takes = Duration::from_millis(20);
    tweaks[8].applicability = Applicability::no("needs Windows 11");
    let tweaks: Vec<_> = tweaks.into_iter().map(Arc::new).collect();
    let engine = bench.engine(&tweaks.iter().collect::<Vec<_>>());
    bench.apply(&engine, "t03");

    let status = engine.get_status(None, &bench.context, &bench.cancel).unwrap();
    assert!(status.iter().zip(0..40).all(|(s, i)| s.metadata.id == format!("t{i:02}")));
    assert_eq!(status.len(), 40);
    assert!(status[3].is_managed_by_us && status[3].state.is_applied && !status[4].is_managed_by_us);
    assert_eq!(status[7].state, TweakState::unknown("read failed: no entry"));
    assert!(status[7].applicability.is_applicable);
    assert_eq!(status[8].state, TweakState::unknown("needs Windows 11"));

    let subset = [engine.registry.get("t05").unwrap()];
    assert_eq!(engine.get_status(Some(&subset), &bench.context, &bench.cancel).unwrap().len(), 1);

    bench.cancel.cancel();
    assert!(engine.get_status(None, &bench.context, &bench.cancel).unwrap_err().is_cancelled());
}

#[test]
fn a_resolved_tweak_is_found_and_reverted_but_never_listed() {
    let bench = Bench::new();
    let (listed, same) = (Arc::new(FakeTweak::new("listed")), Arc::new(FakeTweak::new("listed")));
    let dynamic = Arc::new(FakeTweak::new("dyn:one"));
    let resolved = [Arc::clone(&dynamic), Arc::clone(&same)];
    let registry = TweakRegistry::new(vec![listed.clone()]).unwrap().with_resolver(move |id| {
        resolved.iter().find(|t| t.metadata.id == id).map(|t| Arc::clone(t) as Arc<dyn Tweak>)
    });
    assert_eq!(registry.all().len(), 1);
    assert!(registry.find("dyn:two").is_none());

    let engine = bench.engine_over(registry);
    bench.apply_many(&engine, &["dyn:one", "listed"]);
    // The catalog wins over the resolver.
    assert_eq!([&dynamic, &listed, &same].map(|t| t.value()), ["tweaked", "tweaked", "original"]);
    assert_eq!(engine.revert_all(&bench.context, "test", None, &bench.cancel).unwrap().len(), 2);
    assert_eq!(dynamic.value(), "original");
}

#[test]
fn a_retired_tweak_can_be_undone_but_not_applied() {
    let bench = Bench::new();
    bench.apply(&bench.engine(&[&Arc::new(FakeTweak::new("old.tweak"))]), "old.tweak");

    let old = Arc::new(FakeTweak::with(TweakMetadata { retired: true, ..meta("old.tweak") }));
    old.set("tweaked");
    let registry = TweakRegistry::new(vec![Arc::new(FakeTweak::new("kept.tweak"))]).unwrap();
    let engine = bench.engine_over(registry.with_retired(vec![old.clone()]).unwrap());
    let listed = || engine.get_status(None, &bench.context, &bench.cancel).unwrap();

    // Listed while applied, marked, and never put back after drift.
    assert!(listed().iter().any(|s| s.metadata.id == "old.tweak" && s.metadata.retired && s.is_managed_by_us));
    old.set("reset");
    assert!(engine.reconcile(&bench.context, None, &bench.cancel).unwrap().is_empty());
    let applied = bench.apply(&engine, "old.tweak");
    assert_eq!((applied.outcome, old.value().as_str()), (Outcome::Skipped, "reset"));

    assert_eq!(bench.revert(&engine, "old.tweak").outcome, Outcome::Reverted);
    assert_eq!(old.value(), "original");
    assert_eq!(listed().len(), 1);
}

#[test]
fn a_catalog_with_a_mistake_in_it_is_refused() {
    let list = |metas: &[TweakMetadata]| -> Vec<Arc<dyn Tweak>> {
        metas.iter().map(|m| Arc::new(FakeTweak::with(m.clone())) as Arc<dyn Tweak>).collect()
    };
    let retired = TweakMetadata { retired: true, ..meta("a") };
    assert!(TweakRegistry::new(list(&[meta("a"), meta("A")])).is_err());
    assert!(TweakRegistry::new(list(&[TweakMetadata { category: "shell", ..meta("a") }])).is_err());

    let registry = || TweakRegistry::new(list(&[meta("a")])).unwrap();
    assert!(registry().with_retired(list(&[meta("not.marked")])).is_err());
    assert!(registry().with_retired(list(&[retired])).is_err());
}

#[test]
fn a_query_filters_and_lists_what_a_player_cares_about_first() {
    let tweak = |id: &str, category, risk| {
        Arc::new(FakeTweak::with(TweakMetadata { category, risk, ..meta(id) })) as Arc<dyn Tweak>
    };
    let registry = TweakRegistry::new(vec![
        tweak("a", categories::STARTUP, Risk::Safe),
        tweak("c", categories::PING, Risk::Risky),
        tweak("b", categories::PING, Risk::Safe),
        tweak("d", categories::PERFORMANCE, Risk::Moderate),
    ])
    .unwrap();
    let ids = |category, risk| -> Vec<String> {
        registry.query(category, risk, Evidence::Plausible).iter().map(|t| t.metadata().id.clone()).collect()
    };
    assert_eq!(ids(None, Risk::Experimental), ["d", "b", "c", "a"]);
    assert_eq!(ids(None, Risk::Moderate), ["d", "b", "a"]);
    assert_eq!(ids(Some("Ping"), Risk::Experimental), ["b", "c"]);
}
