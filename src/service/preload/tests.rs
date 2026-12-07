use super::*;
use degenview_market::error::ErrorKind;

const NOW: i64 = 1_000_000_000;

fn market(symbol: &str) -> InstrumentId {
    InstrumentId::new(DataSource::Binance, symbol)
}

fn key(symbol: &str) -> SeriesKey {
    SeriesKey::new(&market(symbol), Timeframe::HOUR_1)
}

fn candles(count: usize) -> Vec<Kline> {
    (0..count as i64)
        .map(|index| Kline {
            open_time: index * 3_600_000,
            close_time: index * 3_600_000 + 3_599_999,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 3.0,
        })
        .collect()
}

fn wanting(favorites: &[InstrumentId]) -> Preloader {
    let mut preloader = Preloader::default();
    preloader.want(favorites.iter(), Timeframe::HOUR_1);
    preloader
}

fn symbols(due: &[(InstrumentId, SeriesKey)]) -> Vec<&str> {
    due.iter()
        .map(|(instrument, _)| instrument.symbol.as_str())
        .collect()
}

/// Puts `answer` where the job asking for `symbol` would, and lets the preloader take it.
fn answer(preloader: &mut Preloader, cache: &SeriesCache, symbol: &str, answer: Option<Answer>) {
    let (sender, receiver) = mpsc::channel();
    if let Some(answer) = answer {
        sender.send((answer, NOW)).expect("send");
    }
    drop(sender);
    preloader.out.push(Request {
        key: key(symbol),
        answer: receiver,
    });
    preloader.receive(cache, NOW);
}

#[test]
fn a_series_is_found_by_any_spelling_of_its_market_and_only_at_its_timeframe() {
    let cache = SeriesCache::default();
    cache.put(key("BTC"), candles(3), NOW);
    assert_eq!(cache.get(&key("btc/usdt"), NOW), Some(candles(3)));
    let daily = SeriesKey::new(&market("BTC"), Timeframe::DAY_1);
    assert_eq!(cache.get(&daily, NOW), None);
}

/// However it got there, a series too old is not drawn.
#[test]
fn a_series_is_drawn_only_while_recent() {
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), candles(3), NOW);
    assert!(
        cache
            .get(&key("BTCUSDT"), NOW + cache::MAX_AGE_MS - 1)
            .is_some()
    );
    assert!(
        cache
            .get(&key("BTCUSDT"), NOW + cache::MAX_AGE_MS)
            .is_none()
    );
    // A clock set back leaves no telling how old it is.
    assert!(cache.get(&key("BTCUSDT"), NOW - 1).is_none());
}

#[test]
fn the_cache_keeps_the_newest_candles_of_the_latest_sighting() {
    let cache = SeriesCache::default();
    let limit = crate::service::CANDLE_LIMIT as usize;
    cache.put(key("BTCUSDT"), candles(limit + 10), NOW);
    let held = cache.get(&key("BTCUSDT"), NOW).expect("held");
    assert_eq!(held.len(), limit);
    assert_eq!(held.last(), candles(limit + 10).last());

    cache.put(key("BTCUSDT"), candles(2), NOW - 1);
    assert_eq!(cache.get(&key("BTCUSDT"), NOW).expect("held").len(), limit);
}

#[test]
fn the_cache_is_bounded_and_drops_what_was_seen_longest_ago() {
    let cache = SeriesCache::default();
    for index in 0..=cache::CAPACITY {
        cache.put(
            key(&format!("C{index}USDT")),
            candles(1),
            NOW + index as i64,
        );
    }
    let now = NOW + cache::CAPACITY as i64;
    assert!(cache.get(&key("C0USDT"), now).is_none());
    assert!(cache.get(&key("C1USDT"), now).is_some());
}

#[test]
fn favorites_are_asked_in_order_as_many_at_once_as_there_are_workers() {
    let preloader = wanting(&[market("AUSDT"), market("BUSDT"), market("CUSDT")]);
    let due = preloader.due(&SeriesCache::default(), NOW);
    assert_eq!(symbols(&due), ["AUSDT", "BUSDT"]);
}

