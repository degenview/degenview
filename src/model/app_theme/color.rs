macro_rules! app_colors {
    ($($(#[$doc:meta])* $variant:ident => $key:literal,)*) => {
        /// One colour of an app theme.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum AppColor {
            $($(#[$doc])* $variant,)*
        }

        impl AppColor {
            pub const COUNT: usize = [$($key),*].len();
            /// Every colour, in the order of [`Self::index`].
            pub const ALL: [Self; Self::COUNT] = [$(Self::$variant),*];

            /// The name a theme file and a saved override use. Stable for good.
            #[allow(dead_code)]
            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => $key,)*
                }
            }

            /// The colour's place in a palette.
            pub const fn index(self) -> usize {
                self as usize
            }
        }
    };
}

app_colors! {
    /// The app's one surface: the page, the toolbars, the side panels and the showing tab.
    Background => "background",
    /// Sheets, dialogs and pickers over a dimmed window.
    Floating => "floating",
    Surface => "surface",
    SurfaceSelected => "surfaceSelected",
    /// Behind the window's tabs.
    TabStrip => "tabStrip",
    /// Text fields and other inset text backgrounds.
    Field => "field",
    /// A pull-down or context menu.
    Menu => "menu",
    /// A banner or a flyout floating beside a control.
    Popover => "popover",

    TextPrimary => "textPrimary",
    TextSecondary => "textSecondary",
    TextTertiary => "textTertiary",
    /// An idle tab's title and price.
    TabIdleText => "tabIdleText",

    Border => "border",
    Separator => "separator",
    /// Gridlines of tables and small interface charts.
    Grid => "grid",
    Widget => "widget",
    WidgetHovered => "widgetHovered",
    WidgetActive => "widgetActive",
    /// A bordered push button's or stepper's bezel.
    Control => "control",
    /// The raised plate under a selected item.
    SelectedPlate => "selectedPlate",
    /// The chosen part of a segmented control.
    Segment => "segment",
    /// What translucent fills, hover washes and hairlines are mixed from.
    Ink => "ink",
    Accent => "accent",

    /// Rises and buys.
    Up => "up",
    /// Falls and sells.
    Down => "down",

    ChartBackground => "chartBackground",
    ChartGrid => "chartGrid",
    ChartText => "chartText",
    ChartScaleLine => "chartScaleLine",
    ChartCrosshair => "chartCrosshair",
    /// The plate of the price and time under the crosshair.
    ChartCrosshairTag => "chartCrosshairTag",
    ChartWatermark => "chartWatermark",
    ChartLine => "chartLine",
    ChartNeutralLine => "chartNeutralLine",
    /// What the bottom of a gradient background leans towards.
    ChartGradient => "chartGradient",
    CandleUp => "candleUp",
    CandleDown => "candleDown",
}
