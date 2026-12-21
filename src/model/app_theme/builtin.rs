//! The themes the app ships. They live in code, never in storage, so an update can only improve
//! them and a user can never edit, overwrite or lose one.

use super::{AppColor, AppPalette};
use crate::model::editor_theme::Rgba;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppBuiltIn {
    Dark,
    Light,
}

// `ALL` and `is_light` are what the theme picker reads.
#[allow(dead_code)]
impl AppBuiltIn {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    /// Whether it is a theme for a light appearance.
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light)
    }

    pub const fn color(self, key: AppColor) -> Rgba {
        match self {
            Self::Dark => dark(key),
            Self::Light => light(key),
        }
    }

    pub fn palette(self) -> AppPalette {
        AppPalette::from_fn(|key| self.color(key))
    }
}

const WHITE: Rgba = Rgba::hex(0xFFFFFF);

const fn dark(key: AppColor) -> Rgba {
    use AppColor as C;
    match key {
        C::Background => Rgba::hex(0x0A0D0F),
        C::Floating | C::Menu => Rgba::hex(0x0F1316),
        C::Surface => Rgba::hex(0x141A1C),
        C::SurfaceSelected => Rgba::hex(0x22292C),
        C::TabStrip => Rgba::hex(0x040607),
        C::Field => Rgba::hex(0x0E1315),
        C::Popover => Rgba::hex(0x21282C),
        C::TextPrimary => Rgba::hex(0xEBEBF0),
        C::TextSecondary | C::ChartText => Rgba::hex(0x98989D),
        C::TextTertiary => Rgba::hex(0x626266),
        C::TabIdleText => Rgba::hex(0x7D8186),
        C::Border | C::Separator => Rgba::hex(0x2C3539),
        C::ChartScaleLine => Rgba::hex(0x394449),
        C::Grid => Rgba::hex(0x242C30),
        // The "Default Dark" chart template's background, grid and scales.
        C::ChartGrid => Rgba::with_alpha(0x5A6970, 110),
        C::Widget => Rgba::hex(0x333D42),
        C::WidgetHovered => Rgba::hex(0x414C51),
        C::WidgetActive => Rgba::hex(0x4D585E),
        C::Control => Rgba::hex(0x31383C),
        C::SelectedPlate => Rgba::hex(0x4A5358),
        C::Segment => Rgba::with_alpha(0xFFFFFF, 41),
        C::Ink => WHITE,
        C::Accent => Rgba::hex(0xBF52CB),
        C::Up => Rgba::hex(0x17C972),
        C::Down => Rgba::hex(0xF5484C),
        C::ChartBackground => Rgba::hex(0x0C1012),
        C::ChartCrosshair => Rgba::with_alpha(0x878787, 153),
        C::ChartCrosshairTag => Rgba::hex(0x4F4F4F),
        C::ChartWatermark => Rgba::with_alpha(0xFFFFFF, 22),
        C::ChartLine => Rgba::hex(0x4C8DFF),
        C::ChartNeutralLine => Rgba::hex(0xA0A6B2),
        C::ChartGradient => Rgba::hex(0x0A84FF),
        C::CandleUp => Rgba::hex(0x089981),
        C::CandleDown => Rgba::hex(0xF23645),
    }
}

/// macOS's light system colours: `windowBackgroundColor`, white content, `labelColor` at the
/// secondary and tertiary opacities over white.
const fn light(key: AppColor) -> Rgba {
    use AppColor as C;
    match key {
        C::Background => Rgba::hex(0xF6F6F7),
        C::Floating => Rgba::hex(0xECECEE),
        C::Surface | C::Field | C::Control | C::SelectedPlate | C::Segment | C::ChartBackground => {
            WHITE
        }
        C::SurfaceSelected => Rgba::hex(0xE2E4E8),
        C::TabStrip => Rgba::hex(0xDBDCE0),
        C::Menu | C::Popover => Rgba::hex(0xFAFAFB),
        C::TextPrimary => Rgba::hex(0x1D1D1F),
        C::TextSecondary | C::ChartText => Rgba::hex(0x6E6E73),
        C::TextTertiary => Rgba::hex(0xAAAAAF),
        C::TabIdleText => Rgba::hex(0x58585E),
        C::Border | C::ChartScaleLine => Rgba::hex(0xD0D1D5),
        C::Separator => Rgba::hex(0xDADBDE),
        C::Grid | C::ChartGrid => Rgba::hex(0xECEDF0),
        C::Widget => Rgba::hex(0xE4E5E8),
        C::WidgetHovered => Rgba::hex(0xDADBDF),
        C::WidgetActive => Rgba::hex(0xCED0D4),
        C::Ink => Rgba::hex(0x000000),
        C::Accent => Rgba::hex(0xBF52CB),
        C::Up => Rgba::hex(0x17C972),
        C::Down => Rgba::hex(0xF5484C),
        C::ChartCrosshair => Rgba::with_alpha(0x878787, 153),
        C::ChartCrosshairTag => Rgba::hex(0x4F4F4F),
        C::ChartWatermark => Rgba::with_alpha(0x000000, 22),
        C::ChartLine => Rgba::hex(0x2962FF),
        C::ChartNeutralLine => Rgba::hex(0x787E8A),
        C::ChartGradient => Rgba::hex(0x0A84FF),
        C::CandleUp => Rgba::hex(0x089981),
        C::CandleDown => Rgba::hex(0xF23645),
    }
}
