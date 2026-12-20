//! Every text field of the app: egui's `TextEdit` with one glyph per character in its layout.
//!
//! egui's cursor code takes a row's glyphs for its characters. egui 0.37's text layout makes more
//! glyphs than characters for right-to-left text (Arabic, Hebrew) and for vowel signs drawn in two
//! parts (Tamil, Bengali, Devanagari among others), so the cursor can land past the end of the text,
//! and deleting a word from there panics. The drawing is tessellated before a galley is handed out, so
//! the glyph list is repaired here without changing a pixel.
//!
//! Remove this once egui keeps one glyph per character itself (emilk/egui#8576); a test keeps
//! `egui::TextEdit` from being used anywhere else meanwhile.

use eframe::egui::epaint::text::{Glyph, PlacedRow};
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align2, AsIdSalt, Atoms, Color32, FontSelection, Galley, Id, IdSalt, IntoAtoms, Margin,
    TextBuffer, Ui, Vec2, text_edit::TextEditOutput,
};
use std::sync::Arc;

type Layouter<'t> = &'t mut dyn FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<Galley>;

/// `egui::TextEdit` with the builder methods the app uses. Add one here when a field needs it.
pub struct TextEdit<'t> {
    text: &'t mut dyn TextBuffer,
    multiline: bool,
    id: Option<Id>,
    id_salt: Option<IdSalt>,
    frame: Option<egui::Frame>,
    font: Option<FontSelection>,
    text_color: Option<Color32>,
    hint: Option<Atoms<'static>>,
    desired_width: Option<f32>,
    desired_rows: Option<usize>,
    margin: Option<Margin>,
    align: Option<Align2>,
    char_limit: Option<usize>,
    password: bool,
    min_size: Option<Vec2>,
    lock_focus: bool,
    layouter: Option<Layouter<'t>>,
}

impl<'t> TextEdit<'t> {
    pub fn singleline(text: &'t mut dyn TextBuffer) -> Self {
        Self::new(text, false)
    }

    pub fn multiline(text: &'t mut dyn TextBuffer) -> Self {
        Self::new(text, true)
    }

