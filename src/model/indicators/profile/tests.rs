use super::*;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn bar(open_time: i64, length: i64, volume: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + length - 1,
        open: 10.0,
        high: 12.0,
        low: 10.0,
        close: 11.0,
        volume,
    }
}

#[test]
fn the_finest_length_under_the_limit_is_read() {
    // A day of an hour chart: 1,440 minutes.
    assert_eq!(intrabar_timeframe(HOUR, DAY), Some(Timeframe::MINUTE_1));
    // Ten days are 14,400 minutes and 2,880 five-minute candles.
    assert_eq!(
        intrabar_timeframe(HOUR, 10 * DAY),
        Some(Timeframe::MINUTE_5)
    );
    // Nothing finer than a one-minute chart's own bars.
    assert_eq!(intrabar_timeframe(60_000, DAY), None);
    // A five-minute chart is refined only with minutes.
    assert_eq!(intrabar_timeframe(300_000, 10 * DAY), None);
    // Years of a daily chart hold too many hours.
    assert_eq!(intrabar_timeframe(DAY, 300 * DAY), None);
}

#[test]
fn sessions_are_whole_days_that_touch_the_view() {
    let bars: Vec<Kline> = (0..72).map(|i| bar(i * HOUR, HOUR, 1.0)).collect();
    let day = |bar: &Kline| bar.open_time / DAY;
    assert_eq!(sessions(&bars, 30, 50, day), [(24, 47), (48, 71)]);
    assert_eq!(sessions(&bars, 0, 0, day), [(0, 23)]);
    assert!(sessions(&bars, 80, 90, day).is_empty());
}

#[test]
fn intrabars_are_read_only_where_they_cover_the_range() {
    let chart: Vec<Kline> = (0..4).map(|i| bar(i * HOUR, HOUR, 1.0)).collect();
    let fine: Vec<Kline> = (0..240).map(|i| bar(i * 60_000, 60_000, 1.0)).collect();
    assert_eq!(source_candles(&chart[1..3], &chart, &fine).len(), 120);
    // Fetched from the third hour on only: the chart's own bars.
    assert_eq!(source_candles(&chart, &chart, &fine[120..]), &chart[..]);
    // Stops short of the newest bar: the same.
    assert_eq!(source_candles(&chart, &chart, &fine[..60]), &chart[..]);
    assert_eq!(source_candles(&chart, &chart, &[]), &chart[..]);
}

#[test]
fn a_profile_holds_the_volume_of_its_candles() {
    let bars = [bar(0, HOUR, 3.0), bar(HOUR, HOUR, 5.0)];
    let profile = ProfileSettings::visible().profile(&bars).expect("volume");
    assert_eq!(profile.rows.len(), 24);
    assert!((profile.total - 8.0).abs() < 1e-9);
    assert!(ProfileSettings::visible().profile(&[]).is_none());
}

#[test]
fn settings_a_stored_row_cannot_be_drawn_with_are_clamped() {
    let wild = ProfileSettings {
        rows: 0,
        value_area: 200,
        width: 0,
        ..ProfileSettings::session()
    };
    let sane = wild.sanitized();
    assert_eq!((sane.rows, sane.value_area, sane.width), (1, 100, 5));
}
