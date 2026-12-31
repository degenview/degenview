//! The buttons of a card in the grid, the same on a market chart and on a portfolio card: the star
//! that keeps it in a watchlist, the grip it is dragged by and the cross that removes it. They are
//! one group in the card's top right corner, which comes up while the pointer is on the card, like
//! the groups on the plot (`chart::buttons`).

use super::{ChartCardAction, WatchlistMembership};
use crate::i18n::tr;
use crate::ui::accessibility;
use crate::ui::chart::buttons::{self, BUTTON, CLICKABLE, GAP, PADDING};
use crate::ui::icons::Icon;
use crate::ui::theme;
use eframe::egui::{self, CursorIcon, Id, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

/// The centre of a header's first row, from the header's top. A market chart's name, the trade
/// pills beside it and this group all stand on it.
pub(in crate::ui) const TITLE_LINE: f32 = 10.0;
/// How wide the grip is.
const GRIP: f32 = 12.0;
/// Between the group and what stands left of it.
const AFTER: f32 = 4.0;

/// How far the group reaches into a header from its right edge, the gap after it included.
pub(in crate::ui) fn reach(closable: bool) -> f32 {
    width(closable) + AFTER
}

fn width(closable: bool) -> f32 {
    let cross = if closable { GAP + BUTTON } else { 0.0 };
    PADDING + BUTTON + GAP + GRIP + cross + PADDING
}

/// A card's group.
pub(in crate::ui) struct CardButtons<'a> {
    /// The card's id in the grid, which the grip drags.
    pub card: u64,
    /// Whether the card can be removed: one that cannot has no cross.
    pub closable: bool,
    pub is_favorite: bool,
    /// What a click on the star does.
    pub star_tip: &'a str,
    pub watchlists: &'a [WatchlistMembership],
    /// Whether the pointer is on the card.
    pub hovered: bool,
}

impl CardButtons<'_> {
    /// Draws the group into a header's right-to-left end and puts what it was asked for in
    /// `action`. Returns where it stands. The buttons are there for the keyboard and a screen
    /// reader while the group is not seen.
    pub fn show(&self, ui: &mut Ui, action: &mut ChartCardAction) -> Rect {
        let size = vec2(width(self.closable), BUTTON + 2.0 * PADDING);
        let (end, _) = ui.allocate_exact_size(vec2(size.x, ui.available_height()), Sense::hover());
        ui.spacing_mut().item_spacing.x = AFTER;
        let line = end.top() + TITLE_LINE;
        let pill = Rect::from_center_size(pos2(end.center().x, line), size);
        let mut left = pill.left() + PADDING;
        let mut place = |width: f32| {
            let rect = Rect::from_min_size(pos2(left, line - BUTTON / 2.0), vec2(width, BUTTON));
            left += width + GAP;
            rect
        };
        let (star, grip, cross) = (place(BUTTON), place(GRIP), place(BUTTON));

        let id = Id::unique(("card-buttons", self.card));
        let (star_id, cross_id) = (id.with("star"), id.with("cross"));
        let grip_id = Id::unique(("chart-drag", self.card));
        // Under a card being dragged the others keep still.
        let dragged = egui::DragAndDrop::payload::<u64>(ui.ctx());
        let wanted = dragged.map_or(self.hovered, |card| *card == self.card);
        let opacity = buttons::reveal(ui, id, wanted, &[star_id, grip_id, cross_id]);
        if opacity > 0.01 {
            buttons::paint_group(ui, pill, opacity);
        }

        let icon = if self.is_favorite {
            Icon::StarFill
        } else {
            Icon::Star
        };
        let star = button(ui, star, star_id, icon, self.star_tip, opacity);
        star.context_menu(|ui| self.lists(ui, action));
        action.toggle_favorite |= taken(&star, opacity);
        self.grip(ui, grip, grip_id, opacity);
        if self.closable {
            let tip = tr!("Remove Chart");
            let cross = button(ui, cross, cross_id, Icon::Xmark, tip, opacity);
            action.remove_requested |= taken(&cross, opacity);
        }
        pill
    }

    /// The star's menu: the watchlists, ticked where the card is in them.
    fn lists(&self, ui: &mut Ui, action: &mut ChartCardAction) {
        ui.label(egui::RichText::new(tr!("Add to Watchlist")).small().weak());
        for list in self.watchlists {
            let mut included = list.contains_market;
            if ui.checkbox(&mut included, &list.name).changed() {
                action.watchlist_change = Some((list.id, included));
                ui.close();
            }
        }
    }

    /// The dots a card is dragged by to another place in its grid. A handle of its own, so that a
    /// click on the card's title never moves its icon and text into egui's drag layer.
    fn grip(&self, ui: &mut Ui, rect: Rect, id: Id, opacity: f32) {
        ui.new_child(egui::UiBuilder::new().max_rect(rect))
            .dnd_drag_source(id, self.card, |ui| {
                let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
                let ink = theme::text_secondary().gamma_multiply(opacity);
                for x in [-2.0, 2.0] {
                    for y in [-4.0, 0.0, 4.0] {
                        let dot = rect.center() + Vec2::new(x, y);
                        ui.painter().circle_filled(dot, 1.0, ink);
                    }
                }
            })
            .response
            .on_hover_text(tr!("Drag to reorder charts"));
    }
}

fn button(ui: &Ui, rect: Rect, id: Id, icon: Icon, tip: &str, opacity: f32) -> Response {
    let response = ui
        .interact(rect, id, Sense::click())
        // A header is drawn over the plot, whose crosshair cursor would show here.
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    let response = accessibility::label(response, tip);
    if opacity > 0.01 {
        let lit = response.hovered() || response.has_focus();
        buttons::paint_button(ui, rect, icon, lit, true, opacity);
    }
    response
}

/// Whether a click counts: a pointer's once the group can be seen, and any the keyboard or a screen
/// reader makes, which has no place on the screen.
fn taken(button: &Response, opacity: f32) -> bool {
    button.clicked() && (opacity >= CLICKABLE || button.interact_pointer_pos().is_none())
}
