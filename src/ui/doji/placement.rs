//! Where the Doji window floats: pure geometry, so the clamping and the resizing are tested without
//! a frame. The window lives in `area`, the part of the screen below the tab bar and toolbar.

use crate::model::doji::WindowPrefs;
use eframe::egui::{Rect, Vec2, pos2, vec2};

/// The smallest the window can be made.
pub const MIN: Vec2 = vec2(320.0, 360.0);
/// Room kept free around a window that fills the area.
const MARGIN: f32 = 8.0;

/// What a drag on an edge or corner moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Handle {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Handle {
    fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }
    fn moves_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }
    fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }
    fn moves_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

/// The room the window may take: `area` less a margin, never smaller than the least size.
fn room(area: Rect) -> Rect {
    let shrunk = area.shrink(MARGIN);
    if shrunk.width() >= MIN.x && shrunk.height() >= MIN.y {
        shrunk
    } else {
        Rect::from_min_size(area.min, area.size().max(MIN))
    }
}

/// The window's rectangle: its saved size kept within the room, at its saved place in what is
/// left over.
pub fn rect(area: Rect, prefs: &WindowPrefs) -> Rect {
    let room = room(area);
    let size = vec2(prefs.width, prefs.height)
        .max(MIN)
        .min(room.size().max(MIN));
    let free = (room.size() - size).max(Vec2::ZERO);
    let at = room.min
        + vec2(
            free.x * prefs.x.clamp(0.0, 1.0),
            free.y * prefs.y.clamp(0.0, 1.0),
        );
    Rect::from_min_size(at, size)
}

/// The diameter of the ball the card shrinks to.
pub const BALL: f32 = 48.0;

/// Room a new ball leaves at the right and at the bottom of the area: the chart's price scale is
/// a column about this wide and its time scale a strip about this tall, and the ball is not to
/// cover either.
const BALL_CLEARANCE: Vec2 = vec2(96.0, 44.0);

/// The ball's rectangle: at its saved place in the room left around it, or, before it has been
/// moved, in the lower right corner of the chart.
pub fn ball_rect(area: Rect, prefs: &WindowPrefs) -> Rect {
    let room = room(area);
    let free = (room.size() - Vec2::splat(BALL)).max(Vec2::ZERO);
    let at = match prefs.ball {
        Some([x, y]) => room.min + vec2(free.x * x.clamp(0.0, 1.0), free.y * y.clamp(0.0, 1.0)),
        None => room.max - Vec2::splat(BALL) - BALL_CLEARANCE,
    };
    let at = pos2(
        at.x.clamp(room.min.x, (room.max.x - BALL).max(room.min.x)),
        at.y.clamp(room.min.y, (room.max.y - BALL).max(room.min.y)),
    );
    Rect::from_min_size(at, Vec2::splat(BALL))
}

/// What to save for a ball left at `rect`: its place as shares of the free room.
pub fn ball_shares(area: Rect, rect: Rect) -> (f32, f32) {
    let room = room(area);
    let free = (room.size() - rect.size()).max(Vec2::ZERO);
    let share = |offset: f32, free: f32| {
        if free <= 0.5 {
            1.0
        } else {
            (offset / free).clamp(0.0, 1.0)
        }
    };
    (
        share(rect.min.x - room.min.x, free.x),
        share(rect.min.y - room.min.y, free.y),
    )
}

/// What to save for a window left at `rect`: its place as a share of the free room.
pub fn prefs_of(area: Rect, rect: Rect, open: bool) -> WindowPrefs {
    let room = room(area);
    let free = (room.size() - rect.size()).max(Vec2::ZERO);
    let share = |offset: f32, free: f32| {
        if free <= 0.5 {
            1.0
        } else {
            (offset / free).clamp(0.0, 1.0)
        }
    };
    WindowPrefs {
        open,
        x: share(rect.min.x - room.min.x, free.x),
        y: share(rect.min.y - room.min.y, free.y),
        width: rect.width(),
        height: rect.height(),
        ..WindowPrefs::default()
    }
}

/// `rect` dragged by `delta`, kept in the room.
pub fn moved(area: Rect, rect: Rect, delta: Vec2) -> Rect {
    let room = room(area);
    let mut at = rect.min + delta;
    at.x =
        at.x.clamp(room.min.x, (room.max.x - rect.width()).max(room.min.x));
    at.y =
        at.y.clamp(room.min.y, (room.max.y - rect.height()).max(room.min.y));
    Rect::from_min_size(at, rect.size())
}

