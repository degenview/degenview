//! The Studio's debug sessions: either engine behind one neutral interface.
//!
//! The panels and the editor only see [`DebugEvent`], [`model`](super::model) types and this
//! session handle. Each engine's events, values and errors are converted here, once.

use std::sync::Arc;
#[cfg(test)]
use std::sync::Weak;

use degenview_market_core::Kline;
use degenview_pine::debug as pine;
use degenview_pine::logs::{LogBatch, LogEvent, LogLevel};
use degenview_pine::syntax::token::SourceRange;

use super::model::{
    self, BreakpointSpec, DebugCommand, DebugState, Page, PausedSnapshot, ValueRef, WatchRow,
    Watched,
};

/// What the Studio's debugger receives from either engine.
#[derive(Debug)]
pub enum DebugEvent {
    Started,
    Paused(Box<PausedSnapshot>),
    Variables {
        token: u64,
        frame: usize,
        groups: Vec<model::VariableGroup>,
    },
    Expanded {
        token: u64,
        result: Result<Page, String>,
    },
    Watches {
        token: u64,
        frame: usize,
        rows: Vec<WatchRow>,
    },
    Evaluated {
        token: u64,
        result: Watched,
    },
    Stale {
        token: u64,
    },
    Logs(LogBatch),
    Finished {
        outcome: super::Outcome,
        hits: Vec<(u64, u64)>,
    },
}

pub enum ScriptDebugSession {
    Pine(pine::DebugSession),
    Mql {
        session: degenview_mql::debug::DebugSession,
        source_map: degenview_mql::SourceMap,
        source: String,
        next_log: u64,
        now_ms: i64,
        bar_time_ms: i64,
        bar_index: Option<i64>,
    },
}

impl ScriptDebugSession {
    pub fn start_pine(
        config: pine::DebugConfig,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        pine::DebugSession::start(config, wake)
            .map(Self::Pine)
            .map_err(|error| error.to_string())
    }

    pub fn start_mql(
        config: degenview_mql::debug::DebugConfig,
        now_ms: i64,
        bars: &[Kline],
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        let source_map = config.source_map.clone();
        let source = config.source.clone();
        let session = degenview_mql::debug::DebugSession::start(config, wake)
            .map_err(|error| error.to_string())?;
        Ok(Self::Mql {
            session,
            source_map,
            source,
            next_log: 0,
            now_ms,
            bar_time_ms: bars.last().map_or(0, |bar| bar.open_time),
            bar_index: bars.len().checked_sub(1).map(|index| index as i64),
        })
    }

    pub fn state(&self) -> DebugState {
        match self {
            Self::Pine(session) => model::from_pine_state(session.state()),
            Self::Mql { session, .. } => model::from_mql_state(session.state()),
        }
    }

    #[cfg(test)]
    pub fn liveness(&self) -> Option<Weak<()>> {
        match self {
            Self::Pine(session) => Some(session.liveness()),
            Self::Mql { session, .. } => Some(session.liveness()),
        }
    }

    pub fn is_paused(&self) -> bool {
        match self {
            Self::Pine(session) => session.is_paused(),
            Self::Mql { session, .. } => session.is_paused(),
        }
    }

    #[cfg(test)]
    pub fn paused_on_error(&self) -> bool {
        match self {
            Self::Pine(session) => session.paused_on_error(),
            Self::Mql { session, .. } => session.paused_on_error(),
        }
    }

    pub fn is_for_source(&self, source: &str) -> bool {
        match self {
            Self::Pine(session) => session.is_for_source(source),
            Self::Mql { session, .. } => session.is_for_source(source),
        }
    }

    pub fn allows(&self, command: DebugCommand) -> bool {
        match self {
            Self::Pine(session) => session.allows(model::from_pine_command(command)),
            Self::Mql { session, .. } => {
                model::from_mql_command(command).is_some_and(|command| session.allows(command))
            }
        }
    }

    pub fn command(&mut self, command: DebugCommand) -> bool {
        match self {
            Self::Pine(session) => session.command(model::from_pine_command(command)).is_ok(),
            Self::Mql { session, .. } => model::from_mql_command(command)
                .is_some_and(|command| session.command(command).is_ok()),
        }
    }

    pub fn set_breakpoints(&self, breakpoints: Vec<BreakpointSpec>) {
        match self {
            Self::Pine(session) => {
                session.set_breakpoints(breakpoints.iter().map(model::pine_spec).collect());
            }
            Self::Mql { session, .. } => {
                session.set_breakpoints(breakpoints.iter().map(model::mql_spec).collect());
            }
        }
    }

    pub fn set_bar_break(&self, target: Option<pine::BarBreak>) {
        if let Self::Pine(session) = self {
            session.set_bar_break(target);
        }
    }

    pub fn set_watches(&self, watches: Vec<String>) {
        match self {
            Self::Pine(session) => session.set_watches(watches),
            Self::Mql { session, .. } => session.set_watches(watches),
        }
    }

    pub fn request_variables(&mut self, frame: usize) -> Option<u64> {
        match self {
            Self::Pine(session) => session.request_variables(frame),
            Self::Mql { session, .. } => session.request_variables(frame),
        }
    }

    pub fn request_expand(
        &mut self,
        reference: ValueRef,
        start: usize,
        limit: usize,
    ) -> Option<u64> {
        match (self, reference) {
            (Self::Pine(session), ValueRef::Pine(reference)) => {
                session.request_expand(reference, start, limit)
            }
            (Self::Mql { session, .. }, ValueRef::Mql(reference)) => {
                session.request_expand(reference, start, limit)
            }
            _ => None,
        }
    }

    pub fn request_watches(&mut self, frame: usize) -> Option<u64> {
        match self {
            Self::Pine(session) => session.request_watches(frame),
            Self::Mql { session, .. } => session.request_watches(frame),
        }
    }

