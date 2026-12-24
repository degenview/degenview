//! Watchlist prices: the last trade of each symbol, and the close of the day before the trade's,
//! read from its daily candles. dxFeed's `Summary` is not asked: once it has begun a day with no
//! trade yet, its "previous day" is the day of the last trade, and every change reads as zero.

use super::{DxFeed, failed, wire};
use crate::error::ProviderError;
use crate::ports::dxlink::Error;
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use degenview_market_core::Timeframe;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::dxfeed::{Class, class};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::market::session::eastern_offset_ms;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

/// A symbol dxFeed does not know answers nothing, so a round with one waits this long.
const DEADLINE: Duration = Duration::from_secs(5);

/// How long after its last trade a market still counts as trading: the demo runs a quarter hour
/// late.
const OPEN_FOR_MS: i64 = 30 * 60_000;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How far back the daily candles are read: over the longest run of days a market is shut.
const DAYS_BACK: i64 = 12;

#[derive(Default)]
struct Heard {
    price: Option<(f64, i64)>,
    /// Closes by day.
    closes: BTreeMap<i64, f64>,
    /// The daily candles have all come.
    whole: bool,
}

/// The date a trade belongs to, as the daily candles count them. A US share trades on after
/// midnight UTC, which is still its New York day.
fn trade_day(symbol: &str, time_ms: i64) -> i64 {
    // An id with a venue after its colon (`HSI:HK`, `N225:JP`) is an index of another country,
    // whose session falls within one UTC date.
    let offset = match class(symbol) {
        Class::Stock | Class::Index if !symbol.contains(':') => eastern_offset_ms(time_ms),
        _ => 0,
    };
    (time_ms + offset).div_euclid(DAY_MS)
}

impl QuoteSource for DxFeed {
    fn batch_size(&self, _market: Market) -> usize {
        50
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let connection = self.link.connection().map_err(failed)?;
        let from = self
            .clock
            .now_ms()
            .saturating_sub(DAYS_BACK * DAY_MS)
            .max(0);
        let asks = requests
            .iter()
            .flat_map(|request| {
                let symbol = request.symbol.as_str();
                [
                    json!({"type": "Trade", "symbol": symbol}),
                    json!({
                        "type": "Candle",
                        "symbol": wire::candle_symbol(symbol, Timeframe::DAY_1),
                        "fromTime": from,
                    }),
                ]
            })
            .collect();
        let session = wire::session(&connection, asks);
        let mut heard: HashMap<String, Heard> = HashMap::new();
        let mut refused = None;
        let mut refusals = wire::Refusals::default();
        let answered = self.link.converse(&session, DEADLINE, &mut |text| {
            if let Some(error) = refusals.read(text) {
                refused = Some(error);
                return true;
            }
            for event in wire::events(text) {
                let Some(market) = wire::event_market(&event) else {
                    continue;
                };
                let entry = heard.entry(market.to_uppercase()).or_default();
                match event["eventType"].as_str() {
                    Some("Trade") => {
                        if let Some(price) = wire::number(&event["price"]) {
                            entry.price = Some((price, event["time"].as_i64().unwrap_or_default()));
                        }
                    }
                    Some("Candle") => {
                        if let Some((time, [.., close], _)) = wire::candle(&event) {
                            entry.closes.entry(time.div_euclid(DAY_MS)).or_insert(close);
                        }
                        entry.whole |= wire::ends_snapshot(&event);
                    }
                    _ => {}
                }
            }
            heard.len() == requests.len()
                && heard.values().all(|one| one.price.is_some() && one.whole)
        });
        if let Some(error) = refused {
            return Err(failed(error));
        }
        match answered {
            Err(Error::Silent) => {}
            other => other.map_err(failed)?,
        }
        let now = self.clock.now_ms();
        let quotes = requests
            .iter()
            .filter_map(|request| {
                let symbol = request.symbol.as_str();
                let one = heard.get(&symbol.to_uppercase())?;
                let (price, time_ms) = one.price?;
                let timed = time_ms > 0;
                let day = trade_day(symbol, if timed { time_ms } else { now });
                let previous = one.closes.range(..day).next_back().map(|(_, close)| *close);
                Some((
                    symbol.to_owned(),
                    SourceQuote {
                        price,
                        previous_day_price: previous,
                        timestamp_ms: timed.then_some(time_ms),
                        market_closed: timed && now - time_ms > OPEN_FOR_MS,
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        Ok(Fetched::from_quotes(quotes))
    }
}