/// `rect` with the side or corner `handle` dragged by `delta`: never smaller than [`MIN`], never
/// out of the room, the opposite side held still.
pub fn resized(area: Rect, rect: Rect, handle: Handle, delta: Vec2) -> Rect {
    let room = room(area);
    let (mut left, mut right) = (rect.min.x, rect.max.x);
    let (mut top, mut bottom) = (rect.min.y, rect.max.y);
    if handle.moves_left() {
        left = (left + delta.x).clamp(room.min.x, right - MIN.x);
    }
    if handle.moves_right() {
        right = (right + delta.x).clamp(left + MIN.x, room.max.x.max(left + MIN.x));
    }
    if handle.moves_top() {
        top = (top + delta.y).clamp(room.min.y, bottom - MIN.y);
    }
    if handle.moves_bottom() {
        bottom = (bottom + delta.y).clamp(top + MIN.y, room.max.y.max(top + MIN.y));
    }
    Rect::from_min_max(pos2(left, top), pos2(right, bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::from_min_size(pos2(0.0, 90.0), vec2(1200.0, 800.0))
    }

    #[test]
    fn a_new_ball_keeps_clear_of_the_price_and_time_scales() {
        let ball = ball_rect(area(), &WindowPrefs::default());
        assert_eq!(ball.size(), Vec2::splat(BALL));
        // About a price column from the right edge and a time strip from the bottom.
        assert!(ball.max.x <= area().max.x - 90.0, "{ball:?}");
        assert!(ball.max.y <= area().max.y - 40.0, "{ball:?}");
        // Once moved, the ball keeps its share of the room.
        let moved = WindowPrefs {
            ball: Some([1.0, 1.0]),
            ..WindowPrefs::default()
        };
        assert_eq!(ball_rect(area(), &moved).max, pos2(1192.0, 882.0));
    }

    #[test]
    fn a_new_window_sits_in_the_bottom_right_corner() {
        let rect = rect(area(), &WindowPrefs::default());
        assert_eq!(rect.size(), vec2(380.0, 560.0));
        assert_eq!(rect.max, pos2(1192.0, 882.0));
    }

    #[test]
    fn a_window_keeps_its_share_of_the_room_when_the_screen_changes() {
        let prefs = WindowPrefs {
            open: true,
            x: 0.5,
            y: 0.0,
            ..WindowPrefs::default()
        };
        let wide = rect(area(), &prefs);
        let small = rect(
            Rect::from_min_size(pos2(0.0, 90.0), vec2(800.0, 700.0)),
            &prefs,
        );
        assert_eq!(wide.min.y, 98.0);
        assert_eq!(small.min.y, 98.0);
        assert!((wide.center().x - 600.0).abs() < 1.0);
        assert!((small.center().x - 400.0).abs() < 1.0);
    }

    #[test]
    fn a_window_never_outgrows_a_small_screen_or_shrinks_below_the_least() {
        let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 400.0));
        let rect = rect(
            tiny,
            &WindowPrefs {
                width: 900.0,
                height: 900.0,
                ..WindowPrefs::default()
            },
        );
        assert!(rect.width() <= 484.0 && rect.height() <= 384.0, "{rect:?}");
        let least = super::rect(
            area(),
            &WindowPrefs {
                width: 10.0,
                height: 10.0,
                ..WindowPrefs::default()
            },
        );
        assert_eq!(least.size(), MIN);
    }

    #[test]
    fn a_drag_stops_at_the_edges() {
        let start = rect(area(), &WindowPrefs::default());
        let far = moved(area(), start, vec2(500.0, 500.0));
        assert_eq!(far, start, "already in the corner");
        let away = moved(area(), start, vec2(-5000.0, -5000.0));
        assert_eq!(away.min, pos2(8.0, 98.0));
        assert_eq!(away.size(), start.size());
    }

    #[test]
    fn the_saved_place_is_where_the_window_was_left() {
        let left = Rect::from_min_size(pos2(8.0, 98.0), vec2(400.0, 500.0));
        let saved = prefs_of(area(), left, true);
        assert_eq!((saved.x, saved.y), (0.0, 0.0));
        assert_eq!((saved.width, saved.height), (400.0, 500.0));
        assert_eq!(rect(area(), &saved), left);
        // A window as big as the room has nowhere to go: the corner it was first put in.
        let full = prefs_of(
            area(),
            Rect::from_min_max(pos2(8.0, 98.0), pos2(1192.0, 882.0)),
            true,
        );
        assert_eq!((full.x, full.y), (1.0, 1.0));
    }

    #[test]
    fn a_corner_resizes_both_sides_and_holds_the_others_still() {
        let start = Rect::from_min_size(pos2(400.0, 300.0), vec2(400.0, 500.0));
        let grown = resized(area(), start, Handle::BottomRight, vec2(60.0, 40.0));
        assert_eq!(grown.min, start.min);
        assert_eq!(grown.max, pos2(860.0, 840.0));
        let pulled = resized(area(), start, Handle::TopLeft, vec2(-50.0, -30.0));
        assert_eq!(pulled.max, start.max);
        assert_eq!(pulled.min, pos2(350.0, 270.0));
    }

    #[test]
    fn resizing_stops_at_the_least_size_and_the_edge() {
        let start = Rect::from_min_size(pos2(400.0, 300.0), vec2(400.0, 500.0));
        let squeezed = resized(area(), start, Handle::Left, vec2(900.0, 0.0));
        assert_eq!(squeezed.width(), MIN.x);
        assert_eq!(squeezed.max, start.max);
        let short = resized(area(), start, Handle::Bottom, vec2(0.0, -900.0));
        assert_eq!(short.height(), MIN.y);
        let out = resized(area(), start, Handle::Right, vec2(9000.0, 0.0));
        assert_eq!(out.max.x, 1192.0);
        let high = resized(area(), start, Handle::Top, vec2(0.0, -9000.0));
        assert_eq!(high.min.y, 98.0);
    }
}
