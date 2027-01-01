//! Turns a right-click on a chart into the snapshot its menu works from.
//!
//! The click is classified with the same [`navigation::Regions`] that decide which gesture a
//! press starts, and its time and price are read through the chart's own projection and price
//! scale, so the menu agrees with the labels, the crosshair and the drawings. Nothing is
//! recomputed later: the request is a plain value the workspace keeps while the menu is open.

use super::navigation::{Region, Regions};
use super::plus_button::PlusButton;
use super::{ChartCard, PriceScale};
use crate::model::chart::context::Target;
use crate::model::chart::price_scale::ScalePick;
use crate::model::timezone::ChartTimezone;
use crate::model::{Anchor, MagnetMode, Tool};
use crate::ui::alert::lines;
use crate::ui::drawing::layer::DrawingFrame;
use crate::ui::drawing::layer::Projection;
use degenview_market_core::market::session::SessionMode;
use eframe::egui::{self, Pos2, Rect};

/// A right-click that is the chart menu's to answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextRequest {
    /// Where the pointer was, for placing the menu.
    pub at: Pos2,
    pub time_ms: Option<i64>,
    pub price: Option<f64>,
    pub target: Target,
    /// The plus button that asked, when it was one.
    pub button: Option<PlusButton>,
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
        Region::Pane | Region::PaneAxis => panes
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
        button: None,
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
        (projection, released_on): (&Projection, &Projection),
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
                button: None,
            });
        }
        if let Some((key, at)) = indicator {
            return Some(ContextRequest {
                at,
                time_ms: None,
                price: None,
                target: key.map_or(Target::StatusLine, |key| Target::Indicator { key }),
                button: None,
            });
        }
        if let Some(menu) = alert {
            return Some(ContextRequest {
                at: menu.at,
                time_ms: None,
                price: None,
                target: Target::Alert { id: menu.id },
                button: None,
            });
        }
        if let Some(plus) = self.plus_request(response) {
            return Some(plus);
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
            self.layer.release(drawing, released_on);
            drawing.put_down = true;
            return None;
        }
        if answered_by_layer(spot, drawing.pane_drawing_menu) {
            return None;
        }
        Some(request(at, spot, projection, scale, &self.pane_ids))
    }
}

/// Whether the drawing layer answers a right-click on `spot` with a menu of its own: on the plot
/// always (it classifies the click: a drawing, or the chart's background), on a script pane only
/// when the click landed on one of the pane's drawings, else the pane's indicator menu opens.
fn answered_by_layer(spot: Spot, on_pane_drawing: bool) -> bool {
    match spot {
        Spot::Plot => true,
        Spot::Pane(_) => on_pane_drawing,
        Spot::PriceAxis | Spot::TimeAxis => false,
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
    /// moved alert then watches, the tick a drop lands on, and whether a level may be zero or
    /// less.
    pub fn set_alert_market(&mut self, last: Option<f64>, tick: f64, signed: bool) {
        self.alert_market = lines::Market {
            last,
            tick,
            signed,
            ..lines::Market::default()
        };
    }

    /// Shows or hides the price-scale menu in the corner of the chart.
    pub fn set_scale_menu(&mut self, shown: bool) {
        self.scale_menu = shown;
    }

    /// What was picked from the corner menu since the last call.
    pub fn take_scale_request(&mut self) -> Option<ScalePick> {
        self.scale_request.take()
    }

    /// The session picked from the corner menu since the last call.
    pub fn take_session_request(&mut self) -> Option<SessionMode> {
        self.session_request.take()
    }

    /// The chart time zone picked from the bottom-row clock since the last call.
    pub fn take_timezone_request(&mut self) -> Option<ChartTimezone> {
        self.timezone_request.take()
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
    fn a_right_click_on_a_pane_drawing_is_the_drawings_and_elsewhere_in_the_pane_the_indicators() {
        assert!(answered_by_layer(Spot::Plot, false));
        assert!(answered_by_layer(Spot::Pane(1), true));
        assert!(!answered_by_layer(Spot::Pane(1), false));
        assert!(!answered_by_layer(Spot::PriceAxis, true));
        assert!(!answered_by_layer(Spot::TimeAxis, true));
    }

    #[test]
    fn the_corner_and_the_outside_have_no_menu() {
        let (regions, panes) = (regions(), panes());
        assert_eq!(spot(pos2(470.0, 310.0), &regions, &panes), None);
        assert_eq!(spot(pos2(900.0, 100.0), &regions, &panes), None);
    }
}
