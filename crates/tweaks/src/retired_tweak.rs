use nostos_core::tweak::{Applicability, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Error, Result};

/// A tweak taken out of the catalog, kept so a PC that still has it applied can undo it.
///
/// It reads and reverts from the same definition as ever, so the undo is the one that was promised
/// when it was applied. The engine refuses to apply it, and so does this.
pub struct RetiredTweak<T> {
    inner: T,
    metadata: TweakMetadata,
}

impl<T: Tweak> RetiredTweak<T> {
    pub fn new(inner: T) -> Self {
        let metadata = TweakMetadata { retired: true, reapplies_on_drift: false, ..inner.metadata().clone() };
        Self { inner, metadata }
    }
}

/// The answer to capturing for, or applying, a tweak that is only here to be undone.
pub(crate) fn no_longer_offered<T>(id: &str) -> Result<T> {
    Err(Error::other(format!("{id} is no longer offered; it can only be undone.")))
}

impl<T: Tweak> Tweak for RetiredTweak<T> {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        self.inner.read(context)
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        no_longer_offered(&self.metadata.id)
    }

    fn apply(&self, _: &TweakContext) -> Result<()> {
        no_longer_offered(&self.metadata.id)
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        self.inner.revert(snapshot, context)
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        self.inner.verify(context)
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        self.inner.check_applicability(context)
    }
}
