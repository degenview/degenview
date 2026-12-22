//! Recent closes of markets, read in the background and kept for a while, so a tile, a watchlist
//! row or the symbol picker can draw them. One loader reads one span (a week, a month, the last
//! day).

use crate::model::session_stats::MarketHours;
use crate::service::{self};
use degenview_market::error::ProviderError;
use degenview_market_core::market::trend::{self, DayVolume, Trend};
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a span of days is shown before it is read again.
const FRESH_FOR: Duration = Duration::from_secs(10 * 60);
/// How long the last day is shown before it is read again.
const DAY_FRESH_FOR: Duration = Duration::from_secs(2 * 60);
/// The candles of the last day: 24 hours of them.
const DAY_CANDLE: Timeframe = Timeframe::MINUTE_15;
const DAY_CANDLES: u32 = 96;
/// How long a market that gave no closes is left alone.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);
/// Calendar days of the watchlist's month.
pub const MONTH_DAYS: u32 = 30;

struct Slot {
    /// What the last read found; `None` until the first one ends.
    trend: Option<Trend>,
    /// When the candles of those closes opened, for a span of days.
    opens: Vec<i64>,
    /// The volume the last daily read gave; a market may report none.
    volume: Option<DayVolume>,
    /// When that read ended (or began, before it has).
    at: Instant,
    reading: bool,
}

/// Where a loader's candles come from: the providers, or canned ones under test.
pub type Fetch = fn(DataSource, &str, Timeframe, u32) -> Result<Vec<Kline>, ProviderError>;

/// What a loader reads of each market.
/// What one read of a market gave.
struct Read {
    closes: Vec<f32>,
    /// When the candles of `closes` opened; empty where they are not one a day.
    opens: Vec<i64>,
    /// Only daily candles tell a day's volume.
    volume: Option<DayVolume>,
}

#[derive(Clone, Copy, Debug)]
enum Span {
    /// Daily closes of this many calendar days.
    Days(u32),
    /// The last day's opening price and 15-minute closes; a stock's last session.
    LastDay,
}

/// Shared with the reading threads, so cloning it is cheap and every clone sees the same closes.
#[derive(Clone)]
pub struct TrendLoader {
    span: Span,
    fetch: Fetch,
    slots: Arc<Mutex<HashMap<String, Slot>>>,
}

impl TrendLoader {
    /// A loader of `days` calendar days of daily closes, read through `fetch`.
    pub fn new(days: u32, fetch: Fetch) -> Self {
        Self::reading(Span::Days(days.max(2)), fetch)
    }

    /// A loader of the last day, for a chart beside a price and its change.
    pub fn last_day(fetch: Fetch) -> Self {
        Self::reading(Span::LastDay, fetch)
    }

    fn reading(span: Span, fetch: Fetch) -> Self {
        Self {
            span,
            fetch,
            slots: Arc::default(),
        }
    }

    /// What is known of one market.
    pub fn get(&self, key: &str) -> Option<Trend> {
        self.slots.lock().ok()?.get(key)?.trend.clone()
    }

    /// The market's newest daily volume and its average; `None` until read, from a loader of the
    /// last day, or for a market that reports no volume.
    pub fn volume(&self, key: &str) -> Option<DayVolume> {
        self.slots.lock().ok()?.get(key)?.volume
    }

    /// Like [`Self::request`] for one market whose read is only worth making while `wanted` says
    /// so when its turn comes: a market scrolled past is not fetched.
    pub fn request_if(
        &self,
        instrument: &InstrumentId,
        wanted: impl Fn() -> bool + Send + 'static,
        arrived: Arc<dyn Fn() + Send + Sync>,
    ) {
        let claimed = self.claim(std::slice::from_ref(instrument), Instant::now());
        if let Some(instrument) = claimed.into_iter().next() {
            self.read_in_background(instrument, wanted, arrived);
        }
    }

    /// Reads a claimed market on its provider's workers, unless it is no longer wanted by then.
    fn read_in_background(
        &self,
        instrument: InstrumentId,
        wanted: impl Fn() -> bool + Send + 'static,
        arrived: Arc<dyn Fn() + Send + Sync>,
    ) {
        let loader = self.clone();
        let (source, symbol) = (instrument.source, instrument.symbol.clone());
        service::work_queue::submit_for_market(source, &symbol, move || {
            if !wanted() {
                loader.release(&instrument.key());
                return;
            }
            let result = loader.read(&instrument);
            loader.finish(&instrument.key(), result, Instant::now());
            arrived();
        });
    }

    /// Gives up a read that was never made, so the next request makes it.
    fn release(&self, key: &str) {
        let Ok(mut slots) = self.slots.lock() else {
            return;
        };
        let Some(slot) = slots.get_mut(key) else {
            return;
        };
        if slot.trend.is_none() {
            slots.remove(key);
        } else {
            slot.reading = false;
        }
    }

