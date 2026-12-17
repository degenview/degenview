//! The disk cache over a temporary directory and a fake provider: nothing here reaches the
//! network or the app's own cache folder.

use super::*;
use degenview_market::error::{ErrorKind, ProviderError};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

const H: i64 = 3_600_000;
/// An hour boundary in November 2023.
const T0: i64 = 472_222 * H;
const TF: Timeframe = Timeframe::HOUR_1;
const BIG: usize = 1_000_000;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dv-hcache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A cache in a fresh temporary folder that takes every venue to page without limit.
fn cache_at(name: &str) -> HistoryCache {
    HistoryCache::new(temp_dir(name)).paging_whole_by(Arc::new(|_| true))
}

fn bar(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + H,
        open: close,
        high: close + 1.0,
        low: close - 1.0,
        close,
        volume: 10.0,
    }
}

/// A provider of hourly bars from `listed` on, each bar's close its hour number plus `shift`; it
/// keeps the requests it served.
struct Fake {
    listed: i64,
    /// The provider has no bar opening at or after this yet (it lags).
    until: AtomicI64,
    /// It answers at most this many bars, whatever `max` asked (a venue that pages no further).
    cap: Mutex<usize>,
    shift: Mutex<f64>,
    calls: Mutex<Vec<(i64, i64, usize)>>,
}

impl Fake {
    fn new(listed: i64) -> Arc<Self> {
        Arc::new(Self {
            listed,
            until: AtomicI64::new(i64::MAX),
            cap: Mutex::new(usize::MAX),
            shift: Mutex::new(0.0),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn fetch(self: &Arc<Self>) -> RangeFetch {
        let fake = Arc::clone(self);
        Arc::new(move |_, _, timeframe, start, end, max| {
            fake.calls.lock().unwrap().push((start, end, max));
            let step = timeframe.nominal_ms();
            let shift = *fake.shift.lock().unwrap();
            let end = end.min(fake.until.load(Ordering::SeqCst));
            let max = max.min(*fake.cap.lock().unwrap());
            let first = start.max(fake.listed).div_euclid(step) * step;
            let first = if first < start { first + step } else { first };
            let mut bars: Vec<Kline> = (0..)
                .map(|n| first + n * step)
                .take_while(|time| *time < end)
                .map(|time| bar(time, (time / H) as f64 + shift))
                .collect();
            let excess = bars.len().saturating_sub(max);
            bars.drain(..excess);
            Ok(bars)
        })
    }

    fn calls(&self) -> Vec<(i64, i64, usize)> {
        self.calls.lock().unwrap().clone()
    }
}

struct Clock(Arc<AtomicI64>);

impl Clock {
    fn at(now: i64) -> Self {
        Self(Arc::new(AtomicI64::new(now)))
    }

    fn set(&self, now: i64) {
        self.0.store(now, Ordering::SeqCst);
    }

    fn source(&self) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        let now = Arc::clone(&self.0);
        Arc::new(move || now.load(Ordering::SeqCst))
    }
}

/// A day after the fake's bars: every bar asked for in the tests has closed.
fn later() -> Clock {
    Clock::at(T0 + 1_000 * H)
}

fn cached(cache: &HistoryCache, fake: &Arc<Fake>, refresh: bool, clock: &Clock) -> RangeFetch {
    cached_range_fetch_at(cache.clone(), fake.fetch(), refresh, clock.source())
}

fn get(fetch: &RangeFetch, start: i64, end: i64, max: usize) -> Vec<Kline> {
    fetch(DataSource::Binance, "BTCUSDT.P", TF, start, end, max).expect("bars")
}

fn opens(bars: &[Kline]) -> Vec<i64> {
    bars.iter().map(|bar| (bar.open_time - T0) / H).collect()
}

fn stored(cache: &HistoryCache) -> Covered<Kline> {
    cache
        .read_candles(DataSource::Binance, "BTCUSDT.P", TF)
        .expect("readable")
        .expect("a file")
}

#[test]
fn a_second_request_reads_the_cache_without_the_network() {
    let cache = cache_at("second");
    let fake = Fake::new(0);
    let clock = later();
    let first = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls().len(), 1);
    let second = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(
        fake.calls().len(),
        1,
        "the second request reached the provider"
    );
    assert_eq!(first, second);
    assert_eq!(opens(&second), (0..10).collect::<Vec<_>>());
    // A part of the covered range is served too.
    let part = get(
        &cached(&cache, &fake, false, &clock),
        T0 + 3 * H,
        T0 + 5 * H,
        BIG,
    );
    assert_eq!(opens(&part), vec![3, 4]);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn only_the_missing_tail_is_fetched() {
    let cache = cache_at("tail");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 15 * H, BIG);
    assert_eq!(fake.calls()[1], (T0 + 10 * H, T0 + 15 * H, BIG));
    assert_eq!(fake.calls().len(), 2);
    assert_eq!(opens(&bars), (0..15).collect::<Vec<_>>());
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 15 * H));
    assert_eq!(opens(&file.records), (0..15).collect::<Vec<_>>());
}

