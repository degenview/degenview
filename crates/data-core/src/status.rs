//! Where a source's connection stands.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    /// Bringing itself up to date.
    Synchronizing,
    /// Fetching older history.
    Backfilling,
    Reconnecting,
    /// Connected, but nothing new for longer than the data's schedule allows.
    Stale,
    RateLimited,
    AuthenticationFailed,
    ConfigurationInvalid,
    Error,
    Disabled,
}

impl ConnectionState {
    /// Whether values shown now may be taken as current. Anything else shows what was kept.
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::Connected | Self::Synchronizing | Self::Backfilling
        )
    }

    /// Whether only the user can get it going again.
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::AuthenticationFailed | Self::ConfigurationInvalid
        )
    }
}

/// A source's state and the times behind it, in milliseconds since the epoch.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SourceStatus {
    pub state: ConnectionState,
    pub since_ms: i64,
    /// The last time the source was read without a fault.
    pub last_success_ms: Option<i64>,
    /// When the newest observation arrived.
    pub last_data_ms: Option<i64>,
    pub retry_at_ms: Option<i64>,
    /// Technical detail of the last fault, free of secrets.
    pub detail: Option<String>,
}

impl SourceStatus {
    /// The state to show at `now_ms`: a connection whose data is older than `stale_after_secs`
    /// is stale, however healthy the connection.
    pub fn state_at(&self, now_ms: i64, stale_after_secs: Option<u64>) -> ConnectionState {
        let old = |after: u64| {
            let after_ms = i64::try_from(after.saturating_mul(1_000)).unwrap_or(i64::MAX);
            self.last_data_ms
                .is_none_or(|at| now_ms.saturating_sub(at) > after_ms)
        };
        match stale_after_secs {
            Some(after) if self.state == ConnectionState::Connected && old(after) => {
                ConnectionState::Stale
            }
            _ => self.state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_connection_turns_stale_and_nothing_else_does() {
        let mut status = SourceStatus {
            state: ConnectionState::Connected,
            last_data_ms: Some(1_000),
            ..SourceStatus::default()
        };
        assert_eq!(
            status.state_at(11_000, Some(10)),
            ConnectionState::Connected
        );
        assert_eq!(status.state_at(11_001, Some(10)), ConnectionState::Stale);
        assert_eq!(status.state_at(99_000, None), ConnectionState::Connected);
        status.state = ConnectionState::Reconnecting;
        assert_eq!(
            status.state_at(99_000, Some(10)),
            ConnectionState::Reconnecting
        );
        assert!(!status.state.is_live());
    }
}
