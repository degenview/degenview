//! Doji's window, in three places (`Dock`): a card that floats over the app, which the user drags by
//! its header and resizes by its edges and can shrink to a ball; a sidebar at the right edge of the
//! app's window; and a window of its own. The first is drawn here by `show`, the other two by
//! `show_sidebar` and `show_window`, which the app places in its panel and its viewport. A view over [`DojiHost`]: it draws the chat and the box, and the host acts on what is
//! pressed. Drawn once per frame, by the focused OS window only, so a second window never shows a
//! second copy (the chat is app-wide and follows the user from tab to tab).
//!
//! A question Doji's tools raise ("Allow Doji to delete a chart?") is asked here, as a card under the
//! chat, while the window is open; with it closed the modal of `ui::mcp::confirmation` asks instead.

mod ball;
mod body;
mod composer;
mod engine;
pub mod placement;
mod transcript;
pub(crate) use engine::claude_models;
pub(crate) use transcript::problem_text;

use crate::host::doji::DojiHost;
use crate::mcp::confirm::PendingView;
use crate::model::doji::Dock;
use crate::ui::icons::{self, Icon};
use crate::ui::mcp::confirmation::Answer;
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Context, CursorIcon, Id, Order, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, vec2,
};
use placement::Handle;

/// The smallest Doji's window of its own can be made.
pub const MIN_WINDOW: [f32; 2] = [320.0, 360.0];

/// The header's height: the strip the window is dragged by.
const HEADER: f32 = 52.0;
/// The width of the strip along an edge that resizes it, and the square at a corner.
const EDGE: f32 = 6.0;
const CORNER: f32 = 14.0;
const RADIUS: f32 = 12.0;
/// The least and the most the sidebar is made wide.
const SIDEBAR_MIN: f32 = 300.0;
const SIDEBAR_MAX: f32 = 640.0;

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
    /// How tall the attached files were on the last frame, in as many rows as they took.
    files_height: f32,
    /// How tall the attached files may be in this window.
    files_room: f32,
    /// The place picked in the dock menu, taken up by `take_up_dock`.
    next_dock: Option<Dock>,
    /// The mode switch does not fit beside the buttons and has a row above them.
    switch_apart: bool,
    /// The box was clicked, so what a message sends is said, if it has not been read yet.
    box_clicked: bool,
    /// How tall the empty chat was on the last frame, to centre it.
    empty_height: f32,
}

/// What the window asks of the app.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The user's answer to the question shown in the window.
    pub answer: Option<Answer>,
    /// Open Settings on the AI page.
    pub open_settings: bool,
}

/// Moves Doji to the place picked in its dock menu. Called before a frame draws any of it: the
/// frame the menu was clicked in has drawn the chat where it was, and a move in the middle of it
/// would draw the chat a second time in the new place.
pub fn take_up_dock(host: &mut DojiHost, state: &mut State) {
    let Some(dock) = state.next_dock.take() else {
        return;
    };
    host.set_dock(dock);
    if dock == Dock::Floating {
        host.set_minimized(false);
    }
}

/// Notes that the chat was just opened or shown again, so the box takes the keyboard and the chat
/// goes to its end. Called once a frame, by the window that draws the floating card.
fn track_opening(host: &DojiHost, state: &mut State) {
    let shown = host.shows_chat();
    if shown && !state.was_open {
        state.focus_box = true;
        state.scroll_to_end = true;
    }
    state.was_open = shown;
}

/// Draws the floating card, or its ball, in `area` if the assistant is open and floats. `pending`
/// is every open question of the tools.
pub fn show(
    ctx: &Context,
    host: &mut DojiHost,
    state: &mut State,
    area: Rect,
    pending: &[PendingView],
) -> Output {
    let mut output = Output::default();
    track_opening(host, state);
    if !host.is_open() || host.dock() != Dock::Floating {
        state.live = None;
        return output;
    }
    host.poll();
    if host.minimized() {
        ball::show(ctx, host, state, area, pending);
        return output;
    }
    let saved = placement::rect(area, &host.window());
    let rect = state.live.map_or(saved, |live| {
        // A screen that shrank under a drag keeps the window inside it.
        placement::moved(area, live, vec2(0.0, 0.0))
    });
    if host.is_running() {
        kit::loading::next_frame(ctx);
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
                .fill(theme::floating())
                .stroke(Stroke::new(1.0, theme::border()));
            let outer = frame
                .show(ui, |ui| {
                    ui.set_min_size(rect.size());
                    ui.set_max_size(rect.size());
                    let inner = ui.min_rect();
                    floating_body(ui, inner, host, state, area, pending, &mut output);
                })
                .response
                .rect;
            // Last, so a strip along an edge wins the press over what is drawn under it.
            handles(ui, outer, host, state, area);
        });
    output
}

