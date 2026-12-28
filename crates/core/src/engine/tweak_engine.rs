use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{BatchProgress, Outcome, TweakOperationResult, TweakRegistry, TweakSelection, TweakStatus};
use crate::journal::{Journal, JournalAction, JournalEntry};
use crate::log::Log;
use crate::safety::{AlwaysElevated, PermissiveSafetyGate, PrivilegeCheck, SafetyGate};
use crate::tweak::{
    Applicability, Tweak, TweakContext, TweakLifetime, TweakMetadata, TweakScope, TweakSnapshot, TweakState,
};
use crate::{Cancel, Result, Timestamp, paths};

/// Most threads used to read the catalog at once. Reads mostly wait, for a service or a tool.
const MAX_READERS: usize = 8;

/// How long one thread reads by itself first. The window reads everything again every few seconds,
/// which is usually done by then, and starting threads for it would cost more than the reading.
const ALONE_FOR: Duration = Duration::from_millis(8);

/// Applies and reverts tweaks so that the machine can always be put back.
///
/// Every apply follows the same order, and the order is the safety property: check, capture the
/// prior value, journal the intent, change, verify, journal the result. The journal is written
/// before the change, so a crash at any point still leaves a record of what the value used to be.
pub struct TweakEngine {
    pub registry: TweakRegistry,
    journal: Arc<dyn Journal>,
    privileges: Box<dyn PrivilegeCheck>,
    gate: Box<dyn SafetyGate>,
    log: Log,
}

impl TweakEngine {
    /// An engine that takes itself to be elevated, asks no safety gate and logs nothing.
    pub fn new(registry: TweakRegistry, journal: Arc<dyn Journal>) -> Self {
        Self {
            registry,
            journal,
            privileges: Box::new(AlwaysElevated),
            gate: Box::new(PermissiveSafetyGate),
            log: Log::default(),
        }
    }

    pub fn with_privileges(mut self, privileges: impl PrivilegeCheck + 'static) -> Self {
        self.privileges = Box::new(privileges);
        self
    }

    pub fn with_gate(mut self, gate: impl SafetyGate + 'static) -> Self {
        self.gate = Box::new(gate);
        self
    }

    pub fn with_log(mut self, log: Log) -> Self {
        self.log = log;
        self
    }

    // ------------------------------------------------------------ status

