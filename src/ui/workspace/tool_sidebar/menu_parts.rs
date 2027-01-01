//! What the cursor menu and the tool menus share: the star's place at the end of a row, the width
//! of a name, and where the keyboard lands when a menu opens.

use crate::ui::kit;
use eframe::egui::{Color32, Id, Rect, Response, Ui, Vec2, pos2};

/// The star's target at the right end of a row: a little larger than the glyph, so it is easy to
/// hit and cannot be mistaken for the row.
pub const STAR_TARGET: f32 = 24.0;
/// How wide a menu row draws its star.
pub const ROW_STAR: f32 = 14.0;

/// Where the star of the menu row in `rect` takes clicks: its right end.
pub fn row_star_target(rect: Rect) -> Rect {
    Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.center().y),
        Vec2::splat(STAR_TARGET),
    )
}

/// How wide `name` is in a row.
pub fn name_width(ui: &Ui, name: &str) -> f32 {
    kit::galley(
        ui,
        name,
        kit::size::BODY,
        kit::REGULAR,
        Color32::PLACEHOLDER,
        f32::INFINITY,
    )
    .size()
    .x
}

/// Puts the keyboard on one row of a menu, once for each time the menu opens.
#[derive(Clone, Copy)]
pub struct Landing(Id);

impl Landing {
    /// `id` names the menu.
    pub const fn new(id: Id) -> Self {
        Self(id)
    }

    /// Gives `row` the keyboard, unless a row already had it since the menu opened.
    pub fn land(self, ui: &Ui, row: &Response) {
        let landed = ui.data(|data| data.get_temp::<bool>(self.0).unwrap_or(false));
        if !landed {
            row.request_focus();
            ui.data_mut(|data| data.insert_temp(self.0, true));
        }
    }

    /// A row was picked and the menu closes: the next opening places the keyboard again.
    pub fn reset(self, ui: &Ui) {
        ui.data_mut(|data| data.remove::<bool>(self.0));
    }

    /// Call once every row is drawn: when nothing took the focus, the next opening may place it
    /// again.
    pub fn settle(self, ui: &Ui) {
        if !ui.ctx().memory(|memory| memory.focused().is_some()) {
            self.reset(ui);
        }
    }
}