    fn new(text: &'t mut dyn TextBuffer, multiline: bool) -> Self {
        Self {
            text,
            multiline,
            id: None,
            id_salt: None,
            frame: None,
            font: None,
            text_color: None,
            hint: None,
            desired_width: None,
            desired_rows: None,
            margin: None,
            align: None,
            char_limit: None,
            password: false,
            min_size: None,
            lock_focus: false,
            layouter: None,
        }
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn id_salt(mut self, salt: impl AsIdSalt) -> Self {
        self.id_salt = Some(IdSalt::new(salt));
        self
    }

    pub fn frame(mut self, frame: egui::Frame) -> Self {
        self.frame = Some(frame);
        self
    }

    pub fn font(mut self, font: impl Into<FontSelection>) -> Self {
        self.font = Some(font.into());
        self
    }

    pub fn text_color(mut self, color: Color32) -> Self {
        self.text_color = Some(color);
        self
    }

    pub fn hint_text(mut self, hint: impl IntoAtoms<'static>) -> Self {
        self.hint = Some(hint.into_atoms());
        self
    }

    pub fn desired_width(mut self, width: f32) -> Self {
        self.desired_width = Some(width);
        self
    }

    pub fn desired_rows(mut self, rows: usize) -> Self {
        self.desired_rows = Some(rows);
        self
    }

    pub fn margin(mut self, margin: impl Into<Margin>) -> Self {
        self.margin = Some(margin.into());
        self
    }

    pub fn align(mut self, align: Align2) -> Self {
        self.align = Some(align);
        self
    }

    pub fn char_limit(mut self, limit: usize) -> Self {
        self.char_limit = Some(limit);
        self
    }

    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    pub fn min_size(mut self, size: Vec2) -> Self {
        self.min_size = Some(size);
        self
    }

    pub fn lock_focus(mut self, tab_will_indent: bool) -> Self {
        self.lock_focus = tab_will_indent;
        self
    }

    pub fn layouter(mut self, layouter: Layouter<'t>) -> Self {
        self.layouter = Some(layouter);
        self
    }

    pub fn show(self, ui: &mut Ui) -> TextEditOutput {
        let Self {
            text,
            multiline,
            id,
            id_salt,
            frame,
            font,
            text_color,
            hint,
            desired_width,
            desired_rows,
            margin,
            align,
            char_limit,
            password,
            min_size,
            lock_focus,
            mut layouter,
        } = self;
        let selection = font.clone().unwrap_or_default();
        let mut repaired = |ui: &Ui, buffer: &dyn TextBuffer, wrap_width: f32| {
            let galley = match layouter.as_mut() {
                Some(layouter) => layouter(ui, buffer, wrap_width),
                None => {
                    let text = if password {
                        std::iter::repeat_n(
                            egui::epaint::text::PASSWORD_REPLACEMENT_CHAR,
                            buffer.as_str().chars().count(),
                        )
                        .collect()
                    } else {
                        buffer.as_str().to_owned()
                    };
                    plain_layout(
                        ui, text, &selection, text_color, align, multiline, wrap_width,
                    )
                }
            };
            one_glyph_per_char(galley)
        };
        let mut field = if multiline {
            egui::TextEdit::multiline(text)
        } else {
            egui::TextEdit::singleline(text)
        };
        if let Some(id) = id {
            field = field.id(id);
        }
        if let Some(salt) = id_salt {
            field = field.id_salt(salt);
        }
        if let Some(frame) = frame {
            field = field.frame(frame);
        }
        if let Some(font) = font {
            field = field.font(font);
        }
        if let Some(color) = text_color {
            field = field.text_color(color);
        }
        if let Some(hint) = hint {
            field = field.hint_text(hint);
        }
        if let Some(width) = desired_width {
            field = field.desired_width(width);
        }
        if let Some(rows) = desired_rows {
            field = field.desired_rows(rows);
        }
        if let Some(margin) = margin {
            field = field.margin(margin);
        }
        if let Some(align) = align {
            field = field.align(align);
        }
        if let Some(limit) = char_limit {
            field = field.char_limit(limit);
        }
        if let Some(size) = min_size {
            field = field.min_size(size);
        }
        field
            .lock_focus(lock_focus)
            .password(password)
            .layouter(&mut repaired)
            .show(ui)
    }
}

impl egui::Widget for TextEdit<'_> {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        self.show(ui).response.response
    }
}

