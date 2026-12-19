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
    job.halign = align.unwrap_or_else(|| ui.layout().align2()).x();
    job.keep_trailing_whitespace = true;
    for section in &mut job.sections {
        section.format.line_height = Some(line_height);
    }
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// How far past the next glyph a character's own glyph is looked for: a cluster has at most this
/// many glyphs more than it has characters.
const EXTRA_GLYPHS: usize = 2;

/// `galley` with each row holding exactly one glyph for each of its characters. Untouched when it
/// already does, which is nearly always.
pub fn one_glyph_per_char(mut galley: Arc<Galley>) -> Arc<Galley> {
    let job = Arc::clone(&galley.job);
    let text = &job.text;
    let mut paragraphs = text.split('\n');
    let mut glyphs = 0;
    let mut exact = true;
    for placed in &galley.rows {
        glyphs += placed.row.glyphs.len();
        if placed.ends_with_newline {
            exact &= paragraphs
                .next()
                .is_some_and(|p| p.chars().count() == glyphs);
            glyphs = 0;
        }
    }
    exact &= paragraphs
        .next()
        .is_none_or(|p| p.chars().count() == glyphs);
    if exact {
        return galley;
    }

    let mut paragraphs = text.split('\n');
    let mut left: Vec<char> = paragraphs.next().unwrap_or_default().chars().collect();
    let rows = &mut Arc::make_mut(&mut galley).rows;
    let count = rows.len();
    for (index, placed) in rows.iter_mut().enumerate() {
        let ends = placed.ends_with_newline;
        let row = Arc::make_mut(&mut placed.row);
        // A wrapped row keeps as many as it was given; a paragraph's last row takes the rest.
        let take = if ends || index + 1 == count {
            left.len()
        } else {
            row.glyphs.len().min(left.len())
        };
        let chars: Vec<char> = left.drain(..take).collect();
        let old = std::mem::take(&mut row.glyphs);
        let mut next = 0;
        for chr in chars {
            let found = (next..old.len())
                .take(EXTRA_GLYPHS + 1)
                .find(|&at| old[at].chr == chr);
            let mut glyph = match found.or((next < old.len()).then_some(next)) {
                Some(at) => {
                    next = at + 1;
                    old[at]
                }
                // No glyph left: a character of no width at the row's end.
                None => {
                    let Some(&last) = old.last() else { continue };
                    let mut end = last;
                    end.pos.x += end.advance_width;
                    end.advance_width = 0.0;
                    end
                }
            };
            glyph.chr = chr;
            row.glyphs.push(glyph);
        }
        if ends {
            left = paragraphs.next().unwrap_or_default().chars().collect();
        }
    }
    galley
}

#[cfg(test)]
#[path = "text_edit_tests.rs"]
mod tests;
