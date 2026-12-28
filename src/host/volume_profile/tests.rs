use super::*;

fn bar(open_time: i64, volume: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 59_999,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume,
    }
}

fn wanted(from_ms: i64, to_ms: i64, newest: i64) -> Wanted<'static> {
    Wanted {
        source: DataSource::Binance,
        symbol: "BTCUSDT",
        session: SessionMode::Regular,
        timeframe: Timeframe::MINUTE_1,
        from_ms,
        to_ms,
        newest: (newest, 0),
    }
}

#[test]
fn asks_for_the_whole_range_once_then_for_older_or_newer_candles_only() {
    let now = Instant::now();
    let mut held = Held::default();
    assert_eq!(
        next_request(&held, &wanted(0, 600_000, 1), now),
        Some((0, 600_000))
    );
    held.from_ms = Some(0);
    held.newest = Some((1, 0));
    held.asked_at = Some(now);
    held.candles = Arc::new(vec![bar(0, 1.0), bar(60_000, 1.0)]);
    // Nothing moved.
    assert_eq!(
        next_request(&held, &wanted(0, 600_000, 1), now + TAIL_EVERY),
        None
    );
    // The chart's newest candle moved: the tail, but not straight away.
    assert_eq!(next_request(&held, &wanted(0, 600_000, 2), now), None);
    assert_eq!(
        next_request(&held, &wanted(0, 600_000, 2), now + TAIL_EVERY),
        Some((60_000, 600_000))
    );
    // Scrolled back.
    assert_eq!(
        next_request(&held, &wanted(-60_000, 600_000, 1), now),
        Some((-60_000, 600_000))
    );
}

#[test]
fn a_failed_request_waits_before_the_next() {
    let now = Instant::now();
    let held = Held {
        failed_at: Some(now),
        ..Held::default()
    };
    assert_eq!(next_request(&held, &wanted(0, 1, 1), now), None);
    assert!(next_request(&held, &wanted(0, 1, 1), now + RETRY_AFTER).is_some());
}

#[test]
fn newer_reads_replace_the_candles_they_overlap() {
    let held = [bar(0, 1.0), bar(60_000, 1.0)];
    let merged = merge(&held, vec![bar(60_000, 5.0), bar(120_000, 2.0)]);
    let read: Vec<(i64, f64)> = merged.iter().map(|b| (b.open_time, b.volume)).collect();
    assert_eq!(read, [(0, 1.0), (60_000, 5.0), (120_000, 2.0)]);
    let older = merge(&held, vec![bar(-60_000, 3.0)]);
    assert_eq!(older.len(), 3);
    assert_eq!(merge(&held, Vec::new()).len(), 2);
}
