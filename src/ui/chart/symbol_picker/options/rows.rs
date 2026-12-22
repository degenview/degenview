//! The open chain: the bar that names what it is on, the captions over the two sides, and one row
//! per strike with its call at the left of the strike and its put at the right. The share's price
//! is a line between the two strikes it falls between. Each half of a row is a contract of its own:
//! the pointer, a click and the context menu act on the half they are over.

use super::super::columns::{END, MARK, PAD};
use super::super::list::{self, RowOutput, RowState};
use super::super::offer::{Offer, Overlay};
use super::{ContractRow, StrikeRow};
use crate::format;
use crate::i18n::{tr, tr_c, tr_n};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD};
use crate::ui::theme;
use degenview_market::venue::options::OptionQuote;
use degenview_market_core::DataSource;
use degenview_market_core::market::option::{Right, strike_text};
use degenview_market_core::market::option_price::{
    Priced, RISK_FREE_RATE, black_scholes, days_to_expiry, implied_volatility, mid_price,
    quoted_at_ms, years_to_expiry,
};
use eframe::egui::{self, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const ROW_HEIGHT: f32 = 44.0;
pub const BAR_HEIGHT: f32 = 44.0;
/// The room the price line takes above (or under) the row it is next to.
const LINE_HEIGHT: f32 = 30.0;
const TITLE_HEIGHT: f32 = 28.0;
const CAPTION_HEIGHT: f32 = 24.0;
/// The column the strikes stand in, between the two sides.
const STRIKE_WIDTH: f32 = 72.0;
const STRIKE_PILL: Vec2 = vec2(62.0, 26.0);
/// From a row's outer edge to the mark (the plus or the check) of its side.
const EDGE: f32 = 4.0;
/// From a column's edge to its figures.
const CELL_PAD: f32 = 6.0;
const FIGURE: f32 = 13.5;
const SUB: f32 = 11.5;
const CAPTION: f32 = 12.0;
const BAR_THICKNESS: f32 = 3.0;

/// What a side shows of its contracts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Delta,
    Breakeven,
    Volatility,
    Last,
    Bid,
    Ask,
    Distance,
    Volume,
    OpenInterest,
}

impl Column {
    /// The columns of a side, outermost first, as TradingView orders them. The put side reads them
    /// the other way round.
    const OUTWARD_IN: [Self; 9] = [
        Self::Delta,
        Self::Breakeven,
        Self::Volatility,
        Self::Last,
        Self::Bid,
        Self::Ask,
        Self::Distance,
        Self::Volume,
        Self::OpenInterest,
    ];

    /// The order a narrowing list keeps them in: the first is the last to go.
    const BY_NEED: [Self; 9] = [
        Self::Bid,
        Self::Ask,
        Self::OpenInterest,
        Self::Volume,
        Self::Delta,
        Self::Volatility,
        Self::Breakeven,
        Self::Distance,
        Self::Last,
    ];

    pub fn caption(self) -> &'static str {
        match self {
            Self::Delta => tr_c!("option chain column", "Delta"),
            Self::Breakeven => tr_c!("option chain column", "Breakeven"),
            Self::Volatility => tr_c!("option chain column", "IV"),
            Self::Last => tr_c!("option chain column", "Last"),
            Self::Bid => tr_c!("option chain column", "Bid"),
            Self::Ask => tr_c!("option chain column", "Ask"),
            Self::Distance => tr_c!("option chain column", "Distance"),
            Self::Volume => tr_c!("option chain column", "Volume"),
            Self::OpenInterest => tr_c!("option chain column", "Open int."),
        }
    }

    /// The room its figures need.
    fn width(self) -> f32 {
        match self {
            Self::Delta => 54.0,
            Self::Volatility | Self::Last => 58.0,
            Self::Breakeven => 66.0,
            Self::Distance => 62.0,
            Self::Volume => 64.0,
            Self::OpenInterest => 70.0,
            Self::Bid | Self::Ask => 56.0,
        }
    }
}

/// Where everything of a row sits, from the row's left edge, for a list `width` wide.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    width: f32,
    /// The call side's columns, outermost first, with their widths.
    columns: Vec<(Column, f32)>,
}

impl Geometry {
    pub fn new(width: f32) -> Self {
        let room = (width - STRIKE_WIDTH) / 2.0 - MARK - EDGE;
        let mut kept = Vec::new();
        let mut used = 0.0;
        for column in Column::BY_NEED {
            if used + column.width() <= room {
                used += column.width();
                kept.push(column);
            }
        }
        // The least the narrowest picker leaves still holds the prices.
        if kept.is_empty() {
            kept.extend([Column::Bid, Column::Ask]);
            used = Column::Bid.width() + Column::Ask.width();
        }
        // What the columns do not need is shared out in proportion to what they do.
        let share = room.max(used) / used;
        let columns = Column::OUTWARD_IN
            .into_iter()
            .filter(|column| kept.contains(column))
            .map(|column| (column, column.width() * share))
            .collect();
        Self { width, columns }
    }

