//! The Report tab's closed trades: one row each, newest first, in aligned columns (number, side,
//! entry to exit, how long it was held, what it made). Hovering a row says when it ran, its orders
//! and their comments, and shows a target beside its entry and exit price: each takes the chart
//! to that bar, as TradingView's "Show on chart" does for each order.

use super::tab_chrome::{self as chrome, card, hairline, panel};
use crate::i18n::{tr, tr_n};
use crate::ui::icons::{self, Icon};
use crate::ui::pine::bar_time::{self, BarDates};
use crate::ui::pine::report::{self, PineReportFormat};
use crate::ui::{kit, theme};
use degenview_pine::strategy::{StrategyReport, Trade};
use eframe::egui::{Color32, Galley, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

/// The most trades listed; the rest are counted under the list.
const TRADE_LIMIT: usize = 100;
const ROW_HEIGHT: f32 = 30.0;
const PAD_X: f32 = 12.0;
/// The space between two columns.
const GAP: f32 = 12.0;
const SIDE_ICON: f32 = 10.0;
/// The room beside each price for its target, held free so nothing moves when it appears. A row
/// without it to spare keeps the prices whole and puts both targets over the side instead.
const TARGET: f32 = 20.0;
/// The narrowest the prices may get before the held column, then the prices, give way.
const MIN_PRICES: f32 = 64.0;

/// The trades card, or a word on where trades will show while there are none. `dates` says how
/// the bars the strategy ran over are dated. Returns the bar time of the entry or exit whose
/// target was clicked.
pub(super) fn trades_card(ui: &mut Ui, report: &StrategyReport, dates: BarDates) -> Option<i64> {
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
    let shown: Vec<&Trade> = report.trades.iter().rev().take(TRADE_LIMIT).collect();
    let columns = Columns::measure(ui, &shown);
    let mut chosen = None;
    card(ui, |ui| {
        for (index, trade) in shown.into_iter().enumerate() {
            if index > 0 {
                hairline(ui);
            }
            chosen = trade_row(ui, trade, &columns, dates).or(chosen);
        }
    });
    if report.trades.len() > TRADE_LIMIT {
        chrome::footnote(
            ui,
            &tr!(
                "Showing the latest {shown} of {total}",
                shown = TRADE_LIMIT,
                total = report.trades.len()
            ),
        );
    }
    chosen
}

/// "1 bar", "12 bars": how long a trade was held.
pub(super) fn held(trade: &Trade) -> String {
    let bars = trade.exit_bar.saturating_sub(trade.entry_bar);
    tr_n!(bars, "{count} bar", "{count} bars")
}

/// What hovering a trade says: when it opened and closed, then its orders, size and comments.
fn hover_text(trade: &Trade, dates: BarDates) -> String {
    let summary = report::trade_summary(trade);
    if trade.entry_time > 0 && trade.exit_time > 0 {
        format!(
            "{} \u{2192} {}\n{summary}",
            bar_time::moment_text(dates, trade.entry_time),
            bar_time::moment_text(dates, trade.exit_time)
        )
    } else {
        summary
    }
}

/// The widths the rows share, so their columns line up.
struct Columns {
    number: f32,
    side: f32,
    held: f32,
    profit: f32,
    /// The entry and exit prices, whole.
    prices: f32,
}

impl Columns {
    fn measure(ui: &Ui, trades: &[&Trade]) -> Self {
        let width = |text: &str, size: f32, weight: f32| {
            kit::digits(ui, text, size, weight, Color32::PLACEHOLDER, f32::INFINITY)
                .size()
                .x
        };
        let widest = |text: &dyn Fn(&Trade) -> String, size: f32, weight: f32| {
            trades
                .iter()
                .map(|trade| width(&text(trade), size, weight))
                .fold(0.0, f32::max)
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
            held: widest(&held, kit::size::CAPTION, kit::REGULAR),
            profit: widest(&profit, kit::size::SUBHEADLINE, kit::MEDIUM),
            prices: widest(&prices, kit::size::SUBHEADLINE, kit::REGULAR),
        }
    }
}

fn long() -> &'static str {
    tr!("Long")
}

fn short() -> &'static str {
    tr!("Short")
}

fn prices(trade: &Trade) -> String {
    format!(
        "{} \u{2192} {}",
        PineReportFormat::price(trade.entry_price),
        PineReportFormat::price(trade.exit_price)
    )
}

fn number(trade: &Trade) -> String {
    format!("#{}", trade.id)
}

fn profit(trade: &Trade) -> String {
    PineReportFormat::signed_money(trade.profit)
}

