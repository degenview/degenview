//! The Report tab's closed trades: one row each, newest first. Its first line holds aligned columns
//! (number, side, size, entry to exit, what it made), its second when it ran and how long it was
//! held. Hovering a row names its orders and their comments; a double click shows it on the chart.
//! Every trade is listed, though only the rows in view are drawn; a trade picked on the equity
//! curve is marked and scrolled to.

use super::tab_chrome::{self as chrome, card, hairline, panel};
use crate::i18n::datetime;
use crate::i18n::{tr, tr_n};
use crate::service::system::timezone::local_utc_offset_secs;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::time_text::{clock_time, date_time_text};
use crate::ui::pine::report::{self, PineReportFormat};
use crate::ui::{kit, theme};
use degenview_market_core::calendar::civil_from_days;
use degenview_pine::strategy::{StrategyReport, Trade};
use eframe::egui::{Color32, Galley, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

const ROW_HEIGHT: f32 = 44.0;
/// Where the middles of a row's two lines sit below its top.
const FIRST_LINE: f32 = 16.0;
const SECOND_LINE: f32 = 31.0;
const PAD_X: f32 = 12.0;
/// The space between two columns.
const GAP: f32 = 12.0;
const SIDE_ICON: f32 = 10.0;
/// The narrowest the prices may get before the size column, then the prices, give way.
const MIN_PRICES: f32 = 64.0;

/// A trade picked elsewhere in the report, and whether the list still has to scroll to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Focus {
    pub id: usize,
    pub reveal: bool,
}

/// The trade the equity was riding at `bar`: the latest one open on it, else the latest closed
/// before it.
pub(super) fn trade_at(trades: &[Trade], bar: usize) -> Option<&Trade> {
    trades
        .iter()
        .filter(|trade| trade.entry_bar <= bar)
        .max_by_key(|trade| (trade.exit_bar >= bar, trade.entry_bar, trade.id))
}

/// The trades card, or a word on where trades will show while there are none. `focus` is a trade
/// picked on the equity curve. Returns the entry time of a trade double-clicked, for the chart to
/// show.
pub(super) fn trades_card(
    ui: &mut Ui,
    report: &StrategyReport,
    focus: Option<Focus>,
) -> Option<i64> {
    if report.trades.is_empty() {
        chrome::caption(ui, tr!("Trades"));
        panel(ui, |ui| {
            ui.label(kit::text(
                tr!("No closed trades yet"),
                kit::size::CALLOUT,
                kit::MEDIUM,
                theme::text_secondary(),
            ));
            ui.add_space(3.0);
            ui.label(kit::text(
                tr!("Each trade is listed here once the strategy closes it."),
                kit::size::CAPTION,
                kit::REGULAR,
                theme::text_tertiary(),
            ));
        });
        return None;
    }
    chrome::caption(ui, &tr!("Trades ({count})", count = report.trades.len()));
    let columns = Columns::measure(ui, &report.trades);
    card(ui, |ui| {
        let mut opened = None;
        for (index, trade) in report.trades.iter().rev().enumerate() {
            if index > 0 {
                hairline(ui);
            }
            let focused = focus.filter(|focus| focus.id == trade.id);
            if trade_row(ui, trade, &columns, focused) && trade.entry_time > 0 {
                opened = Some(trade.entry_time);
            }
        }
        opened
    })
}

/// "1 bar", "12 bars": how long a trade was held.
pub(super) fn held(trade: &Trade) -> String {
    let bars = trade.exit_bar.saturating_sub(trade.entry_bar);
    tr_n!(bars, "{count} bar", "{count} bars")
}

