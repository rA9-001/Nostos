use std::sync::Arc;

use crate::categories;
use crate::tweak::{Evidence, Risk, Tweak};
use crate::{Error, Result};

/// Builds a tweak for an id that is not in the catalog. This is how NVIDIA driver settings get
/// the same journal and revert as everything else: there are thousands, but an id such as
/// `nvidia:Base Profile:1057EB71` names exactly one.
pub type Resolver = Box<dyn Fn(&str) -> Option<Arc<dyn Tweak>> + Send + Sync>;

/// The catalog. Built once at startup.
pub struct TweakRegistry {
    all: Vec<Arc<dyn Tweak>>,
    retired: Vec<Arc<dyn Tweak>>,
    resolve: Option<Resolver>,
}

impl TweakRegistry {
    pub fn new(tweaks: Vec<Arc<dyn Tweak>>) -> Result<Self> {
        for (i, tweak) in tweaks.iter().enumerate() {
            let meta = tweak.metadata();
            categories::get(meta.category)?;
            refuse_duplicate(&tweaks[..i], &meta.id)?;
        }
        Ok(Self { all: tweaks, retired: Vec::new(), resolve: None })
    }

    /// Resolved tweaks are found by id but never part of [`all`](Self::all).
    pub fn with_resolver(mut self, resolve: impl Fn(&str) -> Option<Arc<dyn Tweak>> + Send + Sync + 'static) -> Self {
        self.resolve = Some(Box::new(resolve));
        self
    }

    /// Tweaks taken out of the catalog that a PC may still have applied. Found by id, so they
    /// can be undone, but never part of [`all`](Self::all).
    pub fn with_retired(mut self, retired: Vec<Arc<dyn Tweak>>) -> Result<Self> {
        for (i, tweak) in retired.iter().enumerate() {
            let meta = tweak.metadata();
            if !meta.retired {
                return Err(Error::invalid(format!("'{}' is listed as retired but not marked so.", meta.id)));
            }
            refuse_duplicate(&self.all, &meta.id)?;
            refuse_duplicate(&retired[..i], &meta.id)?;
        }
        self.retired = retired;
        Ok(self)
    }

    pub fn all(&self) -> &[Arc<dyn Tweak>] {
        &self.all
    }

    pub fn retired(&self) -> &[Arc<dyn Tweak>] {
        &self.retired
    }

    pub fn find(&self, id: &str) -> Option<Arc<dyn Tweak>> {
        in_list(&self.all, id)
            .or_else(|| in_list(&self.retired, id))
            .cloned()
            .or_else(|| self.resolve.as_ref().and_then(|resolve| resolve(id)))
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn Tweak>> {
        self.find(id).ok_or_else(|| Error::not_found(format!("Unknown tweak '{id}'.")))
    }

    /// The catalog in the order a player prioritises: group, category, then id.
    pub fn query(&self, category: Option<&str>, max_risk: Risk, weakest_evidence: Evidence) -> Vec<Arc<dyn Tweak>> {
        let mut found: Vec<_> = self
            .all
            .iter()
            .filter(|t| {
                let meta = t.metadata();
                category.is_none_or(|c| meta.category.eq_ignore_ascii_case(c))
                    && meta.risk <= max_risk
                    && meta.evidence <= weakest_evidence
            })
            .cloned()
            .collect();
        found.sort_by(|a, b| {
            let key = |t: &Arc<dyn Tweak>| {
                let category = t.metadata().category;
                (categories::group_of(category), categories::order_of(category))
            };
            key(a).cmp(&key(b)).then_with(|| a.metadata().id.cmp(&b.metadata().id))
        });
        found
    }
}

fn in_list<'a>(list: &'a [Arc<dyn Tweak>], id: &str) -> Option<&'a Arc<dyn Tweak>> {
    list.iter().find(|t| t.metadata().id.eq_ignore_ascii_case(id))
}

fn refuse_duplicate(list: &[Arc<dyn Tweak>], id: &str) -> Result<()> {
    match in_list(list, id) {
        Some(_) => Err(Error::invalid(format!("Duplicate tweak id '{id}'."))),
        None => Ok(()),
    }
}