#[test]
fn only_the_missing_head_is_fetched() {
    let cache = cache_at("head");
    let fake = Fake::new(0);
    let clock = later();
    get(
        &cached(&cache, &fake, false, &clock),
        T0 + 5 * H,
        T0 + 10 * H,
        BIG,
    );
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls()[1], (T0, T0 + 5 * H, BIG));
    assert_eq!(fake.calls().len(), 2);
    assert_eq!(opens(&bars), (0..10).collect::<Vec<_>>());
}

#[test]
fn both_ends_are_fetched_when_the_request_spans_the_covered_range() {
    let cache = cache_at("both");
    let fake = Fake::new(0);
    let clock = later();
    get(
        &cached(&cache, &fake, false, &clock),
        T0 + 5 * H,
        T0 + 10 * H,
        BIG,
    );
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    assert_eq!(
        fake.calls()[1..],
        [(T0, T0 + 5 * H, BIG), (T0 + 10 * H, T0 + 12 * H, BIG)]
    );
    assert_eq!(opens(&bars), (0..12).collect::<Vec<_>>());
}

#[test]
fn an_unclosed_last_bar_is_not_stored() {
    let cache = cache_at("unclosed");
    let fake = Fake::new(0);
    // Half way through the bar that opens at T0 + 10h.
    let clock = Clock::at(T0 + 10 * H + H / 2);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 11 * H, BIG);
    assert_eq!(opens(&bars), (0..10).collect::<Vec<_>>());
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 10 * H));
    assert_eq!(file.records.len(), 10);
    // Up to the forming bar, the file serves.
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls().len(), 1);
    // Once it has closed, only it and what follows are fetched.
    clock.set(T0 + 12 * H);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    assert_eq!(fake.calls()[1], (T0 + 10 * H, T0 + 12 * H, BIG));
    assert_eq!(opens(&bars), (0..12).collect::<Vec<_>>());
}

#[test]
fn an_empty_range_before_listing_is_remembered() {
    let cache = cache_at("listing");
    let fake = Fake::new(T0 + 5 * H);
    let clock = later();
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(opens(&bars), (5..10).collect::<Vec<_>>());
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 10 * H));
    // Before the listing there is nothing, and the cache knows it.
    let none = get(&cached(&cache, &fake, false, &clock), T0, T0 + 3 * H, BIG);
    assert!(none.is_empty());
    let some = get(&cached(&cache, &fake, false, &clock), T0, T0 + 8 * H, BIG);
    assert_eq!(opens(&some), vec![5, 6, 7]);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn a_capped_fetch_covers_only_what_it_returned() {
    let cache = cache_at("capped");
    let fake = Fake::new(0);
    let clock = later();
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, 4);
    assert_eq!(opens(&bars), vec![6, 7, 8, 9]);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0 + 6 * H, T0 + 10 * H));
    // The rest is asked for when it is wanted.
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls()[1], (T0, T0 + 6 * H, BIG));
    assert_eq!(opens(&bars), (0..10).collect::<Vec<_>>());
}

