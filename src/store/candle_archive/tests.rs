use super::*;

fn key(symbol: &str) -> SeriesKey {
    SeriesKey {
        source: DataSource::Tiingo,
        symbol: symbol.to_owned(),
        length: Timeframe::MINUTE_30,
    }
}

fn candle(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 1_799_999,
        open: close,
        high: close + 1.0,
        low: close - 1.0,
        close,
        volume: 0.0,
    }
}

#[test]
fn nothing_else_can_write_between_what_a_merge_reads_and_what_it_writes() {
    let dir = std::env::temp_dir().join(format!("candle-archive-merge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("candle-archive.sqlite");
    // The app's connection and the alert agent's.
    let mut app = CandleArchiveStore::open(&path).unwrap();
    let mut agent = CandleArchiveStore::open(&path).unwrap();
    agent.connection.busy_timeout(Duration::ZERO).unwrap();
    app.merge(&key("eurusd"), 0, |_, _| {
        let landed = agent.store(&key("eurusd"), &[candle(0, 2.0)], None);
        assert!(landed.is_err(), "a download landed inside the merge");
        Some(candle(0, 1.0))
    })
    .unwrap();
    agent
        .store(&key("eurusd"), &[candle(0, 2.0)], None)
        .unwrap();
    assert_eq!(
        app.candles(&key("eurusd"), 0, 1, 1).unwrap(),
        [candle(0, 2.0)]
    );
    drop((app, agent));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_merge_sees_what_is_stored_and_downloaded_and_writes_what_it_makes_of_them() {
    let mut archive = CandleArchiveStore::in_memory().unwrap();
    let span = Span {
        start_ms: 0,
        end_ms: 10,
    };
    archive
        .merge(&key("eurusd"), 0, |held, downloaded| {
            assert_eq!((held, downloaded), (None, None));
            Some(candle(0, 1.0))
        })
        .unwrap();
    archive.store(&key("eurusd"), &[], Some(span)).unwrap();
    archive
        .merge(&key("eurusd"), 0, |held, downloaded| {
            assert_eq!((held, downloaded), (Some(&candle(0, 1.0)), Some(span)));
            None
        })
        .unwrap();
    assert_eq!(
        archive.candles(&key("eurusd"), 0, 1, 1).unwrap(),
        [candle(0, 1.0)]
    );
}

#[test]
fn candles_come_back_oldest_first_newest_max_and_a_rewrite_replaces() {
    let mut archive = CandleArchiveStore::in_memory().unwrap();
    let candles: Vec<Kline> = (0..5).map(|i| candle(i * 1_800_000, i as f64)).collect();
    archive.store(&key("eurusd"), &candles, None).unwrap();
    let newest = archive.candles(&key("eurusd"), 0, i64::MAX, 2).unwrap();
    assert_eq!(newest, candles[3..].to_vec());
    archive
        .store(&key("eurusd"), &[candle(4 * 1_800_000, 9.0)], None)
        .unwrap();
    let last = archive.candles(&key("eurusd"), 0, i64::MAX, 1).unwrap();
    assert_eq!(last[0].close, 9.0);
    assert!(
        archive
            .candles(&key("gbpusd"), 0, i64::MAX, 9)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_downloaded_span_joins_what_meets_it_and_restarts_past_a_gap() {
    let mut archive = CandleArchiveStore::in_memory().unwrap();
    assert_eq!(archive.coverage(&key("eurusd")).unwrap(), None);
    let span = |start_ms, end_ms| Some(Span { start_ms, end_ms });
    archive.store(&key("eurusd"), &[], span(100, 200)).unwrap();
    archive.store(&key("eurusd"), &[], span(50, 100)).unwrap();
    assert_eq!(archive.coverage(&key("eurusd")).unwrap(), span(50, 200));
    archive.store(&key("eurusd"), &[], span(300, 400)).unwrap();
    assert_eq!(archive.coverage(&key("eurusd")).unwrap(), span(300, 400));
}

#[test]
fn requests_are_counted_by_time_and_forgotten_after_two_days() {
    let archive = CandleArchiveStore::in_memory().unwrap();
    let hour = 3_600_000;
    for at in [0, hour, 2 * hour] {
        archive.record_request(DataSource::Tiingo, at).unwrap();
    }
    assert_eq!(archive.requests_since(DataSource::Tiingo, hour).unwrap(), 2);
    assert_eq!(archive.requests_since(DataSource::Oanda, 0).unwrap(), 0);
    // Two days after the first, it is forgotten: 1h, 2h and 49h are left.
    archive
        .record_request(DataSource::Tiingo, 49 * hour)
        .unwrap();
    assert_eq!(archive.requests_since(DataSource::Tiingo, 0).unwrap(), 3);
}

#[test]
fn downloads_add_up_by_day() {
    let archive = CandleArchiveStore::in_memory().unwrap();
    let day = 86_400_000;
    archive
        .record_download(DataSource::Tiingo, 10 * day, 100)
        .unwrap();
    archive
        .record_download(DataSource::Tiingo, 10 * day + 5, 50)
        .unwrap();
    archive
        .record_download(DataSource::Tiingo, 12 * day, 7)
        .unwrap();
    assert_eq!(
        archive
            .downloaded_since(DataSource::Tiingo, 10 * day)
            .unwrap(),
        157
    );
    assert_eq!(
        archive
            .downloaded_since(DataSource::Tiingo, 11 * day)
            .unwrap(),
        7
    );
    assert_eq!(archive.downloaded_since(DataSource::Oanda, 0).unwrap(), 0);
}

#[test]
fn the_archive_on_disk_keeps_its_candles_across_opens() {
    let dir = std::env::temp_dir().join(format!("candle-archive-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("candle-archive.sqlite");
    {
        let mut archive = CandleArchiveStore::open(&path).unwrap();
        archive
            .store(&key("xauusd"), &[candle(0, 2_000.0)], None)
            .unwrap();
    }
    let archive = CandleArchiveStore::open(&path).unwrap();
    assert_eq!(
        archive.candles(&key("xauusd"), 0, 1, 1).unwrap()[0].close,
        2_000.0
    );
    drop(archive);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_file_says_its_layout_and_a_newer_one_is_left_alone() {
    let archive = CandleArchiveStore::in_memory().unwrap();
    let version: i64 = archive
        .connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);

    let newer = Connection::open_in_memory().unwrap();
    newer
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(CandleArchiveStore::with(newer).is_err());
}

#[test]
fn deleting_the_candles_keeps_what_was_spent() {
    let mut archive = CandleArchiveStore::in_memory().unwrap();
    let span = Span {
        start_ms: 0,
        end_ms: 1_800_000,
    };
    archive
        .store(&key("eurusd"), &[candle(0, 1.0)], Some(span))
        .unwrap();
    archive.record_request(DataSource::Tiingo, 10).unwrap();
    archive.record_download(DataSource::Tiingo, 10, 1).unwrap();
    let other = SeriesKey {
        source: DataSource::Bybit,
        ..key("BTCUSDT.P_OI")
    };
    archive.store(&other, &[candle(0, 1.0)], None).unwrap();
    archive.delete_candles(DataSource::Tiingo).unwrap();
    assert_eq!(archive.candles(&other, 0, i64::MAX, 9).unwrap().len(), 1);
    assert!(
        archive
            .candles(&key("eurusd"), 0, i64::MAX, 9)
            .unwrap()
            .is_empty()
    );
    assert_eq!(archive.coverage(&key("eurusd")).unwrap(), None);
    assert_eq!(archive.requests_since(DataSource::Tiingo, 0).unwrap(), 1);
    assert_eq!(archive.downloaded_since(DataSource::Tiingo, 0).unwrap(), 1);
}
