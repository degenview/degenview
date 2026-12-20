use super::step::StepKey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The steps this person has been shown, as the saved names of [`StepKey::key`].
///
/// Names are kept as text so that one a newer build wrote survives when an older build saves the
/// list again. Otherwise going back and forth between versions would show a step twice.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Seen(BTreeSet<String>);

impl Seen {
    pub fn contains(&self, step: StepKey) -> bool {
        self.0.contains(step.key())
    }

    /// This list with `steps` added. Everything already in it stays, known or not.
    #[must_use]
    pub fn with(mut self, steps: impl IntoIterator<Item = StepKey>) -> Self {
        self.0
            .extend(steps.into_iter().map(|step| step.key().to_owned()));
        self
    }

    /// Whether none of the steps this build has was ever shown. Names only a newer build knows do
    /// not count: a computer that has only seen those is still new to this build's steps.
    pub fn knows_none(&self) -> bool {
        !self.0.iter().any(|key| StepKey::parse(key).is_some())
    }
}
