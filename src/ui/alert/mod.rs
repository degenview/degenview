//! Alert screens: center, editors, banner and chart lines.

pub mod art;
pub mod banner;
pub mod center;
pub mod editor;
pub(in crate::ui) mod lines;
pub mod pine_editor;
pub mod script_list;

use crate::model::alert::AlertAsset;
use eframe::egui::{Rect, Ui};

/// The picture of the market an alert watches: asked by its id, the ticker naming the coin.
fn alert_icon(ui: &Ui, rect: Rect, asset: &AlertAsset) {
    crate::ui::kit::ticker_icon(
        ui,
        rect,
        &asset.instrument.symbol,
        &asset.symbol,
        asset.source(),
    );
}
