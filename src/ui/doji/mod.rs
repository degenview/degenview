//! Doji's window: a card that floats over the app, which the user drags by its header and resizes by
//! its edges. A view over [`DojiHost`]: it draws the chat and the box, and the host acts on what is
//! pressed. Drawn once per frame, by the focused OS window only, so a second window never shows a
//! second copy (the chat is app-wide and follows the user from tab to tab).
//!
//! A question Doji's tools raise ("Allow Doji to delete a chart?") is asked here, as a card under the
//! chat, while the window is open; with it closed the modal of `ui::mcp::confirmation` asks instead.

mod body;
mod composer;
pub mod placement;
mod transcript;

use crate::host::doji::DojiHost;
use crate::mcp::confirm::PendingView;
use crate::ui::icons::{self, Icon};
use crate::ui::mcp::confirmation::Answer;
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Context, CursorIcon, Id, Order, Rect, Sense, Stroke, Ui, UiBuilder, vec2,
};
use placement::Handle;

/// The header's height: the strip the window is dragged by.
const HEADER: f32 = 40.0;
/// The width of the strip along an edge that resizes it, and the square at a corner.
const EDGE: f32 = 6.0;
const CORNER: f32 = 14.0;
const RADIUS: f32 = 12.0;

/// What the window's own state is: what is not saved with the chat or the placement.
#[derive(Default)]
pub struct State {
    /// The window while it is being dragged or resized, before the new place is saved.
    live: Option<Rect>,
    /// The window was closed on the previous frame, so the box takes the keyboard when it opens.
    was_open: bool,
    /// The box takes the keyboard on the next frame.
    focus_box: bool,
    /// The chat scrolls to its end on the next frame.
    scroll_to_end: bool,
}

/// What the window asks of the app.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The user's answer to the question shown in the window.
    pub answer: Option<Answer>,
    /// Open Settings on the AI page.
    pub open_settings: bool,
}

/// Draws the window in `area` if it is open. `pending` is every open question of the tools.
pub fn show(
    ctx: &Context,
    host: &mut DojiHost,
    state: &mut State,
    area: Rect,
    pending: &[PendingView],
) -> Output {
    let mut output = Output::default();
    let open = host.is_open();
    if open && !state.was_open {
        state.focus_box = true;
        state.scroll_to_end = true;
    }
    state.was_open = open;
    if !open {
        state.live = None;
        return output;
    }
    host.poll();
    let saved = placement::rect(area, &host.window());
    let rect = state.live.map_or(saved, |live| {
        // A screen that shrank under a drag keeps the window inside it.
        placement::moved(area, live, vec2(0.0, 0.0))
    });
    if host.is_running() {
        ctx.request_repaint();
    }

    egui::Area::new(Id::unique("doji-window"))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .interactable(true)
        .constrain(false)
        .show(ctx, |ui| {
            let frame = kit::menu_frame()
                .inner_margin(egui::Margin::ZERO)
                .corner_radius(RADIUS)
                .fill(theme::background())
                .stroke(Stroke::new(1.0, theme::border()));
            let outer = frame
                .show(ui, |ui| {
                    ui.set_min_size(rect.size());
                    ui.set_max_size(rect.size());
                    let inner = ui.min_rect();
                    window_body(ui, inner, host, state, area, pending, &mut output);
                })
                .response
                .rect;
            // Last, so a strip along an edge wins the press over what is drawn under it.
            handles(ui, outer, host, state, area);
        });
    output
}

