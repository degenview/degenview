//! The themes the app ships. They live in code, never in storage, so an update can only improve
//! them and a user can never edit, overwrite or lose one.

use super::{AppColor, AppPalette, seeds};
use crate::i18n::tr;
use crate::model::editor_theme::Rgba;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppBuiltIn {
    Dark,
    Light,
    Midnight,
    Dracula,
    Nord,
    SolarizedDark,
    SolarizedLight,
}

impl AppBuiltIn {
    pub const ALL: [Self; 7] = [
        Self::Dark,
        Self::Light,
        Self::Midnight,
        Self::Dracula,
        Self::Nord,
        Self::SolarizedDark,
        Self::SolarizedLight,
    ];

    /// Stable for good: a saved selection and an exported theme's `base` name it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dark => "builtin.dark",
            Self::Light => "builtin.light",
            Self::Midnight => "builtin.midnight",
            Self::Dracula => "builtin.dracula",
            Self::Nord => "builtin.nord",
            Self::SolarizedDark => "builtin.solarized-dark",
            Self::SolarizedLight => "builtin.solarized-light",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.id() == id)
    }

    /// A theme's own name. Dark and Light are words and are translated; the others are names.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => tr!("Dark"),
            Self::Light => tr!("Light"),
            Self::Midnight => "Midnight",
            Self::Dracula => "Dracula",
            Self::Nord => "Nord",
            Self::SolarizedDark => "Solarized Dark",
            Self::SolarizedLight => "Solarized Light",
        }
    }

    /// Whether it is a theme for a light appearance.
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light | Self::SolarizedLight)
    }

    pub const fn color(self, key: AppColor) -> Rgba {
        match self {
            Self::Dark => dark(key),
            Self::Light => light(key),
            Self::Midnight => seeds::MIDNIGHT.color(key),
            Self::Dracula => seeds::DRACULA.color(key),
            Self::Nord => seeds::NORD.color(key),
            Self::SolarizedDark => seeds::SOLARIZED_DARK.color(key),
            Self::SolarizedLight => seeds::SOLARIZED_LIGHT.color(key),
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
        // Menus and sheets are translucent over the chart, as TradingView's are; without egui's
        // backdrop blur the chart shows through sharply, but the dimming still reads as glass.
        C::Floating => Rgba::with_alpha(0x0F1316, 235),
        C::Menu => Rgba::with_alpha(0x0F1316, 242),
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
        C::Floating => Rgba::with_alpha(0xECECEE, 235),
        C::Surface | C::Field | C::Control | C::SelectedPlate | C::Segment | C::ChartBackground => {
            WHITE
        }
        C::SurfaceSelected => Rgba::hex(0xE2E4E8),
        C::TabStrip => Rgba::hex(0xDBDCE0),
        C::Menu => Rgba::with_alpha(0xFAFAFB, 242),
        C::Popover => Rgba::hex(0xFAFAFB),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::editor_theme::contrast::contrast_ratio;

    #[test]
    fn ids_find_their_themes() {
        for theme in AppBuiltIn::ALL {
            assert_eq!(AppBuiltIn::from_id(theme.id()), Some(theme));
        }
    }

    /// Dimming an idle tab never costs legibility, and text reads on every surface it sits on.
    #[test]
    fn every_theme_is_readable() {
        use AppColor as C;
        for theme in AppBuiltIn::ALL {
            let ratio = |text, behind| contrast_ratio(theme.color(text), theme.color(behind));
            assert!(
                ratio(C::TabIdleText, C::TabStrip) >= 4.5,
                "{theme:?} idle tab"
            );
            for behind in [C::Background, C::Floating, C::Menu, C::Field] {
                assert!(ratio(C::TextPrimary, behind) >= 4.5, "{theme:?} {behind:?}");
            }
        }
    }
}
