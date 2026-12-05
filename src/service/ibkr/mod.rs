//! IBKR positions, read only: the Open Positions of a Flex Web Service statement, as the user's own
//! Flex query answers it. Nothing here places, changes or cancels an order, and nothing here trades:
//! the live trading side of the app is `service::live` and its brokers, a different door.
//!
//! Two settings make a fetch possible, and both are the user's: the Flex token (kept in the
//! operating system's secret store, see `keychain::flex_token`) and the query id (a plain setting).
//! IBKR builds the statement when asked, so the app asks, waits and reads it once; the tab then
//! shows that statement until the user asks for another.

pub mod client;

#[cfg(test)]
mod tests;

use crate::service::net::http::{self, Retry};
use degenview_broker_core::ibkr::flex;
use degenview_broker_core::{ParsedPositions, Report};

/// The largest statement that is read: a year of trades in CSV is a few megabytes.
const MAX_STATEMENT_BYTES: u64 = 64 * 1024 * 1024;

/// Why a statement did not arrive. `Display` is for logs; the tab says what to do about each case in
/// the language in use.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FlexError {
    #[error("{0}")]
    Network(String),
    /// IBKR says no: the token, the query or the account is wrong, and it says which in `message`.
    #[error("IBKR refused the request ({code:?}): {message}")]
    Refused {
        code: Option<String>,
        message: String,
    },
    /// IBKR was still building the statement after the longest wait: asking again later works.
    #[error("IBKR is still building the statement")]
    StillBuilding,
    /// The query hands the statement over in XML; this app reads the CSV format.
    #[error("the Flex query's format is XML, not CSV")]
    XmlStatement,
    /// An answer that is neither an envelope nor a statement.
    #[error("IBKR's answer could not be read")]
    Unreadable,
}

/// Where a request goes. The network in the app; a scripted answer in a test.
pub trait Transport: Send + Sync {
    fn get(&self, url: &str) -> Result<String, FlexError>;
}

/// The real network, through the app's shared agent, so a proxy setting applies here too.
pub struct NetTransport;

impl Transport for NetTransport {
    fn get(&self, url: &str) -> Result<String, FlexError> {
        http::get_text_with_limit(url, &[], Retry::Transient, MAX_STATEMENT_BYTES)
            .map_err(|error| FlexError::Network(error.to_string()))
    }
}

/// One statement, asked for and waited for, read both ways: into the typed positions and fills the
/// page and charts draw today, and into the report that keeps every section and column the query
/// carried. Blocks for as long as IBKR takes to build it: call it from a job, not from a frame.
pub struct FetchedStatement {
    pub report: Report,
    pub positions: ParsedPositions,
}

pub fn fetch_statement(token: &str, query_id: &str) -> Result<FetchedStatement, FlexError> {
    let csv = client::statement(token, query_id, &NetTransport, std::thread::sleep)?;
    Ok(FetchedStatement {
        report: flex::parse_report(&csv),
        positions: flex::parse(&csv),
    })
}
