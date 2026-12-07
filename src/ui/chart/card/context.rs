//! Turns a right-click on a chart into the snapshot its menu works from.
//!
//! The click is classified with the same [`navigation::Regions`] that decide which gesture a
//! press starts, and its time and price are read through the chart's own projection and price
//! scale, so the menu agrees with the labels, the crosshair and the drawings. Nothing is
//! recomputed later: the request is a plain value the workspace keeps while the menu is open.

use super::navigation::{Region, Regions};
use super::{ChartCard, PriceScale};
use crate::model::chart::context::Target;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::{Anchor, BrokerMark, BrokerMarks, MagnetMode, StatementMark, Tool};
use crate::ui::alert::lines;
use crate::ui::drawing::layer::DrawingFrame;
use crate::ui::drawing::layer::Projection;
use degenview_broker_core::{SoldOption, Trade};
use eframe::egui::{self, Pos2, Rect};
use std::sync::Arc;

/// A right-click that is the chart menu's to answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextRequest {
    /// Where the pointer was, for placing the menu.
    pub at: Pos2,
    pub time_ms: Option<i64>,
    pub price: Option<f64>,
    pub target: Target,
}

/// What a classified click is, before time and price are read: which pane, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Spot {
    Plot,
    PriceAxis,
    TimeAxis,
    Pane(usize),
}

/// Where `at` is, with the script pane it is in; `None` in the corner and outside the chart.
pub(super) fn spot(at: Pos2, regions: &Regions, panes: &[Rect]) -> Option<Spot> {
    match regions.of(at) {
        Region::Plot => Some(Spot::Plot),
        Region::PriceAxis => Some(Spot::PriceAxis),
        Region::TimeAxis => Some(Spot::TimeAxis),
        Region::Pane => panes
            .iter()
            .position(|pane| pane.contains(at))
            .map(Spot::Pane),
        Region::Elsewhere => None,
    }
}

/// The request for a click at `at` on `spot`, read through the chart's projection and scale.
/// A price off the chart's scale (not finite) is dropped, never invented.
pub(super) fn request(
    at: Pos2,
    spot: Spot,
    projection: &Projection,
    scale: &PriceScale,
    pane_ids: &[u64],
) -> ContextRequest {
    let finite = |price: f64| price.is_finite().then_some(price);
    let (time_ms, price, target) = match spot {
        Spot::Plot => {
            let Anchor { time_ms, price } = projection.bar_anchor(at, MagnetMode::Off).0;
            (Some(time_ms), finite(price), Target::Background)
        }
        Spot::PriceAxis => (None, finite(scale.price(at.y)), Target::PriceAxis),
        Spot::TimeAxis => (Some(projection.bar_time(at.x)), None, Target::TimeAxis),
        Spot::Pane(index) => match pane_ids.get(index) {
            Some(&instance) => (None, None, Target::Pane { instance }),
            None => (None, None, Target::Background),
        },
    };
    ContextRequest {
        at,
        time_ms,
        price,
        target,
    }
}

impl ChartCard {
    /// The request for this frame's right-click, if the chart's menu is to answer it. This is the
    /// one place that decides what a right-click on the chart does, so exactly one thing answers
    /// it. A drawing answers its own clicks; a paper marker or an alert tag is reported by its pill
    /// (drawn last frame); an axis opens its menu whatever is armed. On the plot or a script pane
    /// with a drawing tool or Zoom In in hand the click puts it down (finishing an open shape,
    /// letting go of a half-placed one) and nothing opens: the menu is the next click's.
    pub(super) fn context_request(
        &mut self,
        response: &egui::Response,
        regions: &Regions,
        panes: &[Rect],
        projection: &Projection,
        scale: &PriceScale,
        drawing: &mut DrawingFrame,
    ) -> Option<ContextRequest> {
        // Every candidate is taken, so one that is not chosen cannot open on a later frame.
        let marker = self.paper.menu.take();
        let alert = self.alert_menu.take();
        let indicator = self.indicator_menu.take();
        // The layer reports a plot click it did not use (no drawing, no draft to finish).
        let background = drawing.background_click.take();
        if let Some(marker) = marker {
            return Some(ContextRequest {
                at: marker.at,
                time_ms: None,
                price: None,
                target: marker.target,
            });
        }
        if let Some((key, at)) = indicator {
            return Some(ContextRequest {
                at,
                time_ms: None,
                price: None,
                target: key.map_or(Target::StatusLine, |key| Target::Indicator { key }),
            });
        }
        if let Some(menu) = alert {
            return Some(ContextRequest {
                at: menu.at,
                time_ms: None,
                price: None,
                target: Target::Alert { id: menu.id },
            });
        }
        if let Some(at) = background {
            return Some(request(at, Spot::Plot, projection, scale, &self.pane_ids));
        }
        if !drawing.is_menu_click(response) {
            return None;
        }
        let at = response.interact_pointer_pos()?;
        let spot = spot(at, regions, panes)?;
        let on_chart = matches!(spot, Spot::Plot | Spot::Pane(_));
        if on_chart && (drawing.tool != Tool::Cursor || self.is_zoom_armed()) {
            self.layer.release(drawing, projection);
            drawing.put_down = true;
            return None;
        }
        match spot {
            // A plot click is the layer's to classify.
            Spot::Plot => None,
            other => Some(request(at, other, projection, scale, &self.pane_ids)),
        }
    }
}

