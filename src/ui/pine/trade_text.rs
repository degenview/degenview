//! How a strategy's trade is written: in full in the Report's list of trades (its number, side and
//! size, the prices it went in and out at, what it made, when it ran and how long it was held), and
//! in one line at each of its marks on the chart (what the mark did, its size, price and profit).

use crate::i18n::datetime;
use crate::i18n::{tr, tr_n};
use crate::service::system::timezone::local_utc_offset_secs;
use crate::ui::kit::time_text::{clock_time, date_time_text};
use crate::ui::pine::report::PineReportFormat;
use degenview_market_core::calendar::civil_from_days;
use degenview_pine::strategy::{OpenTrade, Trade};

/// "Long" or "Short".
pub fn side(is_long: bool) -> &'static str {
    if is_long { tr!("Long") } else { tr!("Short") }
}

/// "#12".
pub fn number(trade: &Trade) -> String {
    format!("#{}", trade.id)
}

/// "Qty 3": how much was traded.
pub fn size(quantity: f64) -> String {
    tr!(
        "Qty {quantity}",
        quantity = PineReportFormat::price(quantity)
    )
}

/// "3,086 \u{2192} 3,077": where the trade went in and out.
pub fn prices(trade: &Trade) -> String {
    format!(
        "{} \u{2192} {}",
        PineReportFormat::price(trade.entry_price),
        PineReportFormat::price(trade.exit_price)
    )
}

/// "+96.16": what the trade made.
pub fn profit(trade: &Trade) -> String {
    PineReportFormat::signed_money(trade.profit)
}

/// "1 bar", "12 bars": how long a trade was held.
pub fn held(trade: &Trade) -> String {
    let bars = trade.exit_bar.saturating_sub(trade.entry_bar);
    tr_n!(bars, "{count} bar", "{count} bars")
}

/// "Jul 8, 2026 14:15 \u{2192} 14:45": when the trade opened and closed, `offset_secs` from UTC.
/// The close leaves out the day when it is the entry's, and the year when that is. None while the
/// trade has no times.
fn when(trade: &Trade, offset_secs: impl Fn(i64) -> i64) -> Option<String> {
    if trade.entry_time <= 0 || trade.exit_time <= 0 {
        return None;
    }
    let local = |ms: i64| ms + offset_secs(ms) * 1_000;
    let (entry, exit) = (local(trade.entry_time), local(trade.exit_time));
    let day = |ms: i64| civil_from_days(ms.div_euclid(86_400_000));
    let closed = match (day(entry), day(exit)) {
        (opened, closed) if opened == closed => clock_time(exit, 0),
        ((year, ..), closed) if year == closed.0 => {
            let minutes = exit.rem_euclid(86_400_000) / 60_000;
            datetime::month_day_time(closed, (minutes / 60, minutes % 60, 0), false)
        }
        _ => date_time_text(exit, 0),
    };
    Some(format!("{} \u{2192} {closed}", date_time_text(entry, 0)))
}

/// When the trade ran, in the system time zone, then how long it was held.
pub fn times(trade: &Trade) -> String {
    match when(trade, local_utc_offset_secs) {
        Some(when) => format!("{when} \u{b7} {}", held(trade)),
        None => held(trade),
    }
}

/// "Long entry", "Short exit": what a trade's mark on the chart did, as Wenhua's BK, SK, SP and
/// BP say it.
fn action(is_long: bool, entry: bool) -> &'static str {
    match (is_long, entry) {
        (true, true) => tr!("Long entry"),
        (false, true) => tr!("Short entry"),
        (true, false) => tr!("Long exit"),
        (false, false) => tr!("Short exit"),
    }
}

