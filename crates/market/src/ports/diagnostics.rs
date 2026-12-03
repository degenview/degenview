//! Where a venue says what went wrong with work nobody is waiting on: a background download, a
//! candle that could not be written. Without it such a failure leaves no trace. The app keeps the
//! lines in a log file; no line may hold a credential.

use degenview_market_core::DataSource;

pub trait Diagnostics: Send + Sync {
    /// Records one line about `source`.
    fn note(&self, source: DataSource, line: &str);
}
