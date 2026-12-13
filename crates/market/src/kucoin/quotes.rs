//! KuCoin's prices for a watchlist. `/v1/market/allTickers` answers every spot market in one
//! request and the requested ones are kept. `changePrice` is the move over the last 24 hours.
//! `time` is when the list was taken: nothing says when a market's `last` traded.

use super::{BASE_URL, KuCoin};
use crate::error::{Asked, ProviderError};
use crate::ports::http::Retry;
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for KuCoin {
    fn batch_size(&self, _: Market) -> usize {
        2_500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again.
        let data = self.data(
            &format!("{BASE_URL}/v1/market/allTickers"),
            Asked::List,
            Retry::Never,
        )?;
        parse(&data, requests).map(Fetched::from_quotes)
    }
}

/// One row: the market and its quote. A market with no price has none.
fn ticker(row: &Value, taken_ms: Option<i64>) -> Option<(String, SourceQuote)> {
    let id = row.get("symbol")?.as_str()?.to_owned();
    let price = number(row.get("last")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(row.get("changePrice"))
            .map(|change| price - change)
            .filter(|open| *open > 0.0),
        timestamp_ms: taken_ms,
        trade_time_unknown: true,
        ..SourceQuote::default()
    };
    let dollar_quoted = id
        .split_once('-')
        .is_some_and(|(_, quote)| DOLLAR_QUOTES.contains(&quote));
    if let (true, Some(turnover)) = (dollar_quoted, number(row.get("volValue"))) {
        quote.volume_24h = Some(turnover);
        quote.volume_kind = Some(VolumeKind::QuoteCurrency);
    } else if let Some(units) = number(row.get("vol")) {
        quote.volume_24h = Some(units);
        quote.volume_kind = Some(VolumeKind::Base);
    }
    Some((id, quote))
}

fn parse(
    data: &Value,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let taken_ms = data.get("time").and_then(Value::as_i64);
    let tickers: HashMap<String, SourceQuote> = data
        .get("ticker")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::KuCoin, "expected a ticker list"))?
        .iter()
        .filter_map(|row| ticker(row, taken_ms))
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
    use crate::error::ErrorKind;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use crate::venue::quotes::Outcome;

    const TICKERS: &str = r#"{"code":"200000","data":{"time":1796745534682,"ticker":[
        {"symbol":"BTC-USDT","last":"65100","changePrice":"100","vol":"14040.5","volValue":"908513512.9"},
        {"symbol":"ETH-BTC","last":"0.05","changePrice":"-0.001","vol":"2000","volValue":"100"},
        {"symbol":"DEAD-USDT","last":null,"changePrice":null,"vol":"0","volValue":"0"}
    ]}}"#;

    fn fetch(rig: &Rig, markets: &[&str]) -> Result<Outcome, ProviderError> {
        let requests: Vec<QuoteRequest> = markets
            .iter()
            .map(|market| QuoteRequest::plain(DataSource::KuCoin, market))
            .collect();
        KuCoin::new(&rig.context())
            .fetch_quotes(Market::Spot, &requests)
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_request_for_the_whole_list_and_keeps_what_was_asked() {
        let rig = Rig::new();
        rig.http.on("/allTickers", TICKERS);
        let quotes = fetch(&rig, &["BTC-USDT", "ETH-BTC", "DEAD-USDT", "MISSING-USDT"])
            .expect("priced")
            .quotes;
        assert_eq!(quotes.len(), 2, "unlisted and priceless are left out");
        let btc = &quotes["BTC-USDT"];
        assert_eq!(btc.price, 65_100.0);
        assert_eq!(btc.previous_day_price, Some(65_000.0));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(908_513_512.9), Some(VolumeKind::QuoteCurrency))
        );
        assert_eq!(btc.timestamp_ms, Some(1_796_745_534_682));
        assert!(btc.trade_time_unknown);
        // A pair quoted in a coin reports the units traded.
        let eth = &quotes["ETH-BTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.kucoin.com/api/v1/market/allTickers".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
    }

    #[test]
    fn odd_answers_and_refusals() {
        let failure = |body: &str| {
            let rig = Rig::new();
            rig.http.on("/allTickers", body);
            fetch(&rig, &["BTC-USDT"]).unwrap_err().kind
        };
        assert_eq!(failure(r#"{"code":"429000"}"#), ErrorKind::RateLimited);
        assert!(matches!(
            failure(r#"{"code":"200000","data":[]}"#),
            ErrorKind::Malformed(_)
        ));
        let rig = Rig::new();
        rig.http.fail("/allTickers", Error::Status(403));
        assert_eq!(
            fetch(&rig, &["BTC-USDT"]).unwrap_err().kind,
            ErrorKind::Blocked
        );
    }
}
