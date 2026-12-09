//! The moving picture at the head of the welcome page: a card with a key and a masked field in the
//! middle, and small cards for what the steps connect drifting in around it and settling, each tied
//! to the key by a faint line along which a dot travels. Painter code only, flat, so it follows the
//! theme.

use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use crate::ui::tradingview::welcome::art::grid;
use eframe::egui::{Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::time::Duration;

/// The picture's height when the sheet has room, and when it is short.
pub const HEIGHT: f32 = 148.0;
pub const COMPACT_HEIGHT: f32 = 108.0;
/// How often the picture moves on.
const FRAME: Duration = Duration::from_millis(33);
const KEY_CARD: Vec2 = vec2(92.0, 64.0);
const SATELLITE: f32 = 30.0;
/// How long a card takes to settle, and how long after the one before it each one starts.
const SETTLE: f64 = 0.8;
const STAGGER: f64 = 0.09;

/// The small cards: where each settles (from the key card's centre, mirrored by the picture's width
/// where it is narrow), what it shows, and where it is in its drift.
const SATELLITES: [(Vec2, Icon, f32); 6] = [
    (vec2(-122.0, -26.0), Icon::AlpacaMark, 0.0),
    (vec2(-168.0, 22.0), Icon::OandaMark, 1.3),
    (vec2(-96.0, 38.0), Icon::CTraderMark, 2.4),
    (vec2(122.0, -26.0), Icon::SecEdgarMark, 3.1),
    (vec2(168.0, 22.0), Icon::TiingoMark, 4.2),
    (vec2(96.0, 38.0), Icon::CoinMarketCapMark, 5.3),
];

/// Draws the picture across `rect`. `time` moves the drift; `age` is how long the sheet has been
/// open, which is how far the cards have settled.
pub fn paint(ui: &Ui, rect: Rect, time: f64, age: f64) {
    let painter = ui.painter().with_clip_rect(rect);
    grid(&painter, rect);
    let middle = rect.center() + vec2(0.0, 4.0);
    // A narrow sheet keeps the cards within it.
    let squeeze = ((rect.width() / 2.0 - SATELLITE) / 168.0).min(1.0);
    let key = Rect::from_center_size(middle, KEY_CARD);
    for (index, (offset, icon, phase)) in SATELLITES.into_iter().enumerate() {
        let settled = ease(((age - index as f64 * STAGGER) / SETTLE).clamp(0.0, 1.0) as f32);
        let drift = vec2(
            (time * 0.5 + phase as f64).cos() as f32 * 1.6,
            (time * 0.9 + phase as f64).sin() as f32 * 3.0,
        );
        let target = middle + vec2(offset.x * squeeze, offset.y);
        let at = middle + (target - middle) * settled + drift * settled;
        satellite(&painter, key, at, icon, time, phase, settled);
    }
    key_card(&painter, key);
    ui.ctx().request_repaint_after(FRAME);
}

/// Ease-out: quick at first, then settling.
fn ease(progress: f32) -> f32 {
    1.0 - (1.0 - progress).powi(3)
}

fn card(painter: &Painter, rect: Rect, radius: f32, opacity: f32) {
    painter.rect_filled(rect, radius, theme::chrome().gamma_multiply(opacity));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.2, theme::text_tertiary().gamma_multiply(opacity)),
        StrokeKind::Inside,
    );
}

/// The key, over the field it is typed into.
fn key_card(painter: &Painter, rect: Rect) {
    card(painter, rect, 12.0, 1.0);
    icons::paint(
        painter,
        Rect::from_center_size(rect.center() - vec2(0.0, 11.0), Vec2::splat(24.0)),
        Icon::Key,
        theme::text_primary(),
    );
    let field = Rect::from_center_size(rect.center() + vec2(0.0, 18.0), vec2(60.0, 14.0));
    painter.rect_filled(field, 7.0, theme::ink(14));
    for dot in 0..5 {
        painter.circle_filled(
            pos2(field.left() + 12.0 + dot as f32 * 9.0, field.center().y),
            1.9,
            theme::text_secondary(),
        );
    }
}

/// One small card, tied to the key by a dashed line, and a dot on its way along that line.
fn satellite(
    painter: &Painter,
    key: Rect,
    centre: Pos2,
    icon: Icon,
    time: f64,
    phase: f32,
    settled: f32,
) {
    if settled <= 0.0 {
        return;
    }
    let rect = Rect::from_center_size(centre, Vec2::splat(SATELLITE));
    let from = rect.center();
    let to = key.shrink2(vec2(-2.0, 0.0)).clamp(from);
    let toward = (to - from).normalized();
    let start = from + toward * (SATELLITE / 2.0 + 4.0);
    let end = to - toward * 4.0;
    if (end - start).length() > 8.0 {
        painter.extend(Shape::dashed_line(
            &[start, end],
            Stroke::new(1.0, theme::ink(26).gamma_multiply(settled)),
            3.0,
            4.0,
        ));
        // The dot leaves the card, travels to the key and is gone before the next leaves.
        let travel = ((time * 0.35 + phase as f64 * 0.37).rem_euclid(1.0)) as f32;
        let along = (travel / 0.6).min(1.0);
        let shown = (along.min(1.0 - along) / 0.15).min(1.0) * settled;
        if travel < 0.6 {
            painter.circle_filled(
                start + (end - start) * along,
                2.2,
                theme::text_secondary().gamma_multiply(shown),
            );
        }
    }
    card(painter, rect, 9.0, settled);
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
        icon,
        theme::text_secondary().gamma_multiply(settled),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_start_at_the_key_and_end_where_they_settle() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.5) > 0.5, "quick at first");
    }

    #[test]
    fn the_cards_stay_inside_a_narrow_picture() {
        for width in [460.0_f32, 588.0, 620.0] {
            let squeeze = ((width / 2.0 - SATELLITE) / 168.0).min(1.0);
            for (offset, ..) in SATELLITES {
                assert!(
                    offset.x.abs() * squeeze + SATELLITE / 2.0 + 3.0 <= width / 2.0,
                    "{width}"
                );
            }
        }
    }
}
