//! A macOS-style popover: a rounded panel with a pointed edge aimed at the control that opened
//! it. It sits below its anchor (above, when there is no room), keeps inside the window and
//! dismisses on Esc or a press anywhere outside it. One too tall for either side leaves its anchor
//! for the top of the window and drops the point, and stays there while open, so a page or a switch
//! that changes its height does not move it from under the pointer. It never covers the window's
//! tab strip, which holds the window buttons.

use crate::ui::kit;
use crate::ui::window::tab_bar;
use eframe::egui::{
    self, Align2, Area, Color32, Context, Frame, Id, Margin, Order, Pos2, Rect, Shadow, Shape,
    Stroke, Ui, Vec2, pos2, vec2,
};

/// The pointed edge: how wide its base is and how far it stands out of the panel.
const ARROW_WIDTH: f32 = 20.0;
const ARROW_HEIGHT: f32 = 9.0;
/// Space between the anchor and the arrow's tip.
const GAP: f32 = 2.0;
/// What the panel keeps clear of the window's edge.
const EDGE: f32 = 8.0;
/// What it keeps clear at the top: the tab strip, which is the title bar, and the same margin.
const TOP: f32 = tab_bar::HEIGHT + EDGE;
/// How near the arrow may come to the panel's rounded corner.
const CORNER_CLEARANCE: f32 = 22.0;
const RADIUS: f32 = 12.0;

/// The tallest a popover can be in a window this tall, pointed edge not counted.
pub fn max_height(window_height: f32) -> f32 {
    window_height - TOP - EDGE
}

/// Where the panel sits against its anchor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Below,
    Above,
    /// Fits neither side: over its anchor, its top under the tab strip.
    Window,
}

impl Side {
    /// How much of the panel's height the pointed edge takes; none where it left its anchor.
    fn arrow_height(self) -> f32 {
        match self {
            Self::Below | Self::Above => ARROW_HEIGHT,
            Self::Window => 0.0,
        }
    }
}

/// Where the panel sits along its anchor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
    /// Centred on the anchor, the usual pointed popover.
    Centered,
    /// Its left edge at the anchor's left edge: for a wide anchor at the left of the window, where
    /// centring would push the panel out over what lies to the left of it.
    Start,
}

/// Shows `body` in a panel `width` wide, pointing at `anchor`. `padding` is the panel's inner
/// margin. Returns whether it was dismissed: Esc, or a press outside the panel and its anchor.
/// `consume_escape` takes the Esc away from whatever draws after it (a sheet that would close too).
pub fn show(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    width: f32,
    padding: i8,
    consume_escape: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    show_placed(
        ctx,
        id,
        anchor,
        Placement::Centered,
        width,
        padding,
        consume_escape,
        body,
    )
}

fn shown_key(ctx: &Context) -> Id {
    Id::unique(("popover-shown", ctx.viewport_id()))
}

/// Whether a popover of this window was up on this frame or the previous one, so an Esc is its own.
pub fn is_open(ctx: &Context) -> bool {
    // The key first: made inside `data` it would lock the context a second time, which hangs for
    // good when another thread (a worker asking for a repaint) wants the lock in between.
    let key = shown_key(ctx);
    let shown: Option<u64> = ctx.data(|data| data.get_temp(key));
    shown.is_some_and(|frame| ctx.cumulative_frame_nr() <= frame + 1)
}

/// [`show`], with the panel placed along its anchor as `placement` says.
#[allow(clippy::too_many_arguments)]
pub fn show_placed(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    placement: Placement,
    width: f32,
    padding: i8,
    consume_escape: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    show_moved(
        ctx,
        id,
        anchor,
        placement,
        width,
        padding,
        consume_escape,
        Vec2::ZERO,
        body,
    )
    .0
}

/// [`show_placed`] for a panel the user can move: `offset` is how far from where its anchor puts it
/// it has been dragged (the body reads the drag; this draws it). Moved, it no longer points at
/// its anchor and a press outside no longer dismisses it, so it can sit beside what it edits;
/// only Esc does. Returns whether it was dismissed and the offset kept inside the window, the
/// whole panel in it when it fits.
#[allow(clippy::too_many_arguments)]
pub fn show_moved(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    placement: Placement,
    width: f32,
    padding: i8,
    consume_escape: bool,
    offset: Vec2,
    body: impl FnOnce(&mut Ui),
) -> (bool, Vec2) {
    let moved = offset != Vec2::ZERO;
    let frame = ctx.cumulative_frame_nr();
    let key = shown_key(ctx);
    ctx.data_mut(|data| data.insert_temp(key, frame));
    // A menu or colour picker opened from inside is not "outside": its clicks and its Esc are its
    // own.
    let nested_open = crate::ui::kit::focus::any_menu_open(ctx);
    let (rect, offset) = panel(
        ctx, id, anchor, placement, width, padding, true, offset, body,
    );
    // A press was aimed at the panel as it was on screen, which what it pressed may have reshaped
    // already.
    let seen = seen_before(ctx, id, frame, rect);

    // Only a panel that was on screen can be pressed outside of. In its first frame the press read
    // is the one that opened it, which a quick click or a trackpad's tap brings together with its
    // release.
    let pressed_outside = !nested_open
        && !moved
        && seen != Rect::NOTHING
        && ctx.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|pos| {
                    !rect.contains(pos) && !seen.contains(pos) && !anchor.contains(pos)
                })
        });
    let escaped = !nested_open
        && if consume_escape {
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        } else {
            ctx.input(|input| input.key_pressed(egui::Key::Escape))
        };
    (pressed_outside || escaped, offset)
}

