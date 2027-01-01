//! The pure rules for folding candles and finding them.

use super::*;
use crate::runtime::request::fold::{fold_one, last_index, newest_first_index};

fn candle_opening(open_time: i64) -> Kline {
    bar(open_time, 1.0)
}

#[test]
fn the_newest_candles_are_found_by_index_not_by_elapsed_time() {
    const DAY: i64 = 86_400_000;
    // 2024-06-01, 07-01 and 08-01: months of 30, 31 and 31 days.
    let months: Vec<Kline> = [1_717_200_000_000, 1_719_792_000_000, 1_722_470_400_000]
        .into_iter()
        .map(candle_opening)
        .collect();
    let august_31 = 1_722_470_400_000 + 30 * DAY;
    assert_eq!(
        newest_first_index(&months, august_31, 2),
        1,
        "July and August"
    );
    assert_eq!(newest_first_index(&months, august_31, 1), 2);
    assert_eq!(
        newest_first_index(&months, august_31, 9),
        0,
        "fewer than asked for"
    );
    // A weekday source: Friday, then Monday and Tuesday after the weekend.
    let friday = 1_717_718_400_000;
    let days: Vec<Kline> = [friday, friday + 3 * DAY, friday + 4 * DAY]
        .into_iter()
        .map(candle_opening)
        .collect();
    assert_eq!(
        newest_first_index(&days, friday + 4 * DAY, 2),
        1,
        "Monday and Tuesday"
    );
    assert_eq!(
        newest_first_index(&days, friday + 2 * DAY, 2),
        0,
        "Saturday sees Friday"
    );
    assert_eq!(
        newest_first_index(&days, friday - DAY, 2),
        0,
        "before every candle"
    );
    assert_eq!(newest_first_index(&[], 0, 2), 0);
}

#[test]
fn fold_one_takes_open_high_low_close_and_sums_volume() {
    let folded = fold_one(
        Grid::Utc,
        &[bar(3_600_000, 10.0), bar(7_200_000, 12.0)],
        14_400.0,
    );
    assert_eq!(folded.open, 10.0);
    assert_eq!(folded.close, 12.0);
    assert_eq!(folded.volume, 2.0);
    assert_eq!(folded.open_time, 0);
}

#[test]
fn fold_one_of_a_quarter_spans_the_calendar_quarter() {
    let february = time::calendar::make(2024, 2, 10, 0, 0, 0, 0).unwrap();
    let folded = fold_one(Grid::Utc, &[bar(february, 10.0)], 7_776_000.0);
    assert_eq!(
        folded.open_time,
        time::calendar::make(2024, 1, 1, 0, 0, 0, 0).unwrap()
    );
    assert_eq!(
        folded.close_time,
        time::calendar::make(2024, 4, 1, 0, 0, 0, 0).unwrap()
    );
}

#[test]
fn last_index_bisects() {
    let candles = [bar(0, 1.0), bar(3_600_000, 2.0), bar(7_200_000, 3.0)];
    assert_eq!(last_index(0, &candles), Some(0));
    assert_eq!(last_index(3_600_000, &candles), Some(1));
    assert_eq!(last_index(3_599_999, &candles), Some(0));
    assert_eq!(last_index(-1, &candles), None);
}
