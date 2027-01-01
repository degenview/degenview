//! The plus button on the crosshair's level line, at the price axis, and what it stands for. It
//! follows the pointer on the price plot and the script panes, as on TradingView, and opens the menu
//! of what can be done at that value. It is live-chart only: a snapshot never draws it.

use super::context::ContextRequest;
use super::crosshair::{Area, paint_value_tag};
use super::frame::FrameLayout;
use super::*;
use crate::model::app_theme::AppColor;
use crate::model::chart::context::{PaneLevel, Target};

/// The level the button stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct PlusSpot {
    /// The script pane whose value this is; `None` for a price on the price plot.
    pub pane: Option<PaneLevel>,
    pub value: f64,
    /// The time under the pointer, which a line drawn at this level is anchored to.
    pub time_ms: i64,
}

/// The button as it was last painted.
#[derive(Clone, Debug, PartialEq)]
pub struct PlusButton {
    pub rect: Rect,
    pub spot: PlusSpot,
}

/// The button as the card keeps it between frames.
#[derive(Default)]
pub(super) struct PlusState {
    /// The button as last painted.
    pub(super) shown: Option<PlusButton>,
    /// The level of the button whose menu is up.
    pub(super) held: Option<PlusSpot>,
    press: PressClaim,
}

impl ChartCard {
    /// Whether the pointer is the button's, where it stood at the last frame.
    pub(super) fn plus_has_pointer(&mut self, ctx: &egui::Context) -> bool {
        let area = self.plus.shown.as_ref().map(|plus| plus.rect);
        self.plus.press.holds(ctx, area.as_slice())
    }

    /// The menu a click on the button asks for.
    pub(super) fn plus_request(&self, response: &egui::Response) -> Option<ContextRequest> {
        let plus = self.plus.shown.as_ref()?;
        if !(response.clicked() || response.secondary_clicked()) {
            return None;
        }
        let at = response.interact_pointer_pos()?;
        plus.rect.contains(at).then(|| ContextRequest {
            at: plus.rect.right_bottom(),
            time_ms: Some(plus.spot.time_ms),
            price: Some(plus.spot.value),
            target: Target::PriceAdd {
                pane: plus.spot.pane.clone(),
            },
            button: Some(plus.clone()),
        })
    }

    /// The level the button shows now, for a keyboard shortcut that acts at it.
    pub fn plus_spot(&self) -> Option<&PlusSpot> {
        self.plus.shown.as_ref().map(|plus| &plus.spot)
    }

    /// The level of the button whose menu is up, which stays marked while the pointer is in it.
    pub fn set_plus_held(&mut self, held: Option<PlusSpot>) {
        self.plus.held = held;
    }

    /// Paints the button for this frame: on the crosshair's level while the pointer is on this
    /// chart, else on the level of its open menu. `offered` is false while the pointer belongs to
    /// something else (a tool in hand, a pick, a replay start).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_plus_button(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        data: &frame::FrameData,
        layout: &FrameLayout,
        view: &View,
        crosshair: Option<&CrosshairInfo>,
        chart_id: u64,
        offered: bool,
        style: &CanvasStyle,
    ) {
        self.plus.shown = None;
        if !offered {
            return;
        }
        let plot = layout.plot;
        let live = crosshair
            .filter(|crosshair| !crosshair.frozen && crosshair.owner_id == chart_id)
            .and_then(|crosshair| {
                let level = crosshair.level?;
                let (area, y, label) = self.level_on_screen(
                    level,
                    plot,
                    &layout.pane_rects,
                    &layout.pane_specs,
                    &layout.pane_outputs,
                    view.visible,
                    data.candles,
                    view.slot_width,
                    &view.scale,
                    layout.main_visible,
                )?;
                let x = plot.left() + plot.width() * crosshair.x_fraction as f32;
                let format = self.price_format();
                let clocks = self.clocks(data.chart_type, (data.symbol, data.source));
                let time_ms = view
                    .projection(plot, data.bars, data.candles, format, clocks, ui.ctx())
                    .bar_time(x);
                let (value, pane) = match (level, area) {
                    (HoverLevel::Price(price), _) => (price, None),
                    (HoverLevel::Pane { id, value }, Area::Pane(_)) => (
                        value,
                        Some(PaneLevel {
                            instance: id,
                            label: label.clone(),
                        }),
                    ),
                    (HoverLevel::Pane { .. }, Area::Plot) => return None,
                };
                Some((
                    y,
                    PlusSpot {
                        pane,
                        value,
                        time_ms,
                    },
                ))
            });
        let (y, spot) = match live {
            Some(found) => found,
            // The pointer left for the menu: the level it asked about stays marked.
            None => {
                let Some(spot) = self.plus.held.clone() else {
                    return;
                };
                let level = match &spot.pane {
                    Some(pane) => HoverLevel::Pane {
                        id: pane.instance,
                        value: spot.value,
                    },
                    None => HoverLevel::Price(spot.value),
                };
                let Some((_, y, label)) = self.level_on_screen(
                    level,
                    plot,
                    &layout.pane_rects,
                    &layout.pane_specs,
                    &layout.pane_outputs,
                    view.visible,
                    data.candles,
                    view.slot_width,
                    &view.scale,
                    layout.main_visible,
                ) else {
                    return;
                };
                canvas::horizontal(painter, (plot.left(), plot.right()), y, style.crosshair);
                paint_value_tag(
                    painter,
                    (plot.right(), layout.rect.right()),
                    y,
                    &label,
                    style,
                );
                (y, spot)
            }
        };
        let side = style.tag_half_height() * 2.0;
        let rect = Rect::from_center_size(
            Pos2::new(plot.right() - side / 2.0 - 1.0, y),
            Vec2::splat(side),
        );
        let hovered = ui.rect_contains_pointer(rect);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let fill = theme::color(AppColor::ChartCrosshairTag);
        painter.rect_filled(rect, 3.0, fill);
        let centre = rect.center();
        let radius = side * 0.34;
        let ink = Stroke::new(if hovered { 1.6 } else { 1.1 }, Color32::WHITE);
        painter.circle_stroke(centre, radius, ink);
        let arm = radius * 0.55;
        for delta in [Vec2::new(arm, 0.0), Vec2::new(0.0, arm)] {
            painter.line_segment([centre - delta, centre + delta], ink);
        }
        self.plus.shown = Some(PlusButton { rect, spot });
    }
}
