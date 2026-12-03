//! What has been asked of a provider whose plan rations requests and bytes: the account's spending,
//! apart from what the answers held (`archive`). Kept where every process of the app sees it and
//! where it outlives a launch.

use super::archive::Error;
use degenview_market_core::DataSource;

pub trait RequestLedger: Send + Sync {
    /// Records a request to `source` made at `at_ms`, by this process or another.
    fn record_request(&self, source: DataSource, at_ms: i64) -> Result<(), Error>;

    /// How many requests to `source` were recorded from `since_ms` on.
    fn requests_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error>;

    /// Records that `source` sent `rows` rows at `at_ms`.
    fn record_download(&self, source: DataSource, at_ms: i64, rows: usize) -> Result<(), Error>;

    /// How many rows `source` sent from `since_ms` on.
    fn downloaded_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error>;
}