impl ChartCard {
    /// The ids of the alerts drawn as lines on this chart, for tests.
    #[cfg(test)]
    pub fn alert_line_ids(&self) -> Vec<u64> {
        self.alert_lines.iter().map(|line| line.id).collect()
    }

    /// Whether every alert line this chart draws can be dragged, for tests.
    #[cfg(test)]
    pub fn alert_lines_editable(&self) -> bool {
        !self.alert_lines.is_empty() && self.alert_lines.iter().all(|line| line.editable)
    }

    /// A tag dropped on `price`, as the pointer would report it, for tests.
    #[cfg(test)]
    pub fn queue_alert_move(&mut self, id: u64, price: f64) {
        self.alert_moves.push(lines::AlertMove { id, price });
    }

    /// Sets the market the alert tags are dragged on: the last price, which decides the side a
    /// moved alert then watches, and the tick a drop lands on.
    pub fn set_alert_market(&mut self, last: Option<f64>, tick: f64) {
        self.alert_market = lines::Market {
            last,
            tick,
            ..lines::Market::default()
        };
    }

    /// Shows or hides the price-scale menu in the corner of the chart.
    pub fn set_scale_menu(&mut self, shown: bool) {
        self.scale_menu = shown;
    }

    /// The mode picked from the corner menu since the last call.
    pub fn take_scale_request(&mut self) -> Option<PriceScaleMode> {
        self.scale_request.take()
    }

    /// The alert tags dropped on a new level since the last call.
    pub fn take_alert_moves(&mut self) -> Vec<lines::AlertMove> {
        std::mem::take(&mut self.alert_moves)
    }

    /// The alerts deleted from their pill since the last call.
    pub fn take_alert_deletes(&mut self) -> Vec<crate::model::alert::AlertId> {
        std::mem::take(&mut self.alert_deletes)
    }

    /// Opens or shuts the pill of alert `id`, for tests.
    #[cfg(test)]
    pub fn set_alert_open(&mut self, id: crate::model::alert::AlertId, open: bool) {
        if open {
            self.alert_open.insert(id);
        } else {
            self.alert_open.remove(&id);
        }
    }

    /// Sets the price alerts this chart draws as lines.
    pub fn set_alert_lines(&mut self, lines: Vec<crate::model::alert::line::AlertLine>) {
        if self.alert_lines != lines {
            self.alert_lines = lines;
        }
    }

    /// Sets the IBKR cost basis this chart draws a line at. `None` leaves the chart as it was
    /// before a statement was read, and for a market the account holds nothing in.
    ///
    /// The statement now hands over the same level as a [`StatementMark::Level`]; this field is
    /// kept beside it until every kind of mark carries its own paint.
    pub fn set_cost_basis(&mut self, price: Option<f64>) {
        if self.cost_basis != price {
            self.cost_basis = price;
        }
    }

    /// Sets the neutral marks the statement puts on this chart. The workspace hands over the same
    /// set each frame for as long as the statement it came from stands, so the frames in between
    /// cost a slice compare.
    pub fn set_statement_marks(&mut self, marks: Arc<[StatementMark]>) {
        if self.statement_marks.as_ref() != marks.as_ref() {
            self.statement_marks = marks;
        }
    }

    /// Sets the statement's fills of this chart's market, which the chart draws arrows from. An
    /// empty slice leaves the chart as it was before a statement was read, and for a market the
    /// account never traded.
    ///
    /// The workspace hands over the same allocation each frame for as long as the statement it
    /// came from stands, so the frames in between cost a pointer compare.
    pub fn set_ibkr_trades(&mut self, trades: Arc<[Trade]>) {
        if !Arc::ptr_eq(&self.ibkr_trades, &trades) {
            self.ibkr_trades = trades;
        }
    }

    /// The fills drawn on this chart, for tests.
    #[cfg(test)]
    pub fn ibkr_trades(&self) -> &[Trade] {
        &self.ibkr_trades
    }