    #[cfg(test)]
    pub fn columns(&self) -> impl Iterator<Item = Column> + '_ {
        self.columns.iter().map(|(column, _)| *column)
    }

    fn side_width(&self) -> f32 {
        self.columns.iter().map(|(_, width)| width).sum()
    }

    /// Where the strikes' column starts.
    fn strike_left(&self) -> f32 {
        MARK + EDGE + self.side_width()
    }

    fn strike_center(&self) -> f32 {
        self.strike_left() + STRIKE_WIDTH / 2.0
    }

    /// The call side's columns from the strike outward, for the puts: the sides mirror each other
    /// but the bid still comes before the ask, as it does on the calls.
    fn put_order(&self) -> Vec<(Column, f32)> {
        let mut order: Vec<(Column, f32)> = self.columns.iter().rev().copied().collect();
        let at = |order: &[(Column, f32)], column| order.iter().position(|(c, _)| *c == column);
        if let (Some(ask), Some(bid)) = (at(&order, Column::Ask), at(&order, Column::Bid)) {
            order.swap(ask, bid);
        }
        order
    }

    /// The columns of `side` as `(column, left, right)` offsets from the row's left edge.
    fn cells(&self, side: Right) -> Vec<(Column, f32, f32)> {
        let mut cells = Vec::with_capacity(self.columns.len());
        match side {
            Right::Call => {
                let mut x = MARK + EDGE;
                for (column, width) in &self.columns {
                    cells.push((*column, x, x + width));
                    x += width;
                }
            }
            Right::Put => {
                let mut x = self.strike_left() + STRIKE_WIDTH;
                for (column, width) in self.put_order() {
                    cells.push((column, x, x + width));
                    x += width;
                }
            }
        }
        cells
    }

    /// The span a side's contract takes: its columns and the mark beyond them.
    fn half(&self, side: Right) -> (f32, f32) {
        match side {
            Right::Call => (0.0, self.strike_left()),
            Right::Put => (self.strike_left() + STRIKE_WIDTH, self.width),
        }
    }
}

/// The figures a column gives for one contract.
#[derive(Clone, Debug, PartialEq)]
struct Cell {
    main: String,
    /// A smaller line under the figure.
    sub: Option<String>,
    /// How much of a full bar to draw under the figure, from 0 to 1.
    bar: Option<f32>,
}

const MISSING: &str = "—";

impl Cell {
    fn of(main: Option<String>) -> Self {
        Self {
            main: main.unwrap_or_else(|| MISSING.to_owned()),
            sub: None,
            bar: None,
        }
    }
}

fn premium(value: f64) -> String {
    format!("{value:.2}")
}

fn count(value: u64) -> String {
    format::group_thousands(&value.to_string())
}

/// How many times the open interest the day's volume is: a contract traded more than held is
/// busy.
fn volume_to_open_interest(quote: &OptionQuote) -> Option<String> {
    let (volume, open) = (quote.volume?, quote.open_interest?);
    (open > 0).then(|| format!("{:.2}", volume as f64 / open as f64))
}

/// A bar's length against the date's largest open interest.
fn open_interest_bar(quote: &OptionQuote, peak: u64) -> Option<f32> {
    let open = quote.open_interest.filter(|open| *open > 0)?;
    Some((open as f32 / peak.max(open) as f32).clamp(0.0, 1.0))
}

/// How far the strike is from the share's price.
fn distance(strike: f64, price: Option<f64>) -> Option<String> {
    price.map(|price| premium((strike - price).abs()))
}

/// What a chain's contracts are measured against.
#[derive(Clone, Copy, Debug)]
struct Measure {
    /// The share's price.
    price: Option<f64>,
    /// The largest open interest of the date.
    peak: u64,
    now_ms: i64,
}

/// The volatility the contract's figures are worked out with: the one its bid and ask imply at
/// the model's time and rate, which is what the price on screen says, else the one its source
/// quotes (none before the open, and few from Alpaca). The share's price is needed for the first.
fn volatility(row: &ContractRow, right: Right, measure: Measure) -> Option<f64> {
    let quote = &row.quote;
    let implied = measure
        .price
        .zip(mid_price(quote.bid, quote.ask))
        .and_then(|(spot, mid)| {
            implied_volatility(
                right,
                spot,
                quote.strike,
                years_to_expiry(row.expiry, quoted_at_ms(measure.now_ms)),
                mid,
                RISK_FREE_RATE,
            )
        });
    implied.or(quote.implied_volatility)
}

