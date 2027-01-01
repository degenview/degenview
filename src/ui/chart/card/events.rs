//! Event markers along the bottom of the price plot (a share's corporate events, or the releases
//! of a market's economies): where each lies this frame, and its drawing. They are painted with the frame, so a picture of the chart has them too, and never
//! reach the price scale.

use super::ChartCard;
use super::frame::FrameData;
use super::view::View;
use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::Tool;
use crate::model::chart::events::{self, EventKind, EventMarkers, Marker, MarkerKey};
use crate::service::image::icon;
use crate::ui::calendar::release_popover;
use crate::ui::fundamentals::event_popover;
use crate::ui::fundamentals::financials::Place;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::popover;
use crate::ui::news::popover as news_popover;
use crate::ui::{accessibility, kit, theme};
use degenview_calendar::concern::{self, Offer};
use degenview_calendar::{EconomicEvent, Importance};
use degenview_fundamentals::{CompanyFilings, CorporateActions, Day, Filing, ResultsRelease};
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_market_core::market::emblem::{Emblem, Mark};
use degenview_market_core::news::Article;
use eframe::egui::{self, Id, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2};
use std::borrow::Cow;
use std::sync::Arc;

/// A marker's diameter.
const SIZE: f32 = 17.0;
/// Between stacked markers, and below the lowest.
const GAP: f32 = 3.0;
const LETTER_SIZE: f32 = 10.0;

/// The dashes of the line under a pointed marker.
const DASH: f32 = 4.0;

/// What a chart knows of its market's events, handed in by the workspace each frame, and the state
/// of their markers.
#[derive(Default)]
pub(super) struct EventState {
    /// The dividends and splits of the stock shown.
    pub(super) actions: Option<Arc<CorporateActions>>,
    /// The stock's company and filings, and the results releases worked out from them once.
    company: Option<Arc<CompanyFilings>>,
    results: Vec<ResultsRelease>,
    /// The economic releases of every economy, and the economies this market's chart marks.
    releases: Option<Arc<Vec<EconomicEvent>>>,
    countries: Vec<&'static str>,
    /// The newest story about the market, where this chart marks it.
    story: Option<Article>,
    /// The marker a click pinned open. View state, not saved.
    pub(super) pin: Option<MarkerKey>,
    /// Where the markers were at the last frame: a press there is a marker's, not the chart's.
    pub(super) hits: Vec<Rect>,
    press: super::PressClaim,
    /// What the popovers asked for, until the workspace takes it.
    pub(super) requests: EventRequests,
}

/// What a marker's popover or menu asked the workspace for.
#[derive(Debug, Default)]
pub(super) struct EventRequests {
    /// The place in the Financials window a popover's button asked for.
    pub financials: Option<Place>,
    /// A marker's menu asked for the Events page of the settings.
    pub settings: bool,
    /// A popover asked for the calendar at this day.
    pub calendar: Option<i64>,
    /// The news marker's popover asked for the news panel.
    pub news: Option<NewsRequest>,
}

impl EventRequests {
    /// Adds what `newer` asks for; the newer of two requests of a kind stands.
    pub(super) fn add(&mut self, newer: Self) {
        self.financials = newer.financials.or(self.financials.take());
        self.settings |= newer.settings;
        self.calendar = newer.calendar.or(self.calendar);
        self.news = newer.news.or(self.news.take());
    }
}

/// What the pointer did with the markers this frame.
#[derive(Debug, Default)]
pub(super) struct PointerOutcome {
    /// The marker pinned open from now on.
    pub pinned: Option<MarkerKey>,
    /// Where the markers are: next frame's presses there are theirs.
    pub hits: Vec<Rect>,
    /// What a popover or a menu asked the workspace for.
    pub requests: EventRequests,
    /// What a marker's menu left marked.
    pub shown: Option<EventMarkers>,
}

/// What a news marker asks the tab for.
#[derive(Clone, Debug, PartialEq)]
pub enum NewsRequest {
    /// This story, read in the panel.
    Open(Box<Article>),
    /// The panel's list.
    SeeAll,
}