#[test]
fn the_newest_max_bars_are_served_from_the_cache() {
    let cache = cache_at("max");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, 3);
    assert_eq!(opens(&bars), vec![7, 8, 9]);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn a_later_request_bridges_the_gap_to_the_file() {
    let cache = cache_at("bridge-later");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 5 * H, BIG);
    let bars = get(
        &cached(&cache, &fake, false, &clock),
        T0 + 8 * H,
        T0 + 12 * H,
        BIG,
    );
    assert_eq!(fake.calls()[1], (T0 + 5 * H, T0 + 12 * H, BIG));
    assert_eq!(opens(&bars), vec![8, 9, 10, 11]);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 12 * H));
    assert_eq!(opens(&file.records), (0..12).collect::<Vec<_>>());
}

#[test]
fn an_earlier_request_bridges_the_gap_to_the_file() {
    let cache = cache_at("bridge-earlier");
    let fake = Fake::new(0);
    let clock = later();
    get(
        &cached(&cache, &fake, false, &clock),
        T0 + 10 * H,
        T0 + 12 * H,
        BIG,
    );
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 3 * H, BIG);
    assert_eq!(fake.calls()[1], (T0, T0 + 10 * H, BIG));
    assert_eq!(opens(&bars), vec![0, 1, 2]);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 12 * H));
}

#[test]
fn a_gap_too_wide_to_bridge_leaves_the_file_alone() {
    let cache = cache_at("bridge-wide");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 5 * H, BIG);
    // Bridging would fetch 7 bars where the request may take 4.
    let bars = get(
        &cached(&cache, &fake, false, &clock),
        T0 + 8 * H,
        T0 + 12 * H,
        4,
    );
    assert_eq!(fake.calls()[1], (T0 + 8 * H, T0 + 12 * H, 4));
    assert_eq!(opens(&bars), vec![8, 9, 10, 11]);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 5 * H));
    assert_eq!(file.records.len(), 5);
}

#[test]
fn a_venue_that_caps_its_pages_is_not_cached() {
    let cache = HistoryCache::new(temp_dir("capping-venue")).paging_whole_by(Arc::new(|_| false));
    let fake = Fake::new(0);
    // It answers the newest 3 bars of any request, saying nothing of the cut.
    *fake.cap.lock().unwrap() = 3;
    let clock = later();
    let first = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(opens(&first), vec![7, 8, 9]);
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls().len(), 2, "both requests go to the provider");
    assert!(
        !cache
            .candles_path(DataSource::Binance, "BTCUSDT.P", TF)
            .exists()
    );
}

#[test]
fn own_data_and_formulas_are_not_cached() {
    let cache = cache_at("own");
    let fake = Fake::new(0);
    let clock = later();
    let fetch = cached(&cache, &fake, false, &clock);
    for (source, symbol) in [
        (DataSource::Custom, "MINE"),
        (DataSource::Formula, "BTCUSDT/ETHUSDT"),
    ] {
        fetch(source, symbol, TF, T0, T0 + 10 * H, BIG).expect("bars");
        fetch(source, symbol, TF, T0, T0 + 10 * H, BIG).expect("bars");
        assert!(
            !cache.candles_path(source, symbol, TF).exists(),
            "{source:?}"
        );
    }
    assert_eq!(fake.calls().len(), 4);
}

