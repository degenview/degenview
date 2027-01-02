//! The rows of the watchlist panel: column header, symbol rows, section headings and
//! the empty-section placeholder. Each is painted by hand so the left and right edges
//! line up exactly (see `watchlist_style`), and each returns the `Response` the
//! sidebar uses for clicks, drags and menus.

use crate::i18n::{tr, tr_c, tr_n};
use crate::model::PriceFormat;
use crate::model::watchlist;
use crate::model::watchlist::layout::Flags;
use crate::model::watchlist::quote::{Direction, ExtendedText, WatchlistQuote};
use crate::model::watchlist::{
    WatchlistColumn, WatchlistDisplaySettings, WatchlistInstrument, WatchlistSection,
    WatchlistSortKey, WatchlistSymbolDisplay,
};
use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, size, sparkline};
use crate::ui::theme;
use crate::ui::watchlist::style::{
    self as style, CHART_GAP, CHART_WIDTH, COLUMN_GAP, LEADING_INSET, LOGO_GAP, ROW_HEIGHT_COMPACT,
    ROW_HEIGHT_WITH_SUBTITLE, SCROLL_BAR, TRAILING_INSET,
};
use degenview_market_core::market::option::OptionContract;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::market::trend::Trend;
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{
    self, Align2, Color32, FontId, Id, Pos2, Rect, Response, Sense, Stroke, Vec2, text::LayoutJob,
};
use std::borrow::Cow;

pub type QuoteLookup<'a> = &'a dyn Fn(&InstrumentId) -> Option<WatchlistQuote>;

/// What a name gives up for the extended-hours dot after it.
const MARKER_ROOM: f32 = 10.0;
/// Between a name and the badge of a late market.
const BADGE_GAP: f32 = 4.0;

/// Strength of the hairline between two symbol rows: there to part them, not to be seen.
const DIVIDER_ALPHA: u8 = 9;
/// What a row with an extended-hours price is taller by.
const EXTENDED_LINE_HEIGHT: f32 = 12.0;
/// From the middle of a row's body to the top of its extended-hours line: under the subtitle.
const EXTENDED_LINE_OFFSET: f32 = 15.0;
const EXTENDED_PART_GAP: f32 = 5.0;
const EXTENDED_ICON: f32 = 10.0;
/// How far around the small icon the pointer still counts as on it.
const ICON_HOVER_SLACK: f32 = 3.0;
/// Space above and below a row's sparkline.
const CHART_VERTICAL_INSET: f32 = 12.0;

/// Text clipped to one line with an ellipsis, so a long name gives way to the values.
fn fitted(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = max_width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    painter.layout_job(job)
}

/// The asset whose artwork to look up, matching what a chart card uses.
pub fn icon_base_symbol(item: &WatchlistInstrument) -> String {
    let symbol = &item.instrument.symbol;
    match item.instrument.source {
        source @ (DataSource::Binance
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::Mexc
        | DataSource::Bitstamp) => source.base_asset(symbol),
        DataSource::Coinbase
        | DataSource::Okx
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Bitvavo
        | DataSource::Bitpanda
        | DataSource::Robinhood => symbol.split('-').next().unwrap_or(symbol).to_uppercase(),
        DataSource::Kraken => symbol.split('/').next().unwrap_or(symbol).to_uppercase(),
        DataSource::Gate | DataSource::Oanda => {
            symbol.split('_').next().unwrap_or(symbol).to_uppercase()
        }
        source @ (DataSource::Tiingo
        | DataSource::TwelveData
        | DataSource::DxFeed
        | DataSource::Biquote
        | DataSource::MetaTrader
        | DataSource::Deriv) => source.base_asset(symbol),
        source @ DataSource::Hyperliquid if !source.is_opaque(symbol) => source.base_asset(symbol),
        DataSource::CoinGecko | DataSource::DexScreener | DataSource::Hyperliquid => item
            .label
            .split('/')
            .next()
            .unwrap_or(&item.label)
            .to_uppercase(),
        DataSource::Polymarket | DataSource::Kalshi => item
            .display_name
            .clone()
            .unwrap_or_else(|| item.name.clone()),
        DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::CryptoCap
        | DataSource::Custom => symbol.to_uppercase(),
        source @ (DataSource::Vci | DataSource::Moex) => source.display_symbol(symbol),
        DataSource::CoinMarketCap => "CMC".to_owned(),
        source @ DataSource::Formula => source.display_symbol(symbol),
    }
}

/// The contract an option's row is of.
pub(super) fn contract(item: &WatchlistInstrument) -> Option<OptionContract> {
    item.card
        .is_none()
        .then(|| item.instrument.source.option(&item.instrument.symbol))
        .flatten()
}

/// The ticker symbol for a row in `WatchlistSymbolDisplay::Ticker` mode, resolved from provider
/// metadata rather than trusting `item.label` blindly (which may hold a `"ticker — name"` search
/// label or a CoinGecko coin id from text import or the chart star).
fn ticker_title_with<'a>(
    item: &'a WatchlistInstrument,
    coin_symbol: impl FnOnce(&str) -> Option<String>,
) -> Cow<'a, str> {
    let source = item.instrument.source;
    let symbol = &item.instrument.symbol;
    match source {
        DataSource::CoinGecko => {
            if !item.label.is_empty() && !item.label.eq_ignore_ascii_case(symbol) {
                Cow::Borrowed(&item.label)
            } else if let Some(ticker) = coin_symbol(symbol) {
                Cow::Owned(ticker)
            } else if !item.label.is_empty() {
                Cow::Borrowed(&item.label)
            } else {
                Cow::Owned(source.display_symbol(symbol))
            }
        }
        DataSource::DexScreener => opaque_label(item),
        DataSource::Hyperliquid if source.is_opaque(symbol) => opaque_label(item),
        _ => Cow::Owned(source.display_symbol(symbol)),
    }
}

fn opaque_label(item: &WatchlistInstrument) -> Cow<'_, str> {
    let label = item
        .label
        .split_once(" — ")
        .map_or(item.label.as_str(), |(ticker, _)| ticker)
        .trim();
    if !label.is_empty() {
        Cow::Borrowed(label)
    } else {
        Cow::Owned(
            item.instrument
                .source
                .display_symbol(&item.instrument.symbol),
        )
    }
}

