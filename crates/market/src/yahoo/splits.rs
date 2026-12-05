//! Stock splits, which Yahoo applies to intraday bars only in part (measured 2026-12-05 on the
//! 5:1 split of `SENEA`/`SENEB` and the reverse splits of `INVZ`, `AAOX`, `SXTP` and `MDXH`, at 1,
//! 5 and 30 minutes):
//!
//! * **Prices** are adjusted for a split only by a request whose `period2` reaches the split's
//!   date, from New York midnight on. Such an answer lists the split in `events` (asked for with
//!   `events=split`); one that ends earlier lists nothing and holds the prices of the day they
//!   traded at.
//! * **Volume** is never adjusted, whatever the range.
//!
//! Days are adjusted, volume included, whatever the range. So an intraday answer is put on today's
//! share count here: its prices for the splits it does not list, its volume for every split.

use degenview_market_core::market::session;
use serde_json::Value;

/// One split, or a spin-off Yahoo reports as one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Split {
    /// The New York date (days since the epoch) it takes effect: bars before it are on the old
    /// share count.
    day: i64,
    /// New shares for an old one: 5 for 5:1, 0.05 for 1:20.
    ratio: f64,
}

/// The splits a chart answer (`/chart/result/0`) lists.
pub(super) fn listed(result: &Value) -> Vec<Split> {
    let Some(splits) = result.pointer("/events/splits").and_then(Value::as_object) else {
        return Vec::new();
    };
    splits
        .values()
        .filter_map(|split| {
            let number = |name: &str| split.get(name).and_then(Value::as_f64);
            let ratio = number("numerator")? / number("denominator")?;
            // Its `date`, not the key it is under, which is the answer's bar that holds it.
            let day = session::local_day(split.get("date")?.as_i64()? * 1000);
            (ratio.is_finite() && ratio > 0.0).then_some(Split { day, ratio })
        })
        .collect()
}

/// What the numbers of one bar are divided and multiplied by to be on today's share count.
pub(super) struct Adjustment {
    pub(super) price_divisor: f64,
    pub(super) volume_factor: f64,
}

/// The adjustment of a bar stamped `stamp_ms` in an answer that lists `answered`, where `later`
/// are the splits known from elsewhere (those past the answer's end, and any it shares).
pub(super) fn adjustment(stamp_ms: i64, answered: &[Split], later: &[Split]) -> Adjustment {
    let day = session::local_day(stamp_ms);
    let after = |split: &&Split| day < split.day;
    let unapplied = later
        .iter()
        .filter(after)
        .filter(|split| !answered.iter().any(|done| done.day == split.day));
    let price_divisor: f64 = unapplied.clone().map(|split| split.ratio).product();
    let applied: f64 = answered
        .iter()
        .filter(after)
        .map(|split| split.ratio)
        .product();
    Adjustment {
        price_divisor,
        volume_factor: applied * price_divisor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: i64 = 86_400_000;

    /// Noon UTC of `day`.
    fn noon(day: i64) -> i64 {
        day * DAY_MS + DAY_MS / 2
    }

    #[test]
    fn a_split_an_answer_lists_has_its_prices_applied_and_not_its_volume() {
        let split = Split {
            day: 20_774,
            ratio: 5.0,
        };
        let listed = adjustment(noon(20_773), &[split], &[]);
        assert_eq!((listed.price_divisor, listed.volume_factor), (1.0, 5.0));
        // Known from elsewhere as well: still applied once.
        let both = adjustment(noon(20_773), &[split], &[split]);
        assert_eq!((both.price_divisor, both.volume_factor), (1.0, 5.0));
        let missing = adjustment(noon(20_773), &[], &[split]);
        assert_eq!((missing.price_divisor, missing.volume_factor), (5.0, 5.0));
        // From the split's date on, shares are the new ones.
        let after = adjustment(noon(20_774), &[split], &[split]);
        assert_eq!((after.price_divisor, after.volume_factor), (1.0, 1.0));
    }

    #[test]
    fn two_splits_after_a_bar_multiply() {
        let first = Split {
            day: 20_000,
            ratio: 2.0,
        };
        let second = Split {
            day: 20_010,
            ratio: 0.25,
        };
        // A range that reaches the first and ends before the second.
        let between = adjustment(noon(19_999), &[first], &[first, second]);
        assert_eq!((between.price_divisor, between.volume_factor), (0.25, 0.5));
    }

    #[test]
    fn a_split_is_read_by_its_date_and_one_with_no_ratio_is_left_out() {
        let result = serde_json::json!({"events": {"splits": {
            "1795012200": {"date": 1794925800, "numerator": 5.0, "denominator": 1.0},
            "1": {"date": 1794925800, "numerator": 5.0, "denominator": 0.0},
            "2": {"date": 1794925800, "numerator": 0.0, "denominator": 1.0},
        }}});
        // 2026-11-17.
        assert_eq!(
            listed(&result),
            [Split {
                day: 20_774,
                ratio: 5.0
            }]
        );
        assert!(listed(&serde_json::json!({})).is_empty());
    }
}
