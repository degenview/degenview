//! The drawing tools: which exist, how each is placed, and which style controls it offers.
//!
//! One description for each tool ([`ToolSpec`]) answers every question about it, so the toolbar, the
//! floating toolbar, the properties dialog and the interaction layer never grow a per-tool `if`
//! ladder. The descriptions are in the file of the tool's family; the list below names every tool
//! once, with its description. Pure: no egui types.

mod channels;
mod fibonacci;
mod forecast;
mod group;
mod lines;
mod look;
mod magnet;
mod notes;
mod patterns;
mod pointer;
mod shapes;
mod spec;

pub use group::ToolGroup;
pub use magnet::MagnetMode;
pub(super) use spec::Placed;
pub use spec::{Caps, Placement, ToolSpec};

use crate::model::drawings::style::DrawingStyle;
use serde::{Deserialize, Serialize};

/// Makes [`Tool`], the list of its menus and [`Tool::spec`] of one list, so none can miss a tool.
macro_rules! tools {
    (
        in_no_menu { $($(#[$attribute:meta])* $single:ident => $single_spec:path,)+ }
        in_menus { $($tool:ident => $spec:path,)+ }
    ) => {
        /// A drawing tool armed on the tool strip. `Cursor` is the crosshair (default). A tool is
        /// saved by its name.
        #[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
        pub enum Tool {
            $($(#[$attribute])* $single,)+
            $($tool,)+
        }

        impl Tool {
            /// Every tool that lives in a flyout menu, in display order within its group.
            pub const GROUPED: [Self; [$(stringify!($tool)),+].len()] = [$(Self::$tool),+];

            pub const fn spec(self) -> ToolSpec {
                match self {
                    $(Self::$single => $single_spec,)+
                    $(Self::$tool => $spec,)+
                }
            }
        }
    };
}

tools! {
    in_no_menu {
        #[default]
        Cursor => pointer::CURSOR,
        Ruler => pointer::RULER,
    }
    in_menus {
        FibRetracement => fibonacci::FIB_RETRACEMENT,
        FibExtension => fibonacci::FIB_EXTENSION,
        FibChannel => fibonacci::FIB_CHANNEL,
        FibTimeZone => fibonacci::FIB_TIME_ZONE,
        FibSpeedFan => fibonacci::FIB_SPEED_FAN,
        FibTrendTime => fibonacci::FIB_TREND_TIME,
        FibCircles => fibonacci::FIB_CIRCLES,
        FibSpiral => fibonacci::FIB_SPIRAL,
        FibSpeedArcs => fibonacci::FIB_SPEED_ARCS,
        FibWedge => fibonacci::FIB_WEDGE,
        Pitchfan => fibonacci::PITCHFAN,
        GannBox => fibonacci::GANN_BOX,
        GannSquareFixed => fibonacci::GANN_SQUARE_FIXED,
        GannSquare => fibonacci::GANN_SQUARE,
        GannFan => fibonacci::GANN_FAN,
        TrendLine => lines::TREND_LINE,
        Ray => lines::RAY,
        InfoLine => lines::INFO_LINE,
        ExtendedLine => lines::EXTENDED_LINE,
        TrendAngle => lines::TREND_ANGLE,
        HorizontalLine => lines::HORIZONTAL_LINE,
        HorizontalRay => lines::HORIZONTAL_RAY,
        VerticalLine => lines::VERTICAL_LINE,
        Crossline => lines::CROSSLINE,
        ParallelChannel => channels::PARALLEL_CHANNEL,
        RegressionTrend => channels::REGRESSION_TREND,
        FlatChannel => channels::FLAT_CHANNEL,
        DisjointChannel => channels::DISJOINT_CHANNEL,
        Pitchfork => channels::PITCHFORK,
        SchiffPitchfork => channels::SCHIFF_PITCHFORK,
        ModifiedSchiffPitchfork => channels::MODIFIED_SCHIFF_PITCHFORK,
        InsidePitchfork => channels::INSIDE_PITCHFORK,
        Text => notes::TEXT,
        Note => notes::NOTE,
        PriceNote => notes::PRICE_NOTE,
        Pin => notes::PIN,
        Table => notes::TABLE,
        Callout => notes::CALLOUT,
        Comment => notes::COMMENT,
        PriceLabel => notes::PRICE_LABEL,
        Signpost => notes::SIGNPOST,
        FlagMark => notes::FLAG_MARK,
        Image => notes::IMAGE,
        Post => notes::POST,
        Brush => shapes::BRUSH,
        Highlighter => shapes::HIGHLIGHTER,
        ArrowMarker => shapes::ARROW_MARKER,
        Arrow => shapes::ARROW,
        ArrowMarkUp => shapes::ARROW_MARK_UP,
        ArrowMarkDown => shapes::ARROW_MARK_DOWN,
        Rectangle => shapes::RECTANGLE,
        RotatedRectangle => shapes::ROTATED_RECTANGLE,
        Path => shapes::PATH,
        Circle => shapes::CIRCLE,
        Ellipse => shapes::ELLIPSE,
        Polyline => shapes::POLYLINE,
        Triangle => shapes::TRIANGLE,
        Arc => shapes::ARC,
        Curve => shapes::CURVE,
        DoubleCurve => shapes::DOUBLE_CURVE,
        XabcdPattern => patterns::XABCD_PATTERN,
        CypherPattern => patterns::CYPHER_PATTERN,
        HeadAndShoulders => patterns::HEAD_AND_SHOULDERS,
        AbcdPattern => patterns::ABCD_PATTERN,
        TrianglePattern => patterns::TRIANGLE_PATTERN,
        ThreeDrivesPattern => patterns::THREE_DRIVES_PATTERN,
        ElliottImpulse => patterns::ELLIOTT_IMPULSE,
        ElliottCorrection => patterns::ELLIOTT_CORRECTION,
        ElliottTriangle => patterns::ELLIOTT_TRIANGLE,
        ElliottDoubleCombo => patterns::ELLIOTT_DOUBLE_COMBO,
        ElliottTripleCombo => patterns::ELLIOTT_TRIPLE_COMBO,
        CyclicLines => patterns::CYCLIC_LINES,
        TimeCycles => patterns::TIME_CYCLES,
        SineLine => patterns::SINE_LINE,
        LongPosition => forecast::LONG_POSITION,
        ShortPosition => forecast::SHORT_POSITION,
        PositionForecast => forecast::POSITION_FORECAST,
        BarsPattern => forecast::BARS_PATTERN,
        GhostFeed => forecast::GHOST_FEED,
        Sector => forecast::SECTOR,
        AnchoredVwap => forecast::ANCHORED_VWAP,
        FixedRangeVolumeProfile => forecast::FIXED_RANGE_VOLUME_PROFILE,
        AnchoredVolumeProfile => forecast::ANCHORED_VOLUME_PROFILE,
        PriceRange => forecast::PRICE_RANGE,
        DateRange => forecast::DATE_RANGE,
        DateAndPriceRange => forecast::DATE_AND_PRICE_RANGE,
    }
}

impl Tool {
    pub fn label(self) -> &'static str {
        (self.spec().label)()
    }

    pub const fn caps(self) -> Caps {
        self.spec().caps
    }

    /// Whether the tool works its shape out from the market's candles (a regression, a VWAP, a
    /// volume profile, a position or forecast, a bars pattern, a ghost feed). A script pane has no
    /// candles of its own, so these stay on the price plot.
    pub const fn reads_candles(self) -> bool {
        let caps = self.caps();
        caps.has(Caps::REGRESSION)
            || caps.has(Caps::POSITION)
            || caps.has(Caps::FORECAST)
            || caps.has(Caps::BARS)
            || caps.has(Caps::GHOST)
            || caps.has(Caps::VWAP)
            || caps.has(Caps::PROFILE)
    }

    /// The most characters of text a drawing by this tool may carry.
    pub const fn max_text(self) -> usize {
        self.spec().max_text
    }

    /// The tools of one menu group, in menu order.
    pub fn in_group(group: ToolGroup) -> impl Iterator<Item = Self> {
        Self::GROUPED
            .into_iter()
            .filter(move |tool| tool.spec().group == group)
    }

    /// The tool's own look, before the user changes it.
    pub fn default_style(self) -> DrawingStyle {
        (self.spec().style)()
    }

    /// The key that arms the tool with Alt (Option on a Mac), where TradingView has one.
    pub const fn hotkey(self) -> Option<char> {
        self.spec().hotkey
    }

    /// The tools of the Forecast tile's menu, in order.
    #[cfg(test)]
    pub fn forecast_tools() -> impl Iterator<Item = Self> {
        Self::GROUPED
            .into_iter()
            .filter(|tool| ToolGroup::FORECAST_MENU.contains(&tool.spec().group))
    }

    /// The tools of the Patterns tile's menu, in order.
    #[cfg(test)]
    pub fn pattern_tools() -> impl Iterator<Item = Self> {
        Self::GROUPED
            .into_iter()
            .filter(|tool| ToolGroup::PATTERN_MENU.contains(&tool.spec().group))
    }

    /// The tools of the Fibonacci and Gann tile's menu, in order.
    #[cfg(test)]
    pub fn fib_tools() -> impl Iterator<Item = Self> {
        Self::GROUPED
            .into_iter()
            .filter(|tool| ToolGroup::FIB_MENU.contains(&tool.spec().group))
    }

    /// The tools of the Lines tile's menu, in order.
    #[cfg(test)]
    pub fn line_tools() -> impl Iterator<Item = Self> {
        Self::GROUPED
            .into_iter()
            .filter(|tool| ToolGroup::LINE_MENU.contains(&tool.spec().group))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::chart::kind::LineDash;
    use crate::model::drawings::style::LineEnd;

    #[test]
    fn the_two_menus_list_every_tool_once_in_their_groups() {
        assert_eq!(Tool::GROUPED.len(), 86);
        for (index, tool) in Tool::GROUPED.iter().enumerate() {
            assert!(!Tool::GROUPED[..index].contains(tool), "{tool:?} repeats");
            let group = tool.spec().group;
            let menus = [
                ToolGroup::MENU.as_slice(),
                &ToolGroup::LINE_MENU,
                &ToolGroup::NOTE_MENU,
                &ToolGroup::PATTERN_MENU,
                &ToolGroup::FORECAST_MENU,
                &ToolGroup::FIB_MENU,
            ];
            assert_eq!(
                menus.iter().filter(|menu| menu.contains(&group)).count(),
                1,
                "{tool:?} is in exactly one menu"
            );
        }
        let counts = |groups: &[ToolGroup]| -> Vec<usize> {
            groups
                .iter()
                .map(|group| Tool::in_group(*group).count())
                .collect()
        };
        assert_eq!(counts(&ToolGroup::MENU), [2, 4, 10]);
        assert_eq!(counts(&ToolGroup::LINE_MENU), [9, 4, 4]);
        assert_eq!(counts(&ToolGroup::NOTE_MENU), [10, 2]);
        assert_eq!(counts(&ToolGroup::PATTERN_MENU), [6, 5, 3]);
        assert_eq!(counts(&ToolGroup::FORECAST_MENU), [6, 3, 3]);
        assert_eq!(counts(&ToolGroup::FIB_MENU), [11, 4]);
        assert_eq!(Tool::line_tools().count(), 17);
        assert_eq!(Tool::pattern_tools().count(), 14);
        assert_eq!(Tool::forecast_tools().count(), 12);
        assert_eq!(Tool::fib_tools().count(), 15);
        // The crosshair, the brush's own tile and the ruler are in no menu of theirs.
        assert!(!Tool::GROUPED.contains(&Tool::Ruler));
    }

    #[test]
    fn the_new_tools_place_as_tradingview_does() {
        let anchors = |tool: Tool| match tool.spec().placement {
            Placement::Points(count) => Some(count),
            Placement::Single => Some(1),
            _ => None,
        };
        for tool in [
            Tool::TrendLine,
            Tool::Ray,
            Tool::InfoLine,
            Tool::ExtendedLine,
            Tool::TrendAngle,
            Tool::RegressionTrend,
        ] {
            assert_eq!(anchors(tool), Some(2), "{tool:?}");
        }
        for tool in [
            Tool::HorizontalLine,
            Tool::HorizontalRay,
            Tool::VerticalLine,
            Tool::Crossline,
        ] {
            assert_eq!(anchors(tool), Some(1), "{tool:?}");
        }
        for tool in [
            Tool::ParallelChannel,
            Tool::FlatChannel,
            Tool::DisjointChannel,
            Tool::Pitchfork,
            Tool::SchiffPitchfork,
            Tool::ModifiedSchiffPitchfork,
            Tool::InsidePitchfork,
        ] {
            assert_eq!(anchors(tool), Some(3), "{tool:?}");
        }
    }

    #[test]
    fn hotkeys_are_the_documented_alt_letters() {
        let keys: Vec<(Tool, char)> = Tool::GROUPED
            .into_iter()
            .filter_map(|tool| tool.hotkey().map(|key| (tool, key)))
            .collect();
        assert_eq!(
            keys,
            [
                (Tool::FibRetracement, 'F'),
                (Tool::TrendLine, 'T'),
                (Tool::HorizontalLine, 'H'),
                (Tool::HorizontalRay, 'J'),
                (Tool::VerticalLine, 'V'),
                (Tool::Crossline, 'C'),
            ]
        );
    }

    #[test]
    fn the_new_tools_start_in_the_charting_librarys_look() {
        let ray = Tool::Ray.default_style();
        assert!(ray.extend_right && !ray.extend_left);
        let extended = Tool::ExtendedLine.default_style();
        assert!(extended.extend_left && extended.extend_right);
        let info = Tool::InfoLine.default_style();
        assert!(info.stats.always_show && info.stats.any());
        assert!(info.stats.angle && info.stats.distance && info.stats.time);
        assert!(Tool::HorizontalLine.default_style().price_labels);
        let vertical = Tool::VerticalLine.default_style();
        assert!(vertical.time_label);
        assert_eq!(
            vertical.text.orientation,
            crate::model::drawings::style::TextOrientation::Vertical
        );
        let cross = Tool::Crossline.default_style();
        assert!(cross.price_labels && cross.time_label);
        let parallel = Tool::ParallelChannel.default_style();
        assert!(parallel.middle_line.enabled && parallel.fill.enabled);
        assert_eq!(parallel.stroke.color, [41, 98, 255, 255]);
        assert_eq!(
            Tool::FlatChannel.default_style().stroke.color,
            [255, 152, 0, 255]
        );
        assert_eq!(
            Tool::DisjointChannel.default_style().stroke.color,
            [8, 153, 129, 255]
        );
        let fork = Tool::Pitchfork.default_style();
        assert_eq!(fork.stroke.color, [242, 54, 69, 255]);
        let on: Vec<f32> = fork
            .pitchfork_levels
            .iter()
            .filter(|level| level.line.enabled)
            .map(|level| level.ratio)
            .collect();
        assert_eq!(on, [0.5, 1.0]);
        // All four variants start alike: the variant is geometry, not look.
        assert_eq!(fork, Tool::InsidePitchfork.default_style());
    }

    #[test]
    fn caps_offer_each_new_tool_only_what_it_can_honour() {
        assert!(Tool::TrendLine.caps().has(Caps::TEXT) && Tool::TrendLine.caps().has(Caps::STATS));
        assert!(!Tool::TrendAngle.caps().has(Caps::ENDS));
        assert!(Tool::VerticalLine.caps().has(Caps::ORIENTATION));
        assert!(Tool::VerticalLine.caps().has(Caps::TIME_LABEL));
        assert!(!Tool::VerticalLine.caps().has(Caps::PRICE_LABELS));
        assert!(Tool::HorizontalLine.caps().has(Caps::PRICE_LABELS));
        assert!(!Tool::HorizontalLine.caps().has(Caps::EXTEND));
        assert!(Tool::RegressionTrend.caps().has(Caps::REGRESSION));
        assert!(!Tool::RegressionTrend.caps().has(Caps::TEXT));
        assert!(
            Tool::Pitchfork.caps().has(Caps::LEVELS) && !Tool::Pitchfork.caps().has(Caps::TEXT)
        );
        assert!(Tool::ParallelChannel.caps().has(Caps::MIDDLE_LINE));
        assert!(Tool::ParallelChannel.caps().has(Caps::LEVELS));
        assert!(Tool::Crossline.caps().has(Caps::TIME_LABEL));
        assert!(Caps::STROKE.without(Caps::WIDTH).has(Caps::COLOR));
        assert!(!Caps::STROKE.without(Caps::WIDTH).has(Caps::WIDTH));
    }

    #[test]
    fn every_tool_has_a_label_and_a_default_style_in_range() {
        for tool in Tool::GROUPED {
            assert!(!tool.label().is_empty());
            let style = tool.default_style();
            assert_eq!(style, style.sanitized(), "{tool:?}");
        }
    }

    #[test]
    fn caps_say_what_each_tool_offers() {
        assert!(Tool::Rectangle.caps().has(Caps::FILL));
        assert!(Tool::Rectangle.caps().has(Caps::MIDDLE_LINE));
        assert!(Tool::Rectangle.caps().has(Caps::EXTEND));
        assert!(!Tool::Triangle.caps().has(Caps::TEXT));
        assert!(Tool::Arrow.caps().has(Caps::STATS));
        assert!(!Tool::Arrow.caps().has(Caps::FILL));
        // The marks are colour and text only: their size is fixed.
        assert!(Tool::ArrowMarkUp.caps().has(Caps::COLOR));
        assert!(!Tool::ArrowMarkUp.caps().has(Caps::WIDTH));
        assert!(Tool::Cursor.caps().is_empty());
        assert!(!Caps::NONE.has(Caps::NONE));
    }

    #[test]
    fn placement_counts_match_the_documented_anchor_numbers() {
        let points = |tool: Tool| match tool.spec().placement {
            Placement::Points(count) => Some(count),
            _ => None,
        };
        assert_eq!(points(Tool::Rectangle), Some(2));
        assert_eq!(points(Tool::RotatedRectangle), Some(3));
        assert_eq!(points(Tool::Triangle), Some(3));
        assert_eq!(points(Tool::Curve), Some(3));
        assert_eq!(points(Tool::DoubleCurve), Some(4));
        assert_eq!(
            Tool::Polyline.spec().placement,
            Placement::Open { closable: true }
        );
        assert_eq!(
            Tool::Path.spec().placement,
            Placement::Open { closable: false }
        );
        assert_eq!(Tool::Highlighter.spec().placement, Placement::Freehand);
    }

    #[test]
    fn the_magnet_cycles_and_the_invert_key_flips_it() {
        assert_eq!(MagnetMode::Off.next(), MagnetMode::Weak);
        assert_eq!(MagnetMode::Weak.next(), MagnetMode::Strong);
        assert_eq!(MagnetMode::Strong.next(), MagnetMode::Off);
        assert_eq!(MagnetMode::Off.inverted(false), MagnetMode::Off);
        assert_eq!(MagnetMode::Off.inverted(true), MagnetMode::Weak);
        assert_eq!(MagnetMode::Strong.inverted(true), MagnetMode::Off);
        assert_eq!(MagnetMode::Weak.inverted(false), MagnetMode::Weak);
    }

    #[test]
    fn defaults_follow_the_documented_colours() {
        assert_eq!(
            Tool::Brush.default_style().stroke.color,
            [255, 159, 10, 255]
        );
        assert_eq!(
            Tool::ArrowMarkUp.default_style().stroke.color,
            [8, 153, 129, 255]
        );
        assert_eq!(
            Tool::ArrowMarkDown.default_style().stroke.color,
            [204, 47, 60, 255]
        );
        assert_eq!(Tool::Highlighter.default_style().stroke.width, 20.0);
        assert!(Tool::Rectangle.default_style().fill.enabled);
        assert!(!Tool::Curve.default_style().fill.enabled);
        assert_eq!(Tool::Arrow.default_style().head_end, LineEnd::Arrow);
        assert_eq!(
            Tool::Rectangle.default_style().middle_line.dash,
            LineDash::Dashed
        );
    }
}
