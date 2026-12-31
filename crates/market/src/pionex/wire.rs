//! What Pionex answers in, whatever the request, and how it names its markets. Every answer is
//! `{"result":true,"data":…}`, or `{"result":false,"code":…,"message":…}` with HTTP 200 too: the
//! code says what it was. A rate limit is HTTP 429.

use super::Pionex;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Pace, Request, Retry};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::{DataSource, Listing};
use serde_json::Value;

/// The listing of one of Pionex's markets: whose failures a request for it reports.
pub(super) fn listing(market: Market) -> Listing {
    Listing::new(DataSource::Pionex, market)
}

/// What the statuses of a request mean beyond a rate limit.
const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// A market that was never listed, and one that no longer trades.
const UNKNOWN_MARKET: [&str; 2] = ["MARKET_INVALID_SYMBOL", "TAPI_QUOTE_INVALID_SYMBOL"];
/// Candles asked for further back than the newest 10,000 of their length.
const PAST_THE_HISTORY: &str = "MARKET_INVALID_TIME";

const PERPETUAL_SUFFIX: &str = "_PERP";

/// Pionex tells names apart by case and writes these two assets with a small letter, where an id
/// of the app has capitals. A list's row whose name does not come back from its id is left out
/// (`catalog::pair`).
const MIXED_CASE: [&str; 2] = ["mBTC", "mETH"];

/// Pionex's name of the market `id` names, `BTC_USDT` or `BTC_USDT_PERP`, and which of its
/// markets that is. `None` for an id that is no pair of a quote the app reads.
pub(super) fn native(id: &str) -> Option<(String, Market)> {
    let (pair, market) = split_market(id);
    let pair = pair.to_uppercase();
    let (base, quote) = grammar::of(DataSource::Pionex).split_pair(&pair)?;
    let base = MIXED_CASE
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(base))
        .unwrap_or(base);
    let suffix = match market {
        Market::Spot => "",
        Market::Perpetual => PERPETUAL_SUFFIX,
    };
    Some((format!("{base}_{quote}{suffix}"), market))
}

/// The app's id of the market Pionex names `symbol`.
pub(super) fn id_of(symbol: &str) -> String {
    let symbol = symbol.to_uppercase();
    let (pair, market) = match symbol.strip_suffix(PERPETUAL_SUFFIX) {
        Some(pair) => (pair, Market::Perpetual),
        None => (symbol.as_str(), Market::Spot),
    };
    join_market(&pair.replace('_', ""), market)
}

/// What an answer to a request about one market held.
#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    Data(Value),
    /// The request reached past the candles Pionex keeps.
    PastTheHistory,
}

/// Reads the envelope of `body`: its data, the end of a history, or the provider's refusal.
pub(super) fn answer(market: Market, body: &str) -> Result<Answer, ProviderError> {
    let venue = listing(market);
    let mut value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    match value.get("result").and_then(Value::as_bool) {
        Some(true) => value
            .get_mut("data")
            .map(|data| Answer::Data(data.take()))
            .ok_or_else(|| ProviderError::malformed(venue, "expected data")),
        Some(false) => {
            let code = value.get("code").and_then(Value::as_str);
            if code == Some(PAST_THE_HISTORY) {
                return Ok(Answer::PastTheHistory);
            }
            if code.is_some_and(|code| UNKNOWN_MARKET.contains(&code)) {
                return Err(ProviderError::new(venue, ErrorKind::UnknownSymbol));
            }
            let message = value.get("message").and_then(Value::as_str);
            Err(ProviderError::refused_because(venue, message.or(code)))
        }
        None => Err(ProviderError::malformed(venue, "expected a result")),
    }
}

/// The rows an answer holds under `key`; none past the end of a history.
pub(super) fn rows(market: Market, body: &str, key: &str) -> Result<Vec<Value>, ProviderError> {
    match answer(market, body)? {
        Answer::PastTheHistory => Ok(Vec::new()),
        Answer::Data(mut data) => match data.get_mut(key).map(Value::take) {
            Some(Value::Array(rows)) => Ok(rows),
            _ => Err(ProviderError::malformed(
                listing(market),
                format!("expected {key}"),
            )),
        },
    }
}

impl Pionex {
    /// A request about `market`, which Pionex charges `weight`: 5 for a list of its markets, 1 for
    /// anything else, perpetuals too. The specification of its futures API says 5 for those, but
    /// the server's `x-ratelimit-tokens` counts 1 (measured 2026-12-31).
    pub(super) fn get(
        &self,
        market: Market,
        url: &str,
        weight: u16,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        self.http.fetch(
            listing(market),
            &Request::get(url)
                .retry(retry)
                .paced(Pace::Pionex { weight })
                .statuses(STATUSES),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_market_is_named_as_pionex_names_it_and_back() {
        for (id, symbol, market) in [
            ("BTCUSDT", "BTC_USDT", Market::Spot),
            ("ETHBTC", "ETH_BTC", Market::Spot),
            ("BTCUSDT.P", "BTC_USDT_PERP", Market::Perpetual),
            ("USDTBTC.P", "USDT_BTC_PERP", Market::Perpetual),
            ("MBTCUSDT", "mBTC_USDT", Market::Spot),
            ("龙虾USDT.P", "龙虾_USDT_PERP", Market::Perpetual),
        ] {
            assert_eq!(native(id), Some((symbol.to_owned(), market)));
            assert_eq!(id_of(symbol), id);
        }
        assert_eq!(native("btcusdt.p").unwrap().0, "BTC_USDT_PERP");
        assert_eq!(native("BTC"), None);
    }

    #[test]
    fn a_refusal_is_told_apart_by_its_code() {
        let read = |body: &str| answer(Market::Perpetual, body);
        for code in UNKNOWN_MARKET {
            assert_eq!(
                read(&format!(
                    r#"{{"result":false,"code":"{code}","message":"symbol error"}}"#
                )),
                Err(ProviderError::new(
                    Listing::PIONEX_PERPETUAL,
                    ErrorKind::UnknownSymbol
                ))
            );
        }
        assert_eq!(
            read(r#"{"result":false,"code":"MARKET_INVALID_TIME","message":"time error"}"#),
            Ok(Answer::PastTheHistory)
        );
        assert_eq!(
            read(r#"{"result":false,"code":"MARKET_PARAMETER_ERROR","message":"limit error"}"#),
            Err(ProviderError::refused(
                Listing::PIONEX_PERPETUAL,
                "limit error"
            ))
        );
        assert_eq!(
            read(r#"{"result":true,"data":{"a":1}}"#),
            Ok(Answer::Data(json!({"a": 1})))
        );
        for malformed in ["not json", r#"{"data":[]}"#, r#"{"result":true}"#] {
            assert!(read(malformed).is_err(), "{malformed}");
        }
    }
}
