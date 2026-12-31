//! What the program says in codes, and how it names a share.

use crate::error::{ErrorKind, ProviderError};
use crate::ports::gateway::Error;
use degenview_market_core::DataSource;

/// The program's error code for a security it has no definition of.
const NO_SECURITY_DEFINITION: i32 = 200;
/// The program's errors about market data that the account is not subscribed to: no subscription
/// (354), one that is needed in addition (10089, 10090), and delayed data not asked for (10167,
/// 10168).
const NOT_SUBSCRIBED: [i32; 5] = [354, 10089, 10090, 10167, 10168];
/// A request of historical data that the market data farm refused or had nothing for (162), whose
/// reason is in the words of the message.
const HISTORICAL_DATA: i32 = 162;

/// How TWS writes the share `id` names: a class's dot is its space (`BRK.B` is `BRK B`).
pub(super) fn ticker(id: &str) -> String {
    id.replace('.', " ")
}

/// What a person typed in a search, as the app spells a class share: `BRK-B` and `BRK/B`, the
/// spellings of other sites, are `BRK.B`.
pub(super) fn typed(text: &str) -> String {
    text.trim().replace(['-', '/'], ".")
}

/// The id of a share TWS writes as `ticker`: the app's one spelling of the market.
pub(super) fn id(ticker: &str) -> String {
    DataSource::Ibkr.display_symbol(ticker)
}

/// What the failure `error` of the program is, to the app.
pub(super) fn provider_error(error: Error) -> ProviderError {
    let kind = match error {
        Error::NotRunning(_) => ErrorKind::NotListening,
        Error::Disconnected => ErrorKind::SignedOut,
        Error::TimedOut => ErrorKind::Interrupted,
        Error::Malformed(detail) => ErrorKind::Malformed(detail),
        Error::Refused { code, message } => refusal(code, message),
    };
    ProviderError::new(DataSource::Ibkr, kind)
}

fn refusal(code: i32, message: String) -> ErrorKind {
    let lower = message.to_lowercase();
    if code == NO_SECURITY_DEFINITION {
        ErrorKind::UnknownSymbol
    } else if NOT_SUBSCRIBED.contains(&code) {
        ErrorKind::NotInPlan
    } else if code == HISTORICAL_DATA && lower.contains("pacing") {
        ErrorKind::RateLimited
    } else if code == HISTORICAL_DATA
        && (lower.contains("no data") || lower.contains("no historical market data"))
    {
        ErrorKind::NoData
    } else if code == HISTORICAL_DATA && lower.contains("permission") {
        ErrorKind::NotInPlan
    } else {
        ErrorKind::Refused(Some(message))
    }
}
