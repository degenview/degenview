//! Corporate event markers along the bottom of the price plot: where each lies this frame, and its
//! drawing. They are painted with the frame, so a picture of the chart has them too, and never
//! reach the price scale.

use super::ChartCard;
use super::frame::FrameData;
use super::view::View;
use crate::clock::now_ms;
use crate::model::Tool;
use crate::model::chart::events::{self, EventKind, Marker, MarkerKey};
use crate::ui::fundamentals::event_popover;
use crate::ui::fundamentals::financials::Place;
use crate::ui::kit::popover;
use crate::ui::{accessibility, kit, theme};
use degenview_fundamentals::{CompanyFilings, CorporateActions, Day, Filing, ResultsRelease};
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::session;
use eframe::egui::{self, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2};
use std::borrow::Cow;
use std::sync::Arc;

/// A marker's diameter.
const SIZE: f32 = 17.0;
/// Between stacked markers, and below the lowest.
const GAP: f32 = 3.0;
const LETTER_SIZE: f32 = 10.0;

/// The dashes of the line under a pointed marker.
const DASH: f32 = 4.0;

/// What the pointer did with the markers this frame.
#[derive(Debug, Default)]
pub(super) struct PointerOutcome {
    /// The marker pinned open from now on.
    pub pinned: Option<MarkerKey>,
    /// Where the markers are: next frame's presses there are theirs.
    pub hits: Vec<Rect>,
    /// The place in the Financials window a popover's button asked for.
    pub financials: Option<Place>,
}

/// One marker as drawn this frame.
pub(super) struct Placed {
    pub marker: Marker,
    pub rect: Rect,
}

impl ChartCard {
    /// Hands the card its security's corporate actions and company filings, or none for a market
    /// without any. The workspace sets them each frame.
    pub fn set_corporate_events(
        &mut self,
        actions: Option<Arc<CorporateActions>>,
        company: Option<Arc<CompanyFilings>>,
    ) {
        self.actions = actions;
        let same = match (&self.company, &company) {
            (Some(held), Some(given)) => Arc::ptr_eq(held, given),
            (held, given) => held.is_none() && given.is_none(),
        };
        if !same {
            self.results = company
                .as_deref()
                .map_or_else(Vec::new, CompanyFilings::results);
            self.company = company;
        }
    }

    /// The place a popover asked the Financials window for since this was last read.
    pub fn take_financials_request(&mut self) -> Option<Place> {
        self.financials_requested.take()
    }

    /// Whether a press on a marker is the marker's. Not while anything else uses the press: an
    /// armed drawing tool, the Eraser or Demonstration cursor, Zoom In, Select portion or a pick
    /// of bars.
    pub(super) fn markers_take_pointer(
        &self,
        tool: Tool,
        main_visible: bool,
        picking: bool,
    ) -> bool {
        tool == Tool::Cursor
            && self.cursor.caps().edits_drawings
            && !picking
            // A script asking for a point takes every press on the plot.
            && self.setup.pick.is_none()
            && !self.pointer_is_held(main_visible, picking)
    }