/// The model's price and delta of a contract, when its volatility and the share's price allow.
fn priced(row: &ContractRow, right: Right, measure: Measure) -> Option<Priced> {
    black_scholes(
        right,
        measure.price?,
        row.quote.strike,
        years_to_expiry(row.expiry, quoted_at_ms(measure.now_ms)),
        volatility(row, right, measure)?,
        RISK_FREE_RATE,
    )
}

/// The share's price at which the contract, bought at its theoretical price, pays for itself at
/// expiry.
fn breakeven(right: Right, strike: f64, priced: Priced) -> f64 {
    match right {
        Right::Call => strike + priced.theoretical,
        Right::Put => strike - priced.theoretical,
    }
}

fn volatility_text(volatility: f64) -> String {
    format!("{:.1}%", volatility * 100.0)
}

/// A contract's implied volatility as the chain writes it, for the preview.
pub fn volatility_of(
    row: &ContractRow,
    right: Right,
    price: Option<f64>,
    now_ms: i64,
) -> Option<String> {
    let measure = Measure {
        price,
        peak: 0,
        now_ms,
    };
    volatility(row, right, measure).map(volatility_text)
}

/// The model's figures for a contract, written as the chain writes them.
pub struct Modelled {
    pub delta: String,
    pub theoretical: String,
    pub breakeven: String,
}

pub fn modelled(
    row: &ContractRow,
    right: Right,
    price: Option<f64>,
    now_ms: i64,
) -> Option<Modelled> {
    let measure = Measure {
        price,
        peak: 0,
        now_ms,
    };
    let model = priced(row, right, measure)?;
    Some(Modelled {
        delta: delta_text(model.delta),
        theoretical: premium(model.theoretical),
        breakeven: premium(breakeven(right, row.quote.strike, model)),
    })
}

/// `0.41` or `−0.59`, with the true minus sign; a delta that rounds to nothing has no sign.
fn delta_text(delta: f64) -> String {
    let text = format!("{delta:.2}");
    if text == "-0.00" {
        return "0.00".to_owned();
    }
    text.replace('-', "−")
}

fn cell(column: Column, row: &ContractRow, right: Right, measure: Measure) -> Cell {
    let quote = &row.quote;
    let model = || priced(row, right, measure);
    match column {
        Column::Delta => Cell::of(model().map(|model| delta_text(model.delta))),
        Column::Breakeven => {
            Cell::of(model().map(|model| premium(breakeven(right, quote.strike, model))))
        }
        Column::Volatility => Cell::of(volatility(row, right, measure).map(volatility_text)),
        Column::Last => Cell::of(quote.last.map(premium)),
        Column::Bid => Cell::of(quote.bid.map(premium)),
        Column::Ask => Cell::of(quote.ask.map(premium)),
        Column::Distance => Cell::of(distance(quote.strike, measure.price)),
        Column::Volume => Cell {
            sub: quote.volume.and_then(|_| volume_to_open_interest(quote)),
            ..Cell::of(quote.volume.map(count))
        },
        Column::OpenInterest => Cell {
            bar: open_interest_bar(quote, measure.peak),
            ..Cell::of(quote.open_interest.map(count))
        },
    }
}

/// When the date on screen ends, in words: "Expires in 5 days".
pub fn expires(expiry_day: i64, now_ms: i64) -> String {
    match days_to_expiry(expiry_day, now_ms) {
        None => tr!("Expired").to_owned(),
        Some(0) => tr!("Expires today").to_owned(),
        Some(1) => tr!("Expires tomorrow").to_owned(),
        Some(days) => tr_n!(
            days.unsigned_abs(),
            "Expires in {count} day",
            "Expires in {count} days"
        ),
    }
}

/// How long a date has left, short enough for a pull-down's rows: "in 5 days".
pub fn time_left(expiry_day: i64, now_ms: i64) -> String {
    match days_to_expiry(expiry_day, now_ms) {
        None => tr!("Expired").to_owned(),
        Some(0) => tr!("Today").to_owned(),
        Some(1) => tr!("Tomorrow").to_owned(),
        Some(days) => tr_n!(days.unsigned_abs(), "in {count} day", "in {count} days"),
    }
}

/// What the bar above the strikes names: the chain's stock, its price, the date on screen and who
/// lists it.
pub struct Bar<'a> {
    pub source: DataSource,
    pub underlying: &'a str,
    pub price: Option<f64>,
    /// When the date shown ends.
    pub expires: Option<String>,
}

