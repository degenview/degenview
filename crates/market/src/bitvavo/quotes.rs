//! Bitvavo's prices for a watchlist. `/ticker/24h` answers every market in one request, and the
//! requested ones are kept.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Bitvavo};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, json, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Bitvavo {
    fn batch_size(&self, _: Market) -> usize {
        2_500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::Bitvavo,
            &Request::get(&format!("{BASE_URL}/ticker/24h"))
                .retry(Retry::Never)
                .statuses(LIST_STATUSES),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// One ticker (`/ticker/24h` and the `ticker24h` channel carry the same fields): the market, its
/// last price, the price 24 hours ago (`open`), and the quote-currency volume of a dollar-quoted
/// market, the units traded otherwise. A market nothing traded in has `null`s and no quote.
pub(super) fn ticker(ticker: &Value) -> Option<(String, SourceQuote)> {
    let id = ticker.get("market")?.as_str()?.to_uppercase();
    let price = number(ticker.get("last")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(ticker.get("open")).filter(|open| *open > 0.0),
        timestamp_ms: ticker.get("timestamp").and_then(Value::as_i64),
        ..SourceQuote::default()
    };
    let dollar_quoted = DOLLAR_QUOTES.iter().any(|quote| id.ends_with(quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(ticker.get("volumeQuote"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(ticker.get("volume")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Bitvavo, body)?;
    let tickers: HashMap<String, SourceQuote> = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitvavo, "expected a ticker list"))?
        .iter()
        .filter_map(ticker)
        .collect();
    Ok(requests
        .iter()
        .filter_map(|request| {
            let quote = tickers.get(request.symbol.as_str())?;
            Some((request.symbol.as_str().to_owned(), quote.clone()))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::{Rig, Sent};

    const TICKERS: &str = r#"[
        {"market":"BTC-EUR","open":"5.31E+4","last":"5.445E+4","volume":"998.1","volumeQuote":"54066148.1","timestamp":1796089655997},
        {"market":"BTC-USDC","open":"60000","last":"60550","volume":"2","volumeQuote":"121100","timestamp":1},
        {"market":"IDLE-EUR","open":null,"last":null,"volume":null,"volumeQuote":null,"timestamp":1}
    ]"#;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest::plain(DataSource::Bitvavo, symbol)
    }

    #[test]
    fn the_requested_markets_are_priced_with_the_price_24_hours_ago() {
        let asked = ["BTC-EUR", "BTC-USDC", "IDLE-EUR", "GONE-EUR"].map(request);
        let quotes = parse(TICKERS, &asked).unwrap();
        assert_eq!(quotes.len(), 2, "untraded and unlisted are left out");
        let euro = &quotes["BTC-EUR"];
        assert_eq!(
            (euro.price, euro.previous_day_price),
            (54_450.0, Some(53_100.0))
        );
        assert_eq!(
            (euro.volume_24h, euro.volume_kind),
            (Some(998.1), Some(VolumeKind::Base))
        );
        assert_eq!(euro.timestamp_ms, Some(1_796_089_655_997));
        let dollar = &quotes["BTC-USDC"];
        assert_eq!(
            (dollar.volume_24h, dollar.volume_kind),
            (Some(121_100.0), Some(VolumeKind::QuoteCurrency))
        );
        assert!(parse("not json", &asked).is_err());
        assert!(parse(r#"{"errorCode":105}"#, &asked).is_err());
    }

    #[test]
    fn a_round_is_one_request_for_every_ticker_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/ticker/24h", TICKERS);
        let venue = Bitvavo::new(&rig.context());
        venue
            .fetch_quotes(Market::Spot, &[request("BTC-EUR"), request("BTC-USDC")])
            .expect("priced");
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.bitvavo.com/v2/ticker/24h".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
    }
}
