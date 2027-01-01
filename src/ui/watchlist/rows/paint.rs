//! Draws a symbol row: what its [`RowFace`] says, at the places of its [`RowLayout`].

use super::columns::column_edges;
use super::face::{Cell, ExtendedLine, Figure, Ink, RowFace};

use crate::model::watchlist::quote::Direction;
use crate::model::watchlist::{
    WatchlistColumn, WatchlistDisplaySettings, WatchlistFlag, WatchlistInstrument,
};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, size, sparkline};
use crate::ui::theme;
use crate::ui::watchlist::names::icon_base_symbol;
use crate::ui::watchlist::style::{
    self, CHART_GAP, CHART_WIDTH, LEADING_INSET, LOGO_GAP, TRAILING_INSET,
};
use degenview_market_core::market::trend::Trend;
use eframe::egui::{self, Align2, Color32, FontId, Galley, Pos2, Rect, Stroke, Vec2};
use std::sync::Arc;

/// What a name gives up for the extended-hours dot after it.
const MARKER_ROOM: f32 = 10.0;
/// Between a name and the badge of a late market.
const BADGE_GAP: f32 = 4.0;
/// Strength of the hairline between two symbol rows: there to part them, not to be seen.
const DIVIDER_ALPHA: u8 = 9;
/// From the middle of a row's body to the top of its extended-hours line: under the subtitle.
const EXTENDED_LINE_OFFSET: f32 = 15.0;
const EXTENDED_PART_GAP: f32 = 5.0;
const EXTENDED_ICON: f32 = 10.0;
/// Space above and below a row's sparkline.
const CHART_VERTICAL_INSET: f32 = 12.0;
/// However little room the values leave, a name has this much.
const LEAST_NAME_WIDTH: f32 = 24.0;

/// Where a row's parts go.
pub(super) struct RowLayout {
    row: Rect,
    /// What every row has, laid out as on one without an extended price; that line goes under.
    body: Rect,
    logo: Rect,
    name_left: f32,
    name_width: f32,
    chart: Option<Rect>,
    /// Where each value column's text ends.
    edges: Vec<(WatchlistColumn, f32)>,
}

impl RowLayout {
    /// The layout of a row at `row`, whose body is its first `body_height` points.
    pub(super) fn new(row: Rect, body_height: f32, display: &WatchlistDisplaySettings) -> Self {
        let body = Rect::from_min_size(row.min, Vec2::new(row.width(), body_height));
        let logo_size = style::logo_size(display);
        let logo = Rect::from_center_size(
            Pos2::new(
                row.left() + LEADING_INSET + logo_size / 2.0,
                body.center().y,
            ),
            Vec2::splat(logo_size),
        );
        let (edges, values_left) = column_edges(display, row.right() - TRAILING_INSET);
        // The month's sparkline sits left of the values, and the name fills what is left.
        let chart = chart_rect(display, body, values_left);
        let name_left = logo.right() + LOGO_GAP;
        let name_right = chart.map_or(values_left, |chart| chart.left() - CHART_GAP);
        Self {
            row,
            body,
            logo,
            name_left,
            name_width: (name_right - name_left).max(LEAST_NAME_WIDTH),
            chart,
            edges,
        }
    }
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

/// How a row stands out from the panel.
pub(super) enum Ground {
    Selected,
    Hovered,
    /// A hairline at the top parts it from the symbol row above.
    Divided,
    Plain,
}

pub(super) struct RowPainter<'a> {
    ui: &'a egui::Ui,
    painter: egui::Painter,
    layout: RowLayout,
    /// How strong the logo, the text and the session's marks are drawn; the rest is always full.
    alpha: f32,
}

impl<'a> RowPainter<'a> {
    pub(super) fn new(ui: &'a egui::Ui, layout: RowLayout, alpha: f32) -> Self {
        Self {
            ui,
            painter: ui.painter_at(layout.row),
            layout,
            alpha,
        }
    }

    fn middle(&self) -> f32 {
        self.layout.body.center().y
    }

    fn colour(&self, ink: Ink) -> Color32 {
        let visuals = self.ui.visuals();
        let full = match ink {
            Ink::Text => visuals.text_color(),
            Ink::Weak | Ink::Move(Direction::Flat) => visuals.weak_text_color(),
            Ink::Move(Direction::Up) => theme::up(),
            Ink::Move(Direction::Down) => theme::down(),
            Ink::Warning => Color32::from_rgb(255, 159, 10),
        };
        full.gamma_multiply(self.alpha)
    }

    pub(super) fn ground(&self, ground: Ground) {
        let row = self.layout.row;
        let plate = |colour| {
            self.painter
                .rect_filled(row.shrink2(Vec2::new(2.0, 1.0)), 5.0, colour);
        };
        match ground {
            Ground::Selected => plate(theme::surface_selected()),
            Ground::Hovered => plate(theme::ink(10)),
            Ground::Divided => {
                self.painter.hline(
                    (row.left() + LEADING_INSET)..=(row.right() - TRAILING_INSET),
                    row.top() + 0.5,
                    Stroke::new(1.0, theme::ink(DIVIDER_ALPHA)),
                );
            }
            Ground::Plain => {}
        }
    }

    pub(super) fn flag(&self, flag: WatchlistFlag) {
        style::paint_flag(&self.painter, self.layout.row.left(), self.middle(), flag);
    }