/// The layout egui gives a field that brings none of its own (`TextEdit::show`).
fn plain_layout(
    ui: &Ui,
    text: String,
    font: &FontSelection,
    color: Option<Color32>,
    align: Option<Align2>,
    multiline: bool,
    wrap_width: f32,
) -> Arc<Galley> {
    let font = font.clone().resolve(ui.style());
    let color = color
        .or(ui.visuals().override_text_color)
        .unwrap_or_else(|| ui.visuals().widgets.inactive.text_color());
    let line_height =
        ui.fonts_mut(|fonts| fonts.row_height(&font)) + ui.spacing().extra_text_line_spacing;
    let mut job = if multiline {
        LayoutJob::simple(text, font, color, wrap_width)
    } else {
        LayoutJob::simple_singleline(text, font, color)
    };
    job.halign = align.unwrap_or(Align2::LEFT_TOP).x();
    job.keep_trailing_whitespace = true;
    for section in &mut job.sections {
        section.format.line_height = Some(line_height);
    }
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// `galley` with each row holding exactly one glyph for each of its characters. Untouched when it
/// already does, which is nearly always.
pub fn one_glyph_per_char(mut galley: Arc<Galley>) -> Arc<Galley> {
    let job = Arc::clone(&galley.job);
    let mut paragraphs: Vec<&str> = vec![&job.text];
    if job.break_on_newline {
        paragraphs = job.text.split('\n').collect();
    }
    let mut paragraphs = paragraphs.into_iter();
    let mut first = 0;
    while first < galley.rows.len() {
        let rows = &galley.rows[first..];
        let end = rows
            .iter()
            .position(|row| row.ends_with_newline)
            .map_or(galley.rows.len(), |last| first + last + 1);
        let text = paragraphs.next().unwrap_or_default();
        let glyphs: usize = galley.rows[first..end]
            .iter()
            .map(|placed| placed.row.glyphs.len())
            .sum();
        if glyphs != text.chars().count() {
            let chars: Vec<char> = text.chars().collect();
            repair(&mut Arc::make_mut(&mut galley).rows[first..end], &chars);
        }
        first = end;
    }
    galley
}

/// A character's place in a repaired paragraph: the glyph it takes, and whether it only stands at
/// that glyph's end, having none of its own.
#[derive(Clone, Copy)]
struct Source {
    glyph: usize,
    after: bool,
}

/// Gives the rows of one paragraph, `chars`, one glyph for each character.
fn repair(rows: &mut [PlacedRow], chars: &[char]) {
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut row_of = Vec::new();
    for (index, placed) in rows.iter().enumerate() {
        glyphs.extend_from_slice(&placed.row.glyphs);
        row_of.resize(glyphs.len(), index);
    }
    if glyphs.is_empty() {
        return;
    }
    let sources = if chars.iter().copied().any(is_right_to_left) {
        right_to_left(&glyphs, chars.len())
    } else {
        left_to_right(&glyphs, chars)
    };
    let mut repaired: Vec<Vec<Glyph>> = rows.iter().map(|_| Vec::new()).collect();
    for (source, &chr) in sources.iter().zip(chars) {
        let mut glyph = glyphs[source.glyph];
        if source.after {
            glyph.pos.x += glyph.advance_width;
            glyph.advance_width = 0.0;
        }
        glyph.chr = chr;
        repaired[row_of[source.glyph]].push(glyph);
    }
    for (placed, glyphs) in rows.iter_mut().zip(repaired) {
        Arc::make_mut(&mut placed.row).glyphs = glyphs;
    }
}

/// Left-to-right text: every glyph of a shaped cluster carries the cluster's first character, so a
/// run of glyphs bearing one character stands for the text up to the character the next run bears.
/// A two-part vowel makes that run longer than its text.
fn left_to_right(glyphs: &[Glyph], chars: &[char]) -> Vec<Source> {
    let mut sources: Vec<Source> = Vec::with_capacity(chars.len());
    let mut at = 0;
    while at < glyphs.len() && sources.len() < chars.len() {
        let chr = glyphs[at].chr;
        let run = glyphs[at..].iter().take_while(|g| g.chr == chr).count();
        let rest = &chars[sources.len()..];
        let length = match glyphs.get(at + run) {
            Some(next) => rest
                .iter()
                .skip(1)
                .position(|&c| c == next.chr)
                .map_or(1, |found| found + 1),
            None => rest.len(),
        };
        // Syllables that begin alike share a run; each takes its share of the glyphs.
        let mut starts: Vec<usize> = (0..length).filter(|&i| i == 0 || rest[i] == chr).collect();
        if run <= length {
            starts.truncate(1);
        }
        for (cluster, &start) in starts.iter().enumerate() {
            let end = starts.get(cluster + 1).copied().unwrap_or(length);
            let from = at + run * cluster / starts.len();
            let to = at + run * (cluster + 1) / starts.len();
            sources.extend((0..end - start).map(|i| Source {
                glyph: (from + i).min(to.max(from + 1) - 1),
                after: from + i >= to,
            }));
        }
        at += run;
    }
    sources.resize(
        chars.len(),
        Source {
            glyph: glyphs.len() - 1,
            after: true,
        },
    );
    sources
}

/// Right-to-left text: the shaper gives the glyphs last character first, and epaint ends the run
/// with empty glyphs that stand for nothing. Those go, and each row keeps as many characters as it
/// draws.
fn right_to_left(glyphs: &[Glyph], length: usize) -> Vec<Source> {
    let mut surplus = glyphs.len().saturating_sub(length);
    let mut kept = Vec::with_capacity(glyphs.len());
    for (index, glyph) in glyphs.iter().enumerate().rev() {
        if surplus > 0 && glyph.advance_width == 0.0 && glyph.uv_rect.is_nothing() {
            surplus -= 1;
        } else {
            kept.push(index);
        }
    }
    let mut sources: Vec<Source> = kept
        .into_iter()
        .rev()
        .take(length)
        .map(|glyph| Source {
            glyph,
            after: false,
        })
        .collect();
    sources.resize(
        length,
        Source {
            glyph: glyphs.len() - 1,
            after: true,
        },
    );
    sources
}

fn is_right_to_left(chr: char) -> bool {
    matches!(chr,
        '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

#[cfg(test)]
#[path = "text_edit_tests.rs"]
mod tests;
