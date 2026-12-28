//! What the chart's indicator controls, menus and the indicator picker ask the workspace to do.

use crate::model::overlay::{OverlayCommand, OverlayId};
use crate::model::pine::bundled::BundledIndicator;
use crate::model::pine::script::LocalScript;
use crate::model::{BuiltIn, IndicatorKey};
use crate::ui::icons::Icon;
use eframe::egui::Rect;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Add(BuiltIn),
    /// Apply a saved script to the chart, after the ones already there.
    AddScript(Arc<LocalScript>),
    /// Apply an indicator bundled with the app to the chart, after the ones already there.
    AddBundled(&'static BundledIndicator),
    ToggleVisible(IndicatorKey),
    Remove(BuiltIn),
    /// Take a script off the chart (undoable; the saved script stays).
    RemoveScript(u64),
    EmaPeriod(usize),
    /// Open the saved script an instance came from in the editor.
    OpenSource(u64),
    /// Open (or put away) a script's settings popover, pointing at the row `Rect`.
    ConfigureScript(u64, Rect),
    /// Select an indicator: a script then shows its points on the chart.
    Select(IndicatorKey),
    OpenIndicatorSettings,
    /// Open (or put away) a compared market's settings popover, pointing at its row `Rect` on
    /// the chart's overlay card.
    ConfigureOverlay(OverlayId, Rect),
    /// Change a compared market.
    Overlay(OverlayCommand),
    /// Move a compared market out of the price pane into one of its own.
    OverlayToPane(OverlayId),
}

impl BuiltIn {
    pub(in crate::ui) fn icon(self) -> Icon {
        match self {
            Self::Volume => Icon::BarChart,
            Self::Ema => Icon::ChartUptrend,
            Self::Bollinger => Icon::Bands,
            Self::TrendFlips => Icon::Cycle,
            Self::VisibleProfile | Self::SessionProfile => Icon::BarChart,
        }
    }
}