/// What hovering a trade says: its orders, size and comments, and that a double click shows it.
fn hover_text(trade: &Trade) -> String {
    format!(
        "{}\n{}",
        report::trade_summary(trade),
        tr!("Double-click to show it on the chart")
    )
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

/// The row's second line: when the trade ran, then how long it was held.
fn second_line(trade: &Trade) -> String {
    match when(trade, local_utc_offset_secs) {
        Some(when) => format!("{when} \u{b7} {}", held(trade)),
        None => held(trade),
    }
}

/// The widths the rows share, so their columns line up.
struct Columns {
    number: f32,
    side: f32,
    size: f32,
    profit: f32,
}

impl Columns {
    /// Each column is measured on its longest text: the digits are close enough in width, and
    /// thousands of trades need not be laid out every frame.
    fn measure(ui: &Ui, trades: &[Trade]) -> Self {
        let width = |text: &str, size: f32, weight: f32| {
            kit::digits(ui, text, size, weight, Color32::PLACEHOLDER, f32::INFINITY)
                .size()
                .x
        };
        let widest = |text: &dyn Fn(&Trade) -> String, size: f32, weight: f32| {
            let longest = trades
                .iter()
                .map(text)
                .max_by_key(|text| text.chars().count())
                .unwrap_or_default();
            width(&longest, size, weight)
        };
        Self {
            number: widest(&number, kit::size::CAPTION, kit::REGULAR),
            // Wide enough for either word, whichever language they are in.
            side: SIDE_ICON
                + 4.0
                + width(long(), kit::size::SUBHEADLINE, kit::REGULAR).max(width(
                    short(),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                )),
            size: widest(&size, kit::size::CAPTION, kit::REGULAR),
            profit: widest(&profit, kit::size::SUBHEADLINE, kit::MEDIUM),
        }
    }
}

fn long() -> &'static str {
    tr!("Long")
}

fn short() -> &'static str {
    tr!("Short")
}

fn number(trade: &Trade) -> String {
    format!("#{}", trade.id)
}

/// "Qty 3": how much was traded.
fn size(trade: &Trade) -> String {
    tr!(
        "Qty {quantity}",
        quantity = PineReportFormat::price(trade.quantity)
    )
}

fn profit(trade: &Trade) -> String {
    PineReportFormat::signed_money(trade.profit)
}

