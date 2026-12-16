//! Putting a fallback font on the baseline of the interface's own font, for the scripts Inter lacks.

use eframe::egui;

pub(super) fn shifted(data: egui::FontData, y_offset_factor: f32) -> egui::FontData {
    data.tweak(egui::FontTweak {
        y_offset_factor,
        ..Default::default()
    })
}

/// How far, in em, a glyph of the font at `index` of `bytes` must move down to sit on the baseline
/// of `reference`'s glyphs when the two share a line.
///
/// egui centres each font's own line box (ascent, descent and line gap) in the line and sets its
/// glyphs from the top of that box, so two fonts agree on the baseline only when
/// `ascent - height / 2` is the same. A Chinese font's line gap is large (Hiragino Sans GB: half an
/// em), which puts its characters about 0.23 em above Inter's.
pub(super) fn baseline_offset(bytes: &[u8], index: u32, reference: &[u8]) -> Option<f32> {
    Some(centred_baseline(reference, 0)? - centred_baseline(bytes, index)?)
}

/// `ascent - line height / 2` in em, from the vertical metrics egui reads: the typographic ones when
/// the font asks for them (`USE_TYPO_METRICS`), the `hhea` ones otherwise.
fn centred_baseline(bytes: &[u8], index: u32) -> Option<f32> {
    let face = sfnt_offset(bytes, index)?;
    let table = |tag: &[u8; 4]| table_offset(bytes, face, tag);
    let units_per_em = f32::from(be_u16(bytes, table(b"head")? + 18)?);
    let hhea = table(b"hhea")?;
    let (mut ascent, mut descent, mut gap) = (
        be_i16(bytes, hhea + 4)?,
        be_i16(bytes, hhea + 6)?,
        be_i16(bytes, hhea + 8)?,
    );
    if let Some(os2) = table(b"OS/2") {
        const USE_TYPO_METRICS: u16 = 1 << 7;
        if be_u16(bytes, os2 + 62)? & USE_TYPO_METRICS != 0 {
            (ascent, descent, gap) = (
                be_i16(bytes, os2 + 68)?,
                be_i16(bytes, os2 + 70)?,
                be_i16(bytes, os2 + 72)?,
            );
        }
    }
    let (ascent, descent, gap) = (
        f32::from(ascent) / units_per_em,
        f32::from(descent) / units_per_em,
        f32::from(gap) / units_per_em,
    );
    Some(ascent - (ascent - descent + gap) / 2.0)
}

/// Where face `index` starts: 0 in a single font file, the collection's table of offsets in a `.ttc`.
fn sfnt_offset(bytes: &[u8], index: u32) -> Option<usize> {
    if bytes.get(..4)? == b"ttcf" {
        be_u32(bytes, 12 + 4 * index as usize).map(|at| at as usize)
    } else {
        (index == 0).then_some(0)
    }
}

fn table_offset(bytes: &[u8], face: usize, tag: &[u8; 4]) -> Option<usize> {
    let count = usize::from(be_u16(bytes, face + 4)?);
    (0..count).find_map(|n| {
        let record = face + 12 + 16 * n;
        (bytes.get(record..record + 4)? == tag)
            .then(|| be_u32(bytes, record + 8).map(|at| at as usize))?
    })
}

fn be_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn be_i16(bytes: &[u8], at: usize) -> Option<i16> {
    be_u16(bytes, at).map(|value| value as i16)
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
    const JETBRAINS: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMonoNL-Regular.ttf");

    /// The numbers are the fonts' own `hhea`/`OS/2` values (Inter 1984, -494 over 2048;
    /// JetBrains Mono 1020, -300, gap 0 over 1000).
    #[test]
    fn the_centred_baseline_is_read_from_the_font_tables() {
        let inter = centred_baseline(INTER, 0).expect("Inter has its tables");
        assert!((inter - 0.363_77).abs() < 1e-4, "{inter}");
        let mono = centred_baseline(JETBRAINS, 0).expect("JetBrains Mono has its tables");
        assert!((mono - 0.36).abs() < 1e-4, "{mono}");
        assert_eq!(baseline_offset(INTER, 0, INTER), Some(0.0));
        let shift = baseline_offset(JETBRAINS, 0, INTER).expect("both parse");
        assert!((shift - 0.003_77).abs() < 1e-4, "{shift}");
    }

    #[test]
    fn a_face_that_is_not_there_has_no_baseline() {
        assert_eq!(centred_baseline(INTER, 1), None);
        assert_eq!(centred_baseline(b"not a font", 0), None);
        assert_eq!(centred_baseline(&[], 0), None);
    }
}