#[test]
fn a_short_tail_near_now_is_not_trusted() {
    let cache = cache_at("lagging");
    let fake = Fake::new(0);
    // The provider has bars up to T0 + 9h only; it is T0 + 20h.
    fake.until.store(T0 + 9 * H, Ordering::SeqCst);
    let clock = Clock::at(T0 + 20 * H);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    assert_eq!(opens(&bars), (0..9).collect::<Vec<_>>());
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 9 * H));
    // Later the provider has caught up: the tail is asked for again.
    fake.until.store(i64::MAX, Ordering::SeqCst);
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    assert_eq!(fake.calls()[1], (T0 + 9 * H, T0 + 12 * H, BIG));
    assert_eq!(opens(&bars), (0..12).collect::<Vec<_>>());
}

#[test]
fn an_old_short_tail_is_trusted() {
    let cache = cache_at("delisted");
    let fake = Fake::new(0);
    // Nothing after T0 + 9h, and that was long ago: the market stopped.
    fake.until.store(T0 + 9 * H, Ordering::SeqCst);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0, T0 + 12 * H));
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 12 * H, BIG);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn a_failed_rename_leaves_no_temporary_file() {
    let cache = cache_at("rename");
    let path = cache.candles_path(DataSource::Binance, "BTCUSDT.P", TF);
    // A folder where the file should go: the rename over it fails.
    std::fs::create_dir_all(&path).unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&warnings);
    let cache = cache.reporting_to(Arc::new(move |warning| sink.lock().unwrap().push(warning)));
    let fake = Fake::new(0);
    let clock = later();
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 3 * H, BIG);
    assert_eq!(bars.len(), 3);
    assert!(!warnings.lock().unwrap().is_empty());
    let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn refresh_refetches_and_rewrites() {
    let cache = cache_at("refresh");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    *fake.shift.lock().unwrap() = 0.5;
    let bars = get(
        &cached(&cache, &fake, true, &clock),
        T0 + 2 * H,
        T0 + 6 * H,
        BIG,
    );
    assert_eq!(fake.calls().len(), 2);
    assert_eq!(fake.calls()[1], (T0 + 2 * H, T0 + 6 * H, BIG));
    assert_eq!(bars[0].close, ((T0 + 2 * H) / H) as f64 + 0.5);
    let file = stored(&cache);
    assert_eq!((file.from_ms, file.to_ms), (T0 + 2 * H, T0 + 6 * H));
    assert_eq!(file.records, bars);
}

#[test]
fn a_corrupt_file_is_ignored_and_rewritten() {
    let cache = cache_at("corrupt");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    let path = cache.candles_path(DataSource::Binance, "BTCUSDT.P", TF);
    // A torn write: the file loses its last bytes.
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 3]).unwrap();
    assert!(
        cache
            .read_candles(DataSource::Binance, "BTCUSDT.P", TF)
            .unwrap()
            .is_none()
    );
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls().len(), 2);
    assert_eq!(opens(&bars), (0..10).collect::<Vec<_>>());
    assert_eq!(stored(&cache).records, bars);
    // Garbage of another kind is ignored as well.
    std::fs::write(&path, b"not a cache file at all").unwrap();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(fake.calls().len(), 3);
    assert_eq!(stored(&cache).records.len(), 10);
}

#[test]
fn values_survive_the_file_exactly() {
    let cache = cache_at("exact");
    let odd = vec![Kline {
        open_time: T0,
        close_time: T0 + H - 1,
        open: 0.1 + 0.2,
        high: f64::MAX,
        low: -0.0,
        close: 1e-300,
        volume: 123_456_789.123_456_78,
    }];
    let canned = odd.clone();
    let fetch: RangeFetch = Arc::new(move |_, _, _, _, _, _| Ok(canned.clone()));
    let clock = later();
    let first = cached_range_fetch_at(cache.clone(), fetch, false, clock.source());
    assert_eq!(get(&first, T0, T0 + H, BIG), odd);
    let never: RangeFetch = Arc::new(|_, _, _, _, _, _| panic!("the network"));
    let second = cached_range_fetch_at(cache.clone(), never, false, clock.source());
    assert_eq!(get(&second, T0, T0 + H, BIG), odd);
}

