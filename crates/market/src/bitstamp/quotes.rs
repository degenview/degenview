//! Bitstamp's prices for a watchlist. `/ticker/` answers every market in one request, and the
//! requested spot ones are kept. `open_24` is the price 24 hours ago (`open` is where the UTC day
//! opened) and `volume` the base asset traded since. One market's own address is not used: it
//! answers the whole list for a name it does not know.
//!
//! The socket's trades say nothing of that day, so what a poll read of it is kept for them
//! ([`Days`]).

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Bitstamp};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

/// How long a poll's account of a market's day still describes it.
const DAY_HOLDS_MS: i64 = 600_000;

/// The quote each polled market had last, and when it was read.
#[derive(Default)]
pub(super) struct Days(Mutex<HashMap<String, (SourceQuote, i64)>>);

impl Days {
    fn keep(&self, quotes: &HashMap<String, SourceQuote>, now_ms: i64) {
        let mut days = lock(&self.0);
        for (id, quote) in quotes {
            days.insert(id.clone(), (*quote, now_ms));
        }
    }

    /// Gives `quote`, a trade's, the price a day ago and the volume a recent poll read.
    pub(super) fn complete(&self, id: &str, quote: &mut SourceQuote, now_ms: i64) {
        let days = lock(&self.0);
        let Some((day, _)) = days.get(id).filter(|(_, at)| now_ms - at <= DAY_HOLDS_MS) else {
            return;
        };
        quote.previous_day_price = day.previous_day_price;
        quote.volume_24h = day.volume_24h;
        quote.volume_kind = day.volume_kind;
    }
}

impl QuoteSource for Bitstamp {
    fn batch_size(&self, _: Market) -> usize {
        2_500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::Bitstamp,
            &Request::get(&format!("{BASE_URL}/ticker/"))
                .retry(Retry::Never)
                .statuses(LIST_STATUSES),
        )?;
        let quotes = parse(&body, requests)?;
        self.days.keep(&quotes, self.clock.now_ms());
        Ok(Fetched::from_quotes(quotes))
    }
}

/// One spot row: the market (`BTC/USD` is `BTCUSD`) and its quote. A perpetual, which shares the
/// list, and a market with no price have none.
fn ticker(row: &Value) -> Option<(String, SourceQuote)> {
    if row.get("market_type")?.as_str()? != "SPOT" {
        return None;
    }
    let id = row.get("pair")?.as_str()?.replace('/', "").to_uppercase();
    let price = number(row.get("last")).filter(|price| *price > 0.0)?;
    let volume = number(row.get("volume"));
    let quote = SourceQuote {
        price,
        // `0` for a market with no trade in the day.
        previous_day_price: number(row.get("open_24")).filter(|open| *open > 0.0),
        volume_24h: volume,
        volume_kind: volume.map(|_| VolumeKind::Base),
        timestamp_ms: number(row.get("timestamp")).map(|seconds| seconds as i64 * 1_000),
        ..SourceQuote::default()
    };
    Some((id, quote))
}

fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Bitstamp, body)?;
    let tickers: HashMap<String, SourceQuote> = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitstamp, "expected a ticker list"))?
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
    use crate::ports::fakes::{Rig, Sent};

    const TICKERS: &str = r#"[
        {"pair":"BTC/USD","market_type":"SPOT","last":"47606.73","open":"46384.76",
         "open_24":"45010.85","volume":"4121.1","timestamp":"1796642146"},
        {"pair":"NEW/EUR","market_type":"SPOT","last":"2","open_24":"0","volume":"0","timestamp":"1"},
        {"pair":"BTC/USD-PERP","market_type":"PERPETUAL","last":"1","open_24":"1","timestamp":"1"}
    ]"#;

    fn request(symbol: &str) -> QuoteRequest {
        QuoteRequest::plain(DataSource::Bitstamp, symbol)
    }

    #[test]
    fn the_requested_markets_are_priced_against_the_price_24_hours_ago() {
        let asked = ["BTCUSD", "NEWEUR", "GONEUSD"].map(request);
        let quotes = parse(TICKERS, &asked).unwrap();
        assert_eq!(quotes.len(), 2);
        let bitcoin = &quotes["BTCUSD"];
        assert_eq!(
            (bitcoin.price, bitcoin.previous_day_price),
            (47_606.73, Some(45_010.85))
        );
        assert_eq!(
            (bitcoin.volume_24h, bitcoin.volume_kind),
            (Some(4_121.1), Some(VolumeKind::Base))
        );
        assert_eq!(bitcoin.timestamp_ms, Some(1_796_642_146_000));
        assert_eq!(quotes["NEWEUR"].previous_day_price, None);
        assert!(parse("not json", &asked).is_err());
        assert!(parse(r#"{"code":"x"}"#, &asked).is_err());
    }

    #[test]
    fn a_round_is_one_request_whose_day_the_trades_then_take() {
        let rig = Rig::new();
        rig.http.on("/ticker/", TICKERS);
        let venue = Bitstamp::new(&rig.context());
        venue
            .fetch_quotes(Market::Spot, &[request("BTCUSD")])
            .expect("priced");
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://www.bitstamp.net/api/v2/ticker/".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
        let now = venue.clock.now_ms();
        let trade = SourceQuote {
            price: 47_700.0,
            ..SourceQuote::default()
        };
        let mut seen = trade;
        venue.days.complete("BTCUSD", &mut seen, now);
        assert_eq!(
            (seen.price, seen.previous_day_price, seen.volume_24h),
            (47_700.0, Some(45_010.85), Some(4_121.1))
        );
        let mut late = trade;
        venue
            .days
            .complete("BTCUSD", &mut late, now + DAY_HOLDS_MS + 1);
        assert_eq!(late, trade, "an old poll says nothing of the day now");
    }
}
