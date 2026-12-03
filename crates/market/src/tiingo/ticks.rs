//! The socket's quotes, kept. Tiingo streams the top of the book, not candles, so each quote is
//! taken into the half hour it falls in, and that half hour is the archive's own: the first quote
//! of a half hour starts from what the archive holds of it (downloaded, or built from earlier
//! quotes), so the candle a chart is sent keeps the open, high and low of the whole half hour even
//! when the socket connected halfway through.
//!
//! The archive is the one copy of a candle. What is held here is only the quotes not yet written,
//! which are **merged into** what the archive holds by then, never put in its place: a half hour a
//! download has covered whole is the provider's own and is left alone, and one it covered in part
//! keeps its close if the download is newer than the quotes. Quotes are written when the half hour
//! ends, when the socket was silent for [`UNBROKEN_MS`], and every [`STORE_EVERY_MS`] in between,
//! so a quote is never kept only in memory for long.
//!
//! This also remembers how far the quotes have followed each pair: when its newest written price
//! was quoted (a watchlist price is only as new as that), and up to when the quotes have continued
//! a download without a break (a pair so followed needs no catching up, `history`).
//!
//! The price a day ago that a watchlist row measures its change against is read from the archive
//! too, once per half hour per pair.

use super::HALF_HOUR_MS;
use super::history::series;
use crate::ports::archive::CandleArchive;
use crate::ports::diagnostics::Diagnostics;
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How long the half hour a quote changed may stay unwritten.
const STORE_EVERY_MS: i64 = 10_000;

/// The longest silence quotes may hold and still follow a pair without a break.
pub(super) const UNBROKEN_MS: i64 = 5 * 60_000;

/// The most open market there may be between a kept price and the instant a day ago it stands in
/// for. A weekend is closed, so Friday's close still answers for Sunday.
const DAY_AGO_SLACK_MS: i64 = 4 * 3_600_000;

const DAY_MS: i64 = 86_400_000;

/// The forming half hour of each pair the sockets quote, shared by the chart and watchlist sockets.
pub(super) struct Ticks {
    archive: Arc<dyn CandleArchive>,
    pairs: Mutex<HashMap<String, Pair>>,
    diagnostics: Arc<dyn Diagnostics>,
    /// Whether the last write failed: said once, not at every quote.
    failing: AtomicBool,
}

#[derive(Default)]
struct Pair {
    forming: Option<Forming>,
    stored_at: i64,
    /// When the newest price written from a quote was quoted.
    priced_at: Option<i64>,
    /// Up to when quotes have continued a download without a break.
    followed_to: Option<i64>,
    /// The half hour a day before the one the price a day ago was read for, and that price.
    day_ago: Option<(i64, f64)>,
}

/// The half hour being quoted.
struct Forming {
    open_time: i64,
    /// What the archive held of it when last read.
    held: Option<Kline>,
    /// The quotes taken since.
    unwritten: Option<Quotes>,
    /// When the last quote was taken, whether or not it has been written: a read may write it at
    /// any time, and the silence after it counts just the same.
    quoted_at: i64,
}

#[derive(Clone, Copy)]
struct Quotes {
    first_at: i64,
    last_at: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
}

impl Quotes {
    fn first(at_ms: i64, price: f64) -> Self {
        Self {
            first_at: at_ms,
            last_at: at_ms,
            open: price,
            high: price,
            low: price,
            close: price,
        }
    }

    fn add(&mut self, at_ms: i64, price: f64) {
        self.first_at = self.first_at.min(at_ms);
        self.last_at = self.last_at.max(at_ms);
        self.high = self.high.max(price);
        self.low = self.low.min(price);
        self.close = price;
    }

    /// The half hour that opens at `open_time` with these quotes taken into `held`.
    fn into_candle(self, open_time: i64, held: Option<&Kline>) -> Kline {
        let mut candle = held.cloned().unwrap_or(Kline {
            open_time,
            close_time: open_time + HALF_HOUR_MS - 1,
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: 0.0,
        });
        candle.high = candle.high.max(self.high);
        candle.low = candle.low.min(self.low);
        candle.close = self.close;
        candle
    }
}

impl Ticks {
    pub(super) fn new(archive: Arc<dyn CandleArchive>, diagnostics: Arc<dyn Diagnostics>) -> Self {
        Self {
            archive,
            pairs: Mutex::default(),
            diagnostics,
            failing: AtomicBool::new(false),
        }
    }

    /// Takes a quote of `price` for `symbol` at `at_ms` into its half hour, and returns that half
    /// hour as it now stands.
    pub(super) fn take(&self, symbol: &str, at_ms: i64, price: f64) -> Kline {
        let open_time = Grid::Forex.bucket_start_ms(Timeframe::MINUTE_30, at_ms);
        let mut pairs = lock(&self.pairs);
        let pair = pairs.entry(symbol.to_owned()).or_default();
        let over = pair.forming.as_ref().is_some_and(|forming| {
            forming.open_time != open_time || at_ms - forming.quoted_at > UNBROKEN_MS
        });
        if over {
            self.write(symbol, pair);
            pair.forming = None;
        }
        let forming = pair.forming.get_or_insert_with(|| Forming {
            open_time,
            held: self.held(symbol, open_time),
            unwritten: None,
            quoted_at: at_ms,
        });
        forming.quoted_at = forming.quoted_at.max(at_ms);
        let quotes = match forming.unwritten {
            Some(mut quotes) => {
                quotes.add(at_ms, price);
                quotes
            }
            None => Quotes::first(at_ms, price),
        };
        forming.unwritten = Some(quotes);
        let candle = quotes.into_candle(open_time, forming.held.as_ref());
        if at_ms - pair.stored_at >= STORE_EVERY_MS {
            self.write(symbol, pair);
            pair.stored_at = at_ms;
        }
        candle
    }