/// One marker as drawn this frame.
pub(super) struct Placed {
    pub marker: Marker,
    pub rect: Rect,
    pub face: Face,
    /// The ring's colour, and the line's under the pointer.
    pub colour: egui::Color32,
}

/// What a marker shows inside its ring.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Face {
    /// A company event's letter.
    Letter,
    /// The one release it stands for, by its economy's flag.
    Flag(&'static str),
    /// How many releases it stands for.
    Count(usize),
    /// The newest story's bolt.
    Bolt,
}

impl ChartCard {
    /// Hands the card its security's corporate actions and company filings, or none for a market
    /// without any. The workspace sets them each frame.
    pub fn set_corporate_events(
        &mut self,
        actions: Option<Arc<CorporateActions>>,
        company: Option<Arc<CompanyFilings>>,
    ) {
        self.events.actions = actions;
        let same = match (&self.events.company, &company) {
            (Some(held), Some(given)) => Arc::ptr_eq(held, given),
            (held, given) => held.is_none() && given.is_none(),
        };
        if !same {
            self.events.results = company
                .as_deref()
                .map_or_else(Vec::new, CompanyFilings::results);
            self.events.company = company;
        }
    }

    /// Hands the card every economy's releases, and the economies its market follows: none for
    /// a chart that marks no releases. The workspace sets them each frame.
    pub fn set_releases(
        &mut self,
        releases: Option<Arc<Vec<EconomicEvent>>>,
        countries: Vec<&'static str>,
    ) {
        self.events.releases = releases;
        self.events.countries = countries;
    }

    /// Hands the card the newest story about its market, if a chart marks one. The workspace
    /// sets it each frame.
    pub fn set_latest_news(&mut self, story: Option<&Article>) {
        // Set each frame: a story is copied only when it is another one.
        if self.events.story.as_ref() != story {
            self.events.story = story.cloned();
        }
    }

    /// What the news marker asked for, once.
    pub fn take_news_request(&mut self) -> Option<NewsRequest> {
        self.events.requests.news.take()
    }

    pub(super) fn latest_news(&self) -> Option<&Article> {
        self.events.story.as_ref()
    }

    /// Whether a marker's menu asked for the Events page since this was last read.
    pub fn take_events_settings_request(&mut self) -> bool {
        std::mem::take(&mut self.events.requests.settings)
    }

    /// The day a popover asked to see the calendar at, once.
    pub fn take_calendar_request(&mut self) -> Option<i64> {
        self.events.requests.calendar.take()
    }

    /// The releases held, for the popover of a marker.
    pub(super) fn known_releases(&self) -> &[EconomicEvent] {
        self.events.releases.as_deref().map_or(&[], Vec::as_slice)
    }

    /// The moment the chart stands at: now, or where a replay has come to.
    pub(super) fn now(&self, data: &FrameData) -> i64 {
        self.replay_clock(data).unwrap_or_else(now_ms)
    }

    /// The place a popover asked the Financials window for since this was last read.
    pub fn take_financials_request(&mut self) -> Option<Place> {
        self.events.requests.financials.take()
    }