    /// Sets the options the account sold of this chart's market, which the chart draws bands for.
    /// An empty slice leaves the chart as it was before a statement was read, and for a market the
    /// account has sold nothing of.
    ///
    /// The workspace hands over the same allocation each frame for as long as the statement it
    /// came from stands, so the frames in between cost a pointer compare.
    pub fn set_sold_options(&mut self, options: Arc<[SoldOption]>) {
        if !Arc::ptr_eq(&self.sold_options, &options) {
            self.sold_options = options;
        }
    }

    /// The options sold that this chart draws, for tests.
    #[cfg(test)]
    pub fn sold_options(&self) -> &[SoldOption] {
        &self.sold_options
    }

    /// The cost basis drawn on this chart, for tests.
    #[cfg(test)]
    pub fn cost_basis(&self) -> Option<f64> {
        self.cost_basis
    }

    /// The neutral marks the statement put on this chart, for tests.
    #[cfg(test)]
    pub fn statement_marks(&self) -> &[StatementMark] {
        &self.statement_marks
    }

    /// Which of the statement's marks this chart draws.
    pub fn broker_marks(&self) -> BrokerMarks {
        self.broker_marks
    }

    /// Puts back the marks a saved layout kept hidden.
    pub fn set_broker_marks(&mut self, marks: BrokerMarks) {
        if self.broker_marks != marks {
            self.broker_marks = marks;
        }
    }

    /// Shows or hides one of the statement's marks.
    pub fn toggle_broker_mark(&mut self, mark: BrokerMark) {
        self.broker_marks.toggle(mark);
    }

    /// The statement's marks this chart has data for, in the Object tree's order. A chart with
    /// nothing of a kind lists no row for it; hidden marks are still listed while their data stands.
    pub fn present_broker_marks(&self) -> Vec<BrokerMark> {
        let mut marks = Vec::new();
        if self.cost_basis.is_some()
            || self
                .statement_marks
                .iter()
                .any(|mark| matches!(mark, StatementMark::Level { .. }))
        {
            marks.push(BrokerMark::CostBasis);
        }
        if !self.ibkr_trades.is_empty() {
            marks.push(BrokerMark::Trades);
        }
        if !self.sold_options.is_empty() {
            marks.push(BrokerMark::SoldOptions);
        }
        marks
    }

    /// The statement's marks to paint, hidden kinds left out, without copying them. A level from
    /// the old field is painted as a level until the workspace fills
    /// [`Self::set_statement_marks`] for every case.
    pub(super) fn visible_statement_marks(&self) -> impl Iterator<Item = StatementMark> + '_ {
        self.statement_marks
            .iter()
            .copied()
            .chain(
                self.cost_basis
                    .filter(|_| self.statement_marks.is_empty())
                    .map(|price| StatementMark::Level { price }),
            )
            .filter(|mark| self.mark_shown(mark))
    }

    /// Whether this chart draws `mark`'s kind. A level is the cost-basis switch's until points and
    /// bands are marks too.
    fn mark_shown(&self, mark: &StatementMark) -> bool {
        match mark {
            StatementMark::Level { .. } => self.broker_marks.shown(BrokerMark::CostBasis),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    fn regions() -> Regions {
        let main = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 320.0));
        Regions {
            plot: Rect::from_min_size(pos2(0.0, 0.0), vec2(440.0, 300.0)),
            main,
            chart: Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 420.0)),
        }
    }

    fn panes() -> Vec<Rect> {
        vec![
            Rect::from_min_size(pos2(0.0, 320.0), vec2(500.0, 50.0)),
            Rect::from_min_size(pos2(0.0, 370.0), vec2(500.0, 50.0)),
        ]
    }

    #[test]
    fn a_click_is_classified_by_where_it_lands() {
        let (regions, panes) = (regions(), panes());
        assert_eq!(spot(pos2(100.0, 100.0), &regions, &panes), Some(Spot::Plot));
        assert_eq!(
            spot(pos2(470.0, 100.0), &regions, &panes),
            Some(Spot::PriceAxis)
        );
        assert_eq!(
            spot(pos2(100.0, 310.0), &regions, &panes),
            Some(Spot::TimeAxis)
        );
        assert_eq!(
            spot(pos2(100.0, 335.0), &regions, &panes),
            Some(Spot::Pane(0))
        );
        assert_eq!(
            spot(pos2(100.0, 400.0), &regions, &panes),
            Some(Spot::Pane(1))
        );
    }

    #[test]
    fn the_corner_and_the_outside_have_no_menu() {
        let (regions, panes) = (regions(), panes());
        assert_eq!(spot(pos2(470.0, 310.0), &regions, &panes), None);
        assert_eq!(spot(pos2(900.0, 100.0), &regions, &panes), None);
    }
}
