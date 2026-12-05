//! Sampling strategy for traces.

/// Sampling strategy for traces.
#[derive(Debug, Clone, PartialEq)]
pub enum Sampling {
    /// Always sample all traces.
    AlwaysOn,
    /// Never sample.
    AlwaysOff,
    /// Sample based on trace ID ratio (0.0 to 1.0).
    TraceIdRatio(f64),
    /// Sample based on the parent span's decision, with a configurable
    /// sampler for each branch (default).
    ParentBased(ParentBased),
}

impl Default for Sampling {
    fn default() -> Self {
        Self::ParentBased(ParentBased::default())
    }
}

impl Sampling {
    /// Sample every trace.
    #[must_use]
    pub const fn always_on() -> Self {
        Self::AlwaysOn
    }

    /// Sample no traces.
    #[must_use]
    pub const fn always_off() -> Self {
        Self::AlwaysOff
    }

    /// Sample a fraction of traces based on the trace ID.
    #[must_use]
    pub const fn trace_id_ratio(ratio: f64) -> Self {
        Self::TraceIdRatio(ratio)
    }

    /// Sample based on the parent span's decision.
    #[must_use]
    pub const fn parent_based(parent_based: ParentBased) -> Self {
        Self::ParentBased(parent_based)
    }
}

/// Parent-based sampling: delegates to a different sampler per branch.
///
/// The defaults follow the spec's `parentbased_always_on`: sample when
/// there is no parent or the parent was sampled, drop when the parent
/// was not sampled.
#[derive(Debug, Clone, PartialEq)]
pub struct ParentBased {
    /// Sampler used when there is no parent span.
    pub root: Box<Sampling>,
    /// Sampler used when the remote parent was sampled.
    pub remote_parent_sampled: Box<Sampling>,
    /// Sampler used when the remote parent was not sampled.
    pub remote_parent_not_sampled: Box<Sampling>,
    /// Sampler used when the local parent was sampled.
    pub local_parent_sampled: Box<Sampling>,
    /// Sampler used when the local parent was not sampled.
    pub local_parent_not_sampled: Box<Sampling>,
}

impl Default for ParentBased {
    fn default() -> Self {
        Self {
            root: Box::new(Sampling::AlwaysOn),
            remote_parent_sampled: Box::new(Sampling::AlwaysOn),
            remote_parent_not_sampled: Box::new(Sampling::AlwaysOff),
            local_parent_sampled: Box::new(Sampling::AlwaysOn),
            local_parent_not_sampled: Box::new(Sampling::AlwaysOff),
        }
    }
}

impl ParentBased {
    /// Create a parent-based sampler with the given root sampler and the
    /// spec defaults for the four parent branches (sampled parents sample,
    /// unsampled parents drop).
    #[must_use]
    pub fn new(root: Sampling) -> Self {
        Self { root: Box::new(root), ..Self::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_based_defaults() {
        let parent = ParentBased::default();
        assert_eq!(*parent.root, Sampling::AlwaysOn);
        assert_eq!(*parent.remote_parent_sampled, Sampling::AlwaysOn);
        assert_eq!(*parent.remote_parent_not_sampled, Sampling::AlwaysOff);
        assert_eq!(*parent.local_parent_sampled, Sampling::AlwaysOn);
        assert_eq!(*parent.local_parent_not_sampled, Sampling::AlwaysOff);
    }
}