    /// The live state of `subset`, or of the whole catalog plus the retired tweaks that are still
    /// applied here, which is the one place anybody needs to see those.
    pub fn get_status(
        &self,
        subset: Option<&[Arc<dyn Tweak>]>,
        context: &TweakContext,
        cancel: &Cancel,
    ) -> Result<Vec<TweakStatus>> {
        let outstanding = self.journal.get_outstanding()?;
        let listed: Vec<&dyn Tweak> = match subset {
            Some(subset) => subset.iter().map(|t| &**t).collect(),
            None => {
                let retired = self.registry.retired().iter().filter(|t| outstanding.contains(&t.metadata().id));
                self.registry.all().iter().chain(retired).map(|t| &**t).collect()
            }
        };

        let read = |tweak: &dyn Tweak| {
            let (applicability, state) = self.read_state(tweak, context);
            let metadata = tweak.metadata().clone();
            TweakStatus { is_managed_by_us: outstanding.contains(&metadata.id), metadata, state, applicability }
        };

        let started = Instant::now();
        let mut results = Vec::with_capacity(listed.len());
        while started.elapsed() < ALONE_FOR {
            cancel.check()?;
            let Some(tweak) = listed.get(results.len()) else { return Ok(results) };
            results.push(read(*tweak));
        }

        let rest = &listed[results.len()..];
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_READERS).min(rest.len());
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            while !cancel.is_cancelled() {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(tweak) = rest.get(i) else { break };
                done.push((i, read(*tweak)));
            }
            done
        };
        let mut others = std::thread::scope(|scope| {
            let workers: Vec<_> = (1..threads).map(|_| scope.spawn(work)).collect();
            let mut done = work();
            for worker in workers {
                done.extend(worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
            }
            done
        });
        cancel.check()?;
        others.sort_unstable_by_key(|(i, _)| *i);
        results.extend(others.into_iter().map(|(_, status)| status));
        Ok(results)
    }

    /// Reading must never take down a listing: an unreadable value is itself something to show.
    fn read_state(&self, tweak: &dyn Tweak, context: &TweakContext) -> (Applicability, TweakState) {
        let read = || {
            let applicability = tweak.check_applicability(context)?;
            let state = if applicability.is_applicable {
                tweak.read(context)?
            } else {
                TweakState::unknown(applicability.reason.as_deref().unwrap_or("not applicable"))
            };
            Ok((applicability, state))
        };
        read().unwrap_or_else(|e: crate::Error| {
            self.log.warn(format!("{}: read failed: {e}", tweak.metadata().id));
            (Applicability::APPLICABLE, TweakState::unknown(format!("read failed: {e}")))
        })
    }

    // ------------------------------------------------------------- apply

    pub fn apply(
        &self,
        tweak_id: &str,
        context: &TweakContext,
        origin: &str,
        cancel: &Cancel,
    ) -> Result<TweakOperationResult> {
        let selection = TweakSelection::with_options(tweak_id, context.options.clone());
        Ok(self.apply_many(&[selection], context, origin, None, cancel)?.swap_remove(0))
    }

    /// Applies a batch. The options come from each selection and replace the context's.
    ///
    /// `on_progress` is called as each tweak starts and again as it finishes.
    pub fn apply_many(
        &self,
        selections: &[TweakSelection],
        context: &TweakContext,
        origin: &str,
        on_progress: Option<&dyn Fn(BatchProgress)>,
        cancel: &Cancel,
    ) -> Result<Vec<TweakOperationResult>> {
        let mut results = Vec::with_capacity(selections.len());
        let mut resolved = Vec::with_capacity(selections.len());
        for selection in selections {
            let id = &selection.tweak_id;
            match self.registry.find(id) {
                None => results.push(TweakOperationResult::new(id, Outcome::Failed, "unknown tweak id")),
                Some(tweak) if tweak.metadata().retired => results.push(TweakOperationResult::new(
                    id,
                    Outcome::Skipped,
                    "no longer offered; it can only be undone",
                )),
                Some(tweak) => resolved.push((tweak, context.with(selection.options.clone()))),
            }
        }
        if resolved.is_empty() {
            return Ok(results);
        }

        let batch: Vec<&TweakMetadata> = resolved.iter().map(|(t, _)| t.metadata()).collect();
        let refusal = match find_conflict(&batch) {
            Some(conflict) => Some(conflict),
            None => {
                let clearance = self.gate.before_batch(&batch, cancel)?;
                (!clearance.allowed).then(|| clearance.reason.unwrap_or_else(|| "refused by safety gate".into()))
            }
        };
        if let Some(refusal) = refusal {
            results.extend(batch.iter().map(|m| TweakOperationResult::new(&m.id, Outcome::Skipped, &refusal)));
            return Ok(results);
        }

        let report = |index: usize, tweak_id: &str, outcome: Option<Outcome>| {
            if let Some(on_progress) = on_progress {
                on_progress(BatchProgress { index, total: resolved.len(), tweak_id: tweak_id.into(), outcome });
            }
        };
        for (i, (tweak, context)) in resolved.iter().enumerate() {
            cancel.check()?;
            let id = &tweak.metadata().id;
            report(i + 1, id, None);
            let result = self.apply_one(&**tweak, context, origin)?;
            report(i + 1, id, Some(result.outcome));
            results.push(result);
        }
        Ok(results)
    }

    /// `Err` only when the journal could not be written; what happens to the tweak is an outcome.
    fn apply_one(&self, tweak: &dyn Tweak, context: &TweakContext, origin: &str) -> Result<TweakOperationResult> {
        let meta = tweak.metadata();
        let id = meta.id.as_str();
        let result = |outcome, message: String| TweakOperationResult::new(id, outcome, message);

        if meta.requires_elevation && !self.privileges.is_elevated() {
            let message = "needs administrator rights: start Nostos as administrator or install its service";
            return Ok(result(Outcome::Skipped, message.into()));
        }
        if meta.scope == TweakScope::Process && context.target_process_id.is_none() {
            let message = "this tweak is for one running program, and none was named";
            return Ok(result(Outcome::Skipped, message.into()));
        }

        let snapshot = match self.prepare(tweak, context) {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(done)) => return Ok(done),
            Err(e) => {
                self.log.error(format!("{id}: pre-apply check failed"), Some(&e));
                return Ok(result(Outcome::Failed, e.to_string()).because(e));
            }
        };

        let entry = |action| JournalEntry::create(id, action, context, origin);
        // Durable before destructive. Everything after this point is recoverable.
        self.journal.append(&JournalEntry { snapshot: Some(snapshot.clone()), ..entry(JournalAction::ApplyIntent) })?;

        if let Err(e) = tweak.apply(context) {
            self.log.error(format!("{id}: apply failed, rolling back"), Some(&e));
            self.journal.append(&JournalEntry { error: Some(e.to_string()), ..entry(JournalAction::ApplyFailed) })?;
            return match tweak.revert(&snapshot, context) {
                Ok(()) => {
                    self.journal.append(&JournalEntry {
                        detail: Some("automatic rollback after failed apply".into()),
                        ..entry(JournalAction::RevertCommitted)
                    })?;
                    Ok(result(Outcome::RolledBack, format!("apply failed and was rolled back: {e}")).because(e))
                }
                Err(rollback) => {
                    // The worst case. Say so plainly rather than pretending the machine is clean.
                    self.log.error(format!("{id}: ROLLBACK FAILED"), Some(&rollback));
                    self.journal.append(&JournalEntry {
                        error: Some(rollback.to_string()),
                        ..entry(JournalAction::RevertFailed)
                    })?;
                    let message = format!(
                        "apply failed AND rollback failed: {rollback}. The prior value is recorded in {}.",
                        paths::journal_path().display()
                    );
                    Ok(result(Outcome::Failed, message).because(rollback))
                }
            };
        }

        let verified = tweak.verify(context).inspect_err(|e| self.log.warn(format!("{id}: verify threw: {e}"))).ok();
        let now = read_back(tweak, context);
        self.journal.append(&JournalEntry {
            verified,
            detail: Some(now.clone()),
            ..entry(JournalAction::ApplyCommitted)
        })?;

        Ok(match verified {
            Some(false) => result(Outcome::Unverified, "applied, but the value did not read back as expected".into()),
            _ => result(Outcome::Applied, now),
        }
        .reboot(meta.requires_reboot))
    }

    /// Everything before the first change: the snapshot, or the reason nothing will be changed.
    fn prepare(
        &self,
        tweak: &dyn Tweak,
        context: &TweakContext,
    ) -> Result<std::result::Result<TweakSnapshot, TweakOperationResult>> {
        let meta = tweak.metadata();
        let applicability = tweak.check_applicability(context)?;
        if !applicability.is_applicable {
            let reason = applicability.reason.unwrap_or_else(|| "not applicable to this machine".into());
            return Ok(Err(TweakOperationResult::new(&meta.id, Outcome::Skipped, reason)));
        }

        let state = tweak.read(context)?;
        if state.is_applied && !context.get_bool("force", false) {
            return Ok(Err(TweakOperationResult::new(&meta.id, Outcome::AlreadyApplied, state.description)));
        }

        let snapshot = tweak.capture(context)?;
        if context.dry_run {
            let message = format!("dry run: would change {}", state.description);
            let result = TweakOperationResult::new(&meta.id, Outcome::Skipped, message);
            return Ok(Err(result.reboot(meta.requires_reboot)));
        }
        Ok(Ok(snapshot))
    }

    // ------------------------------------------------------------ revert

    pub fn revert(&self, tweak_id: &str, context: &TweakContext, origin: &str) -> Result<TweakOperationResult> {
        match self.journal.get_outstanding()?.get(tweak_id) {
            Some(snapshot) => self.revert_one(tweak_id, snapshot, context, origin),
            None => {
                let message = "no un-reverted change recorded for this tweak";
                Ok(TweakOperationResult::new(tweak_id, Outcome::NothingToRevert, message))
            }
        }
    }

    /// Undoes everything this program has done, newest first: later tweaks may depend on state
    /// established by earlier ones.
    ///
    /// `include` narrows it, for a host that must leave some changes to another process: the
    /// service leaves the user's own settings and the NVIDIA driver's to the app, which makes them.
    pub fn revert_all(
        &self,
        context: &TweakContext,
        origin: &str,
        include: Option<&dyn Fn(&str) -> bool>,
        cancel: &Cancel,
    ) -> Result<Vec<TweakOperationResult>> {
        let mut results = Vec::new();
        for (id, snapshot) in self.journal.get_outstanding()?.iter().rev() {
            if include.is_none_or(|include| include(id)) {
                cancel.check()?;
                results.push(self.revert_one(id, snapshot, context, origin)?);
            }
        }
        Ok(results)
    }

    fn revert_one(
        &self,
        id: &str,
        snapshot: &TweakSnapshot,
        context: &TweakContext,
        origin: &str,
    ) -> Result<TweakOperationResult> {
        let result = |outcome, message: String| TweakOperationResult::new(id, outcome, message);
        let Some(tweak) = self.registry.find(id) else {
            // The journal outlives the catalog.
            let journal = paths::journal_path();
            let message =
                format!("tweak no longer exists in this build; its prior value is preserved in {}", journal.display());
            return Ok(result(Outcome::Failed, message));
        };
        let captured = sortable(snapshot.captured_utc);
        if context.dry_run {
            return Ok(result(Outcome::Skipped, format!("dry run: would restore the value captured {captured}")));
        }
        let meta = tweak.metadata();
        if meta.requires_elevation && !self.privileges.is_elevated() {
            return Ok(result(Outcome::Skipped, "requires elevation".into()));
        }

        let entry = |action| JournalEntry::create(id, action, context, origin);
        match tweak.revert(snapshot, context) {
            Ok(()) => {
                let detail = Some(read_back(&*tweak, context));
                self.journal.append(&JournalEntry { detail, ..entry(JournalAction::RevertCommitted) })?;
                Ok(result(Outcome::Reverted, format!("restored value captured {captured}"))
                    .reboot(meta.requires_reboot))
            }
            Err(e) => {
                self.log.error(format!("{id}: revert failed"), Some(&e));
                self.journal
                    .append(&JournalEntry { error: Some(e.to_string()), ..entry(JournalAction::RevertFailed) })?;
                Ok(result(Outcome::Failed, e.to_string()).because(e))
            }
        }
    }

    // --------------------------------------------------------- reconcile

    /// Re-applies tweaks the journal says should be on but the machine says are off. Windows
    /// Update resets several of these values, and the user would blame the game.
    ///
    /// Each with the options it was last applied with: with the defaults, a choice the user made
    /// would look like drift, and be undone. `include` is that of `revert_all`.
    pub fn reconcile(
        &self,
        context: &TweakContext,
        include: Option<&dyn Fn(&str) -> bool>,
        cancel: &Cancel,
    ) -> Result<Vec<TweakOperationResult>> {
        let mut drifted = Vec::new();
        let outstanding = self.journal.get_outstanding()?;
        let history = if outstanding.is_empty() { Vec::new() } else { self.journal.read_all()? };
        for (id, _) in outstanding.iter().filter(|(id, _)| include.is_none_or(|include| include(id))) {
            let Some(tweak) = self.registry.find(id) else { continue };
            let meta = tweak.metadata();
            if meta.retired || meta.lifetime != TweakLifetime::Persistent || !meta.reapplies_on_drift {
                continue;
            }
            let applied =
                |e: &&JournalEntry| e.action == JournalAction::ApplyCommitted && e.tweak_id.eq_ignore_ascii_case(id);
            let options = history.iter().rfind(applied).map_or(&context.options, |e| &e.options);
            match tweak.read(&context.with(options.clone())) {
                Ok(state) if state.is_applied => {}
                Ok(_) => {
                    self.log.warn(format!("{id}: drifted back to an unmanaged value, re-applying"));
                    drifted.push(TweakSelection::with_options(id, options.clone()));
                }
                Err(e) => self.log.warn(format!("{id}: drift check failed: {e}")),
            }
        }
        if drifted.is_empty() { Ok(Vec::new()) } else { self.apply_many(&drifted, context, "reconcile", None, cancel) }
    }
}

fn find_conflict(batch: &[&TweakMetadata]) -> Option<String> {
    batch.iter().find_map(|meta| {
        let other = meta.conflicts_with.iter().find(|c| batch.iter().any(|m| m.id.eq_ignore_ascii_case(c)))?;
        Some(format!("'{}' conflicts with '{other}'; the batch was not applied", meta.id))
    })
}

fn read_back(tweak: &dyn Tweak, context: &TweakContext) -> String {
    tweak.read(context).map_or_else(|e| format!("(read-back failed: {e})"), |state| state.description)
}

/// "2026-12-17 22:34:36Z".
fn sortable(when: Timestamp) -> String {
    let c = when.utc();
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}Z", c.year, c.month, c.day, c.hour, c.minute, c.second)
}
