//! The socket's quotes, kept. Tiingo streams the top of the book, not candles, so each quote is
//! taken into the half hour it falls in, and that half hour is the archive's own: the first quote
//! of a half hour starts from what the archive holds of it (downloaded, or built from earlier
//! quotes), so the candle a chart is sent keeps the open, high and low of the whole half hour even
//! when the socket connected halfway through. The half hour is written back to the archive when the
//! next one begins and every [`STORE_EVERY_MS`] in between, so a quote is never kept only in
//! memory for long; a download of those days later replaces the candles quotes built.
//!
//! The price a day ago that a watchlist row measures its change against is read from the archive
//! too, once per half hour per pair.

use super::HALF_HOUR_MS;
use super::history::series;
use crate::ports::archive::CandleArchive;
use degenview_market_core::Kline;
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// How long the half hour a quote changed may stay unwritten.
const STORE_EVERY_MS: i64 = 10_000;

const DAY_MS: i64 = 86_400_000;

/// The forming half hour of each pair the sockets quote, shared by the chart and watchlist sockets.
pub(super) struct Ticks {
    archive: Arc<dyn CandleArchive>,
    pairs: Mutex<HashMap<String, Pair>>,
}

#[derive(Default)]
struct Pair {
    forming: Option<Kline>,
    stored_at: i64,
    /// The half hour a day before the one the price a day ago was read for, and that price.
    day_ago: Option<(i64, Option<f64>)>,
}

impl Ticks {
    pub(super) fn new(archive: Arc<dyn CandleArchive>) -> Self {
        Self {
            archive,
            pairs: Mutex::default(),
        }
    }

    /// Takes a quote of `price` for `symbol` at `at_ms` into its half hour, and returns that half
    /// hour as it now stands.
    pub(super) fn take(&self, symbol: &str, at_ms: i64, price: f64) -> Kline {
        let open_time = Grid::Forex.bucket_start_ms(Timeframe::MINUTE_30, at_ms);
        let mut pairs = lock(&self.pairs);
        let pair = pairs.entry(symbol.to_owned()).or_default();
        let finished = pair
            .forming
            .take_if(|forming| forming.open_time != open_time);
        if let Some(finished) = finished {
            self.keep(symbol, &finished);
        }
        let mut candle = match pair.forming.take() {
            Some(forming) => forming,
            None => self.held(symbol, open_time).unwrap_or(Kline {
                open_time,
                close_time: open_time + HALF_HOUR_MS - 1,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: 0.0,
            }),
        };
        candle.high = candle.high.max(price);
        candle.low = candle.low.min(price);
        candle.close = price;
        if at_ms - pair.stored_at >= STORE_EVERY_MS {
            self.keep(symbol, &candle);
            pair.stored_at = at_ms;
        }
        pair.forming = Some(candle.clone());
        candle
    }

    /// The close of `symbol` a day before `at_ms`: the newest kept half hour that opens before then.
    pub(super) fn day_ago(&self, symbol: &str, at_ms: i64) -> Option<f64> {
        let then = at_ms - DAY_MS;
        let bucket = Grid::Forex.bucket_start_ms(Timeframe::MINUTE_30, then);
        let mut pairs = lock(&self.pairs);
        let pair = pairs.entry(symbol.to_owned()).or_default();
        if let Some((read_for, price)) = pair.day_ago
            && read_for == bucket
        {
            return price;
        }
        let price = self
            .archive
            .candles(&series(symbol), 0, then + 1, 1)
            .ok()
            .and_then(|candles| candles.last().map(|candle| candle.close));
        pair.day_ago = Some((bucket, price));
        price
    }

    /// What the archive holds of the half hour of `symbol` that opens at `open_time`.
    fn held(&self, symbol: &str, open_time: i64) -> Option<Kline> {
        self.archive
            .candles(&series(symbol), open_time, open_time + 1, 1)
            .ok()?
            .pop()
    }

    /// Writes a half hour built from quotes to the archive. A failure costs only those quotes,
    /// which a later download replaces: a chart that reads the archive is told of the failure.
    fn keep(&self, symbol: &str, candle: &Kline) {
        let _ = self
            .archive
            .store(&series(symbol), std::slice::from_ref(candle), None);
    }
}