    /// Whether a press on a marker is the marker's. Not while anything else uses the press: an
    /// armed drawing tool, a shape being placed, the Eraser or Demonstration cursor, Zoom In, Select portion or a pick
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
            // The next point of a drawing or a measurement can be set on a marker.
            && !self.layer.is_placing()
            // A script asking for a point takes every press on the plot.
            && self.setup.pick.is_none()
            && !self.pointer_is_held(main_visible, picking)
    }

    /// Whether the pointer is a marker's, by where they were at the last frame.
    pub(super) fn marker_has_pointer(&mut self, ctx: &egui::Context) -> bool {
        self.events.press.holds(ctx, &self.events.hits)
    }

    /// What the popovers read from.
    pub(super) fn known_events<'a>(
        &'a self,
        symbol: &'a str,
        releases: &'a [ResultsRelease],
    ) -> event_popover::Known<'a> {
        event_popover::Known {
            symbol,
            actions: self.events.actions.as_deref(),
            company: self.events.company.as_deref(),
            results: releases,
        }
    }

    /// The results releases as the chart knows them: a replay has only the filings that were
    /// public by then, so a release may stand on its announcement with its report still to come.
    /// What markers number their events by, so popovers must read the same list.
    pub(super) fn releases(&self, data: &FrameData) -> Cow<'_, [ResultsRelease]> {
        let Some(known) = self.replay_clock(data) else {
            return Cow::Borrowed(&self.events.results);
        };
        let public =
            |filing: &Option<Filing>| filing.clone().filter(|filing| filing.accepted_ms <= known);
        self.events
            .results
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

    /// The markers of the events in view, at the foot of `plot`.
    pub(super) fn event_markers(&self, data: &FrameData, view: &View, plot: Rect) -> Vec<Placed> {
        let Some(timeframe) = self.timeframe else {
            return Vec::new();
        };
        let company = self.event_calendar(data);
        // A release is an instant, marked on any market. One with no clock of its own for bars
        // still to come shuts at weekends, as the forex week does.
        let release = company.unwrap_or(Calendar {
            grid: Grid::Forex,
            timeframe,
        });
        // A type that closes its bars by price movement has bars of its own and no slot for a
        // date. Every other type, Heikin Ashi included, has one bar per candle.
        let by_price = data
            .constructed
            .filter(|built| !built.series.chart_type.is_time_based());
        // Slots past the newest bar, which bars made by price movement do not have.
        let ahead = by_price.is_none();
        let releases = events::releases(
            self.known_releases(),
            &self.events.countries,
            self.appearance
                .canvas
                .events
                .resolved(concern::offered(data.source, data.symbol)),
            self.now(data),
        );
        let positioned = events::events(
            self.events.actions.as_deref(),
            &self.releases(data),
            self.appearance.canvas.events,
        )
        .into_iter()
        .chain(releases)
        // A replay stands before the story was written.
        .chain(
            self.events
                .story
                .as_ref()
                .filter(|_| self.appearance.canvas.events.latest_news && !self.replay.cuts())
                .map(|story| events::news(story.published_ms)),
        )
        .filter_map(|event| {
            // A replay has not reached what lies past its newest bar, but a release was on the
            // calendar before it came: TradingView marks it too.
            let future = ahead && (event.kind == EventKind::Economic || !self.replay.cuts());
            let calendar = if matches!(event.kind, EventKind::Economic | EventKind::News) {
                release
            } else {
                company?
            };
            let source = events::bar_of_event(&event, data.candles, calendar, future)?;
            let bar = match by_price {
                Some(built) => events::constructed_bar_of(source, &built.series.bars)?,
                None => source,
            };
            let x = view.slots(plot).centre(bar as f64);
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
                    face: self.face(&marker),
                    colour: self.marker_colour(&marker),
                    marker,
                }
            })
            .collect()
    }

    /// A marker of releases is as important as the most important one it holds.
    fn marker_colour(&self, marker: &Marker) -> egui::Color32 {
        let medium =
            marker.kind == EventKind::Economic && self.marker_importance(marker) < Importance::High;
        if medium {
            theme::event_release_medium()
        } else {
            colour(marker.kind)
        }
    }

    /// The highest rating among the releases a marker stands for.
    pub(super) fn marker_importance(&self, marker: &Marker) -> Importance {
        marker
            .events
            .iter()
            .filter_map(|event| self.known_releases().get(event.index))
            .map(|release| release.importance)
            .max()
            .unwrap_or_default()
    }

    fn face(&self, marker: &Marker) -> Face {
        if marker.kind == EventKind::News {
            return Face::Bolt;
        }
        if marker.kind != EventKind::Economic {
            return Face::Letter;
        }
        let [only] = marker.events.as_slice() else {
            return Face::Count(marker.events.len());
        };
        let release = self.known_releases().get(only.index);
        release
            .and_then(|release| {
                self.events
                    .countries
                    .iter()
                    .find(|country| **country == release.country)
            })
            .map_or(Face::Count(1), |country| Face::Flag(country))
    }

    /// The moment a replay has reached: when the newest bar it shows stopped trading, so that a
    /// release after that is not yet known. `None` when live.
    fn replay_clock(&self, data: &FrameData) -> Option<i64> {
        let candle = self.replay.cutoff.and_then(|_| data.candles.last())?;
        let grid = self.grid(data.symbol, data.source);
        Some(match self.timeframe {
            Some(timeframe) => Calendar { grid, timeframe }.traded_until(candle),
            None => candle.close_time,
        })
    }

    /// The calendar of the candles' own clock, whatever is drawn from them.
    fn event_calendar(&self, data: &FrameData) -> Option<Calendar> {
        data.source.bar_clock(data.symbol)?;
        Some(Calendar {
            grid: self.grid(data.symbol, data.source),
            timeframe: self.timeframe?,
        })
    }

    /// The New York date the chart stands at, a replay's own: events after it are still to come.
    /// Not the newest candle's date, which is days behind on a weekly or longer chart.
    pub(super) fn today(&self, data: &FrameData) -> Day {
        events::new_york(self.now(data)).0
    }

    pub(super) fn paint_event_markers(
        &self,
        painter: &egui::Painter,
        markers: &[Placed],
        background: egui::Color32,
    ) {
        for placed in markers {
            let open = self.events.pin.is_some() && placed.marker.key() == self.events.pin;
            paint_marker(painter, placed, background, open);
        }
    }

    /// The line down the plot at each marked release, under the bars.
    pub(super) fn paint_release_breaks(
        &self,
        painter: &egui::Painter,
        markers: &[Placed],
        plot: Rect,
    ) {
        let line = self.appearance.canvas.events.economic_breaks.sanitized();
        if !line.visible {
            return;
        }
        let color = line
            .color
            .map_or_else(theme::event_break, crate::ui::chart::series::color);
        let stroke = Stroke::new(f32::from(line.width), color);
        for placed in markers
            .iter()
            .filter(|placed| placed.marker.kind == EventKind::Economic)
        {
            let x = placed.rect.center().x;
            crate::ui::chart::series::stroke_line(
                painter,
                &[pos2(x, plot.top()), pos2(x, plot.bottom())],
                stroke,
                line.dash,
            );
        }
    }
}

