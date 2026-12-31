//! The built-in themes past Dark and Light: a handful of colours each, and the rest mixed from
//! them the same way for all.

use super::AppColor;
use crate::model::editor_theme::Rgba;

/// What a preset theme is made of.
pub(super) struct Seeds {
    pub light: bool,
    pub background: u32,
    pub floating: u32,
    pub surface: u32,
    pub selected: u32,
    pub tab_strip: u32,
    pub field: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub text_tertiary: u32,
    pub tab_idle: u32,
    pub border: u32,
    pub grid: u32,
    pub widget: u32,
    pub hovered: u32,
    pub active: u32,
    pub accent: u32,
    pub up: u32,
    pub down: u32,
}

impl Seeds {
    pub const fn color(&self, key: AppColor) -> Rgba {
        use AppColor as C;
        let ink = if self.light { 0x000000 } else { 0xFFFFFF };
        match key {
            C::Background | C::ChartBackground => Rgba::hex(self.background),
            C::Floating | C::Popover => Rgba::hex(self.floating),
            C::Menu => Rgba::hex(if self.light {
                self.surface
            } else {
                self.floating
            }),
            C::Surface => Rgba::hex(self.surface),
            C::SurfaceSelected => Rgba::hex(self.selected),
            C::TabStrip => Rgba::hex(self.tab_strip),
            C::Field => Rgba::hex(self.field),
            C::TextPrimary => Rgba::hex(self.text),
            C::TextSecondary | C::ChartText | C::ChartNeutralLine => Rgba::hex(self.text_secondary),
            C::TextTertiary => Rgba::hex(self.text_tertiary),
            C::TabIdleText => Rgba::hex(self.tab_idle),
            C::Border | C::Separator => Rgba::hex(self.border),
            C::ChartScaleLine => Rgba::with_alpha(self.border, 0),
            C::Grid | C::ChartGrid => Rgba::hex(self.grid),
            C::Widget | C::Control => Rgba::hex(self.widget),
            C::WidgetHovered => Rgba::hex(self.hovered),
            C::WidgetActive => Rgba::hex(self.active),
            C::SelectedPlate => Rgba::hex(if self.light {
                self.surface
            } else {
                self.active
            }),
            C::Segment => {
                if self.light {
                    Rgba::hex(self.surface)
                } else {
                    Rgba::with_alpha(0xFFFFFF, 41)
                }
            }
            C::Ink => Rgba::hex(ink),
            C::Accent | C::ChartGradient => Rgba::hex(self.accent),
            C::Up | C::CandleUp => Rgba::hex(self.up),
            C::Down | C::CandleDown => Rgba::hex(self.down),
            C::ChartCrosshair => Rgba::with_alpha(self.text_secondary, 153),
            // White text is drawn on it, in every theme.
            C::ChartCrosshairTag => Rgba::hex(if self.light {
                self.text_secondary
            } else {
                self.active
            }),
            C::ChartWatermark => Rgba::with_alpha(ink, 22),
            C::ChartLine => Rgba::hex(if self.light { 0x2962FF } else { 0x4C8DFF }),
        }
    }
}

pub(super) const MIDNIGHT: Seeds = Seeds {
    light: false,
    background: 0x000000,
    floating: 0x0C0E10,
    surface: 0x0E1012,
    selected: 0x1B1F22,
    tab_strip: 0x101214,
    field: 0x08090A,
    text: 0xE6E6EA,
    text_secondary: 0x929297,
    text_tertiary: 0x5C5C61,
    tab_idle: 0x85898E,
    border: 0x24282B,
    grid: 0x1A1E21,
    widget: 0x23272A,
    hovered: 0x2F3539,
    active: 0x3B4246,
    accent: 0xBF52CB,
    up: 0x17C972,
    down: 0xF5484C,
};

/// The Dracula specification's palette.
pub(super) const DRACULA: Seeds = Seeds {
    light: false,
    background: 0x21222C,
    floating: 0x282A36,
    surface: 0x282A36,
    selected: 0x44475A,
    tab_strip: 0x191A21,
    field: 0x282A36,
    text: 0xF8F8F2,
    text_secondary: 0xB4B8D0,
    text_tertiary: 0x6272A4,
    tab_idle: 0x9CA0B8,
    border: 0x44475A,
    grid: 0x343746,
    widget: 0x44475A,
    hovered: 0x515570,
    active: 0x5E6382,
    accent: 0xBD93F9,
    up: 0x50FA7B,
    down: 0xFF5555,
};

/// Nord's Polar Night, Snow Storm and Aurora.
pub(super) const NORD: Seeds = Seeds {
    light: false,
    background: 0x2E3440,
    floating: 0x3B4252,
    surface: 0x3B4252,
    selected: 0x434C5E,
    tab_strip: 0x242933,
    field: 0x3B4252,
    text: 0xECEFF4,
    text_secondary: 0xBCC4D3,
    text_tertiary: 0x7B88A1,
    tab_idle: 0xA7B0C0,
    border: 0x4C566A,
    grid: 0x3B4252,
    widget: 0x434C5E,
    hovered: 0x4C566A,
    active: 0x5A6579,
    accent: 0xB48EAD,
    up: 0xA3BE8C,
    down: 0xBF616A,
};

pub(super) const SOLARIZED_DARK: Seeds = Seeds {
    light: false,
    background: 0x002B36,
    floating: 0x073642,
    surface: 0x073642,
    selected: 0x0E4B5A,
    tab_strip: 0x00212B,
    field: 0x073642,
    text: 0xEEE8D5,
    text_secondary: 0x93A1A1,
    text_tertiary: 0x657B83,
    tab_idle: 0x93A1A1,
    border: 0x1A4B57,
    grid: 0x0A3B47,
    widget: 0x0E4250,
    hovered: 0x165260,
    active: 0x1F6272,
    accent: 0x6C71C4,
    up: 0x859900,
    down: 0xDC322F,
};

pub(super) const SOLARIZED_LIGHT: Seeds = Seeds {
    light: true,
    background: 0xFDF6E3,
    floating: 0xEEE8D5,
    surface: 0xFFFBF0,
    selected: 0xE4DDC8,
    tab_strip: 0xE6DFC9,
    field: 0xFFFBF0,
    text: 0x073642,
    text_secondary: 0x586E75,
    text_tertiary: 0x93A1A1,
    tab_idle: 0x4F646B,
    border: 0xD6CEB5,
    grid: 0xEDE6D1,
    widget: 0xE9E2CC,
    hovered: 0xDFD8C1,
    active: 0xD5CDB5,
    accent: 0x6C71C4,
    up: 0x859900,
    down: 0xDC322F,
};