    pub fn request_evaluate(&mut self, frame: usize, text: String) -> Option<u64> {
        match self {
            Self::Pine(session) => session.request_evaluate(frame, text),
            Self::Mql { session, .. } => session.request_evaluate(frame, text),
        }
    }

    pub fn poll(&mut self) -> Vec<DebugEvent> {
        match self {
            Self::Pine(session) => session.poll().into_iter().map(convert_pine).collect(),
            Self::Mql {
                session,
                source_map,
                source,
                next_log,
                now_ms,
                bar_time_ms,
                bar_index,
            } => session
                .poll()
                .into_iter()
                .map(|event| {
                    convert_mql(
                        event,
                        source_map,
                        source,
                        next_log,
                        *now_ms,
                        *bar_time_ms,
                        *bar_index,
                    )
                })
                .collect(),
        }
    }
}

fn convert_pine(event: pine::DebugEvent) -> DebugEvent {
    use pine::DebugEvent as E;
    match event {
        E::Started => DebugEvent::Started,
        E::Paused(snapshot) => DebugEvent::Paused(Box::new(PausedSnapshot {
            stop: model::from_pine_stop(snapshot.stop),
            stack: snapshot
                .stack
                .into_iter()
                .map(model::from_pine_frame)
                .collect(),
            bar: Some(model::from_pine_bar(snapshot.bar)),
            frame: snapshot.frame,
            variables: model::from_pine_groups(snapshot.variables),
            watches: model::from_pine_watches(snapshot.watches),
            hits: snapshot.hits,
        })),
        E::Variables {
            token,
            frame,
            groups,
        } => DebugEvent::Variables {
            token,
            frame,
            groups: model::from_pine_groups(groups),
        },
        E::Expanded { token, result } => DebugEvent::Expanded {
            token,
            result: result
                .map(model::from_pine_page)
                .map_err(|error| error.to_string()),
        },
        E::Watches { token, frame, rows } => DebugEvent::Watches {
            token,
            frame,
            rows: model::from_pine_watches(rows),
        },
        E::Evaluated { token, result } => DebugEvent::Evaluated {
            token,
            result: model::from_pine_watched(result),
        },
        E::Stale { token } => DebugEvent::Stale { token },
        E::Logs(batch) => DebugEvent::Logs(batch),
        E::Finished { outcome, hits } => DebugEvent::Finished {
            outcome: match outcome {
                pine::Outcome::Completed => super::Outcome::Completed,
                pine::Outcome::Stopped => super::Outcome::Stopped,
                pine::Outcome::Failed(error) => super::Outcome::Failed(error),
            },
            hits,
        },
    }
}

fn convert_mql(
    event: degenview_mql::debug::DebugEvent,
    source_map: &degenview_mql::SourceMap,
    source: &str,
    next_log: &mut u64,
    now_ms: i64,
    bar_time_ms: i64,
    bar_index: Option<i64>,
) -> DebugEvent {
    use degenview_mql::debug::DebugEvent as E;
    match event {
        E::Started => DebugEvent::Started,
        E::Paused(snapshot) => DebugEvent::Paused(Box::new(PausedSnapshot {
            stop: model::from_mql_stop(snapshot.stop, source_map, source),
            stack: snapshot
                .stack
                .into_iter()
                .map(model::from_mql_frame)
                .collect(),
            bar: None,
            frame: snapshot.frame,
            variables: model::from_mql_groups(snapshot.variables),
            watches: model::from_mql_watches(snapshot.watches),
            hits: snapshot.hits,
        })),
        E::Variables {
            token,
            frame,
            groups,
        } => DebugEvent::Variables {
            token,
            frame,
            groups: model::from_mql_groups(groups),
        },
        E::Expanded { token, result } => DebugEvent::Expanded {
            token,
            result: result
                .map(model::from_mql_page)
                .map_err(|error| error.to_string()),
        },
        E::Watches { token, frame, rows } => DebugEvent::Watches {
            token,
            frame,
            rows: model::from_mql_watches(rows),
        },
        E::Evaluated { token, result } => DebugEvent::Evaluated {
            token,
            result: model::from_mql_watched(result),
        },
        E::Stale { token } => DebugEvent::Stale { token },
        E::Logs(logs) => {
            let from = *next_log;
            let mut events = Vec::with_capacity(logs.len());
            for log in logs {
                let sequence = *next_log;
                *next_log = next_log.saturating_add(1);
                let range: SourceRange = log
                    .span
                    .map(|span| crate::host::mql::compile::map_span(span, source_map, source))
                    .unwrap_or(SourceRange::ZERO);
                events.push(LogEvent {
                    sequence,
                    level: match log.level {
                        degenview_mql::debug::LogLevel::Info => LogLevel::Info,
                        degenview_mql::debug::LogLevel::Warning => LogLevel::Warning,
                    },
                    message: log.message,
                    time_ms: now_ms,
                    bar_time_ms,
                    bar_index,
                    realtime: false,
                    confirmed: true,
                    library: None,
                    range,
                    request: None,
                });
            }
            let to = *next_log;
            DebugEvent::Logs(LogBatch {
                reset: from == 0,
                from,
                to,
                events,
                dropped: 0,
            })
        }
        E::Finished { outcome, hits } => DebugEvent::Finished {
            outcome: match outcome {
                degenview_mql::debug::Outcome::Completed => super::Outcome::Completed,
                degenview_mql::debug::Outcome::Stopped => super::Outcome::Stopped,
                degenview_mql::debug::Outcome::Failed(error) => super::Outcome::Failed(
                    crate::host::mql::compile::map_diagnostic(&error, source_map, source),
                ),
            },
            hits,
        },
    }
}