    /// Asks again for the markets that gave nothing, without waiting out their pause: what was
    /// missing (a login, a network) may be there now.
    pub fn forget_unavailable(&self) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|_, slot| slot.reading || slot.trend != Some(Trend::Unavailable));
        }
    }

    /// What is known so far, by market key. A market still being read for the first time is not in it.
    pub fn snapshot(&self) -> HashMap<String, Trend> {
        self.collect(|slot| slot.trend.clone())
    }

    /// Like [`Self::snapshot`], of the newest `days` calendar days alone: a shorter span is a part
    /// of what has been read, so it is there at once and asks the provider for nothing.
    pub fn snapshot_of(&self, days: u32) -> HashMap<String, Trend> {
        self.collect(|slot| {
            Some(match slot.trend.as_ref()? {
                Trend::Ready(closes) => {
                    Trend::Ready(trend::cut_to_days(&slot.opens, closes, days).to_vec())
                }
                Trend::Unavailable => Trend::Unavailable,
            })
        })
    }

    fn collect(&self, trend: impl Fn(&Slot) -> Option<Trend>) -> HashMap<String, Trend> {
        let Ok(slots) = self.slots.lock() else {
            return HashMap::new();
        };
        slots
            .iter()
            .filter_map(|(key, slot)| Some((key.clone(), trend(slot)?)))
            .collect()
    }

    /// Starts reading every market of `wanted` that has no closes yet or whose closes have gone
    /// stale; `arrived` runs after each read (a repaint request).
    pub fn request(&self, wanted: &[InstrumentId], arrived: Arc<dyn Fn() + Send + Sync>) {
        for instrument in self.claim(wanted, Instant::now()) {
            self.read_in_background(instrument, || true, Arc::clone(&arrived));
        }
    }

    /// Marks the markets of `wanted` that need a read as being read, and returns them.
    fn claim(&self, wanted: &[InstrumentId], now: Instant) -> Vec<InstrumentId> {
        let Ok(mut slots) = self.slots.lock() else {
            return Vec::new();
        };
        let mut claimed = Vec::new();
        for instrument in wanted {
            let slot = slots.entry(instrument.key()).or_insert_with(|| Slot {
                trend: None,
                opens: Vec::new(),
                volume: None,
                at: now,
                reading: false,
            });
            let due = match &slot.trend {
                None => true,
                Some(Trend::Ready(_)) => now.duration_since(slot.at) >= self.fresh_for(),
                Some(Trend::Unavailable) => now.duration_since(slot.at) >= RETRY_AFTER,
            };
            if due && !slot.reading {
                slot.reading = true;
                claimed.push(instrument.clone());
            }
        }
        claimed
    }

    fn fresh_for(&self) -> Duration {
        match self.span {
            Span::Days(_) => FRESH_FOR,
            Span::LastDay => DAY_FRESH_FOR,
        }
    }

    /// Records what a read found. A failed refresh keeps the closes already shown.
    fn finish(&self, key: &str, result: Result<Read, ProviderError>, now: Instant) {
        let Ok(mut slots) = self.slots.lock() else {
            return;
        };
        let Some(slot) = slots.get_mut(key) else {
            return;
        };
        slot.reading = false;
        slot.at = now;
        if let Ok(read) = &result {
            slot.volume = read.volume;
        }
        match result {
            Ok(Read { closes, opens, .. }) if closes.len() >= 2 => {
                slot.trend = Some(Trend::Ready(closes));
                slot.opens = opens;
            }
            _ if matches!(slot.trend, Some(Trend::Ready(_))) => {}
            _ => slot.trend = Some(Trend::Unavailable),
        }
    }

    fn read(&self, instrument: &InstrumentId) -> Result<Read, ProviderError> {
        let symbol = instrument.canonical_symbol();
        let fetch = |timeframe, limit| (self.fetch)(instrument.source, &symbol, timeframe, limit);
        match self.span {
            // One more candle than the span has days, so a market that trades every day fills it.
            Span::Days(days) => fetch(Timeframe::DAY_1, days + 1).map(|bars| Read {
                closes: trend::within(&bars, days)
                    .map(|bar| bar.close as f32)
                    .collect(),
                opens: trend::within(&bars, days)
                    .map(|bar| bar.open_time)
                    .collect(),
                volume: trend::day_volume(&bars),
            }),
            Span::LastDay if instrument.source.restates_history(&symbol) => {
                newest_of_a_series(fetch).map(|closes| Read {
                    closes,
                    opens: Vec::new(),
                    volume: None,
                })
            }
            Span::LastDay => fetch(DAY_CANDLE, DAY_CANDLES).map(|bars| {
                let closes = match MarketHours::for_market(instrument.source, &symbol) {
                    MarketHours::UsStock | MarketHours::TorontoStock => {
                        trend::last_session_line(&bars)
                    }
                    MarketHours::ExchangeDays
                    | MarketHours::SaudiDays
                    | MarketHours::ColombianDays
                    | MarketHours::IndianDays => trend::last_utc_day_line(&bars),
                    _ => trend::last_day_line(&bars),
                };
                Read {
                    closes,
                    opens: Vec::new(),
                    volume: None,
                }
            }),
        }
    }
}

