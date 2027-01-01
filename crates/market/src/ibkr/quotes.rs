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
        let mut pending = Vec::new();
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
                    .and_then(|at| self.extended(ticker, price.last, at, now, &mut pending));
                Some((
                    request.symbol.as_str().to_owned(),
                    SourceQuote {
                        price: price.last,
                        previous_day_price: price.previous_close,
                        timestamp_ms: Some(price.at_ms.unwrap_or(now)),
                        trade_time_unknown: price.at_ms.is_none(),
                        feed_delay: price
                            .delayed
                            .then_some(std::time::Duration::from_secs(15 * 60)),
                        extended,
                        market_closed: price.closed,
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        let mut fetched = Fetched::from_quotes(quotes);
        if !pending.is_empty() {
            fetched.background = Some(Background::batch(pending.into_iter().map(|claim| {
                let gateway = self.gateway.clone();
                let clock = self.clock.clone();
                move || claim.read(gateway.as_ref(), clock.as_ref())
            })));
        }
        Ok(fetched)
    }
}

// A Close tick does not identify its trading date. Read dated regular bars
// once per break instead, without holding up the watchlist or a live chart.
type Key = (String, i64);
pub(super) type Closes = Arc<Mutex<HashMap<Key, Close>>>;

#[derive(Clone, Copy)]
pub(super) enum Close {
    Pending,
    RetryAt(i64),
    Ready { regular: f64, previous: Option<f64> },
}

struct Claim {
    closes: Closes,
    key: Key,
}

impl Ibkr {
    fn extended(
        &self,
        ticker: &str,
        price: f64,
        at: i64,
        now: i64,
        pending: &mut Vec<Claim>,
    ) -> Option<ExtendedQuote> {
        let trade = ExtendedTrade::outside_regular(price, at, now)?;
        let key = (
            ticker.to_owned(),
            session::local_day(trade.regular_close_ms),
        );
        let mut closes = lock(&self.closes);
        match closes.get(&key).copied() {
            Some(Close::Pending) => None,
            Some(Close::RetryAt(retry)) if now < retry => None,
            Some(Close::Ready { regular, previous }) => Some(ExtendedQuote {
                session: trade.session,
                price,
                timestamp_ms: at,
                regular_close: regular,
                previous_close: previous,
                regular_close_ms: trade.regular_close_ms,
            }),
            _ => {
                closes.insert(key.clone(), Close::Pending);
                pending.push(Claim {
                    closes: self.closes.clone(),
                    key,
                });
                None
            }
        }
    }
}

impl Claim {
    fn read(self, gateway: &dyn Gateway, clock: &dyn crate::ports::clock::Clock) {
        let (ticker, day) = &self.key;
        let close_ms = session::close_ms(*day);
        if clock.now_ms() >= session::next_open_ms(close_ms) {
            return;
        }
        let bars = gateway.bars(&BarsRequest {
            ticker,
            length: Timeframe::DAY_1,
            session: SessionMode::Regular,
            before_ms: Some(close_ms + 1000),
            count: 2,
        });
        let mut prices = bars
            .iter()
            .flat_map(|rows| rows.iter())
            .rev()
            .filter_map(|bar| match bar.stamp {
                Stamp::Day(date) if date <= *day && bar.close.is_finite() && bar.close > 0.0 => {
                    Some((date, bar.close))
                }
                _ => None,
            });
        let result = match prices.next() {
            Some((date, regular)) if date == *day => Close::Ready {
                regular,
                previous: prices.find(|(date, _)| date < day).map(|(_, price)| price),
            },
            // A failed request or a daily bar still awaiting publication must
            // not spend a history request on every watchlist refresh.
            _ => Close::RetryAt(clock.now_ms() + 60_000),
        };
        if let Some(state) = lock(&self.closes).get_mut(&self.key) {
            *state = result;
        }
    }
}

// A queued job dropped without running leaves the next poll free to claim it.
impl Drop for Claim {
    fn drop(&mut self) {
        let mut closes = lock(&self.closes);
        if matches!(closes.get(&self.key), Some(Close::Pending)) {
            closes.remove(&self.key);
        }
    }
}
