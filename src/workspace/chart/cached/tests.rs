use crate::model::watchlist::WatchlistInstrument;
use crate::service::preload::{SeriesCache, SeriesKey};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::{Chart, Fetched};
use crate::workspace::test_support::{candle, empty_workspace};
use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use eframe::egui;
use std::sync::mpsc;

const HOUR: Timeframe = Timeframe::HOUR_1;

fn row(symbol: &str) -> WatchlistInstrument {
    WatchlistInstrument::from_market(DataSource::Binance, symbol, symbol)
}

fn key(symbol: &str) -> SeriesKey {
    SeriesKey::new(&InstrumentId::new(DataSource::Binance, symbol), HOUR)
}

fn drawn(chart: &Chart) -> &[Kline] {
    chart.cached.drawn(&chart.candles)
}

fn series(close: f64) -> Vec<Kline> {
    (0..3).map(|n| candle(n * 3_600_000, close)).collect()
}

/// A tab on 1h with one chart of `symbol`, its request out and never answering by itself.
fn workspace(symbol: &str, cache: &SeriesCache) -> ChartWorkspace {
    let mut workspace = empty_workspace(1);
    workspace.shared_timeframe = HOUR;
    workspace.set_series_cache(cache);
    let mut chart = Chart::blank(1, symbol, DataSource::Binance);
    wait(&mut chart);
    workspace.charts.push(chart);
    workspace
}

/// Leaves a request out on `chart` that the test answers, if at all.
fn wait(chart: &mut Chart) -> mpsc::Sender<Result<Fetched, ProviderError>> {
    let (sender, receiver) = mpsc::channel();
    chart.inbox = Some(receiver);
    chart.loading = true;
    sender
}

fn answer(chart: &mut Chart, result: Result<Vec<Kline>, ProviderError>) {
    wait(chart)
        .send(result.map(|candles| Fetched {
            candles,
            bars: Vec::new(),
            series: Vec::new(),
        }))
        .expect("send");
    chart.receive_fetch(HOUR);
}

/// What the cache has is drawn and nothing else: no price for orders, alerts or tools to read.
#[test]
fn a_cached_series_is_drawn_but_never_taken_for_the_charts_candles() {
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), series(9.0), crate::clock::now_ms());
    let mut workspace = workspace("BTCUSDT", &cache);
    workspace.exchange_cached_candles();

    let chart = &workspace.charts[0];
    assert_eq!(drawn(chart), series(9.0));
    assert!(chart.candles.is_empty());
    assert_eq!(chart.last_data_ms, None);
    assert_eq!(chart.data_timeframe, None);
    assert!(workspace.charts_candles()[0].bars.is_empty());
}

#[test]
fn the_providers_answer_replaces_the_cached_series() {
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), series(9.0), crate::clock::now_ms());
    let mut workspace = workspace("BTCUSDT", &cache);
    workspace.exchange_cached_candles();

    answer(&mut workspace.charts[0], Ok(series(2.0)));
    workspace.exchange_cached_candles();
    assert_eq!(drawn(&workspace.charts[0]), series(2.0));
    assert_eq!(workspace.charts[0].candles, series(2.0));
}

#[test]
fn a_failed_request_leaves_the_cached_series_drawn() {
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), series(9.0), crate::clock::now_ms());
    let mut workspace = workspace("BTCUSDT", &cache);
    workspace.exchange_cached_candles();

    let chart = &mut workspace.charts[0];
    answer(chart, Err(ProviderError::interrupted(DataSource::Binance)));
    assert!(chart.error.is_some());
    assert_eq!(drawn(chart), series(9.0));
    assert!(chart.candles.is_empty());
}

#[test]
fn a_market_switched_back_to_shows_what_the_chart_left() {
    let ctx = egui::Context::default();
    let cache = SeriesCache::default();
    let mut workspace = workspace("BTCUSDT", &cache);
    answer(&mut workspace.charts[0], Ok(series(2.0)));

    workspace.charts[0].replace_market(&row("ETHUSDT"));
    wait(&mut workspace.charts[0]);
    workspace.exchange_cached_candles();
    assert!(drawn(&workspace.charts[0]).is_empty());

    workspace.charts[0].replace_market(&row("BTCUSDT"));
    workspace.charts[0].fetch(HOUR, &ctx);
    workspace.exchange_cached_candles();
    assert_eq!(drawn(&workspace.charts[0]), series(2.0));
}

#[test]
fn a_timeframe_switched_back_to_shows_what_the_chart_left() {
    let ctx = egui::Context::default();
    let cache = SeriesCache::default();
    let mut workspace = workspace("BTCUSDT", &cache);
    answer(&mut workspace.charts[0], Ok(series(2.0)));

    workspace.reload_for_timeframe(Timeframe::DAY_1, &ctx);
    workspace.exchange_cached_candles();
    assert!(drawn(&workspace.charts[0]).is_empty());

    workspace.reload_for_timeframe(HOUR, &ctx);
    workspace.exchange_cached_candles();
    assert_eq!(drawn(&workspace.charts[0]), series(2.0));
}

/// The series a chart leaves is kept under the market it is of, not the one taking its place.
#[test]
fn only_an_answered_series_is_kept() {
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), series(9.0), crate::clock::now_ms());
    let mut workspace = workspace("BTCUSDT", &cache);
    workspace.exchange_cached_candles();
    // Left before any answer: the preview is not handed back as if it had been seen again.
    workspace.charts[0].replace_market(&row("ETHUSDT"));
    workspace.exchange_cached_candles();
    assert_eq!(cache.get(&key("ETHUSDT"), crate::clock::now_ms()), None);
    assert_eq!(
        cache.get(&key("BTCUSDT"), crate::clock::now_ms()),
        Some(series(9.0))
    );
}
