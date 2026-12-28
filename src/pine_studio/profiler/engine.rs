//! Profiling sessions for either language behind one neutral interface.

use std::sync::Arc;
#[cfg(test)]
use std::sync::Weak;

use degenview_pine::syntax::token::Diagnostic;

use super::model::{self, ProfileReport};

pub enum ProfileConfig {
    Pine(Box<degenview_pine::profile::ProfileConfig>),
    Mql {
        config: Box<degenview_mql::profile::ProfileConfig>,
        source_map: degenview_mql::SourceMap,
        source: String,
    },
}

impl ProfileConfig {
    pub fn from_pine(config: degenview_pine::profile::ProfileConfig) -> Self {
        Self::Pine(Box::new(config))
    }

    pub fn from_mql(
        config: degenview_mql::profile::ProfileConfig,
        source_map: degenview_mql::SourceMap,
        source: String,
    ) -> Self {
        Self::Mql {
            config: Box::new(config),
            source_map,
            source,
        }
    }
}

#[derive(Debug)]
pub struct ProfileOutcome {
    pub result: Result<ProfileReport, Diagnostic>,
    pub compile_ns: u64,
}

pub enum ScriptProfileSession {
    Pine(degenview_pine::profile::ProfileSession),
    Mql {
        session: degenview_mql::profile::ProfileSession,
        source_map: degenview_mql::SourceMap,
        source: String,
    },
}

impl ScriptProfileSession {
    pub fn start(config: ProfileConfig, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        match config {
            ProfileConfig::Pine(config) => {
                degenview_pine::profile::ProfileSession::start(*config, wake)
                    .map(Self::Pine)
                    .map_err(|error| error.to_string())
            }
            ProfileConfig::Mql {
                config,
                source_map,
                source,
            } => degenview_mql::profile::ProfileSession::start(*config, wake)
                .map(|session| Self::Mql {
                    session,
                    source_map,
                    source,
                })
                .map_err(|error| error.to_string()),
        }
    }

    pub fn cancel(&self) {
        match self {
            Self::Pine(session) => session.cancel(),
            Self::Mql { session, .. } => session.cancel(),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        match self {
            Self::Pine(session) => session.is_cancelled(),
            Self::Mql { session, .. } => session.is_cancelled(),
        }
    }

    pub fn progress(&self) -> (u64, u64) {
        match self {
            Self::Pine(session) => session.progress(),
            Self::Mql { session, .. } => session.progress(),
        }
    }

    #[cfg(test)]
    pub fn liveness(&self) -> Weak<()> {
        match self {
            Self::Pine(session) => session.liveness(),
            Self::Mql { session, .. } => session.liveness(),
        }
    }

    pub fn poll(&mut self) -> Option<ProfileOutcome> {
        match self {
            Self::Pine(session) => session.poll().map(|outcome| ProfileOutcome {
                result: outcome
                    .result
                    .map(|report| model::from_pine_report(&report)),
                compile_ns: outcome.compile_ns,
            }),
            Self::Mql {
                session,
                source_map,
                source,
            } => session.poll().map(|outcome| ProfileOutcome {
                result: outcome
                    .result
                    .map_err(|error| {
                        crate::host::mql::compile::map_diagnostic(&error, source_map, source)
                    })
                    .map(|report| model::from_mql_report(&report, source_map, source)),
                compile_ns: outcome.compile_ns,
            }),
        }
    }
}
