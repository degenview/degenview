//! Bybit's prices for a watchlist. `/market/tickers?category=spot` answers every spot market in
//! one request, and the requested ones are kept.

use super::wire::{STATUSES, result_of};
use super::{BASE_URL, Bybit};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{DOLLAR_QUOTES, number};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Bybit {
    fn batch_size(&self, _: Market) -> usize {
        // One call answers every spot market, so a round is one request however many rows.
        2_000
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::Bybit,
            &Request::get(&format!("{BASE_URL}/tickers?category=spot"))
                .retry(Retry::Never)
                .statuses(STATUSES),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// One Bybit spot ticker (`/market/tickers` and the `tickers` topic carry the same fields): the
/// market and its price, with the change measured against the price 24 hours ago
/// (`prevPrice24h`) and the turnover (`turnover24h`, in the quote currency) as the volume of a
/// dollar-quoted pair, the units traded (`volume24h`) otherwise.
pub(super) fn ticker(ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker.get("symbol")?.as_str()?.to_uppercase();
    let price = number(ticker.get("lastPrice")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(ticker.get("prevPrice24h")).filter(|open| *open > 0.0),
        ..SourceQuote::default()
    };
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("turnover24h"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("volume24h")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

/// `/market/tickers?category=spot`: every spot market in one answer; the requested ones are kept.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let result = result_of(body)?;
    let tickers: HashMap<String, SourceQuote> = result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Bybit, "expected a ticker list"))?
        .iter()
        .filter_map(ticker)
        .collect();
    Ok(requests
        .iter()
        .filter_map(|request| {
            let quote = tickers.get(request.symbol.as_str())?;
            Some((request.symbol.as_str().to_owned(), *quote))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::{Rig, Sent};
    use crate::service::market::ports::http::Error;

    #[test]
    fn answers_every_spot_market_with_the_real_24h_reference() {
        let body = r#"{"retCode":0,"retMsg":"OK","result":{"category":"spot","list":[
            {"symbol":"BTCUSDT","lastPrice":"64298.1","prevPrice24h":"64675.6","volume24h":"12398.7","turnover24h":"801728667.2"},
            {"symbol":"ETHBTC","lastPrice":"0.05","prevPrice24h":"0.049","volume24h":"2000","turnover24h":"100"},
            {"symbol":"DEADUSDT","lastPrice":"0","prevPrice24h":"1","volume24h":"1","turnover24h":"1"}
        ]},"time":1}"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::Bybit, "BTCUSDT"),
                QuoteRequest::plain(crate::model::DataSource::Bybit, "ETHBTC"),
                QuoteRequest::plain(crate::model::DataSource::Bybit, "DEADUSDT"),
                QuoteRequest::plain(crate::model::DataSource::Bybit, "MISSINGUSDT"),
            ],
        )
        .unwrap();
        assert_eq!(
            quotes.len(),
            2,
            "unrequested, unlisted and priceless are left out"
        );
        let btc = &quotes["BTCUSDT"];
        assert_eq!(btc.price, 64_298.1);
        assert_eq!(btc.previous_day_price, Some(64_675.6));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(801_728_667.2), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in a coin reports the units traded.
        let eth = &quotes["ETHBTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
    }

    #[test]
    fn reports_its_own_refusals() {
        let refused =
            |code: i64| parse(&format!(r#"{{"retCode":{code},"retMsg":"No"}}"#), &[]).unwrap_err();
        let limited = ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited);
        assert_eq!(refused(10_006), limited);
        assert_eq!(refused(10_018), limited);
        assert_eq!(
            refused(10_001),
            ProviderError::refused(DataSource::Bybit, "No")
        );
        assert!(parse("not json", &[]).is_err());
        assert!(parse(r#"{"retCode":0}"#, &[]).is_err());
    }

    const TICKERS: &str = r#"{"retCode":0,"result":{"list":[{"symbol":"BTCUSDT","lastPrice":"64298.1","prevPrice24h":"64675.6","volume24h":"1","turnover24h":"2"}]}}"#;

    #[test]
    fn a_round_is_one_request_for_the_whole_spot_ticker_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/tickers", TICKERS);
        let outcome = Bybit::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    crate::model::DataSource::Bybit,
                    "BTCUSDT",
                )],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["BTCUSDT"].price, 64_298.1);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.bybit.com/v5/market/tickers?category=spot".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
            }]
        );
    }

    #[test]
    fn a_refused_region_and_a_rate_limit_are_told_apart() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/tickers", Error::Status(status));
            Bybit::new(&rig.context())
                .fetch_quotes(
                    Market::Spot,
                    &[QuoteRequest::plain(
                        crate::model::DataSource::Bybit,
                        "BTCUSDT",
                    )],
                )
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(403), ErrorKind::Blocked);
        assert_eq!(kind(429), ErrorKind::RateLimited);
    }
}