/// The bar above the strikes: back to the stocks, what the chain is on, its price, when it expires
/// and who lists it. True when back was pressed.
pub fn bar(ui: &mut Ui, width: f32, chain: &Bar) -> bool {
    let Bar {
        source,
        underlying,
        price,
        expires,
    } = chain;
    let (source, price) = (*source, *price);
    let (rect, _) = ui.allocate_exact_size(vec2(width, BAR_HEIGHT), Sense::hover());
    let back = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(28.0));
    let response = ui
        .interact(
            back,
            ui.scope_id().with("option_chain_back"),
            Sense::click(),
        )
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

    let by = kit::galley(
        ui,
        source.option_venue_name(),
        12.5,
        REGULAR,
        theme::text_secondary(),
        width * 0.4,
    );
    let by_left = rect.right() - END - by.size().x;
    ui.painter().galley(
        pos2(by_left, rect.center().y - by.size().y / 2.0),
        by,
        theme::text_secondary(),
    );

    let mut right = by_left;
    if let Some(text) = expires {
        let galley = kit::galley(
            ui,
            text,
            12.5,
            REGULAR,
            theme::text_secondary(),
            (width * 0.4).max(40.0),
        );
        right = by_left - 20.0 - galley.size().x;
        ui.painter().galley(
            pos2(right, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
    }
    let mut x = back.right() + 8.0;
    let name = kit::galley(
        ui,
        underlying,
        16.0,
        SEMIBOLD,
        theme::text_primary(),
        (right - x - 16.0).max(40.0),
    );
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
            &premium(price),
            14.0,
            MEDIUM,
            theme::text_secondary(),
            (right - x - 12.0).max(0.0),
        );
        ui.painter().galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
    }
    response.clicked()
}

/// Draws `text` so that `edge` is its right end (`Right::Call`) or its left end.
fn figure(
    ui: &Ui,
    text: &str,
    (size, weight, color): (f32, f32, egui::Color32),
    side: Right,
    (left, right): (f32, f32),
    center_y: f32,
) {
    let galley = kit::digits(
        ui,
        text,
        size,
        weight,
        color,
        (right - left - 2.0 * CELL_PAD).max(0.0),
    );
    let x = match side {
        Right::Call => right - CELL_PAD - galley.size().x,
        Right::Put => left + CELL_PAD,
    };
    ui.painter()
        .galley(pos2(x, center_y - galley.size().y / 2.0), galley, color);
}

/// The titles over the two sides and the captions over their columns. They stay put while the
/// rows scroll.
pub fn header(ui: &mut Ui, geometry: &Geometry) {
    let width = geometry.width;
    let (rect, _) =
        ui.allocate_exact_size(vec2(width, TITLE_HEIGHT + CAPTION_HEIGHT), Sense::hover());
    let titles = rect.top() + TITLE_HEIGHT / 2.0;
    let captions = rect.top() + TITLE_HEIGHT + CAPTION_HEIGHT / 2.0;
    for (side, title) in [(Right::Call, tr!("Calls")), (Right::Put, tr!("Puts"))] {
        let cells = geometry.cells(side);
        let (Some(first), Some(last)) = (cells.first(), cells.last()) else {
            continue;
        };
        let (left, right) = (first.1.min(last.1), first.2.max(last.2));
        let galley = kit::galley(
            ui,
            title,
            13.0,
            SEMIBOLD,
            theme::text_primary(),
            right - left,
        );
        ui.painter().galley(
            pos2(
                rect.left() + (left + right) / 2.0 - galley.size().x / 2.0,
                titles - galley.size().y / 2.0,
            ),
            galley,
            theme::text_primary(),
        );
        for (column, left, right) in cells {
            figure(
                ui,
                column.caption(),
                (CAPTION, MEDIUM, theme::text_secondary()),
                side,
                (rect.left() + left, rect.left() + right),
                captions,
            );
        }
    }
    let strike = kit::galley(
        ui,
        tr_c!("option chain column", "Strike"),
        CAPTION,
        MEDIUM,
        theme::text_secondary(),
        STRIKE_WIDTH,
    );
    ui.painter().galley(
        pos2(
            rect.left() + geometry.strike_center() - strike.size().x / 2.0,
            captions - strike.size().y / 2.0,
        ),
        strike,
        theme::text_secondary(),
    );
    list::paint_separator(ui, rect);
}

/// What a strike's row is drawn with: how each of its two contracts stands, and the chain it is
/// in.
pub struct Sides<'a> {
    pub call: RowState,
    pub put: RowState,
    pub underlying: &'a str,
    pub price: Option<f64>,
    /// The time the chain is read at, which the model counts the time to expiry from.
    pub now_ms: i64,
}