#[test]
fn series_live_in_their_own_files() {
    let cache = cache_at("files");
    let path = |source, symbol: &str, tf| {
        cache
            .candles_path(source, symbol, tf)
            .strip_prefix(cache.dir())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert_eq!(
        path(DataSource::Binance, "BTCUSDT.P", Timeframe::MINUTE_5),
        "binance/BTCUSDT.P/5m.bin"
    );
    // A minute and a month must not share a file on a case-insensitive disk.
    assert_ne!(
        path(DataSource::Binance, "X", Timeframe::MINUTE_1).to_lowercase(),
        path(DataSource::Binance, "X", Timeframe::parse("1M").unwrap()).to_lowercase()
    );
    // Whatever the symbol holds stays inside its folder.
    let odd = path(DataSource::Binance, "../a:b/c*?", Timeframe::HOUR_1);
    assert_eq!(odd.matches('/').count(), 2, "{odd}");
    assert!(!odd.contains(".."), "{odd}");
}

#[test]
fn a_provider_error_is_returned_and_nothing_is_stored() {
    let cache = cache_at("error");
    let fetch: RangeFetch = Arc::new(|_, _, _, _, _, _| {
        Err(ProviderError::new(
            DataSource::Binance,
            ErrorKind::RateLimited,
        ))
    });
    let clock = later();
    let cached = cached_range_fetch_at(cache.clone(), fetch, false, clock.source());
    let error = cached(DataSource::Binance, "BTCUSDT.P", TF, T0, T0 + H, BIG).unwrap_err();
    assert_eq!(error.kind, ErrorKind::RateLimited);
    assert!(
        cache
            .read_candles(DataSource::Binance, "BTCUSDT.P", TF)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_cache_error_falls_back_to_the_provider_with_a_warning() {
    // The cache folder is a file: nothing can be written under it.
    let blocker = temp_dir("broken");
    std::fs::write(&blocker, b"in the way").unwrap();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&warnings);
    let cache = HistoryCache::new(blocker.join("backtest"))
        .paging_whole_by(Arc::new(|_| true))
        .reporting_to(Arc::new(move |warning| sink.lock().unwrap().push(warning)));
    let fake = Fake::new(0);
    let clock = later();
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    assert_eq!(opens(&bars), (0..10).collect::<Vec<_>>());
    let warnings = warnings.lock().unwrap();
    assert!(!warnings.is_empty());
    assert!(
        warnings[0].starts_with("history cache unavailable: "),
        "{warnings:?}"
    );
    let _ = std::fs::remove_file(&blocker);
}

#[test]
fn the_app_cache_dir_is_the_env_then_the_app_cache() {
    let app_cache = Some(PathBuf::from("C:/Users/u/AppData/Local/dv/Cache"));
    assert_eq!(
        app_dir_from(Some("E:/bt".into()), app_cache.clone()),
        Some(PathBuf::from("E:/bt"))
    );
    // An empty variable is as good as none.
    assert_eq!(
        app_dir_from(Some("".into()), app_cache.clone()),
        Some(PathBuf::from("C:/Users/u/AppData/Local/dv/Cache").join("backtest"))
    );
    assert_eq!(
        app_dir_from(None, app_cache),
        Some(PathBuf::from("C:/Users/u/AppData/Local/dv/Cache").join("backtest"))
    );
    assert_eq!(app_dir_from(None, None), None);
}

#[test]
fn a_covered_request_reads_only_the_records_it_needs() {
    let cache = cache_at("partial");
    let fake = Fake::new(0);
    let clock = later();
    get(&cached(&cache, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    let path = cache.candles_path(DataSource::Binance, "BTCUSDT.P", TF);
    // Spoil the last record's close: a whole read would see the checksum fail.
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.len() - 8 - 16;
    bytes[at] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    // The first five hours come from the file, untouched by the spoilt record, with no fetch.
    let bars = get(&cached(&cache, &fake, false, &clock), T0, T0 + 5 * H, BIG);
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(opens(&bars), (0..5).collect::<Vec<_>>());
    assert!(
        cache
            .read_candles(DataSource::Binance, "BTCUSDT.P", TF)
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_least_recently_used_files_go_past_the_cap() {
    let fake = Fake::new(0);
    let clock = later();
    let probe = cache_at("cap-probe");
    get(&cached(&probe, &fake, false, &clock), T0, T0 + 10 * H, BIG);
    let one_file = std::fs::metadata(probe.candles_path(DataSource::Binance, "BTCUSDT.P", TF))
        .unwrap()
        .len();
    // Room for two files of ten bars.
    let cache = cache_at("cap").capped_at(2 * one_file);
    let symbols = ["AAAUSDT", "BBBUSDT", "CCCUSDT"];
    for symbol in symbols {
        let fetch = cached(&cache, &fake, false, &clock);
        fetch(DataSource::Binance, symbol, TF, T0, T0 + 10 * H, BIG).expect("bars");
        // Distinct modification times.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let present = |symbol: &str| cache.candles_path(DataSource::Binance, symbol, TF).exists();
    assert!(!present("AAAUSDT"));
    assert!(present("BBBUSDT") && present("CCCUSDT"));
    // Reading BBB makes it the most recent: the next write evicts CCC instead.
    let fetch = cached(&cache, &fake, false, &clock);
    fetch(DataSource::Binance, "BBBUSDT", TF, T0, T0 + 10 * H, BIG).expect("bars");
    std::thread::sleep(std::time::Duration::from_millis(20));
    fetch(DataSource::Binance, "DDDUSDT", TF, T0, T0 + 10 * H, BIG).expect("bars");
    assert!(present("BBBUSDT") && present("DDDUSDT"));
    assert!(!present("CCCUSDT"));
}

#[test]
fn stale_temporary_files_are_swept() {
    let dir = temp_dir("sweep");
    let folder = dir.join("binance").join("BTCUSDT");
    std::fs::create_dir_all(&folder).unwrap();
    let stale = folder.join("1h.bin.1-0.tmp");
    let fresh = folder.join("1h.bin.1-1.tmp");
    let kept = folder.join("1h.bin");
    for path in [&stale, &fresh, &kept] {
        std::fs::write(path, b"x").unwrap();
    }
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7_200);
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();
    sweep_temporary(&dir, STALE_TEMPORARY);
    assert!(!stale.exists());
    assert!(fresh.exists() && kept.exists());
}

#[test]
fn requests_for_one_series_at_once_take_turns() {
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&warnings);
    let cache = cache_at("at-once").reporting_to(Arc::new(move |warning| {
        heard.lock().unwrap().push(warning);
    }));
    let fake = Fake::new(0);
    let inner = fake.fetch();
    // A slow provider, so the two requests overlap.
    let slow: RangeFetch = Arc::new(move |source, symbol, timeframe, start, end, max| {
        std::thread::sleep(std::time::Duration::from_millis(150));
        inner(source, symbol, timeframe, start, end, max)
    });
    let clock = later();
    let fetch = cached_range_fetch_at(cache.clone(), slow, false, clock.source());
    let answers: Vec<Vec<Kline>> = std::thread::scope(|scope| {
        let requests: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| get(&fetch, T0, T0 + 10 * H, BIG)))
            .collect();
        requests
            .into_iter()
            .map(|request| request.join().unwrap())
            .collect()
    });
    assert_eq!(answers[0], answers[1]);
    assert_eq!(opens(&answers[0]), (0..10).collect::<Vec<_>>());
    // The second waited for the first and read its file.
    assert_eq!(fake.calls().len(), 1, "{:?}", fake.calls());
    assert_eq!(opens(&stored(&cache).records), (0..10).collect::<Vec<_>>());
    assert!(warnings.lock().unwrap().is_empty(), "{warnings:?}");
}