/// The newest closes of a custom series. It comes at its own pace, from ticks to a figure a
/// quarter, so what is drawn is its newest values however far apart, not the last day. A bar with
/// no value does not exist, so the shortest candle the series has gives exactly that: values far
/// apart are each a bar, and a busy feed shows its last day.
fn newest_of_a_series(
    fetch: impl Fn(Timeframe, u32) -> Result<Vec<Kline>, ProviderError>,
) -> Result<Vec<f32>, ProviderError> {
    let mut last = Ok(Vec::new());
    for timeframe in [
        DAY_CANDLE,
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
        Timeframe::MONTH_1,
    ] {
        last = fetch(timeframe, DAY_CANDLES)
            .map(|bars| bars.iter().map(|bar| bar.close as f32).collect::<Vec<_>>());
        if last.as_ref().is_ok_and(|closes| closes.len() >= 2) {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    fn market(symbol: &str) -> InstrumentId {
        InstrumentId::new(DataSource::Binance, symbol)
    }

    /// No read here reaches a provider.
    fn no_candles(
        _: DataSource,
        _: &str,
        _: Timeframe,
        _: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        Ok(Vec::new())
    }

    #[test]
    fn a_market_is_read_once_while_it_is_being_read() {
        let loader = TrendLoader::new(7, no_candles);
        let now = Instant::now();
        let wanted = [market("BTCUSDT"), market("btcusdt"), market("ETHUSDT")];
        let claimed = loader.claim(&wanted, now);
        assert_eq!(claimed.len(), 2, "two spellings of one market are one read");
        assert!(loader.claim(&wanted, now).is_empty());
        assert!(
            loader.snapshot().is_empty(),
            "nothing is shown before it arrives"
        );
    }

    #[test]
    fn closes_are_shown_then_read_again_when_stale() {
        let loader = TrendLoader::new(7, no_candles);
        let btc = market("BTCUSDT");
        let now = Instant::now();
        loader.claim(std::slice::from_ref(&btc), now);
        let read = Read {
            closes: vec![1.0, 2.0, 3.0],
            opens: Vec::new(),
            volume: None,
        };
        loader.finish(&btc.key(), Ok(read), now);
        assert_eq!(
            loader.snapshot().get(&btc.key()),
            Some(&Trend::Ready(vec![1.0, 2.0, 3.0]))
        );
        assert!(loader.claim(std::slice::from_ref(&btc), now).is_empty());
        let later = now + FRESH_FOR;
        assert_eq!(loader.claim(std::slice::from_ref(&btc), later).len(), 1);
        // The old closes stay on screen while the new ones are read, and survive a failed read.
        assert!(loader.snapshot().contains_key(&btc.key()));
        loader.finish(
            &btc.key(),
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Binance,
                "offline",
            )),
            later,
        );
        assert_eq!(
            loader.snapshot().get(&btc.key()),
            Some(&Trend::Ready(vec![1.0, 2.0, 3.0]))
        );
    }

    #[test]
    fn a_market_without_history_is_retried_later() {
        let loader = TrendLoader::new(7, no_candles);
        let market = market("NOPEUSDT");
        let now = Instant::now();
        loader.claim(std::slice::from_ref(&market), now);
        loader.finish(
            &market.key(),
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Binance,
                "unknown market",
            )),
            now,
        );
        assert_eq!(
            loader.snapshot().get(&market.key()),
            Some(&Trend::Unavailable)
        );
        assert!(loader.claim(std::slice::from_ref(&market), now).is_empty());
        assert_eq!(
            loader
                .claim(std::slice::from_ref(&market), now + RETRY_AFTER)
                .len(),
            1
        );
    }

    #[test]
    fn a_read_given_up_is_made_again_and_a_failed_one_forgotten_on_request() {
        let loader = TrendLoader::new(7, no_candles);
        let btc = market("BTCUSDT");
        let now = Instant::now();
        loader.claim(std::slice::from_ref(&btc), now);
        loader.release(&btc.key());
        assert_eq!(loader.claim(std::slice::from_ref(&btc), now).len(), 1);
        loader.finish(
            &btc.key(),
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Binance,
                "no key",
            )),
            now,
        );
        assert_eq!(loader.get(&btc.key()), Some(Trend::Unavailable));
        loader.forget_unavailable();
        assert_eq!(loader.get(&btc.key()), None);
        assert_eq!(loader.claim(std::slice::from_ref(&btc), now).len(), 1);
    }

    #[test]
    fn one_close_is_not_a_trend() {
        let loader = TrendLoader::new(7, no_candles);
        let market = market("BTCUSDT");
        let now = Instant::now();
        loader.claim(std::slice::from_ref(&market), now);
        let read = Read {
            closes: vec![5.0],
            opens: Vec::new(),
            volume: None,
        };
        loader.finish(&market.key(), Ok(read), now);
        assert_eq!(
            loader.snapshot().get(&market.key()),
            Some(&Trend::Unavailable)
        );
    }

    #[test]
    fn a_shorter_span_is_a_part_of_the_month_that_was_read() {
        fn month(
            _: DataSource,
            _: &str,
            _: Timeframe,
            limit: u32,
        ) -> Result<Vec<Kline>, ProviderError> {
            Ok((0..i64::from(limit))
                .map(|day| Kline {
                    open_time: day * 86_400_000,
                    close_time: (day + 1) * 86_400_000 - 1,
                    open: day as f64,
                    high: day as f64,
                    low: day as f64,
                    close: day as f64,
                    volume: 1.0,
                })
                .collect())
        }
        let loader = TrendLoader::new(MONTH_DAYS, month);
        let (btc, none) = (market("BTCUSDT"), market("NOPEUSDT"));
        let now = Instant::now();
        loader.claim(&[btc.clone(), none.clone()], now);
        loader.finish(&btc.key(), loader.read(&btc), now);
        assert!(
            !loader.snapshot_of(3).contains_key(&none.key()),
            "still read"
        );
        loader.finish(
            &none.key(),
            Err(ProviderError::refused(DataSource::Binance, "unknown")),
            now,
        );
        let closes = |days| match loader.snapshot_of(days).remove(&btc.key()) {
            Some(Trend::Ready(closes)) => closes,
            other => panic!("{other:?}"),
        };
        assert_eq!(closes(3), [28.0, 29.0, 30.0]);
        assert_eq!(closes(7).len(), 7);
        assert_eq!(loader.snapshot_of(MONTH_DAYS), loader.snapshot());
        assert_eq!(
            loader.snapshot_of(3).get(&none.key()),
            Some(&Trend::Unavailable)
        );
        assert!(
            loader.claim(std::slice::from_ref(&btc), now).is_empty(),
            "no span asks for a read of its own"
        );
    }

    #[test]
    fn a_series_is_drawn_at_a_spacing_it_has() {
        let bar = |close: f64| Kline {
            open_time: 0,
            close_time: 0,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        };
        // Monthly candles refuse anything shorter.
        let monthly = |timeframe: Timeframe, _| {
            if timeframe == Timeframe::MONTH_1 {
                Ok(vec![bar(1.0), bar(2.0)])
            } else {
                Err(ProviderError::refused(DataSource::Custom, "unsupported"))
            }
        };
        assert_eq!(newest_of_a_series(monthly).unwrap(), [1.0, 2.0]);
        // Ticks over two days are two daily bars but many short ones: the short ones are drawn.
        let ticks = |timeframe: Timeframe, _| {
            Ok(if timeframe == Timeframe::DAY_1 {
                vec![bar(1.0), bar(3.0)]
            } else {
                vec![bar(1.0), bar(2.0), bar(3.0)]
            })
        };
        assert_eq!(newest_of_a_series(ticks).unwrap(), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn a_session_that_has_just_opened_has_a_last_day() {
        fn first_candle(
            _: DataSource,
            _: &str,
            _: Timeframe,
            _: u32,
        ) -> Result<Vec<Kline>, ProviderError> {
            Ok(vec![Kline {
                open_time: 0,
                close_time: 899_999,
                open: 10.0,
                high: 11.0,
                low: 10.0,
                close: 11.0,
                volume: 1.0,
            }])
        }
        let loader = TrendLoader::last_day(first_candle);
        for source in [DataSource::Yahoo, DataSource::Binance] {
            let market = InstrumentId::new(source, "AAPL");
            let now = Instant::now();
            loader.claim(std::slice::from_ref(&market), now);
            let read = loader.read(&market);
            loader.finish(&market.key(), read, now);
            assert_eq!(
                loader.get(&market.key()),
                Some(Trend::Ready(vec![10.0, 11.0])),
                "{source:?}"
            );
        }
    }
}
