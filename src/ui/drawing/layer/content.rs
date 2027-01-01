//! Pictures and link cards, which are chosen before they are placed: where a chosen one goes, and
//! swapping the picture of a drawing.

use super::{Draft, DrawingFrame, DrawingLayer, Projection, draw};
use crate::model::annotation::image_content::{Content, ImageContent};
use crate::model::annotation::link_card::LinkCard;
use crate::model::{Caps, DrawingCommand, Geometry, Tool};
use crate::ui::drawing::content::card;
use eframe::egui::{Painter, Pos2, Rect, vec2};

/// How faint what waits to be placed is shown under the pointer.
const WAITING_OPACITY: f32 = 0.55;

impl DrawingLayer {
    /// Puts the waiting picture in the middle of the plot when the workspace says it arrived by
    /// a drop or a paste, instead of waiting for a click.
    pub(super) fn place_waiting_content(&mut self, frame: &mut DrawingFrame, proj: &Projection) {
        if !frame.place_pending || frame.pending_content.is_none() {
            return;
        }
        frame.place_pending = false;
        let (tool, size) = match frame.pending_content.clone().expect("checked above") {
            Content::Image(picture) => (
                Tool::Image,
                placed_rect(&picture, proj.plot.center(), proj.plot).size(),
            ),
            Content::Link(card) => (
                Tool::Post,
                placed_card_rect(&card, proj.plot.center(), proj.plot).size(),
            ),
        };
        let at = proj.anchor(proj.plot.center() - size / 2.0);
        let draft = Draft {
            tool,
            placed: vec![at],
            rubber: at,
            dragging: false,
            opening_press: None,
        };
        self.commit_draft(draft, false, frame, proj);
    }

    /// The picture or card waiting to be placed follows the pointer, faint, where a click would
    /// put it.
    pub(super) fn paint_waiting_content(
        &mut self,
        painter: &Painter,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        if !frame.tool.caps().has(Caps::CONTENT) {
            return;
        }
        match (&frame.pending_content, self.pointer) {
            (Some(Content::Image(picture)), Some(point)) => draw::draw_picture(
                painter,
                &mut self.textures,
                placed_rect(picture, point, proj.plot),
                &picture.asset,
                &picture.name,
                WAITING_OPACITY,
            ),
            (Some(Content::Link(link)), Some(point)) => {
                let rect = placed_card_rect(link, point, proj.plot);
                card::paint(painter, rect, link, WAITING_OPACITY, None);
            }
            _ => {}
        }
    }

    /// Swaps the picture of a drawing for the one the user chose: the same place, the same
    /// width and the same opacity, one undo step. A picture of another shape takes the shape
    /// that suits it, from the same top-left corner, unless the drawing was told not to keep it.
    pub(super) fn replace_picture(&mut self, frame: &mut DrawingFrame) {
        let Some((id, content)) = frame.replace_with.take() else {
            return;
        };
        let Some(drawing) = frame
            .drawings
            .iter()
            .find(|drawing| drawing.id() == id && !drawing.locked())
        else {
            return;
        };
        let mut changed = drawing.clone();
        let Some(Geometry::Image(image)) = changed.geometry_mut() else {
            return;
        };
        image.name.clone_from(&content.name);
        image.swap_picture(&content);
        frame.commands.push(DrawingCommand::Replace {
            id,
            drawing: changed,
        });
    }
}

/// The rectangle a picture takes when it is dropped with its top-left corner at `at`: the size it
/// starts at, scaled down to at most 40 % of the plot's width and half its height, and moved back
/// onto the plot if that would put it over an edge.
pub(super) fn placed_rect(picture: &ImageContent, at: Pos2, plot: Rect) -> Rect {
    let (width, height) = (picture.size[0].max(1.0), picture.size[1].max(1.0));
    let scale = (plot.width() * 0.4 / width)
        .min(plot.height() * 0.5 / height)
        .min(1.0);
    let size = vec2((width * scale).max(24.0), (height * scale).max(24.0));
    let left = at.x.min(plot.right() - size.x).max(plot.left());
    let top = at.y.min(plot.bottom() - size.y).max(plot.top());
    Rect::from_min_size(Pos2::new(left, top), size)
}

/// The rectangle a card takes when it is dropped with its top-left corner at `at`: its own size,
/// moved back onto the plot if that would put it over an edge.
pub(super) fn placed_card_rect(card: &LinkCard, at: Pos2, plot: Rect) -> Rect {
    let size = vec2(
        card.size[0].min(plot.width()),
        card.size[1].min(plot.height()),
    );
    let left = at.x.min(plot.right() - size.x).max(plot.left());
    let top = at.y.min(plot.bottom() - size.y).max(plot.top());
    Rect::from_min_size(Pos2::new(left, top), size)
}