/// The name a row leads with. A narrow row cuts a contract's full name before its strike, so an
/// option's row leads with strike and right, and its stock and date open the line below. When the
/// list is set to show ticker symbols only, markets with a ticker lead with it instead of the
/// company or asset name.
fn title_with<'a>(
    item: &'a WatchlistInstrument,
    display: WatchlistSymbolDisplay,
    coin_symbol: impl FnOnce(&str) -> Option<String>,
) -> Cow<'a, str> {
    if let Some(contract) = contract(item) {
        return Cow::Owned(contract.strike_name());
    }
    if display == WatchlistSymbolDisplay::Ticker
        && item.card.is_none()
        && !item.instrument.source.is_prediction_market()
        && item.instrument.source != DataSource::CoinMarketCap
    {
        return ticker_title_with(item, coin_symbol);
    }
    Cow::Borrowed(item.shown_name())
}

/// The shortest name a market goes by here: its ticker where it has one.
pub(super) fn ticker_name(item: &WatchlistInstrument) -> Cow<'_, str> {
    title(item, WatchlistSymbolDisplay::Ticker)
}

fn title(item: &WatchlistInstrument, display: WatchlistSymbolDisplay) -> Cow<'_, str> {
    title_with(
        item,
        display,
        crate::service::discovery::coin_index::cached_symbol_for_id,
    )
}

/// The line under the name: the provider ("Binance"). Where the short label says
/// something the name does not (a stock's ticker beside its company name) it
/// comes first: "AAPL · Alpaca (IEX)". When the row already leads with the ticker,
/// only the provider is shown.
pub fn subtitle(item: &WatchlistInstrument, display: WatchlistSymbolDisplay) -> String {
    // A portfolio card's label is the portfolio it covers; there is no provider to name.
    if item.card.is_some() {
        return item.label.clone();
    }
    let source = item.instrument.source.name_beside(&item.instrument.symbol);
    if let Some(contract) = contract(item) {
        let expiry = contract.expiry_text();
        return format!("{} {expiry} · {source}", contract.root);
    }
    // A prediction market's label is the provider's opaque token (rows saved before it was
    // dropped still carry it), so only the provider names the row.
    if display == WatchlistSymbolDisplay::Ticker
        || item.instrument.source.is_prediction_market()
        || item.label.is_empty()
        || item.label.eq_ignore_ascii_case(item.shown_name())
    {
        source.to_owned()
    } else {
        format!("{} · {source}", item.label)
    }
}

fn direction_color(direction: Direction, flat: Color32) -> Color32 {
    match direction {
        Direction::Up => theme::up(),
        Direction::Down => theme::down(),
        Direction::Flat => flat,
    }
}

// MARK: Column header