    /// Whether the pointer is a marker's: from a press made on one until its release has been
    /// seen, and with no button down while it rests on one. Where a drag ends never counts, or
    /// what is dragged onto a marker would be dropped. To be asked once a frame.
    pub(super) fn marker_has_pointer(&mut self, ctx: &egui::Context) -> bool {
        let (pressed, down, released, at) = ctx.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.any_pressed(),
                pointer.any_down(),
                pointer.any_released(),
                pointer.press_origin().or_else(|| pointer.interact_pos()),
            )
        });
        let on_one = at.is_some_and(|at| self.event_hits.iter().any(|hit| hit.contains(at)));
        if pressed {
            self.marker_press = Some(on_one);
        }
        match self.marker_press {
            Some(own) if down || released => own,
            _ => {
                self.marker_press = None;
                !down && on_one
            }
        }
    }

    /// What the popovers read from.
    pub(super) fn known_events<'a>(
        &'a self,
        symbol: &'a str,
        releases: &'a [ResultsRelease],
    ) -> event_popover::Known<'a> {
        event_popover::Known {
            symbol,
            actions: self.actions.as_deref(),
            company: self.company.as_deref(),
            results: releases,
        }
    }

    /// The results releases as the chart knows them: a replay has only the filings that were
    /// public by then, so a release may stand on its announcement with its report still to come.
    /// What markers number their events by, so popovers must read the same list.
    pub(super) fn releases(&self, data: &FrameData) -> Cow<'_, [ResultsRelease]> {
        let Some(known) = self.replay_clock(data) else {
            return Cow::Borrowed(&self.results);
        };
        let public =
            |filing: &Option<Filing>| filing.clone().filter(|filing| filing.accepted_ms <= known);
        self.results
            .iter()
            .filter_map(|release| {
                let announcement = public(&release.announcement);
                let report = public(&release.report);
                (announcement.is_some() || report.is_some()).then_some(ResultsRelease {
                    announcement,
                    report,
                })
            })
            .collect()
    }

    /// The calendar of the bars the chart draws, in the candles' own clock: what places anything
    /// dated on a bar, a release or a fill. `None` for a market whose bars are not clocked.
    pub(super) fn calendar(&self, data: &FrameData) -> Option<Calendar> {
        let timeframe = self.timeframe?;
        let grid = data.source.bar_clock()?;
        Some(Calendar { grid, timeframe })
    }

    /// The markers of the events in view, at the foot of `plot`.
    pub(super) fn event_markers(&self, data: &FrameData, view: &View, plot: Rect) -> Vec<Placed> {
        // The candles' own clock, whatever is drawn from them.
        let Some(calendar) = self.calendar(data) else {
            return Vec::new();
        };
        // A type that closes its bars by price movement has bars of its own and no slot for a
        // date. Every other type, Heikin Ashi included, has one bar per candle.
        let by_price = data
            .constructed
            .filter(|built| !built.series.chart_type.is_time_based());
        // A replay has not reached what lies past its newest bar.
        let future = self.series_cutoff.is_none() && by_price.is_none();
        let positioned = events::events(
            self.actions.as_deref(),
            &self.releases(data),
            self.appearance.canvas.events,
        )
        .into_iter()
        .filter_map(|event| {
            let source = events::bar_of_event(&event, data.candles, calendar, future)?;
            let bar = match by_price {
                Some(built) => events::constructed_bar_of(source, &built.series.bars)?,
                None => source,
            };
            let x =
                plot.left() + view.slot_width * (bar as f32 - view.start as f32 + 0.5 + view.lead);
            (plot.left()..=plot.right())
                .contains(&x)
                .then_some((x, event))
        })
        .collect();
        events::arrange(positioned, SIZE)
            .into_iter()
            .map(|marker| {
                let y = plot.bottom() - GAP - SIZE / 2.0 - marker.row as f32 * (SIZE + GAP);
                Placed {
                    rect: Rect::from_center_size(pos2(marker.x, y), Vec2::splat(SIZE)),
                    marker,
                }
            })
            .collect()
    }

    /// The moment a replay has reached: when the newest bar it shows stopped trading, so that a
    /// release after that session's close is not yet known. `None` when live.
    fn replay_clock(&self, data: &FrameData) -> Option<i64> {
        self.series_cutoff
            .and_then(|_| data.candles.last())
            .map(|candle| session::traded_until(candle.close_time))
    }

    /// The New York date the chart stands at, a replay's own: events after it are still to come.
    /// Not the newest candle's date, which is days behind on a weekly or longer chart.
    pub(super) fn today(&self, data: &FrameData) -> Day {
        events::new_york(self.replay_clock(data).unwrap_or_else(now_ms)).0
    }

    pub(super) fn paint_event_markers(
        painter: &egui::Painter,
        markers: &[Placed],
        background: egui::Color32,
    ) {
        for placed in markers {
            paint_marker(
                painter,
                placed.marker.kind,
                placed.rect.center(),
                background,
            );
        }
    }
}

/// How much of the plot's bottom the markers take.
pub(super) fn strip_height(markers: &[Placed]) -> f32 {
    markers
        .iter()
        .map(|placed| placed.marker.row + 1)
        .max()
        .map_or(0.0, |rows| rows as f32 * (SIZE + GAP) + GAP)
}

pub(super) fn colour(kind: EventKind) -> egui::Color32 {
    match kind {
        EventKind::Earnings => theme::event_earnings(),
        EventKind::Dividend => theme::event_dividend(),
        EventKind::Split => theme::event_split(),
    }
}