pub(super) fn colour(kind: EventKind) -> egui::Color32 {
    match kind {
        EventKind::News => theme::event_news(),
        EventKind::Earnings => theme::event_earnings(),
        EventKind::Dividend => theme::event_dividend(),
        EventKind::Split => theme::event_split(),
        EventKind::Economic => theme::event_release(),
    }
}

/// The letter a marker carries: TradingView's, in every language.
pub(super) fn letter(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Earnings => "E",
        EventKind::Dividend => "D",
        EventKind::Split => "S",
        // A release wears a flag or a count, and news a bolt, never a letter.
        EventKind::Economic | EventKind::News => "",
    }
}

fn paint_marker(painter: &egui::Painter, placed: &Placed, background: egui::Color32, open: bool) {
    let kind = placed.marker.kind;
    let centre = placed.rect.center();
    let colour = placed.colour;
    let radius = SIZE / 2.0 - 0.75;
    let stroke = Stroke::new(1.5, colour);
    let tint = theme::with_alpha(colour, 0.22);
    // Opaque under the tint, so candles do not show through the letter. Results are square, as
    // TradingView draws a release with no surprise; the others are round.
    if kind == EventKind::Earnings {
        let square = Rect::from_center_size(centre, Vec2::splat(radius * 2.0));
        painter.rect_filled(square, 3.0, background);
        painter.rect(square, 3.0, tint, stroke, StrokeKind::Middle);
    } else {
        painter.circle_filled(centre, radius, background);
        painter.circle(centre, radius, tint, stroke);
    }
    let written = |text: &str, ink: egui::Color32| {
        let text = kit::galley_on(
            painter,
            text,
            LETTER_SIZE,
            kit::SEMIBOLD,
            ink,
            f32::INFINITY,
        );
        painter.galley(centre - text.size() / 2.0, text, ink);
    };
    match placed.face {
        Face::Letter => written(letter(kind), colour),
        Face::Bolt => {
            if open {
                painter.circle_filled(centre, radius, colour);
            }
            let ink = if open { egui::Color32::WHITE } else { colour };
            let inside = Rect::from_center_size(centre, Vec2::splat(LETTER_SIZE + 1.0));
            icons::paint(painter, inside, Icon::Bolt, ink);
        }
        // The pinned marker is filled, as TradingView fills the one whose popover is open.
        Face::Count(count) => {
            if open {
                painter.circle_filled(centre, radius, colour);
            }
            let ink = if open { egui::Color32::WHITE } else { colour };
            written(&count.to_string(), ink);
        }
        Face::Flag(country) => {
            let flag = |mark: Mark, size: Vec2| {
                let image = egui::Image::new(icon::flag_url(mark)?)
                    .fit_to_exact_size(size)
                    .show_loading_spinner(false);
                match image.load_for_size(painter.ctx(), size) {
                    Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture.id),
                    _ => None,
                }
            };
            let ring = if open { 2.5 } else { 1.5 };
            let emblem = Emblem {
                front: Mark::Country(country),
                back: None,
            };
            let inside = Rect::from_center_size(centre, Vec2::splat((radius - ring) * 2.0));
            kit::emblem::paint(painter, inside, emblem, background, 1.0, &flag);
            painter.circle_stroke(centre, radius - ring / 2.0 + 0.5, Stroke::new(ring, colour));
        }
    }
}

