use crate::i18n::tr;
use crate::model::editor_theme::Rgba;

/// What the theme editor lists a colour under.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppColorGroup {
    Surfaces,
    Text,
    Controls,
    Market,
    Chart,
}

impl AppColorGroup {
    pub const ALL: [Self; 5] = [
        Self::Surfaces,
        Self::Text,
        Self::Controls,
        Self::Market,
        Self::Chart,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Surfaces => tr!("Surfaces"),
            Self::Text => tr!("Text"),
            Self::Controls => tr!("Lines and controls"),
            Self::Market => tr!("Market"),
            Self::Chart => tr!("Chart"),
        }
    }

    /// Its colours, in the order they are listed.
    pub fn colors(self) -> impl Iterator<Item = AppColor> {
        AppColor::ALL
            .into_iter()
            .filter(move |color| color.group() == self)
    }
}

/// One colour of an app theme.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppColor {
    /// The app's one surface: the page, the toolbars, the side panels and the showing tab.
    Background,
    /// Sheets, dialogs and pickers over a dimmed window.
    Floating,
    Surface,
    SurfaceSelected,
    /// Behind the window's tabs.
    TabStrip,
    /// Text fields and other inset text backgrounds.
    Field,
    /// A pull-down or context menu.
    Menu,
    /// A banner or a flyout floating beside a control.
    Popover,
    TextPrimary,
    TextSecondary,
    TextTertiary,
    /// An idle tab's title and price.
    TabIdleText,
    Border,
    Separator,
    /// Gridlines of tables and small interface charts.
    Grid,
    Widget,
    WidgetHovered,
    WidgetActive,
    /// A bordered push button's or stepper's bezel.
    Control,
    /// The raised plate under a selected item.
    SelectedPlate,
    /// The chosen part of a segmented control.
    Segment,
    /// What translucent fills, hover washes and hairlines are mixed from.
    Ink,
    Accent,
    /// Rises and buys.
    Up,
    /// Falls and sells.
    Down,
    ChartBackground,
    ChartGrid,
    ChartText,
    ChartScaleLine,
    ChartCrosshair,
    /// The plate of the price and time under the crosshair.
    ChartCrosshairTag,
    ChartWatermark,
    ChartLine,
    ChartNeutralLine,
    /// What the bottom of a gradient background leans towards.
    ChartGradient,
    CandleUp,
    CandleDown,
}

impl AppColor {
    /// Whether it may be see-through: it is drawn over other things.
    pub fn translucent(self) -> bool {
        matches!(
            self,
            Self::Segment
                | Self::ChartGrid
                | Self::ChartScaleLine
                | Self::ChartCrosshair
                | Self::ChartWatermark
        )
    }

    /// `color` as this place can wear it. A see-through background would leave the window with
    /// nothing behind its text, whatever a file or a synced row says.
    pub fn fit(self, color: Rgba) -> Rgba {
        if self.translucent() {
            color
        } else {
            Rgba { a: 255, ..color }
        }
    }

    pub const COUNT: usize = 37;
    /// Every colour, in the order of [`Self::index`].
    pub const ALL: [Self; Self::COUNT] = [
        Self::Background,
        Self::Floating,
        Self::Surface,
        Self::SurfaceSelected,
        Self::TabStrip,
        Self::Field,
        Self::Menu,
        Self::Popover,
        Self::TextPrimary,
        Self::TextSecondary,
        Self::TextTertiary,
        Self::TabIdleText,
        Self::Border,
        Self::Separator,
        Self::Grid,
        Self::Widget,
        Self::WidgetHovered,
        Self::WidgetActive,
        Self::Control,
        Self::SelectedPlate,
        Self::Segment,
        Self::Ink,
        Self::Accent,
        Self::Up,
        Self::Down,
        Self::ChartBackground,
        Self::ChartGrid,
        Self::ChartText,
        Self::ChartScaleLine,
        Self::ChartCrosshair,
        Self::ChartCrosshairTag,
        Self::ChartWatermark,
        Self::ChartLine,
        Self::ChartNeutralLine,
        Self::ChartGradient,
        Self::CandleUp,
        Self::CandleDown,
    ];