/// The header, the chat and the box.
fn window_body(
    ui: &mut Ui,
    full: Rect,
    host: &mut DojiHost,
    state: &mut State,
    area: Rect,
    pending: &[PendingView],
    output: &mut Output,
) {
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
    let drag = ui.interact(header, Id::unique("doji-drag"), Sense::click_and_drag());
    let cursor = if drag.dragged() {
        CursorIcon::Grabbing
    } else {
        CursorIcon::Grab
    };
    let drag = drag.on_hover_cursor(cursor);
    if drag.dragged() {
        let current = state
            .live
            .unwrap_or_else(|| placement::rect(area, &host.window()));
        state.live = Some(placement::moved(area, current, drag.drag_delta()));
    }
    if drag.drag_stopped() {
        finish_gesture(ui.ctx(), host, state, area);
    }
    body::header(
        &mut ui.new_child(UiBuilder::new().max_rect(header)),
        host,
        state,
    );
    ui.painter().hline(
        full.x_range(),
        header.bottom(),
        Stroke::new(1.0, kit::hairline()),
    );

    let box_height = composer::height();
    let content = Rect::from_min_max(
        header.left_bottom(),
        egui::pos2(
            full.right(),
            (full.bottom() - box_height).max(header.bottom()),
        ),
    );
    let footer = Rect::from_min_max(content.left_bottom(), full.right_bottom());

    let mut chat = ui.new_child(UiBuilder::new().max_rect(content.shrink2(vec2(12.0, 0.0))));
    chat.set_clip_rect(content.intersect(ui.clip_rect()));
    if host.history_open() {
        body::history(&mut chat, host, state);
    } else {
        transcript::show(&mut chat, host, state, pending, output);
    }
    let mut footer_ui = ui.new_child(UiBuilder::new().max_rect(footer.shrink2(vec2(12.0, 8.0))));
    composer::show(&mut footer_ui, host, state, output);
}

/// The eight strips along the edges and corners that resize the window.
fn handles(ui: &mut Ui, outer: Rect, host: &mut DojiHost, state: &mut State, area: Rect) {
    let strips = [
        (
            Handle::Left,
            Rect::from_min_max(
                outer.left_top() + vec2(0.0, CORNER),
                outer.left_bottom() + vec2(EDGE, -CORNER),
            ),
            CursorIcon::ResizeHorizontal,
        ),
        (
            Handle::Right,
            Rect::from_min_max(
                outer.right_top() + vec2(-EDGE, CORNER),
                outer.right_bottom() + vec2(0.0, -CORNER),
            ),
            CursorIcon::ResizeHorizontal,
        ),
        (
            Handle::Top,
            Rect::from_min_max(
                outer.left_top() + vec2(CORNER, 0.0),
                outer.right_top() + vec2(-CORNER, EDGE),
            ),
            CursorIcon::ResizeVertical,
        ),
        (
            Handle::Bottom,
            Rect::from_min_max(
                outer.left_bottom() + vec2(CORNER, -EDGE),
                outer.right_bottom() + vec2(-CORNER, 0.0),
            ),
            CursorIcon::ResizeVertical,
        ),
        (
            Handle::TopLeft,
            Rect::from_min_size(outer.left_top(), vec2(CORNER, CORNER)),
            CursorIcon::ResizeNwSe,
        ),
        (
            Handle::TopRight,
            Rect::from_min_size(outer.right_top() - vec2(CORNER, 0.0), vec2(CORNER, CORNER)),
            CursorIcon::ResizeNeSw,
        ),
        (
            Handle::BottomLeft,
            Rect::from_min_size(
                outer.left_bottom() - vec2(0.0, CORNER),
                vec2(CORNER, CORNER),
            ),
            CursorIcon::ResizeNeSw,
        ),
        (
            Handle::BottomRight,
            Rect::from_min_size(outer.max - vec2(CORNER, CORNER), vec2(CORNER, CORNER)),
            CursorIcon::ResizeNwSe,
        ),
    ];
    for (handle, strip, cursor) in strips {
        let response = ui
            .interact(
                strip,
                Id::unique(("doji-resize", handle as u8)),
                Sense::drag(),
            )
            .on_hover_cursor(cursor);
        if response.dragged() {
            let current = state.live.unwrap_or(outer);
            state.live = Some(placement::resized(
                area,
                current,
                handle,
                response.drag_delta(),
            ));
        }
        if response.drag_stopped() {
            finish_gesture(ui.ctx(), host, state, area);
        }
    }
}

/// A drag or resize ended: the place it ended at is saved.
fn finish_gesture(ctx: &Context, host: &mut DojiHost, state: &mut State, area: Rect) {
    if let Some(live) = state.live.take() {
        host.set_placement(placement::prefs_of(area, live, host.is_open()));
    }
    ctx.request_repaint();
}

/// A bare icon button of the header.
fn header_button(ui: &mut Ui, icon: Icon, tip: &str) -> bool {
    icons::button(ui, icon, 24.0, theme::text_secondary(), tip).clicked()
}

#[cfg(test)]
mod tests;