/// The live chart's side of the markers: pointing at one shows its popover and a line down its
/// date, and a click pins the popover until Escape, a click elsewhere or on it again. Registered
/// after the plot, so a press on a marker is the marker's, except under `controls` (the navigation
/// group and the like), which float over the markers and keep the press.
#[allow(clippy::too_many_arguments)]
pub(super) fn pointer(
    ui: &mut egui::Ui,
    chart_id: u64,
    plot: Rect,
    controls: &[Rect],
    markers: &[Placed],
    known: &event_popover::Known,
    releases: &release_popover::Known,
    story: Option<&Article>,
    today: Day,
    pinned: Option<MarkerKey>,
    shown: EventMarkers,
    offer: Option<Offer>,
    enabled: bool,
) -> PointerOutcome {
    let mut outcome = PointerOutcome::default();
    if !enabled {
        return outcome;
    }
    let mut hovered = None;
    let under_controls = ui
        .input(|input| {
            input
                .pointer
                .press_origin()
                .or_else(|| input.pointer.interact_pos())
        })
        .is_some_and(|at| controls.iter().any(|control| control.contains(at)));
    for placed in markers {
        let Some(key) = placed.marker.key() else {
            continue;
        };
        if under_controls {
            // The controls stand over the markers: a press there is theirs, so no marker takes it.
            if pinned == Some(key) {
                outcome.pinned = Some(key);
            }
            continue;
        }
        let response = ui.interact(
            placed.rect,
            Id::unique(("chart-event", chart_id, key.0, key.1.epoch_days(), key.2)),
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
        marker_menu(
            ui,
            &response,
            placed.marker.kind,
            shown,
            offer,
            &mut outcome,
        );
    }
    let open = outcome.pinned.and_then(|key| {
        markers
            .iter()
            .find(|placed| placed.marker.key() == Some(key))
    });
    // A pinned popover stays while the pointer passes over other markers.
    let Some(marker) = open.or(hovered) else {
        return outcome;
    };
    ui.painter_at(plot).extend(Shape::dashed_line(
        &[
            pos2(marker.rect.center().x, plot.top()),
            pos2(marker.rect.center().x, marker.rect.top()),
        ],
        Stroke::new(1.0, marker.colour),
        DASH,
        DASH,
    ));
    let id = Id::unique(("chart-event-popover", chart_id));
    // Clear of the marker, which the popover's point would otherwise cover.
    let anchor = marker.rect.expand(2.0);
    // The story's popover, too, is opened by a click only.
    if marker.marker.kind == EventKind::News {
        let mut action = None;
        if let (Some(_), Some(story)) = (open, story)
            && popover::show(
                ui.ctx(),
                id,
                anchor,
                news_popover::WIDTH,
                news_popover::PADDING,
                true,
                |ui| action = news_popover::body(ui, story, releases.now_ms),
            )
        {
            outcome.pinned = None;
        }
        if let (Some(action), Some(story)) = (action, story) {
            outcome.requests.news = Some(match action {
                news_popover::Action::Open => NewsRequest::Open(Box::new(story.clone())),
                news_popover::Action::SeeAll => NewsRequest::SeeAll,
            });
            // The panel takes over; the popover has done its job.
            outcome.pinned = None;
        }
        return outcome;
    }
    // A release's popover is opened by a click only, as TradingView's is.
    if marker.marker.kind == EventKind::Economic {
        if open.is_some() {
            let mut action = None;
            if popover::show(
                ui.ctx(),
                id,
                anchor,
                release_popover::WIDTH,
                release_popover::PADDING,
                true,
                |ui| action = release_popover::body(ui, *releases, &marker.marker.events),
            ) {
                outcome.pinned = None;
            }
            if let Some(release_popover::Action::SeeAll(day)) = action {
                outcome.requests.calendar = Some(day);
                // The panel takes over; the popover has done its job.
                outcome.pinned = None;
            }
        }
        return outcome;
    }
    let pinned = open.is_some();
    let mut more = None;
    let body = |ui: &mut egui::Ui| {
        more = event_popover::body(ui, known, &marker.marker.events, today, pinned);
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
        outcome.requests.financials = more;
        // The window takes over; the popover has done its job.
        outcome.pinned = None;
    }
    outcome
}

/// The right-click menu of a marker: TradingView's. A release's opens the settings or hides the
/// releases; a company event's ticks what is marked.
fn marker_menu(
    ui: &egui::Ui,
    response: &egui::Response,
    kind: EventKind,
    shown: EventMarkers,
    offer: Option<Offer>,
    outcome: &mut PointerOutcome,
) {
    if matches!(kind, EventKind::Economic | EventKind::News) {
        let settings = tr!("Settings…");
        let hide = if kind == EventKind::News {
            tr!("Hide news on chart")
        } else {
            tr!("Hide events on chart")
        };
        kit::fitted_context_menu(ui, response, &[(settings, None), (hide, None)], |ui| {
            if kit::menu_item(ui, Icon::Gear, settings, true, false) {
                outcome.requests.settings = true;
                outcome.pinned = None;
                ui.close();
            }
            if kit::menu_item(ui, Icon::EyeSlash, hide, true, false) {
                let mut hidden = shown;
                if kind == EventKind::News {
                    hidden.latest_news = false;
                } else if let Some(offer) = offer {
                    *hidden.economic_switch(offer) = false;
                }
                outcome.shown = Some(hidden);
                outcome.pinned = None;
                ui.close();
            }
        });
        return;
    }
    let rows = [
        (
            tr!("Show dividends"),
            shown.dividends,
            EventMarkers {
                dividends: !shown.dividends,
                ..shown
            },
        ),
        (
            tr!("Show splits"),
            shown.splits,
            EventMarkers {
                splits: !shown.splits,
                ..shown
            },
        ),
        (
            tr!("Show earnings"),
            shown.earnings,
            EventMarkers {
                earnings: !shown.earnings,
                ..shown
            },
        ),
    ];
    let measured: Vec<(&str, Option<&str>)> =
        rows.iter().map(|(label, ..)| (*label, None)).collect();
    kit::fitted_context_menu(ui, response, &measured, |ui| {
        for (label, checked, toggled) in rows {
            let row = kit::MenuRow {
                checked,
                ..kit::MenuRow::new(label)
            };
            if kit::menu_row(ui, row).clicked() {
                outcome.shown = Some(toggled);
                ui.close();
            }
        }
    });
}

fn name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::News => tr!("Latest news"),
        EventKind::Earnings => tr!("Earnings"),
        EventKind::Dividend => tr!("Dividend"),
        EventKind::Split => tr!("Split"),
        EventKind::Economic => tr!("Economic events"),
    }
}