/// Column titles. Clicking one sorts by it; returns the key clicked.
pub fn column_header(
    ui: &mut egui::Ui,
    display: &WatchlistDisplaySettings,
) -> Option<WatchlistSortKey> {
    let width = ui.available_width();
    let (mut rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    // The rows under it give up this much to their scroll bar; the titles stay over them.
    rect.max.x -= SCROLL_BAR;
    let weak = ui.visuals().weak_text_color();
    let strong = ui.visuals().strong_text_color();
    let font = FontId::proportional(10.5);
    let mut clicked = None;

    let paint_title = |ui: &mut egui::Ui,
                       id: &str,
                       title: &str,
                       key: Option<WatchlistSortKey>,
                       anchor: Align2,
                       x: f32|
     -> Option<WatchlistSortKey> {
        let active = key.is_some_and(|key| display.sort.key == key);
        let color = if active { strong } else { weak };
        let arrow = if active {
            if display.sort.ascending {
                " ▲"
            } else {
                " ▼"
            }
        } else {
            ""
        };
        let galley = ui
            .painter()
            .layout_no_wrap(format!("{title}{arrow}"), font.clone(), color);
        let hit = match anchor {
            Align2::RIGHT_CENTER => Rect::from_min_size(
                Pos2::new(x - galley.size().x, rect.top()),
                Vec2::new(galley.size().x, rect.height()),
            ),
            _ => Rect::from_min_size(
                Pos2::new(x, rect.top()),
                Vec2::new(galley.size().x, rect.height()),
            ),
        };
        ui.painter().galley(
            Pos2::new(hit.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        let response = ui.interact(
            hit.expand2(Vec2::new(3.0, 0.0)),
            Id::unique(("wl-col", id)),
            if key.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if response.hovered() && key.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        (response.clicked()).then_some(key).flatten()
    };

    if let Some(key) = paint_title(
        ui,
        "symbol",
        tr!("Symbol"),
        Some(WatchlistSortKey::Symbol),
        Align2::LEFT_CENTER,
        rect.left() + LEADING_INSET,
    ) {
        clicked = Some(key);
    }
    let (edges, values_left) = column_edges(display, rect.right() - TRAILING_INSET);
    for (column, right) in edges {
        if let Some(key) = paint_title(
            ui,
            &format!("{column:?}"),
            column.title(),
            column.sort_key(),
            Align2::RIGHT_CENTER,
            right,
        ) {
            clicked = Some(key);
        }
    }
    if display.shows_chart {
        paint_title(
            ui,
            "chart",
            // The sparkline draws one month: "1M" is how English abbreviates that.
            tr_c!("sparkline column", "1M"),
            None,
            Align2::RIGHT_CENTER,
            values_left,
        );
    }
    clicked
}

// MARK: Symbol row

pub struct RowStyle<'a> {
    pub display: &'a WatchlistDisplaySettings,
    pub flags: &'a Flags,
    pub quote: QuoteLookup<'a>,
    /// The market's month of closes; `None` while it loads.
    pub trend: Option<&'a Trend>,
    pub selected: bool,
    /// The row being dragged is drawn quieter.
    pub dragged: bool,
    /// A hairline at the top parts this row from the symbol row above. Never drawn while the
    /// row is lit.
    pub divider: bool,
}

pub fn row_height(display: &WatchlistDisplaySettings) -> f32 {
    if display.shows_description {
        ROW_HEIGHT_WITH_SUBTITLE
    } else {
        ROW_HEIGHT_COMPACT
    }
}

/// The extended-hours price a row writes on a line of its own under the last price. Only a
/// two-line row with the Last column has the place for it; the others keep to the dot.
fn extended_line(
    display: &WatchlistDisplaySettings,
    item: &WatchlistInstrument,
    quote: Option<&WatchlistQuote>,
) -> Option<ExtendedQuote> {
    let room = display.shows_description
        && display.columns.contains(&WatchlistColumn::Last)
        && item.card.is_none();
    quote.filter(|_| room)?.extended
}

pub fn instrument_row(ui: &mut egui::Ui, item: &WatchlistInstrument, row: &RowStyle) -> Response {
    let width = ui.available_width();
    let quote = (row.quote)(&item.instrument);
    let quote = quote.as_ref();
    let below = extended_line(row.display, item, quote);
    let height = row_height(row.display);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, height + below.map_or(0.0, |_| EXTENDED_LINE_HEIGHT)),
        Sense::click_and_drag(),
    );
    // A list holds thousands of markets: one scrolled out of sight keeps its room and its name,
    // and lays out no text and asks for no logo.
    if !ui.is_rect_visible(rect) {
        return accessibility::label(response, spoken_name(item));
    }
    // What every row has is laid out as on one without an extended price; the line goes under.
    let body = Rect::from_min_size(rect.min, Vec2::new(width, height));
    let dimmed = quote.is_some_and(|quote| quote.last.is_some() && !quote.freshness.is_current());
    let alpha = if row.dragged {
        0.4
    } else if dimmed {
        0.6
    } else {
        1.0
    };
    let painter = ui.painter_at(rect);
    let hovered = response.hovered() && !row.dragged;

    if row.selected {
        painter.rect_filled(
            rect.shrink2(Vec2::new(2.0, 1.0)),
            5.0,
            theme::surface_selected(),
        );
    } else if hovered {
        painter.rect_filled(rect.shrink2(Vec2::new(2.0, 1.0)), 5.0, theme::ink(10));
    } else if row.divider {
        painter.hline(
            (rect.left() + LEADING_INSET)..=(rect.right() - TRAILING_INSET),
            rect.top() + 0.5,
            Stroke::new(1.0, theme::ink(DIVIDER_ALPHA)),
        );
    }
    if let Some(flag) = row.flags.get(&item.instrument.key()) {
        style::paint_flag(&painter, rect.left(), body.center().y, *flag);
    }

    // Logo.
    let logo_size = style::logo_size(row.display);
    let logo = Rect::from_center_size(
        Pos2::new(
            rect.left() + LEADING_INSET + logo_size / 2.0,
            body.center().y,
        ),
        Vec2::splat(logo_size),
    );
    paint_logo(ui, &painter, logo, item, alpha);

    // Value columns, from the right edge.
    let weak = ui.visuals().weak_text_color().gamma_multiply(alpha);
    let text_color = ui.visuals().text_color().gamma_multiply(alpha);
    // A portfolio card has no price, so it shows dashes, not the "no quote" warning.
    let quote = quote.filter(|_| item.card.is_none());
    let direction = watchlist::quote::direction(quote);
    let source = Some(item.instrument.source);
    let format = PriceFormat::quoted(item.instrument.source, &item.instrument.symbol);
    // A late market is marked by its name, and says so under the pointer.
    let delay = item
        .instrument
        .source
        .data_delay(&item.instrument.symbol)
        .filter(|_| item.card.is_none());
    let change_color =
        direction_color(direction, ui.visuals().weak_text_color()).gamma_multiply(alpha);
    // Two-line rows carry the change under the price, unless it has a column of its own.
    let change_under_price =
        row.display.shows_description && !row.display.columns.contains(&WatchlistColumn::Change);
    // A prediction market's move is one figure: with the percentage's column shown, it is there.
    let move_beside_price = item.instrument.source.is_prediction_market()
        && row
            .display
            .columns
            .contains(&WatchlistColumn::ChangePercent);
    let (edges, values_left) = column_edges(row.display, rect.right() - TRAILING_INSET);
    let mut warning = None;
    for &(column, right) in &edges {
        let column_width = style::column_width(column);
        let (text, color) = match column {
            WatchlistColumn::Last => {
                if quote.is_some_and(|quote| quote.last.is_none() && quote.note.is_some()) {
                    warning = quote.and_then(|quote| quote.note.clone());
                    (
                        "⚠".to_owned(),
                        Color32::from_rgb(255, 159, 10).gamma_multiply(alpha),
                    )
                } else {
                    let price = watchlist::quote::last_text(quote, source, format);
                    if change_under_price {
                        let price = kit::digits(
                            ui,
                            &price,
                            size::BODY,
                            kit::MEDIUM,
                            text_color,
                            column_width,
                        );
                        let change = (!move_beside_price).then(|| {
                            kit::digits(
                                ui,
                                &watchlist::quote::change_text(quote, source, format),
                                size::SUBHEADLINE,
                                kit::REGULAR,
                                change_color,
                                column_width,
                            )
                        });
                        let change_height = change.as_ref().map_or(0.0, |line| line.size().y);
                        let top = body.center().y - (price.size().y + change_height) / 2.0;
                        let change_top = top + price.size().y;
                        painter.galley(Pos2::new(right - price.size().x, top), price, text_color);
                        if let Some(change) = change {
                            painter.galley(
                                Pos2::new(right - change.size().x, change_top),
                                change,
                                change_color,
                            );
                        }
                        continue;
                    }
                    (price, text_color)
                }
            }
            WatchlistColumn::Change => (
                watchlist::quote::change_text(quote, source, format),
                change_color,
            ),
            WatchlistColumn::ChangePercent => {
                (watchlist::quote::percent_text(quote, source), change_color)
            }
            WatchlistColumn::Volume => {
                let currency = item
                    .instrument
                    .source
                    .price_currency(&item.instrument.symbol);
                (watchlist::quote::volume_text(quote, &currency), weak)
            }
            WatchlistColumn::ExtendedHours => {
                let Some((percent, direction)) = watchlist::quote::extended_percent(quote) else {
                    continue;
                };
                let color = direction_color(direction, ui.visuals().weak_text_color());
                (percent, color.gamma_multiply(alpha))
            }
            WatchlistColumn::Exchange => {
                let venue = item.instrument.source.name_beside(&item.instrument.symbol);
                (venue.to_owned(), weak)
            }
            WatchlistColumn::Status => {
                let freshness = quote.map_or(watchlist::quote::Freshness::Unavailable, |quote| {
                    quote.freshness
                });
                (freshness.label_for(delay).to_owned(), weak)
            }
        };
        let galley = kit::digits(ui, &text, size::BODY, kit::REGULAR, color, column_width);
        painter.galley(
            Pos2::new(
                right - galley.size().x,
                body.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }

    // The month's sparkline sits left of the values; a portfolio card has none.
    let mut name_right = values_left;
    if let Some(chart) = chart_rect(row.display, body, values_left) {
        if item.card.is_none() {
            sparkline::paint_trail(&painter.with_clip_rect(rect), chart, row.trend);
        }
        name_right = chart.left() - CHART_GAP;
    }

    // Name and subtitle fill what is left.
    let name_left = logo.right() + LOGO_GAP;
    let name_width = (name_right - name_left).max(24.0);
    let marker = quote.and_then(|quote| quote.extended);
    let delay_room = delay.map_or(0.0, |_| BADGE_GAP + kit::delay_badge_size(ui).x);
    let name = kit::galley(
        ui,
        &title(item, row.display.symbol_display),
        size::BODY + 1.0,
        kit::SEMIBOLD,
        text_color,
        name_width - marker.map_or(0.0, |_| MARKER_ROOM) - delay_room,
    );
    // An extended-hours price stands beside this one: a dot in the session's colour by the
    // name, as TradingView marks a symbol. The details card gives the price.
    let name_end = name_left + name.size().x;
    let name_middle = if row.display.shows_description {
        body.center().y - 7.0
    } else {
        body.center().y
    };
    if let Some(extended) = marker {
        painter.circle_filled(
            Pos2::new(name_end + 5.0, name_middle),
            2.5,
            theme::extended_session(extended.session).gamma_multiply(alpha),
        );
    }
    if delay.is_some() {
        let after = name_end + marker.map_or(0.0, |_| MARKER_ROOM);
        kit::paint_delay_badge(ui, &painter, after + BADGE_GAP, name_middle);
    }
    if row.display.shows_description {
        let sub = kit::galley(
            ui,
            &subtitle(item, row.display.symbol_display),
            size::SUBHEADLINE + 0.5,
            kit::REGULAR,
            weak,
            name_width,
        );
        let total = name.size().y + 1.0 + sub.size().y;
        let top = body.center().y - total / 2.0;
        painter.galley(Pos2::new(name_left, top + name.size().y + 1.0), sub, weak);
        painter.galley(Pos2::new(name_left, top), name, text_color);
    } else {
        painter.galley(
            Pos2::new(name_left, body.center().y - name.size().y / 2.0),
            name,
            text_color,
        );
    }

    // The session's icon says what it stands for when pointed at.
    let mut mark = None;
    if let Some(extended) = below {
        let line = ExtendedLine {
            quoted: watchlist::quote::extended_text(&extended, source, format),
            session: extended.session,
            top: body.center().y + EXTENDED_LINE_OFFSET,
            alpha,
        };
        mark = paint_extended_line(ui, &painter, &line, &edges)
            .map(|icon| (icon.expand(ICON_HOVER_SLACK), extended.session));
    }

    let hover = warning.unwrap_or_else(|| hover_text(item, quote));
    let spoken = spoken_name(item);
    // The icon is a hover target of its own, so its tooltip hangs from it and not from the row.
    // It senses no click: one on the icon is still the row's.
    let on_mark = mark.is_some_and(|(rect, session)| {
        let words = crate::model::labels::extended_session(session);
        let icon = ui.interact(rect, response.id.with("session-icon"), Sense::hover());
        accessibility::label_as(icon, egui::accesskit::Role::Image, words)
            .on_hover_text(words)
            .contains_pointer()
    });
    let response = accessibility::label(response, spoken);
    if on_mark {
        response
    } else {
        response.on_hover_text(hover)
    }
}

/// What a market says under the pointer: its names, a late feed, an extended-hours price and
/// what its change is measured from.
pub(super) fn hover_text(item: &WatchlistInstrument, quote: Option<&WatchlistQuote>) -> String {
    let mut text = format!("{}\n{}", item.shown_name(), written_id(item));
    let delay = item
        .instrument
        .source
        .data_delay(&item.instrument.symbol)
        .filter(|_| item.card.is_none());
    if let Some(delay) = delay {
        text.push('\n');
        text.push_str(&crate::model::labels::data_delay(delay));
    }
    // Providers disagree on what a change is measured against, so say which.
    if let Some(extended) = quote.and_then(|quote| quote.extended) {
        let (_, percent) = extended.change();
        let format = PriceFormat::quoted(item.instrument.source, &item.instrument.symbol);
        let price = format.format(extended.price);
        let percent = format!("{percent:+.2}%");
        text.push('\n');
        text.push_str(&match extended.session {
            ExtendedSession::Pre => tr!(
                "Pre-market {price} ({percent})",
                price = price,
                percent = percent
            ),
            ExtendedSession::Post => tr!(
                "Post-market {price} ({percent})",
                price = price,
                percent = percent
            ),
            ExtendedSession::Overnight => tr!(
                "Overnight {price} ({percent})",
                price = price,
                percent = percent
            ),
        });
    }
    if let Some(basis) = quote.and_then(|quote| quote.change_basis) {
        text.push('\n');
        text.push_str(basis.label());
    }
    text
}

/// What a screen reader calls a market.
pub(super) fn spoken_name(item: &WatchlistInstrument) -> String {
    if item.card.is_some() {
        format!("{} {}", item.shown_name(), item.label)
    } else {
        format!("{} {}", item.shown_name(), written_id(item))
    }
}

/// Which market a row is, as it is said to a person: `KRAKEN:BTC/USD`, or the venue alone where
/// the id is a token or an address that says nothing.
fn written_id(item: &WatchlistInstrument) -> String {
    let source = item.instrument.source;
    let symbol = &item.instrument.symbol;
    if source.is_opaque(symbol) {
        source.display_name().to_owned()
    } else {
        format!("{}:{symbol}", source.watchlist_slug())
    }
}

struct ExtendedLine {
    quoted: ExtendedText,
    session: ExtendedSession,
    top: f32,
    alpha: f32,
}

/// The extended-hours price as one more line of the columns: the session's icon and price under
/// Last, the move under the change columns. Without those, the percent follows the price.
/// Returns where the icon went.
fn paint_extended_line(
    ui: &egui::Ui,
    painter: &egui::Painter,
    line: &ExtendedLine,
    edges: &[(WatchlistColumn, f32)],
) -> Option<Rect> {
    let mut mark = None;
    let quoted = &line.quoted;
    let shows = |wanted| edges.iter().any(|(column, _)| *column == wanted);
    let moved = direction_color(quoted.direction, ui.visuals().weak_text_color());
    // A figure with a column of its own is not said twice.
    let percent =
        (!shows(WatchlistColumn::ExtendedHours)).then_some((quoted.percent.as_str(), moved));
    let no_change_column =
        !shows(WatchlistColumn::Change) && !shows(WatchlistColumn::ChangePercent);
    for &(column, right) in edges {
        let parts = match column {
            WatchlistColumn::Last => [
                Some((quoted.price.as_str(), ui.visuals().text_color())),
                percent.filter(|_| no_change_column),
            ],
            WatchlistColumn::Change => [Some((quoted.change.as_str(), moved)), None],
            WatchlistColumn::ChangePercent => [percent, None],
            _ => continue,
        };
        // Right to left, so each column's figures end where its others do.
        let mut x = right;
        let mut height = 0.0;
        for (text, color) in parts.into_iter().rev().flatten() {
            let color = color.gamma_multiply(line.alpha);
            let galley = kit::digits(
                ui,
                text,
                size::SUBHEADLINE,
                kit::REGULAR,
                color,
                f32::INFINITY,
            );
            x -= galley.size().x;
            height = galley.size().y;
            painter.galley(Pos2::new(x, line.top), galley, color);
            x -= EXTENDED_PART_GAP;
        }
        // The session's mark leads the price.
        if column == WatchlistColumn::Last {
            let centre = Pos2::new(x - EXTENDED_ICON / 2.0, line.top + height / 2.0);
            let rect = Rect::from_center_size(centre, Vec2::splat(EXTENDED_ICON));
            icons::paint(
                painter,
                rect,
                Icon::of_session(line.session),
                theme::extended_session(line.session).gamma_multiply(line.alpha),
            );
            mark = Some(rect);
        }
    }
    mark
}

/// Where each value column's text ends, right to left from `right`, and where the space left of
/// them ends. The column header and every row lay out from this one function.
fn column_edges(
    display: &WatchlistDisplaySettings,
    right: f32,
) -> (Vec<(WatchlistColumn, f32)>, f32) {
    let mut x = right;
    let edges = display
        .columns
        .iter()
        .rev()
        .map(|column| {
            let edge = (*column, x);
            x -= style::column_width(*column) + COLUMN_GAP;
            edge
        })
        .collect();
    (edges, x)
}

/// The month's sparkline in `row`, ending where the value columns leave off; `None` when the
/// list hides it.
fn chart_rect(display: &WatchlistDisplaySettings, row: Rect, values_left: f32) -> Option<Rect> {
    display.shows_chart.then(|| {
        let height = (row.height() - 2.0 * CHART_VERTICAL_INSET).max(8.0);
        Rect::from_min_max(
            Pos2::new(values_left - CHART_WIDTH, row.center().y - height / 2.0),
            Pos2::new(values_left, row.center().y + height / 2.0),
        )
    })
}

/// The coin artwork, or a monogram while it resolves (or when there is none).
pub(super) fn paint_logo(
    ui: &egui::Ui,
    painter: &egui::Painter,
    logo: Rect,
    item: &WatchlistInstrument,
    alpha: f32,
) {
    if let Some(card) = &item.card {
        let painter = painter.clone();
        crate::ui::portfolio::cards::paint_badge(&painter, logo, card.kind);
        return;
    }
    let base = icon_base_symbol(item);
    let tint = Color32::WHITE.gamma_multiply(alpha);
    if let Some(url) = item.image_url.as_deref() {
        kit::round_image(ui, logo, url, tint);
        return;
    }
    if kit::cached_logo(
        ui,
        logo,
        item.instrument.source,
        &item.instrument.symbol,
        None,
        tint,
    ) {
        return;
    }
    painter.circle_filled(
        logo.center(),
        logo.width() / 2.0,
        theme::pick(Color32::from_gray(70), Color32::from_gray(222)).gamma_multiply(alpha),
    );
    painter.text(
        logo.center(),
        Align2::CENTER_CENTER,
        base.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default(),
        FontId::proportional(11.0),
        theme::pick(Color32::from_gray(210), Color32::from_gray(90)).gamma_multiply(alpha),
    );
}

// MARK: Section row

/// A section heading: a small-caps title, a hairline to the right, then the count and
/// a fold chevron. Sections are flat: the title starts on the same left edge as every
/// symbol and the chevron ends on the same right edge as every value.
pub fn section_row(
    ui: &mut egui::Ui,
    section: &WatchlistSection,
    count: usize,
    is_first: bool,
    dragged: bool,
) -> Response {
    let top_pad = if is_first { 6.0 } else { 16.0 };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, top_pad + 14.0 + 4.0),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    let hovered = response.hovered() && !dragged;
    let title_color = if dragged {
        ui.visuals().weak_text_color().gamma_multiply(0.5)
    } else if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let y = rect.top() + top_pad + 7.0;

    let chevron_x = rect.right() - TRAILING_INSET - 5.0;
    let count_text = count.to_string();
    let count_galley = painter.layout_no_wrap(
        count_text,
        FontId::monospace(10.0),
        ui.visuals().weak_text_color().gamma_multiply(0.7),
    );
    let count_right = chevron_x - 12.0;
    let count_left = count_right - count_galley.size().x;
    painter.galley(
        Pos2::new(count_left, y - count_galley.size().y / 2.0),
        count_galley,
        Color32::PLACEHOLDER,
    );

    let title_left = rect.left() + LEADING_INSET;
    let title = fitted(
        &painter,
        &section.title.to_uppercase(),
        FontId::proportional(10.5),
        title_color,
        (count_left - title_left - 24.0).max(40.0),
    );
    let title_width = title.size().x;
    painter.galley(
        Pos2::new(title_left, y - title.size().y / 2.0),
        title,
        title_color,
    );
    let rule_left = title_left + title_width + 8.0;
    let rule_right = count_left - 8.0;
    if rule_right > rule_left {
        painter.line_segment(
            [Pos2::new(rule_left, y), Pos2::new(rule_right, y)],
            Stroke::new(1.0, theme::border()),
        );
    }

    // Chevron: down when open, right when folded.
    let chevron_color = if hovered {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let c = Pos2::new(chevron_x, y);
    let points = if section.is_collapsed {
        [
            c + Vec2::new(-2.0, -3.5),
            c + Vec2::new(2.5, 0.0),
            c + Vec2::new(-2.0, 3.5),
        ]
    } else {
        [
            c + Vec2::new(-3.5, -2.0),
            c + Vec2::new(0.0, 2.5),
            c + Vec2::new(3.5, -2.0),
        ]
    };
    painter.line_segment([points[0], points[1]], Stroke::new(1.6, chevron_color));
    painter.line_segment([points[1], points[2]], Stroke::new(1.6, chevron_color));

    accessibility::label(
        response,
        tr_n!(
            count,
            "{title} section, {count} symbol",
            "{title} section, {count} symbols",
            title = section.title
        ),
    )
    .on_hover_text(if section.is_collapsed {
        tr!("Expand section")
    } else {
        tr!("Collapse section")
    })
}

/// What an open section with no symbols shows: a quiet dashed area on the same edges
/// as every row. Dropping a symbol anywhere under the heading puts it in the section.
pub fn empty_section_row(ui: &mut egui::Ui) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::hover());
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + LEADING_INSET, rect.top() + 2.0),
        Pos2::new(rect.right() - TRAILING_INSET, rect.bottom() - 2.0),
    );
    let painter = ui.painter_at(rect);
    let color = ui.visuals().weak_text_color().gamma_multiply(0.35);
    let corners = [
        inner.left_top(),
        inner.right_top(),
        inner.right_bottom(),
        inner.left_bottom(),
        inner.left_top(),
    ];
    painter.add(egui::Shape::dashed_line(
        &corners,
        Stroke::new(1.0, color),
        4.0,
        3.0,
    ));
    painter.text(
        inner.center(),
        Align2::CENTER_CENTER,
        tr!("Drag symbols here"),
        FontId::proportional(11.0),
        ui.visuals().weak_text_color().gamma_multiply(0.7),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::{DataSource, InstrumentId};

    fn item(source: DataSource, symbol: &str, name: &str, label: &str) -> WatchlistInstrument {
        WatchlistInstrument::new(InstrumentId::new(source, symbol), name, label)
    }

    #[test]
    fn icon_base_per_source() {
        let cases = [
            (
                item(DataSource::Binance, "BTCUSDT", "BTCUSDT", "BTC"),
                "BTC",
            ),
            (item(DataSource::Binance, "ethusdc", "ETH", "ETH"), "ETH"),
            (item(DataSource::Binance, "BTCUSDT.P", "BTC", "BTC"), "BTC"),
            (item(DataSource::Binance, "ETHBTC", "ETH", "ETH"), "ETH"),
            (item(DataSource::Binance, "USDT", "USDT", "USDT"), "USDT"),
            (
                item(DataSource::Coinbase, "eth-usd", "ETH/USD", "ETH-USD"),
                "ETH",
            ),
            (
                item(DataSource::CoinGecko, "bitcoin", "Bitcoin", "btc/usd"),
                "BTC",
            ),
            (item(DataSource::Alpaca, "aapl", "Apple", "AAPL"), "AAPL"),
        ];
        for (item, expected) in cases {
            assert_eq!(icon_base_symbol(&item), expected, "{:?}", item.instrument);
        }
        let mut market = item(DataSource::Polymarket, "123", "Q", "123");
        market.display_name = Some("Will it rain?".to_owned());
        assert_eq!(icon_base_symbol(&market), "Will it rain?");
    }

    #[test]
    fn a_market_is_said_with_its_id_only_where_the_id_names_it() {
        let token = "55115078421062885512";
        let polymarket = item(DataSource::Polymarket, token, "Will it rain?", "");
        assert_eq!(hover_text(&polymarket, None), "Will it rain?\nPolymarket");
        assert_eq!(spoken_name(&polymarket), "Will it rain? Polymarket");
        let kalshi = item(DataSource::Kalshi, "KXFED/KXFED-26-T3.00", "Above 3%?", "");
        assert_eq!(
            hover_text(&kalshi, None),
            "Above 3%?\nKALSHI:KXFED/KXFED-26-T3.00"
        );
    }

    #[test]
    fn subtitle_leads_with_the_label_only_when_it_adds_something() {
        let company = WatchlistSymbolDisplay::CompanyName;
        let same = item(DataSource::Binance, "BTCUSDT", "BTCUSDT", "btcusdt");
        assert_eq!(subtitle(&same, company), "Binance");
        let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
        assert_eq!(
            subtitle(&stock, company),
            format!("AAPL · {}", DataSource::Alpaca.display_name())
        );
        let blank = item(DataSource::Binance, "X", "X coin", "");
        assert_eq!(subtitle(&blank, company), "Binance");
        let prediction = item(DataSource::Polymarket, "opaque-token", "Will it rain?", "");
        assert_eq!(subtitle(&prediction, company), "Polymarket");
        let saved = item(
            DataSource::Polymarket,
            "opaque-token",
            "Will it rain?",
            "0xdeadbeef",
        );
        assert_eq!(subtitle(&saved, company), "Polymarket");
    }

    #[test]
    fn ticker_display_shows_only_the_ticker_and_omits_company_name() {
        let ticker = WatchlistSymbolDisplay::Ticker;
        let coin_symbol = |id: &str| match id {
            "bitcoin-cash" => Some("BCH".to_owned()),
            _ => None,
        };
        let title_of =
            |row: &WatchlistInstrument| title_with(row, ticker, coin_symbol).into_owned();

        // Stock from search, text import, and chart star (with resolved company name).
        let stock =
            WatchlistInstrument::from_market(DataSource::Alpaca, "AAPL — Apple Inc.", "aapl");
        assert_eq!(title_of(&stock), "AAPL");
        assert_eq!(subtitle(&stock, ticker), DataSource::Alpaca.display_name());

        let mut starred = WatchlistInstrument::from_market(DataSource::Alpaca, "AAPL", "AAPL");
        starred.resolved_name = Some("Apple Inc.".to_owned());
        assert_eq!(title_of(&starred), "AAPL");
        assert_eq!(
            subtitle(&starred, ticker),
            DataSource::Alpaca.display_name()
        );

        // Hyperliquid xyz:SP500 from search (both split and legacy unsplit saved labels),
        // case-sensitive kPEPE, and opaque numbered spot pair @107.
        let hl_search = WatchlistInstrument::from_market(
            DataSource::Hyperliquid,
            "xyz:SP500 — S&P 500 (SPX)",
            "xyz:SP500",
        );
        assert_eq!(title_of(&hl_search), "xyz:SP500");
        let hl_legacy = item(
            DataSource::Hyperliquid,
            "xyz:SP500",
            "xyz:SP500 — S&P 500 (SPX)",
            "XYZ:SP500 — S&P 500 (SPX)",
        );
        assert_eq!(title_of(&hl_legacy), "xyz:SP500");
        let hl_pepe = WatchlistInstrument::from_market(DataSource::Hyperliquid, "kPEPE", "kPEPE");
        assert_eq!(title_of(&hl_pepe), "kPEPE");
        let hl_spot =
            WatchlistInstrument::from_market(DataSource::Hyperliquid, "HYPE/USDC", "@107");
        assert_eq!(title_of(&hl_spot), "HYPE/USDC");

        // CoinGecko from search carries the ticker; from text import or chart star carries the
        // coin id and resolves the ticker from the cached directory.
        let coin_search =
            WatchlistInstrument::from_market(DataSource::CoinGecko, "bch", "bitcoin-cash");
        assert_eq!(title_of(&coin_search), "BCH");
        assert_eq!(
            subtitle(&coin_search, ticker),
            DataSource::CoinGecko.display_name()
        );
        let imported =
            crate::model::watchlist::text::parse("COINGECKO:bitcoin-cash", DataSource::Alpaca);
        let coin_imported = match &imported.rows[0] {
            crate::model::watchlist::text::Row::Instrument(item) => item.clone(),
            _ => panic!("expected instrument"),
        };
        assert_eq!(title_of(&coin_imported), "BCH");
        let coin_starred =
            WatchlistInstrument::from_market(DataSource::CoinGecko, "BITCOIN-CASH", "bitcoin-cash");
        assert_eq!(title_of(&coin_starred), "BCH");

        // Fallback when label is empty: use the market's display symbol.
        let unlabeled = item(DataSource::Yahoo, "nvda", "NVIDIA Corporation", "");
        assert_eq!(title_of(&unlabeled), "NVDA");
        assert_eq!(
            subtitle(&unlabeled, ticker),
            DataSource::Yahoo.display_name()
        );

        // Prediction markets and portfolio cards keep their names.
        let prediction = item(
            DataSource::Polymarket,
            "opaque-token",
            "Will it rain?",
            "0xdeadbeef",
        );
        assert_eq!(title_of(&prediction), "Will it rain?");
        assert_eq!(subtitle(&prediction, ticker), "Polymarket");

        let card = WatchlistInstrument::for_card(
            crate::model::portfolio::card::PortfolioCard::new(
                crate::model::portfolio::card::CardKind::TopPerformers,
                None,
            ),
            "All",
        );
        assert_eq!(title_of(&card), card.shown_name());
        assert_eq!(subtitle(&card, ticker), "All");
    }

    #[test]
    fn an_options_row_leads_with_what_tells_its_contracts_apart() {
        let company = WatchlistSymbolDisplay::CompanyName;
        let put = item(
            DataSource::Yahoo,
            "AAPL270115P00350000",
            "AAPL Jan 15 2027 350 Put",
            "AAPL270115P00350000",
        );
        assert_eq!(title(&put, company), "350 Put");
        assert_eq!(
            subtitle(&put, company),
            format!("AAPL Jan 15 2027 · {}", DataSource::Yahoo.display_name())
        );
        assert_eq!(title(&put, WatchlistSymbolDisplay::Ticker), "350 Put");
        let share = item(DataSource::Yahoo, "AAPL", "Apple Inc.", "AAPL");
        assert_eq!(title(&share, company), "Apple Inc.");
    }
    /// A stock's row as drawn: its height and every piece of text on it.
    fn drawn(
        display: &WatchlistDisplaySettings,
        quote: &WatchlistQuote,
    ) -> (f32, Vec<(String, f32)>) {
        drawn_for(&apple(), display, quote)
    }

    /// The row of `item` as drawn: its height and every piece of text on it.
    fn drawn_for(
        item: &WatchlistInstrument,
        display: &WatchlistDisplaySettings,
        quote: &WatchlistQuote,
    ) -> (f32, Vec<(String, f32)>) {
        let (height, shapes) = painted(item, display, quote);
        let texts = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.pos.x + text.galley.size().x,
                )),
                _ => None,
            })
            .collect();
        (height, texts)
    }

    fn apple() -> WatchlistInstrument {
        item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL")
    }

    /// The row of `item` as drawn: its height and every shape on it.
    fn painted(
        item: &WatchlistInstrument,
        display: &WatchlistDisplaySettings,
        quote: &WatchlistQuote,
    ) -> (f32, Vec<egui::Shape>) {
        let flags = Flags::default();
        let lookup = |_: &InstrumentId| Some(quote.clone());
        let mut height = 0.0;
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let style = RowStyle {
                display,
                flags: &flags,
                quote: &lookup,
                trend: None,
                selected: false,
                dragged: false,
                divider: false,
            };
            height = instrument_row(ui, item, &style).rect.height();
        });
        output.textures_delta.clear();
        let shapes = output.shapes.into_iter().map(|clipped| clipped.shape);
        (height, shapes.collect())
    }

    fn pre_market() -> WatchlistQuote {
        WatchlistQuote {
            last: Some(348.5),
            extended: Some(ExtendedQuote {
                session: ExtendedSession::Pre,
                price: 348.5,
                timestamp_ms: 0,
                regular_close: 352.27,
                previous_close: Some(354.05),
                regular_close_ms: 0,
            }),
            ..WatchlistQuote::default()
        }
    }

    fn ends(texts: &[(String, f32)], wanted: &str) -> Vec<f32> {
        texts
            .iter()
            .filter(|(text, _)| text == wanted)
            .map(|(_, end)| *end)
            .collect()
    }

    /// A row's quote at `last`, moved there from `previous`.
    fn moved(source: DataSource, last: f64, previous: f64) -> WatchlistQuote {
        let (change, percent) = (last - previous, (last / previous - 1.0) * 100.0);
        WatchlistQuote {
            last: Some(last),
            change: Some(change),
            change_percent: Some(if source.is_prediction_market() {
                change * 100.0
            } else {
                percent
            }),
            ..WatchlistQuote::default()
        }
    }

    fn prediction() -> WatchlistInstrument {
        item(DataSource::Kalshi, "KXRAIN/KXRAIN-26", "Will it rain?", "")
    }

    #[test]
    fn a_prediction_markets_move_is_written_once() {
        let quote = moved(DataSource::Kalshi, 0.14, 0.50);
        let mut display = WatchlistDisplaySettings::default();
        let (height, texts) = drawn_for(&prediction(), &display, &quote);
        assert_eq!(height, ROW_HEIGHT_WITH_SUBTITLE);
        // In the percentage's column, right of the price.
        let (price, change) = (ends(&texts, "14.0%"), ends(&texts, "-36.0 pp"));
        assert_eq!((price.len(), change.len()), (1, 1), "{texts:?}");
        assert!(change[0] > price[0] + 40.0, "{texts:?}");

        // Without that column it goes under the price.
        display.set_column(WatchlistColumn::ChangePercent, false);
        let (_, texts) = drawn_for(&prediction(), &display, &quote);
        let (price, change) = (ends(&texts, "14.0%"), ends(&texts, "-36.0 pp"));
        assert_eq!((price.len(), change.len()), (1, 1), "{texts:?}");
        assert!((change[0] - price[0]).abs() < 0.5, "{texts:?}");

        // And into a column of its own, where there is one.
        display.set_column(WatchlistColumn::Change, true);
        let (_, texts) = drawn_for(&prediction(), &display, &quote);
        assert_eq!(ends(&texts, "-36.0 pp").len(), 1, "{texts:?}");
    }

    #[test]
    fn a_prediction_market_with_no_move_has_one_dash() {
        let quote = WatchlistQuote {
            last: Some(0.14),
            ..WatchlistQuote::default()
        };
        let display = WatchlistDisplaySettings::default();
        let (_, texts) = drawn_for(&prediction(), &display, &quote);
        assert_eq!(ends(&texts, "14.0%").len(), 1, "{texts:?}");
        let dashes = ends(&texts, watchlist::quote::MISSING);
        assert_eq!(dashes.len(), 1, "{texts:?}");
    }

    #[test]
    fn another_markets_amount_stays_under_the_price_beside_its_percentage() {
        let quote = moved(DataSource::Alpaca, 110.0, 100.0);
        let (_, texts) = drawn(&WatchlistDisplaySettings::default(), &quote);
        let (price, change) = (ends(&texts, "110.00"), ends(&texts, "+10.00"));
        assert_eq!((price.len(), change.len()), (1, 1), "{texts:?}");
        assert!((change[0] - price[0]).abs() < 0.5, "{texts:?}");
        assert_eq!(ends(&texts, "+10.00%").len(), 1, "{texts:?}");
    }

    #[test]
    fn an_extended_price_goes_under_last_and_its_move_under_the_change_columns() {
        let mut display = WatchlistDisplaySettings::default();
        let (height, texts) = drawn(&display, &pre_market());
        assert_eq!(height, ROW_HEIGHT_WITH_SUBTITLE + EXTENDED_LINE_HEIGHT);
        // The price ends where the close above it does, the percent at the column's edge.
        assert!((ends(&texts, "348.50")[0] - ends(&texts, "352.27")[0]).abs() < 0.5);
        assert!(ends(&texts, "-1.07%")[0] > ends(&texts, "352.27")[0] + 40.0);
        // The amount has no place until its column is shown.
        assert!(ends(&texts, "-3.77").is_empty(), "{texts:?}");
        display.set_column(WatchlistColumn::Change, true);
        assert_eq!(ends(&drawn(&display, &pre_market()).1, "-3.77").len(), 1);
    }

    #[test]
    fn an_icon_not_a_word_leads_the_extended_price() {
        let (_, shapes) = painted(
            &apple(),
            &WatchlistDisplaySettings::default(),
            &pre_market(),
        );
        let words = shapes.iter().any(
            |shape| matches!(shape, egui::Shape::Text(text) if text.galley.text().contains("Pre")),
        );
        assert!(!words);
        // The dot by the name, and the sun's disc below it in the same colour.
        let discs: Vec<&egui::epaint::CircleShape> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) => Some(circle),
                _ => None,
            })
            .collect();
        let dot = discs.iter().find(|disc| disc.radius == 2.5).expect("dot");
        let sun = discs
            .iter()
            .any(|disc| disc.fill == dot.fill && disc.center.y > dot.center.y + 8.0);
        assert!(sun, "{discs:?}");
    }

    /// Where a pre-market row draws the sun's disc.
    fn sun_centre() -> Pos2 {
        let (_, shapes) = painted(
            &apple(),
            &WatchlistDisplaySettings::default(),
            &pre_market(),
        );
        shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.center.y > 30.0 && circle.radius < 2.0 => {
                    Some(circle.center)
                }
                _ => None,
            })
            .expect("the sun's disc")
    }

    /// What hovering the row at `pointer` shows once the tooltip is up: every text and where it
    /// starts.
    fn hint_at(pointer: Pos2) -> Vec<(String, Pos2)> {
        let display = WatchlistDisplaySettings::default();
        let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
        let flags = Flags::default();
        let lookup = |_: &InstrumentId| Some(pre_market());
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let mut texts = Vec::new();
        for frame in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
                time: Some(f64::from(frame)),
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let style = RowStyle {
                    display: &display,
                    flags: &flags,
                    quote: &lookup,
                    trend: None,
                    selected: false,
                    dragged: false,
                    divider: false,
                };
                instrument_row(ui, &stock, &style);
            });
            output.textures_delta.clear();
            texts = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
                    _ => None,
                })
                .collect();
        }
        texts
    }

    #[test]
    fn pointing_at_the_session_icon_names_the_session() {
        let sun = sun_centre();
        let on_icon = hint_at(sun);
        let (_, at) = on_icon
            .iter()
            .find(|(text, _)| text == "Pre-market")
            .unwrap_or_else(|| panic!("{on_icon:?}"));
        // It hangs from the icon, and the row's own hint stays away.
        assert!((at.x - sun.x).abs() < 60.0, "{at:?} {sun:?}");
        assert!(!on_icon.iter().any(|(text, _)| text.contains("ALPACA:AAPL")));
        // Anywhere else the row's own hint stays.
        let elsewhere = hint_at(Pos2::new(60.0, 20.0));
        assert!(
            elsewhere
                .iter()
                .any(|(text, _)| text.contains("ALPACA:AAPL")),
            "{elsewhere:?}"
        );
    }

    #[test]
    fn a_click_on_the_session_icon_is_the_rows() {
        let display = WatchlistDisplaySettings::default();
        let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
        let flags = Flags::default();
        let lookup = |_: &InstrumentId| Some(pre_market());
        let ctx = egui::Context::default();
        let sun = sun_centre();
        let button = |pressed| egui::Event::PointerButton {
            pos: sun,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut clicked = false;
        let frames = [
            vec![egui::Event::PointerMoved(sun)],
            vec![button(true)],
            vec![button(false)],
        ];
        for events in frames {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let style = RowStyle {
                    display: &display,
                    flags: &flags,
                    quote: &lookup,
                    trend: None,
                    selected: false,
                    dragged: false,
                    divider: false,
                };
                clicked |= instrument_row(ui, &stock, &style).clicked();
            });
            output.textures_delta.clear();
        }
        assert!(clicked);
    }

    #[test]
    fn the_percent_follows_the_price_when_there_is_no_change_column() {
        let mut display = WatchlistDisplaySettings::default();
        display.set_column(WatchlistColumn::ChangePercent, false);
        let (_, texts) = drawn(&display, &pre_market());
        assert!((ends(&texts, "-1.07%")[0] - ends(&texts, "352.27")[0]).abs() < 0.5);
    }

    #[test]
    fn the_line_leaves_the_percent_to_its_column() {
        let mut display = WatchlistDisplaySettings::default();
        display.set_column(WatchlistColumn::ExtendedHours, true);
        let (_, texts) = drawn(&display, &pre_market());
        assert_eq!(ends(&texts, "348.50").len(), 1, "{texts:?}");
        assert_eq!(ends(&texts, "-1.07%").len(), 1, "{texts:?}");
    }

    #[test]
    fn rows_without_a_place_or_a_price_for_the_line_are_as_before() {
        let default = WatchlistDisplaySettings::default();
        let regular = WatchlistQuote {
            extended: None,
            ..pre_market()
        };
        let (height, texts) = drawn(&default, &regular);
        assert_eq!(height, ROW_HEIGHT_WITH_SUBTITLE);
        assert!(ends(&texts, "Pre").is_empty(), "{texts:?}");

        let mut compact = default.clone();
        compact.shows_description = false;
        assert_eq!(drawn(&compact, &pre_market()).0, ROW_HEIGHT_COMPACT);

        let mut no_last = default;
        no_last.set_column(WatchlistColumn::Last, false);
        assert_eq!(drawn(&no_last, &pre_market()).0, ROW_HEIGHT_WITH_SUBTITLE);
    }
}
