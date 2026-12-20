//! Rules about company figures that more than one view applies, so the Financials window and the
//! MCP tool never disagree on what a number is. Pure.

use degenview_fundamentals::{Observation, ResultsRelease};

/// The period's figure as the release's own report stated it, which is what a release row names
/// and links. A restatement in a later filing is not what was released, and neither is a figure
/// the report left out and a later one filled in.
pub fn as_released(release: &ResultsRelease, observation: &Observation) -> Option<f64> {
    let report = release.report.as_ref()?;
    let first = &observation.first;
    (first.accession == report.accession || first.public_ms <= report.accepted_ms)
        .then_some(first.value)
}

#[cfg(test)]
mod tests;