impl Sides<'_> {
    fn of(&self, side: Right) -> RowState {
        match side {
            Right::Call => self.call,
            Right::Put => self.put,
        }
    }
}

/// One strike. A half in the money sits on a faint wash. Returns the row's response, what it asks
/// for and the side of it that asked, or that the pointer is on, or that the cursor is on.
pub fn row(
    ui: &mut Ui,
    strike: &StrikeRow,
    sides: &Sides,
    replacing: Option<&str>,
    geometry: &Geometry,
) -> (Response, RowOutput, Right) {
    let width = ui.available_width();
    let line = strike.price_line;
    let line_room = if line.is_some() { LINE_HEIGHT } else { 0.0 };
    let (full, response) =
        ui.allocate_exact_size(vec2(width, ROW_HEIGHT + line_room), Sense::hover());
    let above = line.is_some_and(|line| !line.below);
    let rect = if above {
        full.with_min_y(full.top() + line_room)
    } else {
        full.with_max_y(full.bottom() - line_room)
    };
    let active = strike.active_side();
    let visible = ui.is_rect_visible(full);
    let measure = Measure {
        price: sides.price,
        peak: strike.peak_open_interest,
        now_ms: sides.now_ms,
    };
    let mut out = RowOutput::default();
    let mut side = active;
    for half_side in [Right::Call, Right::Put] {
        let Some(contract) = strike.contract(half_side) else {
            continue;
        };
        let (left, right) = geometry.half(half_side);
        let half = Rect::from_min_max(
            pos2(rect.left() + left, rect.top()),
            pos2(rect.left() + right, rect.bottom()),
        );
        let state = sides.of(half_side);
        let id = ui
            .scope_id()
            .with(("option_chain_half", contract.result.full_symbol.as_str()));
        let half_response = ui.interact(half, id, Sense::click());
        let half_response = crate::ui::accessibility::label(
            half_response,
            contract.result.company().unwrap_or(&contract.result.symbol),
        );
        let mut half_out = RowOutput {
            hovered: half_response.hovered(),
            opened_menu: half_response.secondary_clicked(),
            ..RowOutput::default()
        };
        list::context_menu(ui, &half_response, replacing, state, &mut half_out);
        if visible {
            let on_cursor = state.highlighted && half_side == active;
            if contract.quote.in_the_money && !on_cursor {
                ui.painter()
                    .rect_filled(half.shrink2(vec2(0.0, 1.0)), 8.0, theme::ink(7));
            }
            list::paint_background(ui, half, on_cursor, half_response.hovered());
            // The plus is the chain's only button: comparing is in the menu, the keys and the
            // preview.
            let marked = RowState {
                highlighted: on_cursor,
                offer: Offer {
                    overlay: Overlay::Unavailable,
                    ..state.offer
                },
                ..state
            };
            let mark_left = match half_side {
                Right::Call => rect.left() + EDGE,
                Right::Put => rect.right() - EDGE - MARK,
            };
            let mark = Rect::from_min_size(
                pos2(mark_left, rect.center().y - MARK / 2.0),
                Vec2::splat(MARK),
            );
            list::marks_at(ui, mark, mark, &contract.result, marked, &mut half_out);
            for (column, left, right) in geometry.cells(half_side) {
                paint_cell(
                    ui,
                    &cell(column, contract, half_side, measure),
                    column,
                    half_side,
                    (rect.left() + left, rect.left() + right),
                    rect.center().y,
                );
            }
        }
        half_out.pick |= half_response.clicked() && !half_out.add && !half_out.overlay;
        if half_out.pick
            || half_out.add
            || half_out.overlay
            || half_out.opened_menu
            || half_out.hovered
        {
            side = half_side;
        }
        out.pick |= half_out.pick;
        out.add |= half_out.add;
        out.overlay |= half_out.overlay;
        out.hovered |= half_out.hovered;
        out.opened_menu |= half_out.opened_menu;
    }
    if visible {
        paint_strike(ui, strike, rect, geometry);
        if let Some(line) = line {
            paint_price_line(ui, line.price, sides.underlying, full, rect, geometry);
        }
    }
    (response, out, side)
}