    pub(super) fn logo(&self, item: &WatchlistInstrument) {
        paint_logo(self.ui, &self.painter, self.layout.logo, item, self.alpha);
    }

    pub(super) fn values(&self, face: &RowFace) {
        for &(column, right) in &self.layout.edges {
            let width = style::column_width(column);
            match face.cell(column) {
                Cell::Empty => {}
                Cell::Figure(figure) => {
                    let galley = self.digits(&figure, size::BODY, kit::REGULAR, width);
                    let top = self.middle() - galley.size().y / 2.0;
                    self.ending_at(right, top, galley, figure.ink);
                }
                Cell::PriceAndChange { price, change } => {
                    let upper = self.digits(&price, size::BODY, kit::MEDIUM, width);
                    let lower = self.digits(&change, size::SUBHEADLINE, kit::REGULAR, width);
                    let top = self.middle() - (upper.size().y + lower.size().y) / 2.0;
                    let change_top = top + upper.size().y;
                    self.ending_at(right, top, upper, price.ink);
                    self.ending_at(right, change_top, lower, change.ink);
                }
            }
        }
    }

    fn digits(&self, figure: &Figure, size: f32, weight: f32, width: f32) -> Arc<Galley> {
        let colour = self.colour(figure.ink);
        kit::digits(self.ui, &figure.text, size, weight, colour, width)
    }

    fn ending_at(&self, right: f32, top: f32, galley: Arc<Galley>, ink: Ink) {
        let at = Pos2::new(right - galley.size().x, top);
        self.painter.galley(at, galley, self.colour(ink));
    }

    /// The month's sparkline; `trend` is `None` while it loads.
    pub(super) fn chart(&self, trend: Option<&Trend>) {
        if let Some(chart) = self.layout.chart {
            sparkline::paint_trail(&self.painter, chart, trend);
        }
    }

    /// The name with its marks, and the line under it.
    pub(super) fn name(&self, face: &RowFace) {
        let RowLayout {
            name_left,
            name_width,
            ..
        } = self.layout;
        let subtitle = face.subtitle();
        let session = face.session();
        let session_room = session.map_or(0.0, |_| MARKER_ROOM);
        let badge_room = if face.is_late() {
            BADGE_GAP + kit::delay_badge_size(self.ui).x
        } else {
            0.0
        };
        let ink = self.colour(Ink::Text);
        let name = kit::galley(
            self.ui,
            &face.title(),
            size::BODY + 1.0,
            kit::SEMIBOLD,
            ink,
            name_width - session_room - badge_room,
        );
        let end = name_left + name.size().x;
        let marks = if subtitle.is_some() {
            self.middle() - 7.0
        } else {
            self.middle()
        };
        // An extended-hours price stands beside this one: a dot in the session's colour by the
        // name, as TradingView marks a symbol. The details card gives the price.
        if let Some(session) = session {
            self.painter.circle_filled(
                Pos2::new(end + 5.0, marks),
                2.5,
                theme::extended_session(session).gamma_multiply(self.alpha),
            );
        }
        // A late market is marked by its name, and says so under the pointer.
        if face.is_late() {
            let left = end + session_room + BADGE_GAP;
            kit::paint_delay_badge(self.ui, &self.painter, left, marks);
        }
        let Some(subtitle) = subtitle else {
            let top = self.middle() - name.size().y / 2.0;
            self.painter.galley(Pos2::new(name_left, top), name, ink);
            return;
        };
        let weak = self.colour(Ink::Weak);
        let sub = kit::galley(
            self.ui,
            &subtitle,
            size::SUBHEADLINE + 0.5,
            kit::REGULAR,
            weak,
            name_width,
        );
        let total = name.size().y + 1.0 + sub.size().y;
        let top = self.middle() - total / 2.0;
        let sub_top = top + name.size().y + 1.0;
        self.painter
            .galley(Pos2::new(name_left, sub_top), sub, weak);
        self.painter.galley(Pos2::new(name_left, top), name, ink);
    }

    /// The extended-hours price under the values, led by its session's icon. Returns where the icon
    /// went.
    pub(super) fn extended(&self, line: &ExtendedLine) -> Option<Rect> {
        let top = self.middle() + EXTENDED_LINE_OFFSET;
        let mut mark = None;
        for &(column, right) in &self.layout.edges {
            // Right to left, so each column's figures end where its others do.
            let mut x = right;
            let mut height = 0.0;
            for (text, ink) in line.under(column).into_iter().rev().flatten() {
                let colour = self.colour(ink);
                let galley = kit::digits(
                    self.ui,
                    text,
                    size::SUBHEADLINE,
                    kit::REGULAR,
                    colour,
                    f32::INFINITY,
                );
                x -= galley.size().x;
                height = galley.size().y;
                self.painter.galley(Pos2::new(x, top), galley, colour);
                x -= EXTENDED_PART_GAP;
            }
            if column == WatchlistColumn::Last {
                let centre = Pos2::new(x - EXTENDED_ICON / 2.0, top + height / 2.0);
                let rect = Rect::from_center_size(centre, Vec2::splat(EXTENDED_ICON));
                icons::paint(
                    &self.painter,
                    rect,
                    Icon::of_session(line.session),
                    theme::extended_session(line.session).gamma_multiply(self.alpha),
                );
                mark = Some(rect);
            }
        }
        mark
    }
}

/// The coin artwork, or a monogram while it resolves (or when there is none).
pub(in crate::ui::watchlist) fn paint_logo(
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
