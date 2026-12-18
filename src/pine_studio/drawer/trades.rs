//! The Report tab's closed trades: one row each, newest first. Its first line holds aligned columns
//! (number, side, size, entry to exit, what it made), its second when it ran and how long it was
//! held. Hovering a row names its orders and their comments; a double click shows it on the chart.

use super::tab_chrome::{self as chrome, card, hairline, panel};
use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::pine::{report, trade_text};
use crate::ui::{kit, theme};
use degenview_pine::strategy::{StrategyReport, Trade};
use eframe::egui::{Color32, Galley, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

/// The most trades listed; the rest are counted under the list.
const TRADE_LIMIT: usize = 100;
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

/// The trades card, or a word on where trades will show while there are none. Returns the entry
/// time of a trade double-clicked, for the chart to show.
pub(super) fn trades_card(ui: &mut Ui, report: &StrategyReport) -> Option<i64> {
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
    let opened = card(ui, |ui| {
        let mut opened = None;
        for (index, trade) in shown.into_iter().enumerate() {
            if index > 0 {
                hairline(ui);
            }
            if trade_row(ui, trade, &columns) && trade.entry_time > 0 {
                opened = Some(trade.entry_time);
            }
        }
        opened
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
    opened
}

/// What hovering a trade says: its orders, size and comments, and that a double click shows it.
fn hover_text(trade: &Trade) -> String {
    format!(
        "{}\n{}",
        report::trade_summary(trade),
        tr!("Double-click to show it on the chart")
    )
}

/// The widths the rows share, so their columns line up.
struct Columns {
    number: f32,
    side: f32,
    size: f32,
    profit: f32,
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
            number: widest(&trade_text::number, kit::size::CAPTION, kit::REGULAR),
            // Wide enough for either word, whichever language they are in.
            side: SIDE_ICON
                + 4.0
                + width(trade_text::side(true), kit::size::SUBHEADLINE, kit::REGULAR).max(width(
                    trade_text::side(false),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                )),
            size: widest(
                &|trade| trade_text::size(trade.quantity),
                kit::size::CAPTION,
                kit::REGULAR,
            ),
            profit: widest(&trade_text::profit, kit::size::SUBHEADLINE, kit::MEDIUM),
        }
    }
}

/// One trade, on two lines: its number, side and size, where it went in and out and what it made;
/// under them when it ran and how long it was held. In a narrow card the size, then the prices,
/// give way to the profit. Returns whether it was double-clicked.
fn trade_row(ui: &mut Ui, trade: &Trade, columns: &Columns) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(4.0, 1.0)), 6.0, theme::ink(10));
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
    paint(
        number_x,
        first,
        caption(&trade_text::number(trade), f32::INFINITY),
    );

    let side_x = number_x + columns.number + GAP;
    let icon = if trade.is_long {
        Icon::ArrowUpRight
    } else {
        Icon::ArrowDownRight
    };
    let side = trade_text::side(trade.is_long);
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
        &trade_text::profit(trade),
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        report::tint(trade.profit, theme::text_primary()),
        f32::INFINITY,
    );
    paint(rect.right() - PAD_X - amount.size().x, first, amount);

    let size_x = side_x + columns.side + GAP;
    let with_size = profit_x - GAP - (size_x + columns.size + GAP) >= MIN_PRICES;
    if with_size {
        paint(
            size_x,
            first,
            caption(&trade_text::size(trade.quantity), f32::INFINITY),
        );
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
                &trade_text::prices(trade),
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
        caption(&trade_text::times(trade), rect.right() - PAD_X - side_x),
    );
    response.on_hover_text(hover_text(trade)).double_clicked()
}