    /// Writes the quotes of `symbol` still held back. Quotes are written as the next one arrives,
    /// so the last before a silence would otherwise stay here while the archive, which charts and
    /// watchlists read, still said what came before.
    pub(super) fn flush(&self, symbol: &str) {
        if let Some(pair) = lock(&self.pairs).get_mut(symbol) {
            self.write(symbol, pair);
        }
    }

    /// Forgets what is held of every pair, for an archive that was emptied.
    pub(super) fn forget(&self) {
        lock(&self.pairs).clear();
    }

    /// When the newest price written from a quote of `symbol` was quoted.
    pub(super) fn priced_at(&self, symbol: &str) -> Option<i64> {
        lock(&self.pairs).get(symbol)?.priced_at
    }

    /// Up to when quotes have continued a download of `symbol` without a break.
    pub(super) fn followed_to(&self, symbol: &str) -> Option<i64> {
        lock(&self.pairs).get(symbol)?.followed_to
    }

    /// The close of `symbol` a day before `at_ms`: the newest kept half hour that opens before
    /// then, unless the market traded for long between it and then (the archive has a hole there).
    pub(super) fn day_ago(&self, symbol: &str, at_ms: i64) -> Option<f64> {
        let then = at_ms - DAY_MS;
        // The half hour looked for, which is what the answer can be remembered by: a `then` on a
        // boundary asks for the one before it.
        let bucket = Grid::Forex.bucket_start_ms(Timeframe::MINUTE_30, then - 1);
        let mut pairs = lock(&self.pairs);
        let pair = pairs.entry(symbol.to_owned()).or_default();
        if let Some((read_for, price)) = pair.day_ago
            && read_for == bucket
        {
            return Some(price);
        }
        let price = self
            .archive
            .candles(&series(symbol), 0, then, 1)
            .ok()
            .and_then(|candles| candles.into_iter().next_back())
            .filter(|candle| forex::open_between(candle.close_time + 1, then) <= DAY_AGO_SLACK_MS)
            .map(|candle| candle.close);
        // Only a price is remembered: a download may yet fill the hole.
        pair.day_ago = price.map(|price| (bucket, price));
        price
    }

    /// What the archive holds of the half hour of `symbol` that opens at `open_time`.
    fn held(&self, symbol: &str, open_time: i64) -> Option<Kline> {
        self.archive
            .candles(&series(symbol), open_time, open_time + 1, 1)
            .ok()?
            .pop()
    }

    /// Merges the unwritten quotes of `pair`'s half hour into what the archive holds of it now. A
    /// failure keeps them for the next write; a chart that reads the archive is told of it.
    fn write(&self, symbol: &str, pair: &mut Pair) {
        let Some(forming) = &mut pair.forming else {
            return;
        };
        let Some(quotes) = forming.unwritten else {
            return;
        };
        let open_time = forming.open_time;
        let mut downloaded_to = None;
        // What the half hour holds afterwards, and whether the quotes went into it.
        let mut stands = None;
        let mut merged = false;
        let written = self
            .archive
            .merge(&series(symbol), open_time, &mut |held, coverage| {
                downloaded_to = coverage.map(|coverage| coverage.end_ms);
                // A half hour downloaded whole is the provider's own: quotes add nothing to it.
                if downloaded_to.is_some_and(|end| end >= open_time + HALF_HOUR_MS) {
                    stands = held.cloned();
                    return None;
                }
                let mut candle = quotes.into_candle(open_time, held);
                if let Some(held) = held
                    && downloaded_to.is_some_and(|end| end > quotes.last_at)
                {
                    candle.close = held.close;
                }
                stands = Some(candle.clone());
                merged = true;
                Some(candle)
            });
        if let Err(error) = written {
            if !self.failing.swap(true, Ordering::Relaxed) {
                self.diagnostics.note(
                    DataSource::Tiingo,
                    &format!("quotes of {symbol} could not be kept: {error}"),
                );
            }
            return;
        }
        if !merged {
            forming.held = stands;
            forming.unwritten = None;
            return;
        }
        self.failing.store(false, Ordering::Relaxed);
        forming.held = stands;
        forming.unwritten = None;
        pair.priced_at = pair.priced_at.max(Some(quotes.last_at));
        // Quotes follow a pair only from where a download, or the quotes before, left off.
        let known_to = downloaded_to.map(|end| end.max(pair.followed_to.unwrap_or(end)));
        // Trading time: the weekend between Friday's last quote and Sunday's first is no break.
        if known_to.is_some_and(|known| forex::open_between(known, quotes.first_at) <= UNBROKEN_MS)
        {
            pair.followed_to = pair.followed_to.max(Some(quotes.last_at));
        }
    }
}