#[test]
fn two_spellings_of_a_market_are_asked_once() {
    let preloader = wanting(&[market("BTC"), market("BTCUSDT")]);
    assert_eq!(
        symbols(&preloader.due(&SeriesCache::default(), NOW)),
        ["BTC"]
    );
}

#[test]
fn rationed_and_counted_providers_are_not_preloaded() {
    let preloader = wanting(&[
        InstrumentId::new(DataSource::CoinGecko, "bitcoin"),
        InstrumentId::new(DataSource::Kraken, "XBTUSD"),
        InstrumentId::new(DataSource::Hyperliquid, "BTC"),
        InstrumentId::new(DataSource::Tiingo, "AAPL"),
        InstrumentId::new(DataSource::CoinMarketCap, "fear-and-greed"),
        market("BTCUSDT"),
    ]);
    assert_eq!(
        symbols(&preloader.due(&SeriesCache::default(), NOW)),
        ["BTCUSDT"]
    );
}

/// A list longer than the preloader takes leaves room in the cache, so fetching settles.
#[test]
fn a_long_list_is_fetched_once_and_then_left_alone() {
    let favorites: Vec<InstrumentId> = (0..cache::CAPACITY + 8)
        .map(|index| market(&format!("C{index}USDT")))
        .collect();
    let preloader = wanting(&favorites);
    let cache = SeriesCache::default();
    let mut fetched = 0;
    loop {
        let due = preloader.due(&cache, NOW);
        if due.is_empty() {
            break;
        }
        for (_, key) in due {
            cache.put(key, candles(1), NOW);
            fetched += 1;
        }
        assert!(fetched <= favorites.len(), "fetching never settled");
    }
    assert_eq!(fetched, MAX_FAVORITES);
}

#[test]
fn a_held_series_is_asked_again_before_it_is_too_old_to_draw() {
    let preloader = wanting(&[market("BTCUSDT")]);
    let cache = SeriesCache::default();
    cache.put(key("BTCUSDT"), candles(1), NOW);
    assert!(preloader.due(&cache, NOW + REFETCH_AFTER_MS - 1).is_empty());
    let again = NOW + REFETCH_AFTER_MS;
    assert_eq!(preloader.due(&cache, again).len(), 1);
    assert!(cache.get(&key("BTCUSDT"), again).is_some());
}

#[test]
fn an_answer_is_kept_and_a_failure_waits_as_long_as_it_deserves() {
    let cache = SeriesCache::default();
    let mut preloader = wanting(&[market("BTCUSDT")]);
    answer(&mut preloader, &cache, "BTCUSDT", Some(Ok(candles(2))));
    assert_eq!(cache.get(&key("BTCUSDT"), NOW), Some(candles(2)));
    assert!(preloader.out.is_empty());

    let busy = ProviderError::new(DataSource::Binance, ErrorKind::RateLimited);
    let unknown = ProviderError::new(DataSource::Binance, ErrorKind::UnknownSymbol);
    for (failure, wait) in [
        (Some(Err(busy)), RETRY_MS),
        (Some(Err(unknown)), REFUSED_RETRY_MS),
        // The job died.
        (None, RETRY_MS),
    ] {
        let cache = SeriesCache::default();
        let mut preloader = wanting(&[market("BTCUSDT")]);
        answer(&mut preloader, &cache, "BTCUSDT", failure);
        assert!(preloader.out.is_empty());
        assert!(preloader.due(&cache, NOW + wait - 1).is_empty());
        assert_eq!(preloader.due(&cache, NOW + wait).len(), 1);
    }
}

#[test]
fn a_new_timeframe_or_list_replaces_what_is_wanted() {
    let mut preloader = wanting(&[market("AUSDT"), market("BUSDT")]);
    let cache = SeriesCache::default();
    preloader.want([market("BUSDT")].iter(), Timeframe::HOUR_1);
    assert_eq!(symbols(&preloader.due(&cache, NOW)), ["BUSDT"]);
    preloader.want([market("BUSDT")].iter(), Timeframe::DAY_1);
    let due = preloader.due(&cache, NOW);
    assert_eq!(due[0].1, SeriesKey::new(&market("BUSDT"), Timeframe::DAY_1));
}