/// One trade: its number and side, where it went in and out, how long it was held, and what it
/// made. In a narrow card the held column, then the prices, give way to the profit. Returns the
/// bar time of the entry or exit whose target was clicked.
fn trade_row(ui: &mut Ui, trade: &Trade, columns: &Columns, dates: BarDates) -> Option<i64> {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    // The targets sit on top of the row, so the row is asked for the pointer, not for its hover.
    let pointed = ui.is_enabled() && response.contains_pointer();
    if pointed {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(4.0, 1.0)), 6.0, theme::ink(10));
    }
    let painter = ui.painter().with_clip_rect(rect);
    let mid = rect.center().y;
    let paint = |left: f32, galley: Arc<Galley>| {
        let top = mid - galley.size().y / 2.0;
        painter.galley(pos2(left, top), galley, Color32::PLACEHOLDER);
    };
    let caption = |text: &str| {
        kit::digits(
            ui,
            text,
            kit::size::CAPTION,
            kit::REGULAR,
            theme::text_tertiary(),
            f32::INFINITY,
        )
    };

    let number_x = rect.left() + PAD_X;
    paint(number_x, caption(&number(trade)));

    let side_x = number_x + columns.number + GAP;
    let prices_x = side_x + columns.side + GAP;
    let profit_x = rect.right() - PAD_X - columns.profit;
    let amount = kit::digits(
        ui,
        &profit(trade),
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        report::tint(trade.profit, theme::text_primary()),
        f32::INFINITY,
    );
    paint(rect.right() - PAD_X - amount.size().x, amount);

    let held_x = profit_x - GAP - columns.held;
    let with_held = held_x - GAP - prices_x >= columns.prices.max(MIN_PRICES);
    if with_held {
        let galley = caption(&held(trade));
        paint(held_x + columns.held - galley.size().x, galley);
    }
    let prices_right = if with_held { held_x } else { profit_x } - GAP;
    let free = prices_right - prices_x;
    let beside = free - 2.0 * TARGET >= columns.prices;
    let room = if beside { free - 2.0 * TARGET } else { free };

    let ids = [0, 1].map(|slot| kit::child_button_id(response.id, slot));
    // A target focused from the keyboard is drawn too, so Enter is not pressed blind.
    let targets_shown = pointed || ui.memory(|m| ids.iter().any(|id| m.has_focus(*id)));
    let mut targets = None;
    if room >= MIN_PRICES / 2.0 {
        let galley = kit::digits(
            ui,
            &prices(trade),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
            room,
        );
        let (left, at) = if beside {
            let exit_x = prices_x + TARGET + galley.size().x;
            (prices_x + TARGET, [prices_x, exit_x])
        } else {
            (prices_x, [side_x, side_x + TARGET])
        };
        targets = Some(at);
        paint(left, galley);
    }
    // Targets with no room of their own stand where the side is written.
    if beside || targets.is_none() || !targets_shown {
        let (icon, side) = if trade.is_long {
            (Icon::ArrowUpRight, long())
        } else {
            (Icon::ArrowDownRight, short())
        };
        icons::paint(
            &painter,
            Rect::from_min_size(pos2(side_x, mid - SIDE_ICON / 2.0), Vec2::splat(SIDE_ICON)),
            icon,
            theme::text_secondary(),
        );
        paint(
            side_x + SIDE_ICON + 4.0,
            kit::galley(
                ui,
                side,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_primary(),
                f32::INFINITY,
            ),
        );
    }
    response.on_hover_text(hover_text(trade, dates));

    let [entry_x, exit_x] = targets?;
    let number = number(trade);
    let mut chosen = None;
    for (id, x, time_ms, tip) in [
        (
            ids[0],
            entry_x,
            trade.entry_time,
            tr!("Show entry of trade {number} on chart", number = number),
        ),
        (
            ids[1],
            exit_x,
            trade.exit_time,
            tr!("Show exit of trade {number} on chart", number = number),
        ),
    ] {
        let target = Rect::from_min_size(pos2(x, mid - TARGET / 2.0), Vec2::splat(TARGET));
        let button = kit::hover_button(ui, target, id, Icon::Target, &tip, targets_shown, true);
        if button.clicked() {
            chosen = Some(time_ms);
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine_studio::drawer::fixtures::{strategy_of, trade};
    use crate::ui::render_tests::{Clicker, Screen};
    use eframe::egui::Event;
    use std::cell::Cell;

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
    fn hovering_names_the_times_only_when_the_trade_has_them() {
        let mut trade = Trade {
            entry_id: "Long".into(),
            exit_id: "Exit".into(),
            quantity: 1.0,
            ..Trade::default()
        };
        assert_eq!(
            hover_text(&trade, BarDates::default()),
            "Long \u{2192} Exit \u{b7} qty 1"
        );
        trade.entry_time = 1_700_000_000_000;
        trade.exit_time = 1_700_003_600_000;
        let text = hover_text(&trade, BarDates::default());
        assert_eq!(
            text.lines().next(),
            Some("Nov 14, 10:13 PM \u{2192} Nov 14, 11:13 PM")
        );
        assert_eq!(text.lines().count(), 2);
        assert!(text.ends_with("Long \u{2192} Exit \u{b7} qty 1"));
        // On a stock's daily bars, dated at the open of their sessions, it is their dates.
        trade.entry_time = 1_797_949_800_000;
        trade.exit_time = trade.entry_time + 86_400_000;
        let daily = BarDates {
            calendar: Some(degenview_market_core::market::bucket::Calendar {
                grid: degenview_market_core::market::bucket::Grid::UsEquities,
                timeframe: degenview_market_core::Timeframe::DAY_1,
            }),
            daily: None,
        };
        assert_eq!(
            hover_text(&trade, daily).lines().next(),
            Some("Dec 22, 2026 \u{2192} Dec 23, 2026")
        );
    }

    #[test]
    fn each_target_chooses_its_own_bar_and_the_row_itself_chooses_nothing() {
        let mut report = strategy_of([65.0].into_iter());
        report.trades = vec![Trade {
            id: 7,
            entry_time: 1_700_000_000_000,
            exit_time: 1_700_003_600_000,
            ..trade(1, true, 65.0)
        }];
        let mut screen = Clicker::new(vec2(420.0, 200.0));
        let chosen = Cell::new(None);
        let mut body = |ui: &mut Ui| {
            if let Some(time_ms) = trades_card(ui, &report, BarDates::default()) {
                chosen.set(Some(time_ms));
            }
        };
        screen.frame(Vec::new(), &mut body);
        // Before any click, which hides tooltips: the pointer rests on the exit's target, just
        // past the prices, and its words are said once.
        let prices = screen.rects_of("101 \u{2192} 102")[0];
        let target = pos2(prices.right() + TARGET / 2.0, prices.center().y);
        screen.frame(vec![Event::PointerMoved(target)], &mut body);
        for _ in 0..60 {
            screen.frame(Vec::new(), &mut body);
        }
        let shown = screen.rects_of("Show exit of trade #7 on chart");
        assert_eq!(shown.len(), 1, "{shown:?}");

        screen.click_text("Long", &mut body);
        assert_eq!(chosen.take(), None, "a click on the row");

        screen.click("Show entry of trade #7 on chart", &mut body);
        assert_eq!(chosen.take(), Some(1_700_000_000_000));
        screen.click("Show exit of trade #7 on chart", &mut body);
        assert_eq!(chosen.take(), Some(1_700_003_600_000));
    }

    /// A card too narrow for the targets beside the prices keeps the prices whole: the targets
    /// stand over the side instead, and work there.
    #[test]
    fn a_narrow_row_keeps_its_prices_whole_and_puts_the_targets_over_the_side() {
        let mut report = strategy_of([65.0].into_iter());
        report.trades = vec![Trade {
            entry_time: 1_700_000_000_000,
            exit_time: 1_700_003_600_000,
            entry_price: 100_123.45,
            exit_price: 101_234.56,
            ..trade(1, true, 65.0)
        }];
        let prices = prices(&report.trades[0]);
        let mut screen = Clicker::new(vec2(320.0, 200.0));
        let chosen = Cell::new(None);
        let mut body = |ui: &mut Ui| {
            if let Some(time_ms) = trades_card(ui, &report, BarDates::default()) {
                chosen.set(Some(time_ms));
            }
        };
        screen.frame(Vec::new(), &mut body);
        let side = screen.rects_of("Long")[0];
        screen.frame(vec![Event::PointerMoved(side.center())], &mut body);
        assert!(
            screen.rects_of("Long").is_empty(),
            "the targets stand there"
        );
        screen.click("Show exit of trade #1 on chart", &mut body);
        assert_eq!(chosen.take(), Some(1_700_003_600_000));
    }

    /// The held column gives way before the prices are cut, at every width that has room for them.
    #[test]
    fn prices_are_never_cut_while_there_is_room_without_the_held_column() {
        let mut report = strategy_of([65.0].into_iter());
        report.trades = vec![Trade {
            entry_price: 100_123.45,
            exit_price: 101_234.56,
            entry_bar: 1,
            exit_bar: 3,
            ..trade(1, true, 65.0)
        }];
        let prices = prices(&report.trades[0]);
        for width in (320..=480).step_by(4) {
            let mut screen = Screen::new(vec2(width as f32, 200.0));
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    trades_card(ui, &report, BarDates::default());
                }));
            }
            let cut = Screen::truncated_text(&last.expect("a frame"));
            assert!(!cut.contains(&prices), "at {width}: {cut:?}");
        }
    }
}
