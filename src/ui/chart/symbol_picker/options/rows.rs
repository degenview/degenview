//! The open chain: the bar that names what it is on and switches calls and puts, the captions of
//! the strikes' columns and one row per contract.

use super::super::columns::{END, MARK, PAD};
use super::super::list::{self, RowOutput, RowState};
use super::ContractRow;
use crate::format;
use crate::i18n::{tr, tr_c};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, outline};
use crate::ui::theme;
use degenview_market_core::DataSource;
use degenview_market_core::market::option::{Right, strike_text};
use eframe::egui::{self, Id, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

pub const ROW_HEIGHT: f32 = 34.0;
pub const BAR_HEIGHT: f32 = 44.0;
const HEADER_HEIGHT: f32 = 26.0;
const TEXT: f32 = 14.0;
/// The narrowest a column of figures gets before the least needed one is dropped.
const COLUMN_MIN: f32 = 62.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Strike,
    Last,
    Bid,
    Ask,
    Volume,
    OpenInterest,
    Volatility,
}

impl Column {
    fn caption(self) -> &'static str {
        match self {
            Self::Strike => tr_c!("option chain column", "Strike"),
            Self::Last => tr_c!("option chain column", "Last"),
            Self::Bid => tr_c!("option chain column", "Bid"),
            Self::Ask => tr_c!("option chain column", "Ask"),
            Self::Volume => tr_c!("option chain column", "Volume"),
            Self::OpenInterest => tr_c!("option chain column", "Open int."),
            Self::Volatility => tr_c!("option chain column", "IV"),
        }
    }
}

/// The columns a list `width` wide has room for, left to right.
pub fn columns(width: f32) -> Vec<Column> {
    let mut columns = vec![
        Column::Strike,
        Column::Last,
        Column::Bid,
        Column::Ask,
        Column::Volume,
        Column::OpenInterest,
        Column::Volatility,
    ];
    let room = width - PAD - END - MARK * 2.0;
    for dropped in [Column::OpenInterest, Column::Volatility, Column::Volume] {
        if columns.len() as f32 * COLUMN_MIN <= room {
            break;
        }
        columns.retain(|column| *column != dropped);
    }
    columns
}

/// Where each column's figures end, from the row's left edge. The strikes start it.
fn edges(width: f32, count: usize) -> impl Fn(usize) -> f32 {
    let step = (width - PAD - END - MARK * 2.0) / count as f32;
    move |at| PAD + step * (at + 1) as f32
}

fn figure(row: &ContractRow, column: Column) -> String {
    let quote = &row.quote;
    let premium = |value: Option<f64>| value.map(|value| format!("{value:.2}"));
    let count = |value: Option<u64>| value.map(|value| format::group_thousands(&value.to_string()));
    match column {
        Column::Strike => Some(strike_text(quote.strike)),
        Column::Last => premium(quote.last),
        Column::Bid => premium(quote.bid),
        Column::Ask => premium(quote.ask),
        Column::Volume => count(quote.volume),
        Column::OpenInterest => count(quote.open_interest),
        Column::Volatility => quote
            .implied_volatility
            .map(|value| format!("{:.1}%", value * 100.0)),
    }
    .unwrap_or_else(|| "—".to_owned())
}

/// What the bar was asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pressed {
    Back,
    Side(Right),
}

