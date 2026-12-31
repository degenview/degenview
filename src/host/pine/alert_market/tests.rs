use super::*;
use crate::service::chart_series::ChartPublisher;
use degenview_market_core::Kline;
use degenview_market_core::lock::lock;
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<MarketKey>>,
    jobs: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
    subscriptions: Mutex<Vec<(Listing, Timeframe, Vec<VenueSymbol>)>>,
    failure: Mutex<Option<ErrorKind>>,
    can_page: bool,
    pages: Mutex<Vec<i64>>,
    /// `connect` opens a feed on a stream with no socket, held in `feeds`.
    live: bool,
}

impl Fake {
    fn complete(&self) {
        let pending = std::mem::take(&mut *lock(&self.jobs));
        for job in pending {
            job();
        }
    }
}

impl Backend for Fake {
    fn submit(&self, _: &MarketKey, job: Box<dyn FnOnce() + Send>) {
        lock(&self.jobs).push_back(job);
    }

    fn fetch(&self, key: &MarketKey, _: u32) -> Result<LiveCandles, ProviderError> {
        lock(&self.calls).push(key.clone());
        if let Some(error) = lock(&self.failure).clone() {
            return Err(ProviderError::new(key.market.listing(), error));
        }
        Ok(vec![candle(0, 3.0)].into())
    }

    fn page(&self, _: &MarketKey, end: i64, room: usize) -> Result<Vec<Kline>, ProviderError> {
        assert!((history::PAGE..=history::SCRIPT_DEPTH).contains(&room));
        lock(&self.pages).push(end);
        let count = history::PAGE as i64;
        Ok((-count..0)
            .map(|offset| candle(end + offset * 3_600_000, 3.0))
            .collect())
    }

    fn pages_back(&self, _: &MarketKey) -> bool {
        self.can_page
    }

    fn connect(
        &self,
        listing: Listing,
        base: Timeframe,
        symbols: Vec<VenueSymbol>,
        _: Option<Notify>,
    ) -> Option<LiveFeed> {
        lock(&self.subscriptions).push((listing, base, symbols.clone()));
        self.live
            .then(|| {
                LiveFeed::connect(
                    crate::service::live::idle_stream(),
                    listing,
                    symbols,
                    base,
                    Notify::new(|| {}),
                )
            })
            .flatten()
    }
}