fn paint_cell(ui: &Ui, cell: &Cell, column: Column, side: Right, span: (f32, f32), center_y: f32) {
    let missing = cell.main == MISSING;
    let color = if missing {
        theme::text_tertiary()
    } else {
        theme::text_primary()
    };
    let weight = if matches!(column, Column::Bid | Column::Ask) {
        MEDIUM
    } else {
        REGULAR
    };
    let stacked = cell.sub.is_some() || cell.bar.is_some();
    let main_y = if stacked { center_y - 7.0 } else { center_y };
    figure(ui, &cell.main, (FIGURE, weight, color), side, span, main_y);
    if let Some(sub) = &cell.sub {
        figure(
            ui,
            sub,
            (SUB, REGULAR, theme::text_secondary()),
            side,
            span,
            center_y + 10.0,
        );
    }
    if let Some(fraction) = cell.bar {
        let room = span.1 - span.0 - 2.0 * CELL_PAD;
        let track = match side {
            Right::Call => Rect::from_min_size(
                pos2(
                    span.1 - CELL_PAD - room,
                    center_y + 10.0 - BAR_THICKNESS / 2.0,
                ),
                vec2(room, BAR_THICKNESS),
            ),
            Right::Put => Rect::from_min_size(
                pos2(span.0 + CELL_PAD, center_y + 10.0 - BAR_THICKNESS / 2.0),
                vec2(room, BAR_THICKNESS),
            ),
        };
        let length = (room * fraction).max(2.0);
        let fill = match side {
            Right::Call => Rect::from_min_max(pos2(track.right() - length, track.top()), track.max),
            Right::Put => {
                Rect::from_min_max(track.min, pos2(track.left() + length, track.bottom()))
            }
        };
        let colour = if side == Right::Call {
            theme::up()
        } else {
            theme::down()
        };
        ui.painter()
            .rect_filled(track, BAR_THICKNESS / 2.0, theme::ink(10));
        ui.painter()
            .rect_filled(fill, BAR_THICKNESS / 2.0, theme::with_alpha(colour, 0.8));
    }
}