/// Records where the panel is in this frame and returns where it was in the one before, or nowhere
/// when it was not up then.
fn seen_before(ctx: &Context, id: Id, frame: u64, rect: Rect) -> Rect {
    let key = id.with("seen");
    ctx.data_mut(|data| {
        let (at, now, before) =
            data.get_temp::<(u64, Rect, Rect)>(key)
                .unwrap_or((0, Rect::NOTHING, Rect::NOTHING));
        // A frame drawn in two passes keeps what the frame before it showed.
        let seen = if at == frame {
            before
        } else if at + 1 == frame {
            now
        } else {
            Rect::NOTHING
        };
        data.insert_temp(key, (frame, rect, seen));
        seen
    })
}

/// The same panel as something to read while the pointer rests on `anchor`: it takes no pointer
/// and dismisses nothing, so it can never take the hover that keeps it up (a panel not measured
/// yet may lie over its anchor for a frame).
pub fn preview(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    width: f32,
    padding: i8,
    body: impl FnOnce(&mut Ui),
) {
    panel(
        ctx,
        id,
        anchor,
        Placement::Centered,
        width,
        padding,
        false,
        Vec2::ZERO,
        body,
    );
}

/// Draws the panel pointing at `anchor` and returns where it is.
#[allow(clippy::too_many_arguments)]
fn panel(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    placement: Placement,
    width: f32,
    padding: i8,
    interactable: bool,
    offset: Vec2,
    body: impl FnOnce(&mut Ui),
) -> (Rect, Vec2) {
    let window = ctx.content_rect();
    let frame = ctx.cumulative_frame_nr();
    // Only what this opening measured and decided counts, not what an earlier one left behind.
    let recent = |at: u64| frame <= at + 1;
    let (height_key, left_key) = (id.with("height"), id.with("left-anchor"));
    let (measured, had_left) = ctx.data(|data| {
        (
            data.get_temp::<(u64, f32)>(height_key)
                .filter(|(at, _)| recent(*at))
                .map(|(_, height)| height),
            data.get_temp::<u64>(left_key).is_some_and(recent),
        )
    });
    let side = if had_left {
        Side::Window
    } else {
        side_for(
            window,
            anchor,
            measured.unwrap_or(320.0) + ARROW_HEIGHT + GAP,
        )
    };
    if side == Side::Window && measured.is_some() {
        ctx.data_mut(|data| data.insert_temp(left_key, frame));
    }
    let moved = offset != Vec2::ZERO;
    // Moved, the panel no longer points at its anchor.
    let arrow = if moved { 0.0 } else { side.arrow_height() };
    let left = panel_left(window, anchor, width, placement);
    let (mut pivot, mut y) = match side {
        Side::Below => (Align2::LEFT_TOP, anchor.bottom() + GAP),
        Side::Above => (Align2::LEFT_BOTTOM, anchor.top() - GAP),
        Side::Window => (Align2::LEFT_TOP, window.top() + TOP),
    };
    let (mut left, mut offset) = (left, offset);
    // Where the panel's top-left is with its arrow, kept while unmoved so that a panel moved later
    // is measured from one place, whatever its height does after.
    let home_key = id.with("home");
    let home = if moved {
        ctx.data(|data| data.get_temp::<Pos2>(home_key))
    } else {
        None
    }
    .unwrap_or_else(|| {
        let height = measured.unwrap_or(320.0);
        let top = match side {
            Side::Below => y + ARROW_HEIGHT,
            Side::Above => y - ARROW_HEIGHT - height,
            Side::Window => y,
        };
        pos2(left, top)
    });
    if !moved {
        ctx.data_mut(|data| data.insert_temp(home_key, home));
    } else {
        // Moved: the panel's top-left is its home plus the offset, kept in the window.
        let lowest = pos2(window.left() + EDGE, window.top() + TOP);
        let highest = pos2(
            (window.right() - EDGE - width).max(lowest.x),
            (window.bottom() - EDGE - measured.unwrap_or(320.0)).max(lowest.y),
        );
        let at = pos2(
            (home.x + offset.x).clamp(lowest.x, highest.x),
            (home.y + offset.y).clamp(lowest.y, highest.y),
        );
        offset = at - home;
        (left, y, pivot) = (at.x, at.y, Align2::LEFT_TOP);
    }
    let arrow_x = anchor
        .center()
        .x
        .clamp(left + CORNER_CLEARANCE, left + width - CORNER_CLEARANCE);

    let fill = kit::menu_fill();
    let border = Stroke::new(1.0, kit::primary(0.12));

    let output = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(pos2(left, y))
        .pivot(pivot)
        .constrain(false)
        .interactable(interactable)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            if side == Side::Below && !moved {
                ui.add_space(arrow);
            }
            let panel = Frame::new()
                .fill(fill)
                .corner_radius(RADIUS)
                .stroke(border)
                .inner_margin(Margin::same(padding))
                .shadow(Shadow {
                    offset: [0, 10],
                    blur: 32,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                })
                .show(ui, |ui| {
                    ui.set_width(width - 2.0 * f32::from(padding) - 2.0);
                    body(ui);
                });
            if side == Side::Above && !moved {
                ui.add_space(arrow);
            }
            if !moved {
                paint_arrow(ui, panel.response.rect, side, arrow_x, fill, border);
            }
        });

    let rect = output.response.rect;
    ctx.data_mut(|data| {
        data.insert_temp(height_key, (frame, rect.height() - arrow));
    });
    (rect, offset)
}

