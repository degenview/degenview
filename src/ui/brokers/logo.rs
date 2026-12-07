//! Interactive Brokers' mark, the artwork the broker's own site serves, bundled into the binary so
//! the settings card draws it without a network round trip. The data sources' logos are in
//! `ui::kit::source_logo`; IBKR is not a market data source, so it has its own.

use eframe::egui::{self, Rect, Ui, Vec2};

fn image(size: f32) -> egui::Image<'static> {
    egui::Image::new(egui::include_image!(
        "../../../assets/broker_logos/interactive_brokers.png"
    ))
    .fit_to_exact_size(Vec2::splat(size))
    .corner_radius(size * 0.22)
}

/// Paints the mark into `rect`, rounded like a data source's logo.
pub(crate) fn paint(ui: &Ui, rect: Rect) {
    image(rect.width().min(rect.height())).paint_at(ui, rect);
}
