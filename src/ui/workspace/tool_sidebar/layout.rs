//! Where each entry of the strip goes: the head downwards from the strip's top, the foot upwards
//! from its bottom, and what gives way to the foot on a short window.

use super::entries::{Content, Entry};
use eframe::egui::{Rect, Vec2, pos2, vec2};

pub const WIDTH: f32 = 44.0;
/// A tile's side.
pub const BUTTON: f32 = 34.0;
/// Between two tiles.
pub const SPACING: f32 = 6.0;
/// Between the strip's ends and the first tile there.
const INSET: f32 = 10.0;
/// What the head leaves free above the strip's bottom inset for the foot.
const FOOT_ROOM: f32 = 135.0;
/// The hairline between two groups.
const RULE: Vec2 = vec2(22.0, 1.0);
/// The head's rule: how far its middle is above where the next tile would go, and what it adds to
/// the way down.
const HEAD_RULE: (f32, f32) = (1.0, 1.0 + SPACING);
/// The foot's, which has more air: how far its middle is above where the last tile's gap ends, and
/// what it adds to the way up.
const FOOT_RULE: (f32, f32) = (2.5, 5.0 + SPACING);

/// What becomes of an entry of the head that would reach into the foot's room.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WhenShort {
    /// It is drawn all the same.
    Stay,
    /// It is left out and its place stays empty.
    LeaveGap,
    /// It is left out and what follows takes its place.
    GiveWay,
}

/// The entries that are drawn and where, in the order to draw them (which is also the keyboard's):
/// the head from the top, then the foot from the bottom.
pub fn arrange<'a>(strip: Rect, head: &'a [Entry], foot: &'a [Entry]) -> Vec<(Rect, &'a Entry)> {
    let centre = strip.center().x;
    let tile = |top| Rect::from_min_size(pos2(centre - BUTTON / 2.0, top), Vec2::splat(BUTTON));
    let rule = |middle| Rect::from_center_size(pos2(centre, middle), RULE);
    let limit = strip.bottom() - FOOT_ROOM - INSET;
    let mut placed = Vec::with_capacity(head.len() + foot.len());

    let mut top = strip.top() + INSET;
    for entry in head {
        match entry.content {
            Content::Rule => {
                placed.push((rule(top - HEAD_RULE.0), entry));
                top += HEAD_RULE.1;
            }
            Content::Tile(..) => {
                let drawn = entry.when_short == WhenShort::Stay || top + BUTTON <= limit;
                if drawn {
                    placed.push((tile(top), entry));
                }
                if drawn || entry.when_short == WhenShort::LeaveGap {
                    top += BUTTON + SPACING;
                }
            }
        }
    }

    let mut bottom = strip.bottom() - INSET;
    for entry in foot {
        match entry.content {
            Content::Rule => {
                placed.push((rule(bottom - FOOT_RULE.0), entry));
                bottom -= FOOT_RULE.1;
            }
            Content::Tile(..) => {
                placed.push((tile(bottom - BUTTON), entry));
                bottom -= BUTTON + SPACING;
            }
        }
    }
    placed
}
