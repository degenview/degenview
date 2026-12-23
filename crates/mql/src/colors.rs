//! Standard MQL5 named colours (`clr*` constants). Values were measured with the MetaTrader 5
//! oracle probe (`oracle/measurements`): names and their packed `0x00BBGGRR` values, canonical
//! names first so reverse lookup returns the same name as `ColorToString(color, true)`.

pub const NAMED_COLORS: &[(&str, u32)] = &[
    ("clrAliceBlue", 0xFFF8F0),
    ("clrAntiqueWhite", 0xD7EBFA),
    ("clrAqua", 0xFFFF00),
    ("clrAquamarine", 0xD4FF7F),
    ("clrAzure", 0xFFFFF0),
    ("clrBeige", 0xDCF5F5),
    ("clrBisque", 0xC4E4FF),
    ("clrBlack", 0x000000),
    ("clrBlanchedAlmond", 0xCDEBFF),
    ("clrBlue", 0xFF0000),
    ("clrBlueViolet", 0xE22B8A),
    ("clrBrown", 0x2A2AA5),
    ("clrBurlyWood", 0x87B8DE),
    ("clrCadetBlue", 0xA09E5F),
    ("clrChartreuse", 0x00FF7F),
    ("clrChocolate", 0x1E69D2),
    ("clrCoral", 0x507FFF),
    ("clrCornflowerBlue", 0xED9564),
    ("clrCornsilk", 0xDCF8FF),
    ("clrCrimson", 0x3C14DC),
    ("clrDarkBlue", 0x8B0000),
    ("clrDarkCyan", 0x8B8B00),
    ("clrDarkGoldenrod", 0x0B86B8),
    ("clrDarkGray", 0xA9A9A9),
    ("clrDarkGreen", 0x006400),
    ("clrDarkKhaki", 0x6BB7BD),
    ("clrDarkMagenta", 0x8B008B),
    ("clrDarkOliveGreen", 0x2F6B55),
    ("clrDarkOrange", 0x008CFF),
    ("clrDarkOrchid", 0xCC3299),
    ("clrDarkRed", 0x00008B),
    ("clrDarkSalmon", 0x7A96E9),
    ("clrDarkSeaGreen", 0x8FBC8F),
    ("clrDarkSlateBlue", 0x8B3D48),
    ("clrDarkSlateGray", 0x4F4F2F),
    ("clrDarkTurquoise", 0xD1CE00),
    ("clrDarkViolet", 0xD30094),
    ("clrDeepPink", 0x9314FF),
    ("clrDeepSkyBlue", 0xFFBF00),
    ("clrDimGray", 0x696969),
    ("clrDodgerBlue", 0xFF901E),
    ("clrFireBrick", 0x2222B2),
    ("clrFloralWhite", 0xF0FAFF),
    ("clrForestGreen", 0x228B22),
    ("clrFuchsia", 0xFF00FF),
    ("clrGainsboro", 0xDCDCDC),
    ("clrGhostWhite", 0xFFF8F8),
    ("clrGold", 0x00D7FF),
    ("clrGoldenrod", 0x20A5DA),
    ("clrGray", 0x808080),
    ("clrGreen", 0x008000),
    ("clrGreenYellow", 0x2FFFAD),
    ("clrHoneydew", 0xF0FFF0),
    ("clrHotPink", 0xB469FF),
    ("clrIndianRed", 0x5C5CCD),
    ("clrIndigo", 0x82004B),
    ("clrIvory", 0xF0FFFF),
    ("clrKhaki", 0x8CE6F0),
    ("clrLavender", 0xFAE6E6),
    ("clrLavenderBlush", 0xF5F0FF),
    ("clrLawnGreen", 0x00FC7C),
    ("clrLemonChiffon", 0xCDFAFF),
    ("clrLightBlue", 0xE6D8AD),
    ("clrLightCoral", 0x8080F0),
    ("clrLightCyan", 0xFFFFE0),
    ("clrLightGoldenrod", 0xD2FAFA),
    ("clrLightGray", 0xD3D3D3),
    ("clrLightGreen", 0x90EE90),
    ("clrLightPink", 0xC1B6FF),
    ("clrLightSalmon", 0x7AA0FF),
    ("clrLightSeaGreen", 0xAAB220),
    ("clrLightSkyBlue", 0xFACE87),
    ("clrLightSlateGray", 0x998877),
    ("clrLightSteelBlue", 0xDEC4B0),
    ("clrLightYellow", 0xE0FFFF),
    ("clrLime", 0x00FF00),
    ("clrLimeGreen", 0x32CD32),
    ("clrLinen", 0xE6F0FA),
    ("clrMaroon", 0x000080),
    ("clrMediumAquamarine", 0xAACD66),
    ("clrMediumBlue", 0xCD0000),
    ("clrMediumOrchid", 0xD355BA),
    ("clrMediumPurple", 0xDB7093),
    ("clrMediumSeaGreen", 0x71B33C),
    ("clrMediumSlateBlue", 0xEE687B),
    ("clrMediumSpringGreen", 0x9AFA00),
    ("clrMediumTurquoise", 0xCCD148),
    ("clrMediumVioletRed", 0x8515C7),
    ("clrMidnightBlue", 0x701919),
    ("clrMintCream", 0xFAFFF5),
    ("clrMistyRose", 0xE1E4FF),
    ("clrMoccasin", 0xB5E4FF),
    ("clrNavajoWhite", 0xADDEFF),
    ("clrNavy", 0x800000),
    ("clrOldLace", 0xE6F5FD),
    ("clrOlive", 0x008080),
    ("clrOliveDrab", 0x238E6B),
    ("clrOrange", 0x00A5FF),
    ("clrOrangeRed", 0x0045FF),
    ("clrOrchid", 0xD670DA),
    ("clrPaleGoldenrod", 0xAAE8EE),
    ("clrPaleGreen", 0x98FB98),
    ("clrPaleTurquoise", 0xEEEEAF),
    ("clrPaleVioletRed", 0x9370DB),
    ("clrPapayaWhip", 0xD5EFFF),
    ("clrPeachPuff", 0xB9DAFF),
    ("clrPeru", 0x3F85CD),
    ("clrPink", 0xCBC0FF),
    ("clrPlum", 0xDDA0DD),
    ("clrPowderBlue", 0xE6E0B0),
    ("clrPurple", 0x800080),
    ("clrRed", 0x0000FF),
    ("clrRosyBrown", 0x8F8FBC),
    ("clrRoyalBlue", 0xE16941),
    ("clrSaddleBrown", 0x13458B),
    ("clrSalmon", 0x7280FA),
    ("clrSandyBrown", 0x60A4F4),
    ("clrSeaGreen", 0x578B2E),
    ("clrSeashell", 0xEEF5FF),
    ("clrSienna", 0x2D52A0),
    ("clrSilver", 0xC0C0C0),
    ("clrSkyBlue", 0xEBCE87),
    ("clrSlateBlue", 0xCD5A6A),
    ("clrSlateGray", 0x908070),
    ("clrSnow", 0xFAFAFF),
    ("clrSpringGreen", 0x7FFF00),
    ("clrSteelBlue", 0xB48246),
    ("clrTan", 0x8CB4D2),
    ("clrTeal", 0x808000),
    ("clrThistle", 0xD8BFD8),
    ("clrTomato", 0x4763FF),
    ("clrTurquoise", 0xD0E040),
    ("clrViolet", 0xEE82EE),
    ("clrWheat", 0xB3DEF5),
    ("clrWhite", 0xFFFFFF),
    ("clrWhiteSmoke", 0xF5F5F5),
    ("clrYellow", 0x00FFFF),
    ("clrYellowGreen", 0x32CD9A),
    ("clrCyan", 0xFFFF00),
    ("clrMagenta", 0xFF00FF),
];

/// Packed RGB components (r low byte, g middle, b high) into a colour value.
pub fn rgb(r: u32, g: u32, b: u32) -> u32 {
    (r & 0xFF) | ((g & 0xFF) << 8) | ((b & 0xFF) << 16)
}

/// Formats a colour as the `R,G,B` decimal triple.
pub fn color_rgb_text(value: u32) -> String {
    format!(
        "{},{},{}",
        value & 0xFF,
        (value >> 8) & 0xFF,
        (value >> 16) & 0xFF
    )
}

/// Looks up a named colour (case-insensitive, no trimming, as MT5 does).
pub fn color_from_name(name: &str) -> Option<u32> {
    NAMED_COLORS
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value)
}

/// Returns the canonical `clr*` name when the colour is one of the standard colours.
pub fn color_name(value: u32) -> Option<&'static str> {
    NAMED_COLORS
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .map(|(name, _)| *name)
}

/// `ColorToString` / implicit colour-to-string formatting: with `named` true, standard colours
/// print their canonical `clr*` name, otherwise `R,G,B`.
pub fn color_to_string(value: u32, named: bool) -> String {
    if named && let Some(name) = color_name(value) {
        return name.to_owned();
    }
    color_rgb_text(value)
}
