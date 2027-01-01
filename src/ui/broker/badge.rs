//! The mark that says "this is real money". It appears wherever live trading does (the panel, the
//! ticket, the confirmation, the chart's order lines) and is never used for paper trading, so the
//! two cannot be mistaken for each other. Amber: not the buy and sell colours, and not blue.

use eframe::egui::{Color32, Sense, Ui, vec2};

use crate::trading::model::VenueKind;
use crate::ui::{kit, theme};

/// The live colour.
pub const LIVE: Color32 = kit::ORANGE;

/// The colour of a question about an order at a venue of this kind: the live one is for real money
/// alone.
pub fn tint(kind: VenueKind) -> Color32 {
    if kind.is_real_money() {
        LIVE
    } else {
        theme::text_secondary()
    }
}

/// [`rule`] where the venue moves real money, and nothing at a test one.
pub fn rule_at(ui: &mut Ui, kind: VenueKind) {
    if kind.is_real_money() {
        rule(ui);
    }
}

/// A thin rule across the top of a live surface.
pub fn rule(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme::with_alpha(LIVE, 0.7));
}