/// Below the anchor when the panel fits there, else above it, else off the anchor.
fn side_for(window: Rect, anchor: Rect, needed: f32) -> Side {
    let below = window.bottom() - EDGE - anchor.bottom();
    let above = anchor.top() - (window.top() + TOP);
    if below >= needed {
        Side::Below
    } else if above >= needed {
        Side::Above
    } else {
        Side::Window
    }
}

/// The panel's left edge: centred on the anchor or starting at it, kept inside the window.
fn panel_left(window: Rect, anchor: Rect, width: f32, placement: Placement) -> f32 {
    let lowest = window.left() + EDGE;
    let highest = (window.right() - EDGE - width).max(lowest);
    let wanted = match placement {
        Placement::Centered => anchor.center().x - width / 2.0,
        Placement::Start => anchor.left(),
    };
    wanted.clamp(lowest, highest)
}

/// The pointed edge, drawn over the panel's border so the two read as one outline.
fn paint_arrow(ui: &Ui, panel: Rect, side: Side, x: f32, fill: Color32, border: Stroke) {
    let (base_y, tip_y) = match side {
        Side::Below => (panel.top(), panel.top() - ARROW_HEIGHT),
        Side::Above => (panel.bottom(), panel.bottom() + ARROW_HEIGHT),
        Side::Window => return,
    };
    let half = ARROW_WIDTH / 2.0;
    let left: Pos2 = pos2(x - half, base_y);
    let tip: Pos2 = pos2(x, tip_y);
    let right: Pos2 = pos2(x + half, base_y);
    let painter = ui.painter();
    painter.add(Shape::convex_polygon(
        vec![left, tip, right],
        fill,
        Stroke::NONE,
    ));
    painter.add(Shape::line(vec![left, tip, right], border));
    // Cover the panel's border where the arrow joins it.
    painter.line_segment(
        [pos2(left.x + 0.75, base_y), pos2(right.x - 0.75, base_y)],
        Stroke::new(border.width + 1.0, fill),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asking_whether_a_popover_is_up_survives_repaint_requests_from_other_threads() {
        use std::sync::atomic::{AtomicBool, Ordering};
        // egui keeps the cause of each request until the next frame, and here none is drawn: without
        // an end to them a fast worker filled more than 20 GB while the loop below ran.
        const MOST_REQUESTS: usize = 1_000_000;
        let ctx = Context::default();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let (ctx, stop) = (ctx.clone(), stop.clone());
            move || {
                for _ in 0..MOST_REQUESTS {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
        });
        // A second lock inside the first stops here: egui's debug build panics after 10 s.
        for _ in 0..200_000 {
            assert!(!is_open(&ctx));
        }
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("the worker");
    }

    fn window() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0))
    }

    #[test]
    fn the_panel_opens_below_unless_it_only_fits_above() {
        let high = Rect::from_min_size(pos2(400.0, 40.0), vec2(80.0, 20.0));
        let low = Rect::from_min_size(pos2(400.0, 640.0), vec2(80.0, 20.0));
        assert_eq!(side_for(window(), high, 400.0), Side::Below);
        assert_eq!(side_for(window(), low, 400.0), Side::Above);
        // Too tall for either side.
        assert_eq!(side_for(window(), high, 900.0), Side::Window);
        assert_eq!(side_for(window(), low, 900.0), Side::Window);
    }

    #[test]
    fn the_panel_centres_on_its_anchor_and_stays_in_the_window() {
        let anchor = |x: f32| Rect::from_min_size(pos2(x, 40.0), vec2(40.0, 20.0));
        assert_eq!(
            panel_left(window(), anchor(480.0), 440.0, Placement::Centered),
            280.0
        );
        assert_eq!(
            panel_left(window(), anchor(0.0), 440.0, Placement::Centered),
            EDGE
        );
        assert_eq!(
            panel_left(window(), anchor(980.0), 440.0, Placement::Centered),
            1000.0 - EDGE - 440.0
        );
        // A window narrower than the panel pins it to the left edge instead of panicking.
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 700.0));
        assert_eq!(
            panel_left(narrow, anchor(100.0), 440.0, Placement::Centered),
            EDGE
        );
    }

    #[test]
    fn a_start_placed_panel_begins_at_its_anchor_and_stays_in_the_window() {
        let anchor = |x: f32| Rect::from_min_size(pos2(x, 40.0), vec2(200.0, 20.0));
        assert_eq!(
            panel_left(window(), anchor(150.0), 360.0, Placement::Start),
            150.0
        );
        assert_eq!(
            panel_left(window(), anchor(0.0), 360.0, Placement::Start),
            EDGE
        );
        assert_eq!(
            panel_left(window(), anchor(900.0), 360.0, Placement::Start),
            1000.0 - EDGE - 360.0
        );
    }

    #[test]
    fn a_moved_panel_keeps_to_the_window_and_ignores_presses_outside() {
        let ctx = Context::default();
        let anchor = Rect::from_min_size(pos2(500.0, 100.0), vec2(60.0, 20.0));
        let mut seen = Vec2::ZERO;
        let mut dismissed = true;
        // A press far from the panel, which a moved one lets be.
        let screen = Some(window());
        let press = egui::RawInput {
            screen_rect: screen,
            events: vec![egui::Event::PointerButton {
                pos: pos2(5.0, 690.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        for frame in 0..3 {
            let input = if frame == 2 {
                press.clone()
            } else {
                egui::RawInput {
                    screen_rect: screen,
                    ..Default::default()
                }
            };
            let mut output = ctx.run_ui(input, |ui| {
                (dismissed, seen) = show_moved(
                    ui.ctx(),
                    Id::unique("moved-popover"),
                    anchor,
                    Placement::Centered,
                    300.0,
                    16,
                    true,
                    // Far past the window's edge.
                    vec2(5000.0, 5000.0),
                    |ui| {
                        ui.label("Hello");
                    },
                );
            });
            output.textures_delta.clear();
        }
        assert!(!dismissed, "a moved panel stays until closed");
        // Its offset was kept where its title can still be grabbed.
        assert!(seen.x < 5000.0 && seen.y < 5000.0, "{seen:?}");
    }

    #[test]
    fn the_popover_draws_and_stays_up_until_dismissed() {
        let ctx = Context::default();
        let anchor = Rect::from_min_size(pos2(500.0, 100.0), vec2(60.0, 20.0));
        let (mut ran, mut dismissed) = (0, true);
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                dismissed = show(
                    ui.ctx(),
                    Id::unique("test-popover"),
                    anchor,
                    300.0,
                    16,
                    true,
                    |ui| {
                        ran += 1;
                        ui.label("Hello");
                    },
                );
            });
            output.textures_delta.clear();
        }
        assert_eq!(ran, 2);
        assert!(!dismissed);
    }

    /// A panel chosen from a menu row by a quick click or a trackpad's tap reads that click in its
    /// own first frame, and can stand clear of the row.
    #[test]
    fn the_click_that_opened_it_does_not_dismiss_it() {
        let ctx = Context::default();
        let anchor = Rect::from_min_size(pos2(100.0, 400.0), vec2(120.0, 18.0));
        let elsewhere = pos2(700.0, 50.0);
        let frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut dismissed = false;
            let mut output = ctx.run_ui(input, |ui| {
                let id = Id::unique("popover-test");
                dismissed = show(ui.ctx(), id, anchor, 200.0, 8, false, |ui| {
                    ui.label("Body");
                });
            });
            output.textures_delta.clear();
            dismissed
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: elsewhere,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = || {
            vec![
                egui::Event::PointerMoved(elsewhere),
                button(true),
                button(false),
            ]
        };
        assert!(!frame(click()), "the click that opened it");
        assert!(!frame(Vec::new()));
        assert!(frame(click()), "the next click outside");
    }
}