fn candle(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 3_600_000 - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

fn bitcoin() -> MarketKey {
    MarketKey::new("BINANCE:BTCUSDT", Timeframe::HOUR_1).unwrap()
}

#[test]
fn one_hundred_alerts_share_one_history_one_stream_and_each_poll() {
    let key = bitcoin();
    for count in [1_usize, 10, 50, 100] {
        let backend = Arc::new(Fake::default());
        let mut market = AlertMarket::with_backend(backend.clone());
        let now = Instant::now();
        let keys = || std::iter::repeat_n(key.clone(), count);
        market.sync(keys(), now, None);
        assert_eq!(lock(&backend.jobs).len(), 1);
        backend.complete();
        market.sync(keys(), now, None);
        assert_eq!(market.snapshot(&key).unwrap().bars[0].close, 3.0);
        assert_eq!(lock(&backend.calls).len(), 1);
        assert_eq!(lock(&backend.subscriptions).len(), 1);

        market.sync(keys(), now + POLL, None);
        backend.complete();
        market.sync(keys(), now + POLL, None);
        assert_eq!(lock(&backend.calls).len(), 2);
        assert_eq!(lock(&backend.subscriptions).len(), 1);

        market.sync([], now + POLL, None);
        assert!(market.snapshot(&key).is_none());
        assert!(market.streams.is_empty());
    }
}

#[test]
fn distinct_markets_load_in_bounded_batches() {
    for count in [1_usize, 10, 50, 100] {
        let backend = Arc::new(Fake::default());
        let mut market = AlertMarket::with_backend(backend.clone());
        let now = Instant::now();
        let keys: Vec<_> = (0..count)
            .map(|number| {
                MarketKey::new(&format!("BINANCE:TEST{number}USDT"), Timeframe::HOUR_1).unwrap()
            })
            .collect();
        for _ in 0..count.div_ceil(MAX_IN_FLIGHT) {
            market.sync(keys.iter().cloned(), now, None);
            assert!(lock(&backend.jobs).len() <= MAX_IN_FLIGHT);
            backend.complete();
        }
        market.sync(keys.iter().cloned(), now, None);
        assert_eq!(lock(&backend.calls).len(), count);
        assert!(
            keys.iter()
                .all(|key| !market.snapshot(key).unwrap().bars.is_empty())
        );
        assert_eq!(market.streams.len(), 1);
        assert_eq!(market.streams.values().next().unwrap().symbols.len(), count);
        assert_eq!(lock(&backend.subscriptions).len(), 1);
    }
}

#[test]
fn an_open_chart_owns_the_fetch_and_the_last_chart_snapshot_survives_closing() {
    let key = MarketKey::new("BINANCE:SHAREDCHARTUSDT", Timeframe::HOUR_1).unwrap();
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    let chart = ChartPublisher::new(key.market.clone(), key.timeframe, now);
    market.sync(std::iter::repeat_n(key.clone(), 100), now, None);
    assert!(
        lock(&backend.jobs).is_empty(),
        "the chart's history is on the way"
    );
    chart.publish(
        now,
        &[candle(0, 3.0), candle(3_600_000, 4.0)],
        0,
        0,
        None,
        Default::default(),
        true,
    );
    market.sync([key.clone()], now, None);
    let before = market.snapshot(&key).unwrap();
    assert_eq!(before.bars[1].close, 4.0);
    assert!(market.streams.is_empty());

    drop(chart);
    market.sync([key.clone()], now, None);
    let while_loading = market.snapshot(&key).unwrap();
    assert!(Arc::ptr_eq(&before.bars, &while_loading.bars));
    assert_eq!(lock(&backend.jobs).len(), 1);
    assert_eq!(lock(&backend.subscriptions).len(), 1);
}

#[test]
fn a_chart_that_changes_feed_starts_the_alerts_history_over() {
    let key = MarketKey::new("BINANCE:FEEDCHARTUSDT", Timeframe::HOUR_1).unwrap();
    let mut market = AlertMarket::with_backend(Arc::new(Fake::default()));
    let now = Instant::now();
    let chart = ChartPublisher::new(key.market.clone(), key.timeframe, now);
    let bars = [candle(0, 3.0), candle(3_600_000, 4.0)];
    market.sync([key.clone()], now, None);
    chart.publish(now, &bars, 0, 1, None, Default::default(), true);
    market.sync([key.clone()], now, None);
    assert_eq!(market.snapshot(&key).unwrap().bars.len(), 2);

    // The same feed's newest bar alone keeps the older one; another feed's does not.
    chart.publish(now, &bars[1..], 0, 1, None, Default::default(), true);
    market.sync([key.clone()], now, None);
    assert_eq!(market.snapshot(&key).unwrap().bars.len(), 2);
    chart.publish(
        now,
        &[candle(3_600_000, 5.0)],
        0,
        2,
        None,
        Default::default(),
        true,
    );
    market.sync([key.clone()], now, None);
    let held = market.snapshot(&key).unwrap();
    assert_eq!((held.bars.len(), held.feed), (1, 2));
}

#[test]
fn a_chart_arriving_cancels_the_queued_alert_request_and_expiring_chart_releases_it() {
    let key = MarketKey::new("BINANCE:CHARTLEASEUSDT", Timeframe::HOUR_1).unwrap();
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    let chart = ChartPublisher::new(key.market.clone(), key.timeframe, now);
    market.sync([key.clone()], now, None);
    backend.complete();
    assert!(lock(&backend.calls).is_empty());
    market.sync([key], now + Duration::from_secs(3), None);
    backend.complete();
    assert_eq!(lock(&backend.calls).len(), 1);
    drop(chart);
}

#[test]
fn equal_spelling_shares_demand_while_distinct_timeframes_and_hours_do_not() {
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let key = bitcoin();
    let alias = MarketKey::new("binance:btc/usdt", key.timeframe).unwrap();
    assert_eq!(key, alias);
    let different = MarketKey::new("BINANCE:BTCUSDT", Timeframe::MINUTE_5).unwrap();
    let regular = MarketKey::new("ALPACA:AAPL", Timeframe::HOUR_1).unwrap();
    let extended = MarketKey::new("ALPACA:AAPL@extended", Timeframe::HOUR_1).unwrap();
    assert_ne!(regular, extended);

    market.sync(
        [key, alias, different, regular, extended],
        Instant::now(),
        None,
    );
    backend.complete();
    assert_eq!(lock(&backend.calls).len(), 4);
}

#[test]
fn alerts_share_failure_backoff_and_last_release_cancels_queued_work() {
    let key = bitcoin();
    let backend = Arc::new(Fake::default());
    *lock(&backend.failure) = Some(ErrorKind::RateLimited);
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    let keys = || std::iter::repeat_n(key.clone(), 100);
    market.sync(keys(), now, None);
    backend.complete();
    market.sync(keys(), now, None);
    market.sync(keys(), now + POLL, None);
    assert_eq!(
        market.snapshot(&key).unwrap().error.unwrap().kind,
        ErrorKind::RateLimited
    );
    assert!(lock(&backend.jobs).is_empty());
    market.sync(keys(), now + RETRY, None);
    assert_eq!(lock(&backend.jobs).len(), 1);
    market.sync([], now + RETRY, None);
    backend.complete();
    assert_eq!(lock(&backend.calls).len(), 1);
}

#[test]
fn a_hundred_alerts_share_the_chart_script_warmup_depth() {
    let key = bitcoin();
    let backend = Arc::new(Fake {
        can_page: true,
        ..Default::default()
    });
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    let keys = || std::iter::repeat_n(key.clone(), 100);
    market.sync(keys(), now, None);
    backend.complete();

    let depth_pages = (history::SCRIPT_DEPTH - 1).div_ceil(history::PAGE);
    for _ in 0..depth_pages {
        market.sync(keys(), now, None);
        assert!(market.snapshot(&key).unwrap().bars.is_empty());
        assert_eq!(lock(&backend.jobs).len(), 1);
        backend.complete();
    }
    market.sync(keys(), now, None);
    let snapshot = market.snapshot(&key).unwrap();
    assert!(snapshot.bars.len() >= history::SCRIPT_DEPTH);
    assert_eq!(snapshot.bars.last().unwrap().open_time, 0);
    assert_eq!(lock(&backend.calls).len(), 1);
    assert_eq!(lock(&backend.pages).len(), depth_pages);
    assert_eq!(lock(&backend.subscriptions).len(), 1);
}

#[test]
fn a_live_bar_neither_stands_in_for_the_history_nor_clears_why_it_failed() {
    let key = bitcoin();
    let backend = Arc::new(Fake::default());
    *lock(&backend.failure) = Some(ErrorKind::RateLimited);
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    backend.complete();
    market.sync([key.clone()], now, None);

    let series = market.series.get_mut(&key).unwrap();
    series.apply_live(&key, key.timeframe, &candle(0, 9.0), false, now, 1_000);
    let snapshot = market.snapshot(&key).unwrap();
    assert!(snapshot.bars.is_empty(), "an alert would read one bar");
    assert_eq!(snapshot.error.unwrap().kind, ErrorKind::RateLimited);
    assert_eq!(snapshot.freshness.as_of_ms, None);
}

#[test]
fn a_reconnected_socket_keeps_the_gap_until_rest_repairs_the_candles() {
    let key = bitcoin();
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    backend.complete();
    market.sync([key.clone()], now, None);
    let fetched_as_of = market.snapshot(&key).unwrap().freshness.as_of_ms;
    assert!(
        fetched_as_of.is_some(),
        "an answer is current as of its request"
    );
    let series = market.series.get_mut(&key).unwrap();
    series.note_gap(&key, fetched_as_of.unwrap());
    let pushed_at = fetched_as_of.unwrap() + 1_000;
    series.apply_live(&key, key.timeframe, &candle(0, 9.0), false, now, pushed_at);
    let broken = market.snapshot(&key).unwrap();
    assert_eq!(broken.error.unwrap().kind, ErrorKind::Interrupted);
    assert!(broken.freshness.gap);
    assert_eq!(broken.freshness.as_of_ms, Some(pushed_at));

    // Asked for after the break: the wall clock has moved on from the answer before it.
    std::thread::sleep(Duration::from_millis(2));
    market.sync([key.clone()], now + POLL, None);
    backend.complete();
    market.sync([key.clone()], now + POLL, None);
    let repaired = market.snapshot(&key).unwrap();
    assert!(repaired.error.is_none());
    assert!(!repaired.freshness.gap);
}

/// A feed with two markets on separate sockets: the break of one is a gap for that market, and
/// the other's candles keep being evaluated.
#[test]
fn a_broken_socket_gaps_only_its_own_market() {
    let (bitcoin, ether) = (
        bitcoin(),
        MarketKey::new("BINANCE:ETHUSDT", Timeframe::HOUR_1).unwrap(),
    );
    let backend = Arc::new(Fake {
        live: true,
        ..Fake::default()
    });
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    let keys = || [bitcoin.clone(), ether.clone()];
    market.sync(keys(), now, None);
    backend.complete();
    market.sync(keys(), now, None);
    let feed = market
        .streams
        .values()
        .find_map(|socket| socket.feed.as_ref())
        .expect("both markets are streamed");
    feed.break_connection_for_test(&["ETHUSDT"]);
    market.sync(keys(), now, None);
    assert!(!market.snapshot(&bitcoin).unwrap().freshness.gap);
    assert!(market.snapshot(&ether).unwrap().freshness.gap);
}

/// A request begun before the stream broke can still be answered afterwards with candles that
/// stop short of the break. Its answer does not repair the gap; only a later request does.
#[test]
fn an_answer_to_a_request_older_than_the_break_leaves_the_gap_open() {
    let key = bitcoin();
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    let asked_at = market.series.get(&key).unwrap().fetch_began_ms;
    assert!(asked_at > 0, "a request is out");
    market
        .series
        .get_mut(&key)
        .unwrap()
        .note_gap(&key, asked_at);
    backend.complete();
    market.sync([key.clone()], now, None);
    let stale = market.snapshot(&key).unwrap();
    assert!(stale.freshness.gap, "the answer pre-dates the break");
    assert_eq!(stale.error.unwrap().kind, ErrorKind::Interrupted);

    std::thread::sleep(Duration::from_millis(2));
    market.sync([key.clone()], now + POLL, None);
    backend.complete();
    market.sync([key.clone()], now + POLL, None);
    let repaired = market.snapshot(&key).unwrap();
    assert!(!repaired.freshness.gap);
    assert!(repaired.error.is_none());
}

/// A failed request leaves the bars as they were and says how old they are; it is no gap.
#[test]
fn a_failed_refresh_keeps_the_bars_and_their_age() {
    let key = bitcoin();
    let backend = Arc::new(Fake::default());
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    backend.complete();
    market.sync([key.clone()], now, None);
    let before = market.snapshot(&key).unwrap();
    *lock(&backend.failure) = Some(ErrorKind::RateLimited);
    market.sync([key.clone()], now + POLL, None);
    backend.complete();
    market.sync([key.clone()], now + POLL, None);
    let after = market.snapshot(&key).unwrap();
    assert_eq!(after.error.unwrap().kind, ErrorKind::RateLimited);
    assert!(Arc::ptr_eq(&before.bars, &after.bars));
    assert_eq!(after.freshness, before.freshness);
    assert!(!after.freshness.gap);
}

#[test]
fn a_page_of_another_feed_is_not_put_before_the_alerts_candles() {
    let key = bitcoin();
    let backend = Arc::new(Fake {
        can_page: true,
        ..Default::default()
    });
    let mut market = AlertMarket::with_backend(backend.clone());
    let now = Instant::now();
    market.sync([key.clone()], now, None);
    backend.complete();
    market.sync([key.clone()], now, None);
    let series = market.series.get_mut(&key).unwrap();
    series.pending.as_mut().expect("a page is out").feed = u64::MAX;
    backend.complete();
    market.sync([key.clone()], now, None);
    let series = &market.series[&key];
    assert_eq!(series.snapshot.bars.len(), 1, "the page is dropped");
    assert!(series.pending.is_some(), "and asked for again");
}
