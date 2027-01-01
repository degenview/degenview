//! Watchlist prices: the program's latest trade of each share and the close before it, one call
//! for a round. A share it has no price for (not listed, or no subscription) is left out of the
//! answer, so it is shown as having none.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::error::ProviderError;
use crate::ports::gateway::{BarsRequest, Gateway, Stamp};
use crate::venue::quotes::{Background, Fetched, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedTrade, SourceQuote};
use degenview_market_core::market::session::{self, SessionMode};
use degenview_market_core::{DataSource, Timeframe, lock::lock};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The most shares priced in one round: the program lets a connection hold some 100 prices.
const BATCH: usize = 50;

impl QuoteSource for Ibkr {
    fn batch_size(&self, _market: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let tickers: Vec<String> = requests
            .iter()
            .map(|request| wire::ticker(request.symbol.as_str()))
            .collect();
        let asked: Vec<&str> = tickers.iter().map(String::as_str).collect();
        let prices = self.gateway.prices(&asked).map_err(provider_error)?;
        let by_ticker: HashMap<String, _> = prices
            .into_iter()
            .map(|price| (price.ticker.clone(), price))
            .collect();
        let now = self.clock.now_ms();
        // Drop completed breaks together. The Friday close remains current
        // through Monday pre-market (or later after a holiday).
        lock(&self.closes)
            .retain(|(_, day), _| now < session::next_open_ms(session::close_ms(*day)));
        let mut pending = Pending {
            closes: self.closes.clone(),
            wanted: Vec::new(),
        };
        let quotes = requests
            .iter()
            .zip(&tickers)
            .filter_map(|(request, ticker)| {
                let price = by_ticker.get(ticker)?;
                let extended = price
                    .at_ms
                    .filter(|_| {
                        price.closed && DataSource::Ibkr.has_extended_hours(request.symbol.as_str())
                    })
                    .and_then(|at| pending.extended(ticker, price.last, at, now));
                Some((
                    request.symbol.as_str().to_owned(),
                    SourceQuote {
                        price: price.last,
                        previous_day_price: price.previous_close,
                        timestamp_ms: Some(price.at_ms.unwrap_or(now)),
                        trade_time_unknown: price.at_ms.is_none(),
                        extended,
                        market_closed: price.closed,
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        let mut fetched = Fetched::from_quotes(quotes);
        if !pending.wanted.is_empty() {
            let gateway = self.gateway.clone();
            fetched.background = Some(Background::new(move || pending.read(gateway.as_ref())));
        }
        Ok(fetched)
    }
}

// A Close tick does not identify its trading date. Read dated regular bars
// once per break instead, without holding up the watchlist or a live chart.
#[derive(Clone, Copy)]
pub(super) struct Close {
    regular: f64,
    previous: Option<f64>,
}

type Key = (String, i64);
pub(super) type Closes = Arc<Mutex<HashMap<Key, Option<Close>>>>;

struct Pending {
    closes: Closes,
    wanted: Vec<Key>,
}

impl Pending {
    fn extended(&mut self, ticker: &str, price: f64, at: i64, now: i64) -> Option<ExtendedQuote> {
        let trade = ExtendedTrade::pre_or_post(price, at, now)?;
        let day = session::local_day(trade.regular_close_ms);
        let mut closes = lock(&self.closes);
        let close = (*closes
            .entry((ticker.to_owned(), day))
            .or_insert_with_key(|key| {
                self.wanted.push(key.clone());
                None
            }))?;
        Some(ExtendedQuote {
            session: trade.session,
            price,
            timestamp_ms: at,
            regular_close: close.regular,
            previous_close: close.previous,
            regular_close_ms: trade.regular_close_ms,
        })
    }

    fn read(&self, gateway: &dyn Gateway) {
        for key @ (ticker, day) in &self.wanted {
            let Ok(bars) = gateway.bars(&BarsRequest {
                ticker,
                length: Timeframe::DAY_1,
                session: SessionMode::Regular,
                before_ms: Some(session::close_ms(*day) + 1000),
                count: 2,
            }) else {
                continue;
            };
            let mut prices = bars.iter().rev().filter_map(|bar| match bar.stamp {
                Stamp::Day(date) if date <= *day && bar.close.is_finite() && bar.close > 0.0 => {
                    Some((date, bar.close))
                }
                _ => None,
            });
            if let Some((date, regular)) = prices.next()
                && date == *day
            {
                let previous = prices.find(|(date, _)| date < day).map(|(_, price)| price);
                lock(&self.closes).insert(key.clone(), Some(Close { regular, previous }));
            }
        }
    }
}

// Release unfilled claims even when a queued job is dropped.
impl Drop for Pending {
    fn drop(&mut self) {
        if self.wanted.is_empty() {
            return;
        }
        let mut closes = lock(&self.closes);
        for key in &self.wanted {
            if matches!(closes.get(key), Some(None)) {
                closes.remove(key);
            }
        }
    }
}
