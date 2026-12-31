//! The ball the floating card shrinks to: Doji's mark in a small disc that is dragged anywhere in
//! the app and opens the card again with a click. It shows that Doji is working, and that a
//! question of its tools is waiting.

use super::{State, placement};
use crate::host::doji::DojiHost;
use crate::i18n::tr;
use crate::mcp::confirm::PendingView;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use eframe::egui::{self, Context, CursorIcon, Id, Order, Rect, Sense, Stroke, pos2, vec2};

pub(super) fn show(
    ctx: &Context,
    host: &mut DojiHost,
    state: &mut State,
    area: Rect,
    pending: &[PendingView],
) {
    let saved = placement::ball_rect(area, &host.window());
    let rect = state
        .live
        .map_or(saved, |live| placement::moved(area, live, vec2(0.0, 0.0)));
    let waiting = pending.iter().any(|question| question.in_app);
    let running = host.is_running();
    if running {
        kit::loading::next_frame(ctx);
    }
    egui::Area::new(Id::unique("doji-ball"))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .interactable(true)
        .constrain(false)
        .show(ctx, |ui| {
            let (slot, response) = ui.allocate_exact_size(
                vec2(placement::BALL, placement::BALL),
                Sense::click_and_drag(),
            );
            let response = response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr!("Open Doji"));
            if response.dragged() {
                let current = state.live.unwrap_or(slot);
                state.live = Some(placement::moved(area, current, response.drag_delta()));
            }
            if response.drag_stopped()
                && let Some(live) = state.live.take()
            {
                let (x, y) = placement::ball_shares(area, live);
                host.set_ball(x, y);
            }
            if response.clicked() {
                host.set_minimized(false);
                state.focus_box = true;
                state.scroll_to_end = true;
            }
            let painter = ui.painter();
            let centre = slot.center();
            let radius = placement::BALL / 2.0;
            let fill = if response.hovered() {
                theme::chrome()
            } else {
                theme::background()
            };
            // A soft shadow: the ball floats over the charts like the other floating surfaces.
            painter.circle_filled(
                centre + vec2(0.0, 1.5),
                radius,
                theme::with_alpha(egui::Color32::BLACK, 0.25),
            );
            painter.circle(centre, radius, fill, Stroke::new(1.0, theme::border()));
            if running {
                // An arc that goes round while Doji works.
                let time = ui.input(|input| input.time) as f32;
                let start = time * 4.0;
                let points: Vec<_> = (0..=24)
                    .map(|step| {
                        let angle = start + step as f32 / 24.0 * 1.6;
                        pos2(
                            centre.x + (radius - 2.5) * angle.cos(),
                            centre.y + (radius - 2.5) * angle.sin(),
                        )
                    })
                    .collect();
                painter.add(egui::Shape::line(
                    points,
                    Stroke::new(2.0, theme::text_secondary()),
                ));
            }
            let side = 24.0;
            let icon = Rect::from_center_size(centre, vec2(side, side));
            icons::paint(painter, icon, Icon::Doji, theme::text_primary());
            if waiting {
                painter.circle_filled(
                    centre + vec2(radius - 7.0, -(radius - 7.0)),
                    5.0,
                    kit::ORANGE,
                );
            }
        });
}
