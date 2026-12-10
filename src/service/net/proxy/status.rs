//! The proxy now in force, as the Settings page shows it.

use super::{ProxyConfig, ProxyMode, Resolved, Source};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    pub mode: ProxyMode,
    pub active: Option<Active>,
    /// Set when the setting is not doing what it says: shown on the page instead of leaving the
    /// user to wonder why the proxy is not in use.
    pub problem: Option<ProxyProblem>,
}

impl Status {
    pub(in crate::service::net) fn new(config: &ProxyConfig, resolved: Option<&Resolved>) -> Self {
        Self {
            mode: config.mode,
            active: resolved.map(|resolved| Active {
                source: resolved.source,
                server: resolved.spec.describe(),
            }),
            problem: problem(config, resolved),
        }
    }
}

/// Why the proxy in force is not the one the setting asks for. The messages are shown as they are.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ProxyProblem {
    /// The manual proxy is complete yet could not be built, so connections go direct.
    #[error("This proxy server cannot be used, so connections go directly.")]
    Unusable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Active {
    pub source: Source,
    /// `host:port`, with the protocol when it is not plain HTTP.
    pub server: String,
}

/// A manual proxy that passed validation but did not resolve: it could not be built, and every
/// connection would go direct without a word. Nothing to say while it is unfinished.
pub(super) fn problem(config: &ProxyConfig, resolved: Option<&Resolved>) -> Option<ProxyProblem> {
    (config.mode == ProxyMode::Manual && resolved.is_none() && config.validate().is_ok())
        .then_some(ProxyProblem::Unusable)
}
