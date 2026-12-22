//! The kinds of data source one can add, as cards on the page and as rows of the "Add a source" menu.
//! Both come from [`Kind::ALL`], so a new kind is added once and cannot be missing from either.

use super::{Action, DxFeedSheet, Sheet, State, TwelveDataSheet};
use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, CARD_RADIUS, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// One kind of source: what opens when it is chosen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    File,
    WebApi,
    Stream,
    Database,
    Push,
    MetaTrader,
    DxFeed,
    TwelveData,
}

impl Kind {
    /// In the order the page and the menu list them: the sources one reads, then the ones that send.
    pub(super) const ALL: [Kind; 8] = [
        Kind::File,
        Kind::WebApi,
        Kind::Stream,
        Kind::Database,
        Kind::Push,
        Kind::MetaTrader,
        Kind::DxFeed,
        Kind::TwelveData,
    ];

    pub(super) fn icon(self) -> Icon {
        match self {
            Kind::File => Icon::DocText,
            Kind::WebApi => Icon::Globe,
            Kind::Stream => Icon::Waveform,
            Kind::Database => Icon::TableTool,
            Kind::Push => Icon::Download,
            Kind::MetaTrader => Icon::BarChart,
            Kind::DxFeed => Icon::ChartUptrend,
            Kind::TwelveData => Icon::ChartLine,
        }
    }

    /// The row of the "Add a source" menu.
    pub(super) fn menu_label(self) -> &'static str {
        match self {
            Kind::File => tr!("Add a file…"),
            Kind::WebApi => tr!("Add a web API…"),
            Kind::Stream => tr!("Add a stream…"),
            Kind::Database => tr!("Add a database…"),
            Kind::Push => tr!("Add a push source…"),
            Kind::MetaTrader => tr!("Add MetaTrader 5…"),
            Kind::DxFeed => tr!("Add dxFeed…"),
            Kind::TwelveData => tr!("Add Twelve Data…"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Kind::File => tr!("File"),
            Kind::WebApi => tr!("Web API"),
            Kind::Stream => tr!("Stream"),
            Kind::Database => tr!("Database"),
            Kind::Push => tr!("Push source"),
            Kind::MetaTrader => tr!("MetaTrader 5"),
            Kind::DxFeed => tr!("dxFeed"),
            Kind::TwelveData => tr!("Twelve Data"),
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Kind::File => tr!("CSV, JSON, JSON Lines or Parquet, read where it is."),
            Kind::WebApi => {
                tr!("An address that answers with JSON, JSON Lines or CSV, asked again and again.")
            }
            Kind::Stream => tr!("A WebSocket that sends JSON messages as things happen."),
            Kind::Database => tr!("A SQLite file or a PostgreSQL server, read with a query."),
            Kind::Push => tr!("Data your own programs send to DegenView."),
            Kind::MetaTrader => {
                tr!("Live prices from your MetaTrader 5 account, through a small bridge app.")
            }
            Kind::DxFeed => tr!("Candles from dxFeed, the public demo or your own account."),
            Kind::TwelveData => {
                tr!("Stocks, forex and crypto candles from Twelve Data, with your API key.")
            }
        }
    }

    /// Open what adds this kind of source.
    pub(super) fn start(self, state: &mut State, actions: &mut Vec<Action>) {
        match self {
            Kind::File => state.sheet = Some(Sheet::default()),
            Kind::WebApi => state.sheet = Some(Sheet::web()),
            Kind::Stream => state.sheet = Some(Sheet::stream()),
            Kind::Database => state.sheet = Some(Sheet::database()),
            Kind::Push => actions.push(Action::AddPush),
            Kind::MetaTrader => actions.push(Action::AddMetaTrader),
            Kind::DxFeed => state.dxfeed = Some(DxFeedSheet::default()),
            Kind::TwelveData => state.twelvedata = Some(TwelveDataSheet::default()),
        }
    }
}

/// Between two cards, across and down.
const GAP: f32 = 10.0;
/// The narrowest a card is drawn before the grid goes down to one column.
const MIN_WIDTH: f32 = 210.0;
/// Between a card's edge and what is in it.
const PAD: f32 = 14.0;
/// The side of a card's icon.
const ICON: f32 = 20.0;
/// How many lines a card's detail may take before it is cut.
const DETAIL_ROWS: usize = 3;

/// The page when no source exists yet: every kind a source can be, as a card to press.
pub(super) fn choices(ui: &mut Ui, state: &mut State, actions: &mut Vec<Action>) {
    ui.add(
        egui::Label::new(kit::text(
            tr!("Pick where the data comes from."),
            size::BODY,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(12.0);
    let width = ui.available_width();
    let columns = if width >= 2.0 * MIN_WIDTH + GAP { 2 } else { 1 };
    let card_width = (width - GAP * (columns as f32 - 1.0)) / columns as f32;
    let text_width = card_width - 2.0 * PAD;

    // Every card is as tall as the tallest, so the rows line up in any language.
    let heights = Kind::ALL.map(|kind| {
        let title = kit::galley_rows(
            ui,
            kind.title(),
            size::BODY + 1.0,
            SEMIBOLD,
            theme::text_primary(),
            text_width,
            2,
        );
        let detail = kit::galley_rows(
            ui,
            kind.detail(),
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
            text_width,
            DETAIL_ROWS,
        );
        title.size().y + 4.0 + detail.size().y
    });
    let text_height = heights.into_iter().fold(0.0_f32, f32::max);
    let card_height = PAD + ICON + 10.0 + text_height + PAD;

    let rows = Kind::ALL.len().div_ceil(columns);
    let (area, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * card_height + (rows as f32 - 1.0) * GAP),
        Sense::hover(),
    );
    for (index, kind) in Kind::ALL.into_iter().enumerate() {
        let (column, row) = (index % columns, index / columns);
        let rect = Rect::from_min_size(
            pos2(
                area.left() + column as f32 * (card_width + GAP),
                area.top() + row as f32 * (card_height + GAP),
            ),
            vec2(card_width, card_height),
        );
        if card(ui, rect, kind, text_width).clicked() {
            kind.start(state, actions);
        }
    }
}

fn card(ui: &mut Ui, rect: Rect, kind: Kind, text_width: f32) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("kind", kind as u8)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(response, kind.title());
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let hovered = response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.rect_filled(rect, CARD_RADIUS, theme::card_fill(hovered));
    painter.rect_stroke(
        rect,
        CARD_RADIUS,
        Stroke::new(1.0, theme::card_border(hovered)),
        StrokeKind::Inside,
    );
    if response.has_focus() {
        kit::focus::paint_ring(painter, rect, CARD_RADIUS);
    }
    let left = rect.left() + PAD;
    icons::paint(
        painter,
        Rect::from_min_size(pos2(left, rect.top() + PAD), vec2(ICON, ICON)),
        kind.icon(),
        if hovered {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    let title = kit::galley_rows(
        ui,
        kind.title(),
        size::BODY + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        text_width,
        2,
    );
    let detail = kit::galley_rows(
        ui,
        kind.detail(),
        size::CALLOUT,
        REGULAR,
        theme::text_secondary(),
        text_width,
        DETAIL_ROWS,
    );
    let top = rect.top() + PAD + ICON + 10.0;
    let below = top + title.size().y + 4.0;
    ui.painter()
        .galley(pos2(left, top), title, theme::text_primary());
    ui.painter()
        .galley(pos2(left, below), detail, theme::text_secondary());
    response
}