/// One trade, on two lines: its number, side and size, where it went in and out and what it made;
/// under them when it ran and how long it was held. In a narrow card the size, then the prices,
/// give way to the profit. A `focused` row is marked, and scrolled to while it asks to be. Every
/// trade takes its room, so the list scrolls over all of them, but only a row in view is drawn
/// and answers the pointer. Returns whether it was double-clicked.
fn trade_row(ui: &mut Ui, trade: &Trade, columns: &Columns, focused: Option<Focus>) -> bool {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
    if focused.is_some_and(|focus| focus.reveal) {
        ui.scroll_to_rect(rect, None);
    }
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("trade-row", trade.id)),
        Sense::click(),
    );
    let plate = rect.shrink2(vec2(4.0, 1.0));
    if focused.is_some() {
        ui.painter()
            .rect_filled(plate, 6.0, theme::selected_tint(response.hovered()));
    } else if response.hovered() {
        ui.painter().rect_filled(plate, 6.0, theme::ink(10));
    }
    let painter = ui.painter().with_clip_rect(rect);
    let first = rect.top() + FIRST_LINE;
    let paint = |left: f32, middle: f32, galley: Arc<Galley>| {
        let top = middle - galley.size().y / 2.0;
        painter.galley(pos2(left, top), galley, Color32::PLACEHOLDER);
    };
    let caption = |text: &str, max_width: f32| {
        kit::digits(
            ui,
            text,
            kit::size::CAPTION,
            kit::REGULAR,
            theme::text_tertiary(),
            max_width,
        )
    };

    let number_x = rect.left() + PAD_X;
    paint(number_x, first, caption(&number(trade), f32::INFINITY));

    let side_x = number_x + columns.number + GAP;
    let (icon, side) = if trade.is_long {
        (Icon::ArrowUpRight, long())
    } else {
        (Icon::ArrowDownRight, short())
    };
    icons::paint(
        &painter,
        Rect::from_min_size(
            pos2(side_x, first - SIDE_ICON / 2.0),
            Vec2::splat(SIDE_ICON),
        ),
        icon,
        theme::text_secondary(),
    );
    paint(
        side_x + SIDE_ICON + 4.0,
        first,
        kit::galley(
            ui,
            side,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_primary(),
            f32::INFINITY,
        ),
    );

    let profit_x = rect.right() - PAD_X - columns.profit;
    let amount = kit::digits(
        ui,
        &profit(trade),
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        report::tint(trade.profit, theme::text_primary()),
        f32::INFINITY,
    );
    paint(rect.right() - PAD_X - amount.size().x, first, amount);

    let size_x = side_x + columns.side + GAP;
    let with_size = profit_x - GAP - (size_x + columns.size + GAP) >= MIN_PRICES;
    if with_size {
        paint(size_x, first, caption(&size(trade), f32::INFINITY));
    }
    let prices_x = if with_size {
        size_x + columns.size + GAP
    } else {
        size_x
    };
    let room = profit_x - GAP - prices_x;
    if room >= MIN_PRICES / 2.0 {
        paint(
            prices_x,
            first,
            kit::digits(
                ui,
                &format!(
                    "{} \u{2192} {}",
                    PineReportFormat::price(trade.entry_price),
                    PineReportFormat::price(trade.exit_price)
                ),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
                room,
            ),
        );
    }

    paint(
        side_x,
        rect.top() + SECOND_LINE,
        caption(&second_line(trade), rect.right() - PAD_X - side_x),
    );
    response.on_hover_text(hover_text(trade)).double_clicked()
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
        assert_eq!(second_line(&trade), "3 bars");
    }

    fn held_over(id: usize, entry_bar: usize, exit_bar: usize) -> Trade {
        Trade {
            id,
            entry_bar,
            exit_bar,
            ..Trade::default()
        }
    }

    #[test]
    fn a_bar_belongs_to_the_trade_open_on_it_else_the_last_one_closed() {
        let trades = [
            held_over(1, 10, 20),
            held_over(2, 15, 30),
            held_over(3, 40, 50),
        ];
        let at = |bar| trade_at(&trades, bar).map(|trade| trade.id);
        assert_eq!(at(5), None);
        assert_eq!(at(12), Some(1));
        // Both are open; the later entry is the one the equity moves with last.
        assert_eq!(at(18), Some(2));
        // Flat between them: the trade that closed last.
        assert_eq!(at(35), Some(2));
        assert_eq!(at(45), Some(3));
        assert_eq!(at(99), Some(3));
    }

    #[test]
    fn every_trade_is_listed_and_a_picked_one_is_scrolled_into_view() {
        use crate::ui::render_tests::Screen;
        use crate::ui::trade::pseudo_text::painted;
        let report = StrategyReport {
            settings: degenview_pine::strategy::StrategySettings::default(),
            trades: (1..=250).map(|id| held_over(id, id, id)).collect(),
            open_trades: Vec::new(),
            equity: Vec::new(),
            open_profit: 0.0,
            chart: crate::model::ChartKind::Standard,
        };
        // Room for a few rows: the list scrolls over all 250 and draws the rows in view.
        let mut screen = Screen::new(vec2(420.0, 300.0));
        let mut shown = |focus: Option<Focus>| {
            let output = screen.run(Vec::new(), |ui| {
                chrome::scroll(ui, "trades-test", |ui| trades_card(ui, &report, focus));
            });
            painted(&output)
        };
        let has = |texts: &[String], number: &str| texts.iter().any(|text| text == number);
        let newest = shown(None);
        assert!(has(&newest, "#250") && !has(&newest, "#30"));
        shown(Some(Focus {
            id: 30,
            reveal: true,
        }));
        let mut picked = Vec::new();
        for _ in 0..30 {
            picked = shown(Some(Focus {
                id: 30,
                reveal: false,
            }));
        }
        assert!(has(&picked, "#30"), "{picked:?}");
        assert!(
            !has(&picked, "#250"),
            "the newest are scrolled out and not drawn"
        );
    }
}