/// The strike in its little plate at the middle of the row.
fn paint_strike(ui: &Ui, strike: &StrikeRow, rect: Rect, geometry: &Geometry) {
    let center = pos2(rect.left() + geometry.strike_center(), rect.center().y);
    let plate = Rect::from_center_size(center, STRIKE_PILL);
    ui.painter()
        .rect_filled(plate, 7.0, theme::card_fill(false));
    ui.painter().rect_stroke(
        plate,
        7.0,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    let galley = kit::digits(
        ui,
        &strike_text(strike.strike),
        FIGURE,
        SEMIBOLD,
        theme::text_primary(),
        plate.width() - 6.0,
    );
    ui.painter()
        .galley(center - galley.size() / 2.0, galley, theme::text_primary());
}

/// The share's price: a hairline across the table with its figure in a plate on the strikes'
/// column, in the room `full` keeps beside `rect`.
fn paint_price_line(
    ui: &Ui,
    price: f64,
    underlying: &str,
    full: Rect,
    rect: Rect,
    geometry: &Geometry,
) {
    let strip = if full.top() < rect.top() {
        Rect::from_min_max(full.min, pos2(full.right(), rect.top()))
    } else {
        Rect::from_min_max(pos2(full.left(), rect.bottom()), full.max)
    };
    let y = strip.center().y;
    ui.painter().hline(
        (strip.left() + PAD)..=(strip.right() - END),
        y,
        Stroke::new(1.0, theme::ink(48)),
    );
    let galley = kit::digits(
        ui,
        &format!("{underlying} {}", premium(price)),
        12.0,
        SEMIBOLD,
        theme::chrome(),
        strip.width() * 0.5,
    );
    let plate = Rect::from_center_size(
        pos2(strip.left() + geometry.strike_center(), y),
        galley.size() + vec2(18.0, 8.0),
    );
    ui.painter()
        .rect_filled(plate, plate.height() / 2.0, theme::text_primary());
    ui.painter().galley(
        plate.center() - galley.size() / 2.0,
        galley,
        theme::chrome(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(bid: Option<f64>, ask: Option<f64>) -> OptionQuote {
        OptionQuote {
            symbol: "AAPL261218C00200000".into(),
            strike: 200.0,
            last: None,
            bid,
            ask,
            volume: Some(1_200),
            open_interest: Some(4_000),
            implied_volatility: None,
            in_the_money: false,
        }
    }

    #[test]
    fn the_prices_are_the_last_to_go_when_the_list_narrows() {
        let wide = Geometry::new(620.0);
        let kept: Vec<_> = wide.columns().collect();
        assert!(
            kept.contains(&Column::Bid) && kept.contains(&Column::Ask),
            "{kept:?}"
        );
        assert!(kept.contains(&Column::OpenInterest), "{kept:?}");
        let widest = Geometry::new(760.0);
        assert!(widest.columns().count() > kept.len());
        let narrow = Geometry::new(380.0);
        assert_eq!(
            narrow.columns().collect::<Vec<_>>(),
            [Column::Bid, Column::Ask]
        );
    }

    #[test]
    fn the_bid_comes_before_the_ask_on_both_sides_and_the_iv_outlasts_the_breakeven() {
        let geometry = Geometry::new(1000.0);
        for side in [Right::Call, Right::Put] {
            let order: Vec<_> = geometry.cells(side).iter().map(|c| c.0).collect();
            let at = |column| order.iter().position(|c| *c == column).expect("kept");
            assert_eq!(at(Column::Ask), at(Column::Bid) + 1, "{side:?} {order:?}");
        }
        // The columns left after the prices go in the order of need: IV before the breakeven.
        let left: Vec<_> = Geometry::new(740.0).columns().collect();
        assert!(
            !left.contains(&Column::Breakeven) || left.contains(&Column::Volatility),
            "{left:?}"
        );
    }

    #[test]
    fn the_sides_mirror_each_other_around_the_strikes() {
        let geometry = Geometry::new(620.0);
        let calls = geometry.cells(Right::Call);
        let puts = geometry.cells(Right::Put);
        let strikes = (
            geometry.strike_left(),
            geometry.strike_left() + STRIKE_WIDTH,
        );
        // The same columns, the open interest next to the strike on both sides.
        assert_eq!(calls.last().map(|c| c.0), puts.first().map(|c| c.0));
        let near = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 0.01);
        assert!(near(calls.last().map(|c| c.2), strikes.0));
        assert!(near(puts.first().map(|c| c.1), strikes.1));
        // Nothing runs past the row.
        assert!(
            puts.last()
                .is_some_and(|c| c.2 <= 620.0 - MARK - EDGE + 0.01)
        );
        assert!(calls.first().is_some_and(|c| c.1 >= MARK + EDGE - 0.01));
    }

    fn contract(right: Right, volatility: Option<f64>) -> ContractRow {
        let symbol = match right {
            Right::Call => "AAPL261218C00200000",
            Right::Put => "AAPL261218P00200000",
        };
        ContractRow {
            result: degenview_market::venue::search::SearchResult::new(
                DataSource::Yahoo,
                symbol.to_owned(),
                symbol,
            ),
            quote: OptionQuote {
                symbol: symbol.into(),
                implied_volatility: volatility,
                ..quote(None, None)
            },
            expiry: degenview_market_core::market::option::parse(symbol)
                .expect("contract")
                .expiry_day,
        }
    }

    #[test]
    fn the_model_prices_a_contract_from_its_volatility_and_leaves_one_without_it_blank() {
        let expiry = contract(Right::Call, Some(0.25)).expiry;
        // A month before the close, on a share at the strike.
        let now =
            degenview_market_core::market::option_price::expiry_close_ms(expiry) - 30 * 86_400_000;
        let call = modelled(
            &contract(Right::Call, Some(0.25)),
            Right::Call,
            Some(200.0),
            now,
        )
        .expect("a call");
        let put = modelled(
            &contract(Right::Put, Some(0.25)),
            Right::Put,
            Some(200.0),
            now,
        )
        .expect("a put");
        // At the money a call's delta is a little over a half and a put's a little under minus a half.
        assert!(call.delta.starts_with("0.5"), "{}", call.delta);
        assert!(
            put.delta.starts_with('−') && put.delta.contains("0.4"),
            "{}",
            put.delta
        );
        // The breakeven is the strike moved by the price, up for a call and down for a put.
        let (call_price, put_price): (f64, f64) = (
            call.theoretical.parse().expect("a number"),
            put.theoretical.parse().expect("a number"),
        );
        assert_eq!(call.breakeven, premium(200.0 + call_price));
        assert_eq!(put.breakeven, premium(200.0 - put_price));
        assert!(modelled(&contract(Right::Call, None), Right::Call, Some(200.0), now).is_none());
        assert!(modelled(&contract(Right::Call, Some(0.25)), Right::Call, None, now).is_none());
        assert_eq!(delta_text(-0.0004), "0.00");
        assert_eq!(delta_text(-0.594), "−0.59");
        // Past the close nothing is left to price.
        let late = degenview_market_core::market::option_price::expiry_close_ms(expiry) + 1;
        assert!(
            modelled(
                &contract(Right::Call, Some(0.25)),
                Right::Call,
                Some(200.0),
                late
            )
            .is_none()
        );
    }

    /// A contract of the test chain with a bid and an ask.
    fn quoted(right: Right, volatility: Option<f64>, bid: f64, ask: f64) -> ContractRow {
        let mut row = contract(right, volatility);
        row.quote.bid = Some(bid);
        row.quote.ask = Some(ask);
        row
    }

    #[test]
    fn the_volatility_is_what_the_bid_and_ask_imply_else_what_the_source_quotes() {
        use degenview_market_core::market::option_price::{black_scholes, expiry_close_ms};
        let expiry = contract(Right::Call, None).expiry;
        // Mid-session a month out, so the model's clock is now.
        let now = expiry_close_ms(expiry) - 30 * 86_400_000;
        let now = now - (now.rem_euclid(86_400_000)) + 15 * 3_600_000;
        let years = (expiry_close_ms(expiry)
            - degenview_market_core::market::option_price::quoted_at_ms(now))
            as f64
            / (365.0 * 86_400_000.0);
        let worth = black_scholes(Right::Call, 200.0, 200.0, years, 0.30, 0.04)
            .expect("priced")
            .theoretical;
        let at = |row: &ContractRow| volatility_of(row, Right::Call, Some(200.0), now);
        // A bid and ask around a price made with 30% say 30%, whatever the source quoted.
        let quoted_around = quoted(Right::Call, Some(0.55), worth - 0.05, worth + 0.05);
        assert_eq!(at(&quoted_around).as_deref(), Some("30.0%"));
        // The model's figures follow it: the mid is the theoretical price.
        let figures = modelled(&quoted_around, Right::Call, Some(200.0), now).expect("figures");
        assert_eq!(figures.theoretical, premium(worth));
        // No bid and ask, or a crossed pair: the source's figure.
        assert_eq!(
            at(&contract(Right::Call, Some(0.55))).as_deref(),
            Some("55.0%")
        );
        let crossed = quoted(Right::Call, Some(0.55), worth + 0.05, worth - 0.05);
        assert_eq!(at(&crossed).as_deref(), Some("55.0%"));
        // A mid below what the contract is worth without volatility, and no figure from the source.
        let impossible = quoted(Right::Call, None, 0.01, 0.03);
        let deep = ContractRow {
            quote: OptionQuote {
                strike: 150.0,
                ..impossible.quote.clone()
            },
            ..impossible
        };
        assert_eq!(at(&deep), None);
        // Without the share's price a source's figure still shows.
        assert_eq!(
            volatility_of(&contract(Right::Call, Some(0.55)), Right::Call, None, now).as_deref(),
            Some("55.0%")
        );
    }

    #[test]
    fn the_bar_says_how_long_the_date_has_left() {
        use degenview_market_core::market::option_price::expiry_close_ms;
        let day = contract(Right::Call, None).expiry;
        let close = expiry_close_ms(day);
        assert_eq!(expires(day, close - 1), "Expires today");
        assert_eq!(expires(day, close - 17 * 3_600_000), "Expires tomorrow");
        assert_eq!(expires(day, close - 30 * 86_400_000), "Expires in 30 days");
        assert_eq!(expires(day, close), "Expired");
        assert_eq!(time_left(day, close - 1), "Today");
        assert_eq!(time_left(day, close - 17 * 3_600_000), "Tomorrow");
        assert_eq!(time_left(day, close - 30 * 86_400_000), "in 30 days");
    }

    #[test]
    fn the_figures_say_what_the_venue_did_not() {
        let measure = Measure {
            price: None,
            peak: 0,
            now_ms: 0,
        };
        let row = contract(Right::Call, None);
        let cell_of = |column, bid, ask| {
            let mut row = row.clone();
            row.quote.bid = bid;
            row.quote.ask = ask;
            cell(column, &row, Right::Call, measure).main
        };
        assert_eq!(cell_of(Column::Bid, Some(4.3), Some(4.4)), "4.30");
        assert_eq!(cell_of(Column::Ask, Some(4.3), Some(4.4)), "4.40");
        assert_eq!(cell_of(Column::Bid, None, Some(4.4)), MISSING);
        assert_eq!(cell_of(Column::Ask, None, None), MISSING);
        assert_eq!(
            volume_to_open_interest(&quote(None, None)).as_deref(),
            Some("0.30")
        );
        let mut idle = quote(None, None);
        idle.open_interest = Some(0);
        assert_eq!(volume_to_open_interest(&idle), None);
        assert_eq!(open_interest_bar(&quote(None, None), 8_000), Some(0.5));
        // A peak below the contract's own (a chain read in parts) still fits the bar.
        assert_eq!(open_interest_bar(&quote(None, None), 100), Some(1.0));
        idle.open_interest = None;
        assert_eq!(open_interest_bar(&idle, 8_000), None);
        assert_eq!(distance(200.0, Some(201.5)).as_deref(), Some("1.50"));
        assert_eq!(distance(200.0, None), None);
    }
}