/// The letter a marker carries: TradingView's, in every language.
pub(super) fn letter(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Earnings => "E",
        EventKind::Dividend => "D",
        EventKind::Split => "S",
    }
}

fn paint_marker(painter: &egui::Painter, kind: EventKind, centre: Pos2, background: egui::Color32) {
    let colour = colour(kind);
    let radius = SIZE / 2.0 - 0.75;
    let stroke = Stroke::new(1.5, colour);
    let tint = theme::with_alpha(colour, 0.22);
    // Opaque under the tint, so candles do not show through the letter. Results are square, as
    // TradingView draws a release with no surprise; actions are round.
    if kind == EventKind::Earnings {
        let square = Rect::from_center_size(centre, Vec2::splat(radius * 2.0));
        painter.rect_filled(square, 3.0, background);
        painter.rect(square, 3.0, tint, stroke, StrokeKind::Middle);
    } else {
        painter.circle_filled(centre, radius, background);
        painter.circle(centre, radius, tint, stroke);
    }
    let text = kit::galley_on(
        painter,
        letter(kind),
        LETTER_SIZE,
        kit::SEMIBOLD,
        colour,
        f32::INFINITY,
    );
    painter.galley(centre - text.size() / 2.0, text, colour);
}

/// The live chart's side of the markers: pointing at one shows its popover and a line down its
/// date, and a click pins the popover until Escape, a click elsewhere or on it again. Registered
/// after the plot, so a press on a marker is the marker's.
#[allow(clippy::too_many_arguments)]
pub(super) fn pointer(
    ui: &mut egui::Ui,
    chart_id: u64,
    plot: Rect,
    markers: &[Placed],
    known: &event_popover::Known,
    today: Day,
    pinned: Option<MarkerKey>,
    enabled: bool,
) -> PointerOutcome {
    let mut outcome = PointerOutcome::default();
    if !enabled {
        return outcome;
    }
    let mut hovered = None;
    for placed in markers {
        let Some(key) = placed.marker.key() else {
            continue;
        };
        let response = ui.interact(
            placed.rect,
            Id::new(("chart-event", chart_id, key.0, key.1.epoch_days())),
            Sense::click(),
        );
        let response = accessibility::label(response, name(placed.marker.kind));
        outcome.hits.push(placed.rect);
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            hovered = Some(placed);
        }
        if response.clicked() {
            outcome.pinned = (pinned != Some(key)).then_some(key);
        } else if pinned == Some(key) {
            outcome.pinned = Some(key);
        }
    }
    let open = outcome.pinned.and_then(|key| {
        markers
            .iter()
            .find(|placed| placed.marker.key() == Some(key))
    });
    // A pinned popover stays while the pointer passes over other markers.
    let Some(shown) = open.or(hovered) else {
        return outcome;
    };
    ui.painter_at(plot).extend(Shape::dashed_line(
        &[
            pos2(shown.rect.center().x, plot.top()),
            pos2(shown.rect.center().x, shown.rect.top()),
        ],
        Stroke::new(1.0, colour(shown.marker.kind)),
        DASH,
        DASH,
    ));
    let id = Id::new(("chart-event-popover", chart_id));
    // Clear of the marker, which the popover's point would otherwise cover.
    let anchor = shown.rect.expand(2.0);
    let pinned = open.is_some();
    let mut more = None;
    let body = |ui: &mut egui::Ui| {
        more = event_popover::body(ui, known, &shown.marker.events, today, pinned);
    };
    if open.is_none() {
        popover::preview(
            ui.ctx(),
            id,
            anchor,
            event_popover::WIDTH,
            event_popover::PADDING,
            body,
        );
    } else if popover::show(
        ui.ctx(),
        id,
        anchor,
        event_popover::WIDTH,
        event_popover::PADDING,
        true,
        body,
    ) {
        outcome.pinned = None;
    }
    if more.is_some() {
        outcome.financials = more;
        // The window takes over; the popover has done its job.
        outcome.pinned = None;
    }
    outcome
}

fn name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Earnings => crate::i18n::tr!("Earnings"),
        EventKind::Dividend => crate::i18n::tr!("Dividend"),
        EventKind::Split => crate::i18n::tr!("Split"),
    }
}