/// The sidebar: a panel at the right edge of the app's window, beside the watchlist. Drawn by every
/// window of the app, so it does not vanish when another program has the focus.
pub fn show_sidebar(
    ui: &mut Ui,
    host: &mut DojiHost,
    state: &mut State,
    pending: &[PendingView],
) -> Output {
    let mut output = Output::default();
    if !host.is_open() || host.dock() != Dock::Sidebar {
        return output;
    }
    host.poll();
    if host.is_running() {
        kit::loading::next_frame(ui.ctx());
    }
    let response = egui::Panel::right("doji-sidebar")
        .default_size(host.window().sidebar_width)
        .min_size(SIDEBAR_MIN)
        .max_size(SIDEBAR_MAX)
        .frame(
            egui::Frame::new()
                .fill(theme::background())
                .inner_margin(egui::Margin::ZERO),
        )
        .show(ui, |ui| {
            let full = ui.available_rect_before_wrap();
            ui.allocate_rect(full, Sense::hover());
            ui.painter().vline(
                full.left(),
                full.y_range(),
                Stroke::new(1.0, kit::hairline()),
            );
            chat(ui, full, host, state, pending, &mut output);
        });
    // The width is saved once the edge is let go, not on every frame of the drag.
    if !ui.input(|input| input.pointer.any_down()) {
        host.set_sidebar_width(response.response.rect.width());
    }
    output
}

/// The contents of the assistant's own window, which fill it.
pub fn show_window(
    ui: &mut Ui,
    host: &mut DojiHost,
    state: &mut State,
    pending: &[PendingView],
) -> Output {
    let mut output = Output::default();
    take_up_dock(host, state);
    host.poll();
    if host.is_running() {
        kit::loading::next_frame(ui.ctx());
    }
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, theme::background());
    ui.allocate_rect(full, Sense::hover());
    chat(ui, full, host, state, pending, &mut output);
    // An outside client's question is a dialog in whichever window is in front, this one included.
    if output.answer.is_none() && ui.input(|input| input.viewport().focused == Some(true)) {
        let outside: Vec<PendingView> = pending
            .iter()
            .filter(|view| !view.in_app)
            .cloned()
            .collect();
        output.answer = crate::ui::mcp::confirmation::show(ui.ctx(), &outside);
    }
    output
}

/// The floating card's body: dragged by its header, then the chat.
fn floating_body(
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
    chat(ui, full, host, state, pending, output);
}

/// The header, the chat and the box, wherever the assistant sits.
fn chat(
    ui: &mut Ui,
    full: Rect,
    host: &mut DojiHost,
    state: &mut State,
    pending: &[PendingView],
    output: &mut Output,
) {
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
    output.open_settings |= body::header(
        &mut ui.new_child(UiBuilder::new().max_rect(header)),
        host,
        state,
    );
    ui.painter().hline(
        full.x_range(),
        header.bottom(),
        Stroke::new(1.0, kit::hairline()),
    );

    take_drops(ui, full, host);
    state.files_room = composer::files_room(full.bottom() - header.bottom());
    let box_height = composer::height(host, state);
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
    transcript::pinned(&mut chat, host, state, pending, output);
    if host.history_open() {
        body::history(&mut chat, host, state);
    } else {
        transcript::show(&mut chat, host, state);
    }
    let mut footer_ui = ui.new_child(UiBuilder::new().max_rect(footer.shrink2(vec2(12.0, 8.0))));
    composer::show(&mut footer_ui, host, state, output);
}

/// Files dropped on the window are attached; a drag over it says so. What is dropped on Doji is
/// Doji's alone: it is taken out of the frame's input, or the chart behind would read it as a
/// picture.
fn take_drops(ui: &mut Ui, full: Rect, host: &mut DojiHost) {
    let hovering = ui.input(|input| !input.raw.hovered_files.is_empty());
    if !hovering && ui.input(|input| input.raw.dropped_files.is_empty()) {
        return;
    }
    let ctx = ui.ctx().clone();
    let over = drag_point(
        ctx.input(|input| input.viewport().inner_rect),
        desktop_cursor(&ctx),
        ctx.input(|input| input.pointer.latest_pos()),
    )
    .is_some_and(|at| full.contains(at));
    if hovering {
        // A drag sends no pointer events, so frames are asked for to follow it.
        ctx.request_repaint();
        if over && !host.is_running() {
            ui.painter().rect_stroke(
                full.shrink(4.0),
                12.0,
                Stroke::new(1.5, theme::text_secondary()),
                egui::StrokeKind::Inside,
            );
        }
    }
    if !over {
        return;
    }
    let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
    if host.is_running() {
        return;
    }
    for file in dropped {
        host.attach_path(file.path());
    }
}

/// The desktop's cursor in egui's points, where the platform tells it.
fn desktop_cursor(ctx: &Context) -> Option<Pos2> {
    let cursor = crate::native_bridge::global_cursor(ctx.pixels_per_point())?;
    // macOS answers in its own points, which egui's zoom divides.
    Some(if cfg!(target_os = "macos") {
        (cursor.to_vec2() / ctx.zoom_factor()).to_pos2()
    } else {
        cursor
    })
}

/// Where a dragged file is, in the window's own points. The window system reports no pointer
/// during a drag, and the last one it reported had already left the window, so the desktop's
/// cursor is used; egui's pointer is what is left where that is not told.
fn drag_point(inner: Option<Rect>, cursor: Option<Pos2>, pointer: Option<Pos2>) -> Option<Pos2> {
    inner
        .zip(cursor)
        .map(|(inner, cursor)| cursor - inner.min.to_vec2())
        .or(pointer)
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