/// "#12", "#12, #14", "#12–#15": the numbers of the trades whose marks lie on one another. A run
/// of more than three in a row is written as its ends.
fn numbers(trades: &[&Trade]) -> String {
    let mut ids: Vec<usize> = trades.iter().map(|trade| trade.id).collect();
    ids.sort_unstable();
    match (ids.first(), ids.last()) {
        (Some(&first), Some(&last)) if ids.len() > 3 && last - first + 1 == ids.len() => {
            format!("#{first}\u{2013}#{last}")
        }
        _ => ids
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// What pointing at an entry arrow says, for the trades that entered there on one bar, one side
/// and one price: "#12, #13 Short entry · Qty 2 · 3,165".
pub fn entry_mark(trades: &[&Trade]) -> String {
    let Some(first) = trades.first() else {
        return String::new();
    };
    format!(
        "{} {} \u{b7} {} \u{b7} {}",
        numbers(trades),
        action(first.is_long, true),
        size(trades.iter().map(|trade| trade.quantity).sum()),
        PineReportFormat::price(first.entry_price)
    )
}

/// What pointing at an exit dot says, for the trades that closed there, with what they made
/// together: "#12, #13 Short exit · Qty 2 · 3,146 · +367.38".
pub fn exit_mark(trades: &[&Trade]) -> String {
    let Some(first) = trades.first() else {
        return String::new();
    };
    format!(
        "{} {} \u{b7} {} \u{b7} {} \u{b7} {}",
        numbers(trades),
        action(first.is_long, false),
        size(trades.iter().map(|trade| trade.quantity).sum()),
        PineReportFormat::price(first.exit_price),
        PineReportFormat::signed_money(trades.iter().map(|trade| trade.profit).sum())
    )
}

/// What pointing at an open trade's arrow says, for those open from one bar, side and price:
/// "Long entry · Qty 1 · 3,100 · Still open". A trade is numbered when it closes, so an open one
/// has no number yet.
pub fn open_mark(trades: &[&OpenTrade]) -> String {
    let Some(first) = trades.first() else {
        return String::new();
    };
    format!(
        "{} \u{b7} {} \u{b7} {} \u{b7} {}",
        action(first.is_long, true),
        size(trades.iter().map(|trade| trade.quantity).sum()),
        PineReportFormat::price(first.entry_price),
        tr!("Still open")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trade_is_held_for_the_bars_between_its_entry_and_exit() {
        let trade = |entry_bar, exit_bar| Trade {
            entry_bar,
            exit_bar,
            ..Trade::default()
        };
        assert_eq!(held(&trade(10, 10)), "0 bars");
        assert_eq!(held(&trade(10, 11)), "1 bar");
        assert_eq!(held(&trade(10, 22)), "12 bars");
    }

    #[test]
    fn the_close_leaves_out_what_it_shares_with_the_entry() {
        // 2023-11-14 22:13:20 UTC.
        let entry_time = 1_700_000_000_000;
        let trade = |minutes: i64| Trade {
            entry_time,
            exit_time: entry_time + minutes * 60_000,
            ..Trade::default()
        };
        let utc = |_| 0;
        assert_eq!(
            when(&trade(30), utc).as_deref(),
            Some("Nov 14, 2023 22:13 \u{2192} 22:43")
        );
        assert_eq!(
            when(&trade(120), utc).as_deref(),
            Some("Nov 14, 2023 22:13 \u{2192} Nov 15, 00:13")
        );
        assert_eq!(
            when(&trade(60 * 24 * 60), utc).as_deref(),
            Some("Nov 14, 2023 22:13 \u{2192} Jan 13, 2024 22:13")
        );
        // Eight hours east both times fall on the next day.
        assert_eq!(
            when(&trade(120), |_| 8 * 3_600).as_deref(),
            Some("Nov 15, 2023 06:13 \u{2192} 08:13")
        );
    }

    #[test]
    fn a_trade_without_times_says_only_how_long_it_was_held() {
        let trade = Trade {
            entry_bar: 4,
            exit_bar: 7,
            ..Trade::default()
        };
        assert_eq!(when(&trade, |_| 0), None);
        assert_eq!(times(&trade), "3 bars");
    }

    #[test]
    fn a_trades_marks_say_what_each_did_and_the_exit_what_it_made() {
        let trade = Trade {
            id: 12,
            is_long: false,
            quantity: 2.0,
            entry_price: 3_165.0,
            exit_price: 3_146.0,
            profit: 183.69,
            ..Trade::default()
        };
        assert_eq!(
            entry_mark(&[&trade]),
            "#12 Short entry \u{b7} Qty 2 \u{b7} 3,165"
        );
        assert_eq!(
            exit_mark(&[&trade]),
            "#12 Short exit \u{b7} Qty 2 \u{b7} 3,146 \u{b7} +183.69"
        );
        let open = OpenTrade {
            is_long: true,
            quantity: 1.0,
            entry_price: 3_100.0,
            ..OpenTrade::default()
        };
        assert_eq!(
            open_mark(&[&open, &open]),
            "Long entry \u{b7} Qty 2 \u{b7} 3,100 \u{b7} Still open"
        );
    }

    #[test]
    fn trades_closed_together_add_up_at_their_one_mark() {
        let trade = |id: usize, profit: f64| Trade {
            id,
            is_long: true,
            quantity: 1.0,
            exit_price: 4_665.0,
            profit,
            ..Trade::default()
        };
        let (a, b) = (trade(1541, -579.41), trade(1540, -359.37));
        assert_eq!(
            exit_mark(&[&a, &b]),
            "#1540, #1541 Long exit \u{b7} Qty 2 \u{b7} 4,665 \u{b7} -938.78"
        );
        let run: Vec<Trade> = (7..=10).map(|id| trade(id, 1.0)).collect();
        let refs: Vec<&Trade> = run.iter().collect();
        assert!(exit_mark(&refs).starts_with("#7\u{2013}#10 Long exit \u{b7} Qty 4"));
        let gaps = [trade(3, 1.0), trade(5, 1.0), trade(6, 1.0), trade(9, 1.0)];
        let refs: Vec<&Trade> = gaps.iter().collect();
        assert!(exit_mark(&refs).starts_with("#3, #5, #6, #9 Long exit"));
    }
}
