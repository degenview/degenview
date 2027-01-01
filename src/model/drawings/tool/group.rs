//! The sections of the toolbar's menus.

use crate::i18n::tr;

/// Where a tool sits in the toolbar's menus.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolGroup {
    /// The crosshair, which draws nothing.
    Pointer,
    /// The Fibonacci and Gann tile's first section.
    Fibonacci,
    Gann,
    Measure,
    Brushes,
    Arrows,
    Shapes,
    /// The trend line and the other lines: the first menu of the Lines tile.
    TrendLines,
    Channels,
    Pitchforks,
    /// Text on the chart: notes, labels, markers.
    TextNotes,
    /// Pictures and links, which need something chosen before they can be placed.
    Content,
    /// The harmonic and structural chart patterns: the first menu of the Patterns tile.
    ChartPatterns,
    ElliottWaves,
    Cycles,
    /// Positions, forecasts and the sector: the first menu of the Forecast tile.
    Forecasting,
    VolumeBased,
    Measurers,
}

impl ToolGroup {
    /// The groups listed in the brushes, arrows and shapes menu, in order.
    pub const MENU: [Self; 3] = [Self::Brushes, Self::Arrows, Self::Shapes];
    /// The groups listed in the Lines tile's menu, in order.
    pub const LINE_MENU: [Self; 3] = [Self::TrendLines, Self::Channels, Self::Pitchforks];
    /// The groups listed in the text and notes tile's menu, in order.
    pub const NOTE_MENU: [Self; 2] = [Self::TextNotes, Self::Content];
    /// The groups listed in the patterns, waves and cycles tile's menu, in order.
    pub const PATTERN_MENU: [Self; 3] = [Self::ChartPatterns, Self::ElliottWaves, Self::Cycles];
    /// The groups listed in the forecasting, volume and measurement tile's menu, in order.
    pub const FORECAST_MENU: [Self; 3] = [Self::Forecasting, Self::VolumeBased, Self::Measurers];
    /// The groups listed in the Fibonacci and Gann tile's menu, in order.
    pub const FIB_MENU: [Self; 2] = [Self::Fibonacci, Self::Gann];

    pub fn title(self) -> &'static str {
        match self {
            Self::Pointer => tr!("Cursor"),
            Self::TrendLines => tr!("Lines"),
            Self::Fibonacci => tr!("Fibonacci"),
            Self::Gann => tr!("Gann"),
            Self::Measure => tr!("Measure"),
            Self::Brushes => tr!("Brushes"),
            Self::Arrows => tr!("Arrows"),
            Self::Shapes => tr!("Shapes"),
            Self::Channels => tr!("Channels"),
            Self::Pitchforks => tr!("Pitchforks"),
            Self::TextNotes => tr!("Text and notes"),
            Self::Content => tr!("Content"),
            Self::ChartPatterns => tr!("Chart patterns"),
            Self::ElliottWaves => tr!("Elliott waves"),
            Self::Cycles => tr!("Cycles"),
            Self::Forecasting => tr!("Forecasting and measurement"),
            Self::VolumeBased => tr!("Volume-based"),
            Self::Measurers => tr!("Measurers"),
        }
    }
}