/// The bar above the strikes: back to the stocks, what the chain is on, its price and who lists
/// it, and the calls and puts switch.
pub fn bar(
    ui: &mut Ui,
    width: f32,
    source: DataSource,
    underlying: &str,
    price: Option<f64>,
    right: Right,
) -> Option<Pressed> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, BAR_HEIGHT), Sense::hover());
    let mut pressed = None;
    let back = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(28.0));
    let response = ui
        .interact(back, Id::unique("option_chain_back"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("Back to stocks"));
    let response = crate::ui::accessibility::label(response, tr!("Back to stocks"));
    if response.hovered() {
        ui.painter().rect_filled(back, 7.0, theme::ink(18));
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(back.center(), Vec2::splat(14.0)),
        Icon::ChevronLeft,
        theme::text_secondary(),
    );
    if response.clicked() {
        pressed = Some(Pressed::Back);
    }

    let mut x = back.right() + 8.0;
    let name = kit::galley(ui, underlying, 16.0, SEMIBOLD, theme::text_primary(), 140.0);
    let name_width = name.size().x;
    ui.painter().galley(
        pos2(x, rect.center().y - name.size().y / 2.0),
        name,
        theme::text_primary(),
    );
    x += name_width + 10.0;
    if let Some(price) = price {
        let galley = kit::digits(
            ui,
            &format!("{price:.2}"),
            TEXT,
            MEDIUM,
            theme::text_secondary(),
            120.0,
        );
        let price_width = galley.size().x;
        ui.painter().galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
        x += price_width + 10.0;
    }

    let sides = [(Right::Call, tr!("Calls")), (Right::Put, tr!("Puts"))];
    let widths = sides.map(|(_, title)| {
        kit::galley(ui, title, TEXT, SEMIBOLD, theme::text_primary(), 120.0)
            .size()
            .x
            + 24.0
    });
    let all: f32 = widths.iter().sum();
    let well = Rect::from_min_size(
        pos2(
            rect.right() - END - all - 2.0 * outline::INSET,
            rect.center().y - 15.0,
        ),
        vec2(all + 2.0 * outline::INSET, 30.0),
    );
    let room = well.left() - x - 8.0;
    if room > 0.0 {
        let by = kit::galley(
            ui,
            source.option_venue_name(),
            12.5,
            REGULAR,
            theme::text_secondary(),
            room,
        );
        ui.painter().galley(
            pos2(x, rect.center().y - by.size().y / 2.0),
            by,
            theme::text_secondary(),
        );
    }
    outline::paint_track(ui.painter(), well, outline::RADIUS, outline::Wash::Rest);
    let mut x = well.left() + outline::INSET;
    for ((side, title), width) in sides.into_iter().zip(widths) {
        let segment = Rect::from_min_size(pos2(x, well.top()), vec2(width, well.height()));
        let response = ui
            .interact(
                segment,
                Id::unique(("option_chain_side", side == Right::Put)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = crate::ui::accessibility::label(response, title);
        let active = side == right;
        if active {
            outline::paint_plate(
                ui.painter(),
                segment.shrink2(vec2(0.0, outline::INSET)),
                outline::PLATE_RADIUS,
                false,
            );
        }
        let color = if active || response.hovered() {
            theme::text_primary()
        } else {
            theme::text_secondary()
        };
        let label = kit::galley(
            ui,
            title,
            TEXT,
            if active { SEMIBOLD } else { MEDIUM },
            color,
            width,
        );
        ui.painter()
            .galley(segment.center() - label.size() / 2.0, label, color);
        if response.clicked() {
            pressed = Some(Pressed::Side(side));
        }
        x += width;
    }
    pressed
}

/// The captions over the strikes' columns. They stay put while the rows scroll.
pub fn header(ui: &mut Ui, width: f32, columns: &[Column]) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEADER_HEIGHT), Sense::hover());
    let edge = edges(width, columns.len());
    for (at, column) in columns.iter().enumerate() {
        let galley = kit::galley(
            ui,
            column.caption(),
            12.5,
            MEDIUM,
            theme::text_secondary(),
            edge(0) - PAD,
        );
        let left = if at == 0 {
            rect.left() + PAD
        } else {
            rect.left() + edge(at) - galley.size().x
        };
        ui.painter().galley(
            pos2(left, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
    }
    list::paint_separator(ui, rect);
}

/// One contract. Strikes in the money sit on a faint wash.
pub fn row(
    ui: &mut Ui,
    contract: &ContractRow,
    state: RowState,
    replacing: Option<&str>,
    columns: &[Column],
) -> (Response, RowOutput) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let mut out = RowOutput {
        hovered: response.hovered(),
        ..RowOutput::default()
    };
    let response = crate::ui::accessibility::label(
        response,
        contract.result.company().unwrap_or(&contract.result.symbol),
    );
    out.opened_menu = response.secondary_clicked();
    list::context_menu(ui, &response, replacing, state, &mut out);
    if !ui.is_rect_visible(rect) {
        return (response, out);
    }
    if contract.quote.in_the_money && !state.highlighted {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(0.0, 1.0)), 8.0, theme::ink(7));
    }
    list::paint_background(ui, rect, state.highlighted, response.hovered());
    list::marks(ui, rect, &contract.result, state, &mut out);
    out.pick |= response.clicked() && !out.add && !out.overlay;

    let edge = edges(width, columns.len());
    for (at, column) in columns.iter().enumerate() {
        let (weight, color) = match column {
            Column::Strike => (SEMIBOLD, theme::text_primary()),
            Column::Last => (MEDIUM, theme::text_primary()),
            _ => (REGULAR, theme::text_secondary()),
        };
        let galley = kit::digits(
            ui,
            &figure(contract, *column),
            TEXT,
            weight,
            color,
            edge(0) - PAD,
        );
        let left = if at == 0 {
            rect.left() + PAD
        } else {
            rect.left() + edge(at) - galley.size().x
        };
        ui.painter().galley(
            pos2(left, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
    }
    (response, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_list_keeps_the_strike_and_the_prices() {
        assert_eq!(columns(660.0).len(), 7);
        assert_eq!(
            columns(380.0),
            [Column::Strike, Column::Last, Column::Bid, Column::Ask]
        );
    }
}
