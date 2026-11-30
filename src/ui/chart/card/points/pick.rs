//! "Click the chart" mode for a script's point: the points clicked so far, the prompt, and the
//! click. A drag still pans and the wheel still zooms; only a click answers.

use super::super::crosshair::paint_value_tag;
use super::super::scripts;
use super::super::*;
use super::markers::Surface;
use super::{PickView, SetupEvent};
use crate::i18n::tr;
use crate::model::MagnetMode;
use crate::ui::pine::setup::prompt;
use eframe::egui::pos2;

/// How far under a pane's top its title ends.
const TITLE: f32 = 20.0;

/// A script being added has drawn no scale in a pane of its own, so a click there sets nothing:
/// the empty pane says where the click goes. Nothing to say for a script with no pane yet.
fn paint_pane_hint(painter: &egui::Painter, layout: &frame::FrameLayout, pick: &PickView) {
    let Some(index) = layout
        .pane_outputs
        .iter()
        .position(|(id, _)| *id == pick.script)
    else {
        return;
    };
    let (Some(pane), Some(spec)) = (layout.pane_rects.get(index), layout.pane_specs.get(index))
    else {
        return;
    };
    if spec.collapsed {
        return;
    }
    // The prompt stands over the bottom of the last pane.
    let under_prompt = if pick.prompt.is_some() && index + 1 == layout.pane_rects.len() {
        prompt::HEIGHT_TAKEN
    } else {
        0.0
    };
    let area = Rect::from_min_max(
        pos2(pane.left(), pane.top() + TITLE),
        pos2(layout.plot.right(), pane.bottom() - under_prompt),
    );
    let color = layout.style.text_color;
    let galley = painter.layout(
        tr!("Click the price chart above").to_owned(),
        FontId::proportional(12.0),
        color,
        (area.width() - 16.0).max(0.0),
    );
    if galley.size().y <= area.height() {
        painter.galley(area.center() - galley.size() / 2.0, galley, color);
    }
}

impl ChartCard {
    /// Whether a click on the plot answers the point being asked: a pick of bars, Select portion,
    /// Zoom In and a drawing tool taken up meanwhile have the pointer first.
    pub(in crate::ui::chart::card) fn picking_point(
        &self,
        tool: crate::model::Tool,
        pointer_taken: bool,
    ) -> bool {
        self.setup.pick.is_some() && tool == crate::model::Tool::Cursor && !pointer_taken
    }

    /// Where the asked point is read: the scale of the script's own pane, or of the price chart.
    /// `None` while that is not on screen (hidden or folded): nothing else may stand in for it,
    /// since a level read on another scale is another number.
    fn pick_surface(&self, layout: &frame::FrameLayout, view: &View) -> Option<Surface> {
        let pick = self.setup.pick.as_ref()?;
        match pick.pane {
            Some(id) => {
                let index = layout
                    .pane_outputs
                    .iter()
                    .position(|(pane, _)| *pane == id)?;
                let rect = *layout.pane_rects.get(index)?;
                let output = layout.pane_outputs[index].1;
                // A time needs no scale; a price is never read off a placeholder one.
                let priceless = pick.axes.price().is_some()
                    && !crate::ui::pine::geometry::pane_has_scale(output, view.visible);
                if !scripts::shows_values(rect) || priceless {
                    return None;
                }
                let plot = scripts::pane_plot(layout.plot, rect);
                let scale = scripts::pane_scale(layout.pane_outputs[index].1, view.visible, plot);
                Some(Surface { rect: plot, scale })
            }
            None => layout.main_visible.then(|| Surface {
                rect: self.below_header(layout.plot),
                scale: view.scale.clone(),
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui::chart::card) fn handle_point_pick(
        &mut self,
        ui: &mut egui::Ui,
        response: &Response,
        painter: &egui::Painter,
        layout: &frame::FrameLayout,
        view: &View,
        projection: &Projection,
        magnet: MagnetMode,
        chart_id: u64,
    ) {
        let Some(pick) = self.setup.pick.clone() else {
            return;
        };
        // The prompt stands at the bottom of the whole chart, under the last script pane.
        let bottom = layout
            .pane_rects
            .last()
            .map_or(layout.plot.bottom(), |pane| pane.bottom());
        let chart = Rect::from_min_max(layout.plot.min, pos2(layout.plot.right(), bottom));
        if let Some(text) = &pick.prompt
            && prompt::show(ui, chart_id, chart, text)
        {
            self.setup_events.push(SetupEvent::PromptClosed);
        }
        if pick.pane.is_none() {
            paint_pane_hint(painter, layout, &pick);
        }
        let Some(surface) = self.pick_surface(layout, view) else {
            return;
        };
        for point in &pick.picked {
            // A point is drawn where it was read: a price from the price chart stays there.
            self.paint_point(painter, &surface, projection, layout, *point);
        }
        // A finger leaves the screen with its tap: the click has a place, though nothing hovers.
        let over = if response.clicked() {
            response.interact_pointer_pos()
        } else {
            response.hover_pos()
        };
        let Some(at) = over.filter(|position| surface.rect.contains(*position)) else {
            return;
        };
        if pick.pane.is_some() && pick.axes.price().is_some() {
            canvas::horizontal(
                painter,
                (surface.rect.left(), surface.rect.right()),
                at.y,
                layout.style.crosshair,
            );
            let label = surface
                .scale
                .tag_label(self.appearance.price_format(), surface.scale.price(at.y));
            let axis = (layout.plot.right(), layout.rect.right());
            paint_value_tag(painter, axis, at.y, &label, &layout.style);
        }
        if !response.clicked() || self.setup.press_spent {
            return;
        }
        // The magnet reads the price chart's bars, so it only pulls a click on the price chart.
        let magnet = match pick.pane {
            None => magnet.inverted(ui.input(|input| input.modifiers.command)),
            Some(_) => MagnetMode::Off,
        };
        let (anchor, snapped) = projection.bar_anchor(at, magnet);
        let price = if snapped {
            anchor.price
        } else {
            self.appearance
                .price_format()
                .picked(surface.scale.price(at.y))
        };
        if price.is_finite() {
            self.setup_events.push(SetupEvent::Picked {
                time_ms: anchor.time_ms,
                price,
            });
        }
    }
}
