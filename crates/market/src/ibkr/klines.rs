//! Interactive Brokers' bars: minutes to the half hour, and days.
//!
//! The program answers the bars that end at a moment, counted in trading time, and is asked for
//! more than are wanted so that a holiday cannot leave a page short of its count (`wire`): a page
//! that comes back short is the start of the share's history. A bar of minutes is stamped where it
//! opens; a day carries its trading date, which is put at the UTC midnight of that date, as the
//! other stock sources' days are.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::candles::normalize;
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::gateway::{Bar, BarsRequest, Stamp};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;

const PAGING: Paging = Paging {
    // A page of the shortest bars is five sessions: one request, a second or less on this computer.
    page: 2_000,
    // Some 130 sessions of minutes, or every day there is.
    max_candles: 50_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

struct Klines<'a> {
    venue: &'a Ibkr,
    session: degenview_market_core::market::session::SessionMode,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Ibkr;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let ticker = wire::ticker(id);
        let request = BarsRequest {
            ticker: &ticker,
            length: base,
            session: self.session,
            before_ms: before,
            count: limit,
        };
        let bars = match self.venue.gateway.bars(&request) {
            Ok(bars) => bars,
            // Nothing before what was held: the start of the history, not a failure.
            Err(error) if before.is_some() && is_no_data(&error) => return Ok(Vec::new()),
            Err(error) => return Err(provider_error(error)),
        };
        let mut candles = normalize(
            bars.into_iter()
                .filter_map(|bar| kline(bar, base))
                .collect(),
        );
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

fn is_no_data(error: &crate::ports::gateway::Error) -> bool {
    provider_error(error.clone()).kind == ErrorKind::NoData
}

/// A bar as a candle of `length`, or `None` for one with a price that is no number.
fn kline(bar: Bar, length: Timeframe) -> Option<Kline> {
    let open_time = match bar.stamp {
        Stamp::Instant(ms) => ms,
        Stamp::Day(days) => days.checked_mul(DAY_MS)?,
    };
    [bar.open, bar.high, bar.low, bar.close]
        .iter()
        .all(|price| price.is_finite())
        .then_some(Kline {
            open_time,
            close_time: open_time.checked_add(length.nominal_ms() - 1)?,
            open: bar.open,
            high: bar.high,
            low: bar.low,
            close: bar.close,
            volume: bar.volume.filter(|volume| *volume >= 0.0).unwrap_or(0.0),
        })
}

impl CandleSource for Ibkr {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let symbol = request.symbol.clone().for_timeframe(request.timeframe);
        let endpoint = Klines {
            venue: self,
            session: symbol.session(),
        };
        kline_endpoint::candles(
            &endpoint,
            self.clock.now_ms(),
            &CandleRequest {
                symbol: &symbol,
                ..*request
            },
        )
    }
}
