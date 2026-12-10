//! The days the Toronto exchanges (TSX and TSX Venture) are shut or close early, by the rules of
//! the TSX calendar. The hours themselves are New York's. Closures the exchange calls once are not
//! in it. The rules match every weekday without a daily bar of `RY.TO` from 2008 to October 2026
//! (Yahoo, checked 2026-12-10).

use super::{MONDAY, easter, is_weekday, nth_weekday, weekday};
use crate::calendar::days_from_civil;
use std::sync::LazyLock;

/// The years listed. Family Day is the newest rule, from 2008; before it the list simply does not
/// have that day.
const YEARS: std::ops::RangeInclusive<i64> = 1900..=2199;

pub(super) fn holidays() -> &'static [i64] {
    static HOLIDAYS: LazyLock<Vec<i64>> = LazyLock::new(|| YEARS.flat_map(rule_holidays).collect());
    &HOLIDAYS
}

/// 24 December, whenever it is a weekday, closes at 13:00.
pub(super) fn early_closes() -> &'static [i64] {
    static HALF_DAYS: LazyLock<Vec<i64>> = LazyLock::new(|| {
        YEARS
            .map(|year| days_from_civil(year, 12, 24))
            .filter(|&day| is_weekday(day))
            .collect()
    });
    &HALF_DAYS
}

/// `day`, or the first weekday after it.
fn from_weekday(mut day: i64) -> i64 {
    while !is_weekday(day) {
        day += 1;
    }
    day
}

fn rule_holidays(year: i64) -> impl Iterator<Item = i64> {
    let christmas = from_weekday(days_from_civil(year, 12, 25));
    // Boxing Day, moved on past Christmas's day off and any weekend.
    let boxing = from_weekday(days_from_civil(year, 12, 26).max(christmas + 1));
    // The Monday before 25 May.
    let may_24 = days_from_civil(year, 5, 24);
    [
        Some(from_weekday(days_from_civil(year, 1, 1))),
        // Family Day.
        (year >= 2008).then(|| nth_weekday(year, 2, MONDAY, 3)),
        // Good Friday.
        Some(easter(year) - 2),
        // Victoria Day.
        Some(may_24 - (weekday(may_24) - MONDAY)),
        // Canada Day.
        Some(from_weekday(days_from_civil(year, 7, 1))),
        // The Civic Holiday, Labour Day and Thanksgiving.
        Some(nth_weekday(year, 8, MONDAY, 1)),
        Some(nth_weekday(year, 9, MONDAY, 1)),
        Some(nth_weekday(year, 10, MONDAY, 2)),
        Some(christmas),
        Some(boxing),
    ]
    .into_iter()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::session::Exchanges;

    fn dates(year: i64) -> Vec<i64> {
        rule_holidays(year).collect()
    }

    fn on(year: i64, list: &[(i64, i64)]) -> Vec<i64> {
        list.iter()
            .map(|&(month, date)| days_from_civil(year, month, date))
            .collect()
    }

    /// The weekdays `RY.TO` has no daily bar for.
    #[test]
    fn the_holidays_are_the_days_toronto_did_not_trade() {
        assert_eq!(
            dates(2026)[..8],
            on(
                2026,
                &[
                    (1, 1),
                    (2, 16),
                    (4, 3),
                    (5, 18),
                    (7, 1),
                    (8, 3),
                    (9, 7),
                    (10, 12)
                ]
            )
        );
        assert_eq!(dates(2026)[8..], on(2026, &[(12, 25), (12, 28)]));
        // New Year's Day on a Saturday is taken on the Monday, unlike New York's; Christmas on a
        // Saturday takes Monday and Tuesday.
        assert_eq!(dates(2022)[0], days_from_civil(2022, 1, 3));
        assert_eq!(dates(2021)[8..], on(2021, &[(12, 27), (12, 28)]));
        assert_eq!(dates(2022)[8..], on(2022, &[(12, 26), (12, 27)]));
        // Canada Day on a Saturday, and Victoria Day when 24 May is itself a Monday.
        assert!(dates(2023).contains(&days_from_civil(2023, 7, 3)));
        assert!(dates(2021).contains(&days_from_civil(2021, 5, 24)));
    }

    #[test]
    fn the_half_days_are_not_new_yorks() {
        let (toronto, us) = (Exchanges::Toronto, Exchanges::UnitedStates);
        // The Friday after US Thanksgiving: New York closes at 13:00, Toronto does not.
        let after_thanksgiving = days_from_civil(2026, 11, 27);
        assert!(us.is_early_close(after_thanksgiving));
        assert!(!toronto.is_early_close(after_thanksgiving));
        assert!(toronto.is_trading_day(days_from_civil(2026, 11, 26)));
        // 24 December 2027 is a Friday: a US holiday, a Toronto half day.
        let eve = days_from_civil(2027, 12, 24);
        assert!(us.is_holiday(eve));
        assert!(toronto.is_early_close(eve) && toronto.is_trading_day(eve));
        assert!(!toronto.is_early_close(days_from_civil(2022, 12, 24)));
    }

    #[test]
    fn the_lists_are_in_order_and_never_name_a_weekend() {
        for list in [holidays(), early_closes()] {
            assert!(list.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(list.iter().all(|&day| is_weekday(day)));
        }
        // A weekend and Christmas's two days off are the longest closure.
        let longest = holidays()
            .iter()
            .map(|&day| {
                let mut end = day;
                let mut start = day;
                while !Exchanges::Toronto.is_trading_day(end + 1) {
                    end += 1;
                }
                while !Exchanges::Toronto.is_trading_day(start - 1) {
                    start -= 1;
                }
                end - start + 1
            })
            .max();
        assert_eq!(longest, Some(4));
    }
}