    /// The name a theme file and a saved override use. Stable for good.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Floating => "floating",
            Self::Surface => "surface",
            Self::SurfaceSelected => "surfaceSelected",
            Self::TabStrip => "tabStrip",
            Self::Field => "field",
            Self::Menu => "menu",
            Self::Popover => "popover",
            Self::TextPrimary => "textPrimary",
            Self::TextSecondary => "textSecondary",
            Self::TextTertiary => "textTertiary",
            Self::TabIdleText => "tabIdleText",
            Self::Border => "border",
            Self::Separator => "separator",
            Self::Grid => "grid",
            Self::Widget => "widget",
            Self::WidgetHovered => "widgetHovered",
            Self::WidgetActive => "widgetActive",
            Self::Control => "control",
            Self::SelectedPlate => "selectedPlate",
            Self::Segment => "segment",
            Self::Ink => "ink",
            Self::Accent => "accent",
            Self::Up => "up",
            Self::Down => "down",
            Self::ChartBackground => "chartBackground",
            Self::ChartGrid => "chartGrid",
            Self::ChartText => "chartText",
            Self::ChartScaleLine => "chartScaleLine",
            Self::ChartCrosshair => "chartCrosshair",
            Self::ChartCrosshairTag => "chartCrosshairTag",
            Self::ChartWatermark => "chartWatermark",
            Self::ChartLine => "chartLine",
            Self::ChartNeutralLine => "chartNeutralLine",
            Self::ChartGradient => "chartGradient",
            Self::CandleUp => "candleUp",
            Self::CandleDown => "candleDown",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.key() == key)
    }

    pub const fn group(self) -> AppColorGroup {
        match self {
            Self::Background
            | Self::Floating
            | Self::Surface
            | Self::SurfaceSelected
            | Self::TabStrip
            | Self::Field
            | Self::Menu
            | Self::Popover => AppColorGroup::Surfaces,
            Self::TextPrimary | Self::TextSecondary | Self::TextTertiary | Self::TabIdleText => {
                AppColorGroup::Text
            }
            Self::Border
            | Self::Separator
            | Self::Grid
            | Self::Widget
            | Self::WidgetHovered
            | Self::WidgetActive
            | Self::Control
            | Self::SelectedPlate
            | Self::Segment
            | Self::Ink
            | Self::Accent => AppColorGroup::Controls,
            Self::Up | Self::Down => AppColorGroup::Market,
            Self::ChartBackground
            | Self::ChartGrid
            | Self::ChartText
            | Self::ChartScaleLine
            | Self::ChartCrosshair
            | Self::ChartCrosshairTag
            | Self::ChartWatermark
            | Self::ChartLine
            | Self::ChartNeutralLine
            | Self::ChartGradient
            | Self::CandleUp
            | Self::CandleDown => AppColorGroup::Chart,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Background => tr!("Background"),
            Self::Floating => tr!("Sheets and dialogs"),
            Self::Surface => tr!("Raised surfaces"),
            Self::SurfaceSelected => tr!("Selected row"),
            Self::TabStrip => tr!("Tab bar"),
            Self::Field => tr!("Text fields"),
            Self::Menu => tr!("Menus"),
            Self::Popover => tr!("Banners and flyouts"),
            Self::TextPrimary => tr!("Text"),
            Self::TextSecondary => tr!("Secondary text"),
            Self::TextTertiary => tr!("Faint text"),
            Self::TabIdleText => tr!("Idle tab text"),
            Self::Border => tr!("Borders"),
            Self::Separator => tr!("Separators"),
            Self::Grid => tr!("Table grid lines"),
            Self::Widget => tr!("Controls"),
            Self::WidgetHovered => tr!("Controls under the pointer"),
            Self::WidgetActive => tr!("Pressed controls"),
            Self::Control => tr!("Buttons and steppers"),
            Self::SelectedPlate => tr!("Raised selection"),
            Self::Segment => tr!("Selected segment"),
            Self::Ink => tr!("Tints and hairlines"),
            Self::Accent => tr!("Accent"),
            Self::Up => tr!("Up and buy"),
            Self::Down => tr!("Down and sell"),
            Self::ChartBackground => tr!("Chart background"),
            Self::ChartGrid => tr!("Chart grid lines"),
            Self::ChartText => tr!("Scale text"),
            Self::ChartScaleLine => tr!("Scale lines"),
            Self::ChartCrosshair => tr!("Crosshair"),
            Self::ChartCrosshairTag => tr!("Crosshair labels"),
            Self::ChartWatermark => tr!("Watermark"),
            Self::ChartLine => tr!("Line series"),
            Self::ChartNeutralLine => tr!("Neutral line"),
            Self::ChartGradient => tr!("Gradient tint"),
            Self::CandleUp => tr!("Candle up"),
            Self::CandleDown => tr!("Candle down"),
        }
    }

    /// The colour's place in a palette.
    pub const fn index(self) -> usize {
        self as usize
    }
}
