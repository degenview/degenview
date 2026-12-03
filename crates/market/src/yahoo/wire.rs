//! What Yahoo answers in, and what its HTTP statuses mean. Adapted from yfinance-rs (MIT), see
//! `NOTICE.md`.

use crate::error::{ErrorKind, ProviderError, Statuses};
use degenview_market_core::DataSource;
use serde_json::Value;

pub(super) const CHART_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart";
pub(super) const SEARCH_URL: &str = "https://query2.finance.yahoo.com/v1/finance/search";
pub(super) const QUOTE_URL: &str = "https://query1.finance.yahoo.com/v7/finance/quote";

/// The US exchanges of Yahoo's `exchange` codes: Nasdaq (`NMS` Global Select, `NGM` Global, `NCM`
/// Capital), NYSE (`NYQ`), NYSE American (`ASE`), NYSE Arca (`PCX`) and Cboe BZX (`BTS`).
const US_EXCHANGES: [&str; 7] = ["NMS", "NGM", "NCM", "NYQ", "ASE", "PCX", "BTS"];

/// Yahoo's codes of the publishers of US indices whose half hours sit on the New York session's:
/// S&P (`SNP`), Nasdaq (`NIM`), Dow Jones (`DJI`), NYSE (`NYS`) and Cboe (`WCB`, and `CXI` for
/// `^VIX`). Not `CGI` (`^TNX`, the Treasury yields): its half hours open at :20 and :50, which that
/// grid would move.
const US_INDEX_EXCHANGES: [&str; 6] = ["SNP", "NIM", "DJI", "NYS", "WCB", "CXI"];

/// Whether a market Yahoo describes is one this venue lists: a US stock or ETF on a US exchange,
/// priced in dollars. Yahoo serves much more (`VOD.L` is a London share priced in pence), and a
/// symbol can reach the venue from a watchlist, a script or a tool without passing the search that
/// filters, so every answer says what it is and is checked here, never taken for a dollar price on
/// the New York session.
pub(super) fn is_us_stock(
    exchange: Option<&str>,
    kind: Option<&str>,
    currency: Option<&str>,
) -> bool {
    matches!(kind, Some("EQUITY" | "ETF"))
        && exchange.is_some_and(|code| US_EXCHANGES.contains(&code))
        && currency == Some("USD")
}

/// Whether a market Yahoo describes is a US index in dollars. Candles only: a script reads one
/// with `request.security`, while search and prices list [`is_us_stock`] alone, so no chart,
/// watchlist or account takes an index for a share.
pub(super) fn is_us_index(
    exchange: Option<&str>,
    kind: Option<&str>,
    currency: Option<&str>,
) -> bool {
    kind == Some("INDEX")
        && exchange.is_some_and(|code| US_INDEX_EXCHANGES.contains(&code))
        && currency == Some("USD")
}

/// The exchange as TradingView's legend names it ("NASDAQ"), from Yahoo's code. Arca and NYSE
/// American are both "AMEX" there, as for Alpaca.
pub(super) fn exchange_name(code: &str) -> &'static str {
    match code {
        "NMS" | "NGM" | "NCM" => "NASDAQ",
        "NYQ" => "NYSE",
        "ASE" | "PCX" => "AMEX",
        _ => "BATS",
    }
}

/// A chart request names one market: Yahoo answers a 404 when it does not know it.
pub(super) const CHART_STATUSES: Statuses = &[(404, ErrorKind::UnknownSymbol)];
/// Search and prices: a list of markets, none of whose statuses names one.
pub(super) const LIST_STATUSES: Statuses = &[];

/// The characters Yahoo's tickers are made of (`BRK-B`, `BF.B`, `^GSPC`, `EURUSD=X`): anything
/// else is not a symbol and is not sent as a path segment.
pub(super) fn is_symbol(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text.chars().any(|c| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '=' | '^'))
        && !text.split('/').any(|part| part == "." || part == "..")
}

/// The symbol as one path segment.
pub(super) fn path_segment(symbol: &str) -> String {
    crate::url::encode_component(symbol)
}

/// A price as Yahoo means it. Its numbers are single-precision (`351.114990234375` for 351.115), and
/// no stock is quoted finer than a hundredth of a cent, so four decimals say what was traded.
pub(super) fn price(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// The refusal Yahoo gives a chart request whose window holds no bar: older than the listing, or
/// across a closed stretch. It is a 400 with `Data doesn't exist for startDate = …` in a chart
/// error, and means the range is empty, not that the request failed.
pub(super) fn is_empty_range(status: u16, body: &str) -> bool {
    status == 400
        && serde_json::from_str::<Value>(body).is_ok_and(|value| {
            value
                .pointer("/chart/error/description")
                .and_then(Value::as_str)
                .is_some_and(|text| text.contains("Data doesn't exist"))
        })
}

pub(super) fn json(body: &str) -> Result<Value, ProviderError> {
    serde_json::from_str(body).map_err(|error| ProviderError::malformed(DataSource::Yahoo, error))
}

/// The refusal a `chart.error` / `finance.error` object says, in the words Yahoo gave.
pub(super) fn api_error(error: &Value) -> ProviderError {
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let description = error.get("description").and_then(Value::as_str);
    match code {
        "Not Found" => ProviderError::new(DataSource::Yahoo, ErrorKind::UnknownSymbol),
        "Too Many Requests" => ProviderError::new(DataSource::Yahoo, ErrorKind::RateLimited),
        _ => ProviderError::refused_because(DataSource::Yahoo, description.or(Some(code))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_us_index_is_one_in_dollars_from_a_publisher_on_the_sessions_half_hours() {
        for code in ["SNP", "NIM", "DJI", "NYS", "WCB", "CXI"] {
            assert!(
                is_us_index(Some(code), Some("INDEX"), Some("USD")),
                "{code}"
            );
            assert!(
                !is_us_stock(Some(code), Some("INDEX"), Some("USD")),
                "{code}"
            );
        }
        // The yields (`^TNX`), the dollar index, and Europe's and Japan's indices.
        for (code, currency) in [
            ("CGI", "USD"),
            ("NYB", "USD"),
            ("ZRH", "EUR"),
            ("OSA", "JPY"),
            ("SNP", "CAD"),
        ] {
            assert!(
                !is_us_index(Some(code), Some("INDEX"), Some(currency)),
                "{code} {currency}"
            );
        }
        assert!(!is_us_index(Some("WCB"), Some("EQUITY"), Some("USD")));
        assert!(!is_us_index(None, Some("INDEX"), Some("USD")));
    }

    #[test]
    fn only_a_ticker_is_a_symbol() {
        for text in ["AAPL", "BRK-B", "BF.B", "^GSPC", "EURUSD=X", "A_B"] {
            assert!(is_symbol(text), "{text}");
        }
        for text in ["", "A B", "A/B", "..", "A?x=1", "A&B", "%41", "---"] {
            assert!(!is_symbol(text), "{text}");
        }
    }

    #[test]
    fn single_precision_noise_is_rounded_off_a_price() {
        assert_eq!(price(351.114_990_234_375), 351.115);
        assert_eq!(price(156.669_998_17), 156.67);
        assert_eq!(price(0.0001), 0.0001);
    }

    #[test]
    fn a_ticker_with_a_caret_is_escaped_in_a_path() {
        assert_eq!(path_segment("^GSPC"), "%5EGSPC");
        assert_eq!(path_segment("BRK-B"), "BRK-B");
    }
}
