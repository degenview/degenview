//! Every text field of the app: egui's `TextEdit` with a right-click menu ([`menu`]) and one glyph
//! per character in its layout.
//!
//! egui's cursor code takes a row's glyphs for its characters. egui 0.37's text layout makes more
//! glyphs than characters for right-to-left text (Arabic, Hebrew) and for vowel signs drawn in two
//! parts (Tamil, Bengali, Devanagari among others), so the cursor can land past the end of the text,
//! and deleting a word from there panics. The drawing is tessellated before a galley is handed out, so
//! the glyph list is repaired here without changing a pixel.
//!
//! Remove this once egui keeps one glyph per character itself (emilk/egui#8576); a test keeps
//! `egui::TextEdit` from being used anywhere else meanwhile.

pub(crate) mod menu;

use eframe::egui::cache::FramePublisher;
use eframe::egui::epaint::text::{Glyph, PlacedRow, TextFormat};
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align2, AsIdSalt, Atoms, Color32, Context, FontSelection, Galley, Id, IdSalt, IntoAtoms,
    Margin, SurrenderFocusOn, TextBuffer, Ui, Vec2,
    text_edit::{TextEditOutput, TextEditState},
};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation as _;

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
    own_menu: bool,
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
            own_menu: false,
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

    /// The caller draws the field's right-click menu itself.
    pub fn own_context_menu(mut self) -> Self {
        self.own_menu = true;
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
            own_menu,
        } = self;
        let editable = text.is_mutable() && ui.is_enabled();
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
            one_glyph_per_char(ui.ctx(), galley)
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
        // The id egui will give the field, asked for before it is drawn so that the selection a
        // right press is about to take can be given back.
        let field_id = id.unwrap_or_else(|| match id_salt {
            Some(salt) => ui.make_persistent_id(salt),
            None => ui.next_auto_id(),
        });
        let before =
            TextEditState::load(ui.ctx(), field_id).and_then(|state| state.cursor.char_range());
        // While the field's menu is open, a click on it must not take the keyboard from the field:
        // one that commits when it is left would be gone before the row ran.
        let surrender_on = (!own_menu && menu::is_open(ui.ctx(), field_id)).then(|| {
            ui.ctx().options_mut(|options| {
                std::mem::replace(
                    &mut options.input_options.surrender_focus_on,
                    SurrenderFocusOn::Never,
                )
            })
        });
        let output = field
            .lock_focus(lock_focus)
            .password(password)
            .layouter(&mut repaired)
            .show(ui);
        if let Some(surrender_on) = surrender_on {
            ui.ctx()
                .options_mut(|options| options.input_options.surrender_focus_on = surrender_on);
        }
        menu::keep_selection(ui, &output, before);
        if !own_menu {
            let field = menu::Field {
                editable,
                secret: password,
            };
            menu::show(ui, &output, field);
        }
        output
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

/// Repaired galleys by the address of the one egui laid out, which is kept with them so that the
/// address stays its own. A field asks every frame.
type Repairs = FramePublisher<usize, (Arc<Galley>, Arc<Galley>)>;

/// `galley` with each row holding exactly one glyph for each of its characters. Untouched when it
/// already does, which is nearly always.
pub fn one_glyph_per_char(ctx: &Context, galley: Arc<Galley>) -> Arc<Galley> {
    let key = Arc::as_ptr(&galley) as usize;
    let held = ctx.memory_mut(|memory| {
        let repairs = memory.caches.cache::<Repairs>();
        repairs.get(&key).map(|(_, repaired)| Arc::clone(repaired))
    });
    let repaired = held.unwrap_or_else(|| repair_paragraphs(ctx, Arc::clone(&galley)));
    if !Arc::ptr_eq(&repaired, &galley) {
        ctx.memory_mut(|memory| {
            let value = (galley, Arc::clone(&repaired));
            memory.caches.cache::<Repairs>().set(key, value);
        });
    }
    repaired
}

/// Repairs each paragraph of `galley` that has more glyphs than characters.
fn repair_paragraphs(ctx: &Context, mut galley: Arc<Galley>) -> Arc<Galley> {
    let job = Arc::clone(&galley.job);
    let mut paragraphs: Vec<&str> = vec![&job.text];
    if job.break_on_newline {
        paragraphs = job.text.split('\n').collect();
    }
    let mut paragraphs = paragraphs.into_iter();
    let (mut first, mut start) = (0, 0);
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
            let rows = &mut Arc::make_mut(&mut galley).rows[first..end];
            repair(ctx, rows, &job, start..start + text.len());
        }
        first = end;
        start += text.len() + 1;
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

/// A stretch of a paragraph that epaint shapes by itself: a word in one direction and one format.
struct Piece<'a> {
    text: &'a str,
    format: &'a TextFormat,
    /// The glyphs it makes, asked of epaint.
    glyphs: usize,
}

/// The longest word whose syllables are measured in place; each takes a layout of all before it.
const LONGEST_MEASURED_WORD: usize = 64;

/// Gives the rows of one paragraph, `job.text[range]`, one glyph for each character.
fn repair(ctx: &Context, rows: &mut [PlacedRow], job: &LayoutJob, range: Range<usize>) {
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut row_of = Vec::new();
    for (index, placed) in rows.iter().enumerate() {
        glyphs.extend_from_slice(&placed.row.glyphs);
        row_of.resize(glyphs.len(), index);
    }
    if glyphs.is_empty() {
        return;
    }
    let count = |text: &str, format: &TextFormat| {
        let mut alone = LayoutJob::single_section(text.to_owned(), format.clone());
        alone.break_on_newline = job.break_on_newline;
        let galley = ctx.fonts_mut(|fonts| fonts.layout_job(alone));
        galley.rows.iter().map(|row| row.row.glyphs.len()).sum()
    };
    let chars = &job.text[range.clone()];
    let mut pieces = pieces(job, range);
    for piece in &mut pieces {
        piece.glyphs = count(piece.text, piece.format);
    }
    let sources = if pieces.iter().map(|piece| piece.glyphs).sum::<usize>() == glyphs.len() {
        let mut sources: Vec<Source> = Vec::new();
        let mut from: usize = 0;
        for piece in &pieces {
            if piece.glyphs == 0 {
                // Characters epaint draws nothing for stand after the glyph before them.
                let before = Source {
                    glyph: from.saturating_sub(1),
                    after: from > 0,
                };
                sources.extend(piece.text.chars().map(|_| before));
                continue;
            }
            let block = &glyphs[from..from + piece.glyphs];
            let placed = place(piece, block, &count);
            sources.extend(placed.into_iter().map(|source| Source {
                glyph: from + source.glyph,
                ..source
            }));
            from += piece.glyphs;
        }
        sources
    } else {
        // The pieces do not add up to the paragraph: keep its glyphs in order.
        in_order((0..glyphs.len()).collect(), chars.chars().count())
    };
    let mut repaired: Vec<Vec<Glyph>> = rows.iter().map(|_| Vec::new()).collect();
    for (source, chr) in sources.iter().zip(chars.chars()) {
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

/// The paragraph `job.text[range]` cut where epaint's shaping cannot reach across: at formats,
/// whitespace and a change of direction.
fn pieces(job: &LayoutJob, range: Range<usize>) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    for section in &job.sections {
        let from = section.byte_range.start.0.max(range.start);
        let to = section.byte_range.end.0.min(range.end);
        if from >= to {
            continue;
        }
        let text = &job.text[from..to];
        let mut start = 0;
        let mut before: Option<(bool, bool)> = None;
        for (at, grapheme) in text.grapheme_indices(true) {
            let kind = (
                grapheme.starts_with(char::is_whitespace),
                grapheme.chars().any(is_right_to_left),
            );
            if before.is_some_and(|before| before.0 || kind.0 || before.1 != kind.1) {
                pieces.push(&text[start..at]);
                start = at;
            }
            before = Some(kind);
        }
        pieces.push(&text[start..]);
    }
    let formats = |piece: &str| {
        let at = piece.as_ptr() as usize - job.text.as_ptr() as usize;
        let section = job
            .sections
            .iter()
            .find(|section| section.byte_range.end.0 > at);
        section.map(|section| &section.format)
    };
    pieces
        .into_iter()
        .filter_map(|text| {
            Some(Piece {
                text,
                format: formats(text)?,
                glyphs: 0,
            })
        })
        .collect()
}

/// Which of its `glyphs` each character of `piece` takes.
fn place(
    piece: &Piece<'_>,
    glyphs: &[Glyph],
    count: &dyn Fn(&str, &TextFormat) -> usize,
) -> Vec<Source> {
    let length = piece.text.chars().count();
    if glyphs.len() == length {
        return in_order((0..length).collect(), length);
    }
    if piece.text.chars().any(is_right_to_left) {
        // The shaper gives the glyphs last character first, and epaint ends the run with empty
        // glyphs that stand for nothing. Those go.
        let mut surplus = glyphs.len().saturating_sub(length);
        let mut kept = Vec::new();
        for (index, glyph) in glyphs.iter().enumerate().rev() {
            if surplus > 0 && glyph.advance_width == 0.0 && glyph.uv_rect.is_nothing() {
                surplus -= 1;
            } else {
                kept.push(index);
            }
        }
        kept.reverse();
        return in_order(kept, length);
    }
    // Left to right, each syllable starts after the glyphs of the word before it: a two-part vowel
    // makes more of them than it has characters.
    let syllables: Vec<(usize, &str)> = piece.text.grapheme_indices(true).collect();
    let measured = syllables.len() <= LONGEST_MEASURED_WORD;
    let mut sources = Vec::with_capacity(length);
    let mut from = 0;
    for (index, &(at, syllable)) in syllables.iter().enumerate() {
        let to = if index + 1 == syllables.len() {
            glyphs.len()
        } else if measured {
            count(&piece.text[..at + syllable.len()], piece.format)
        } else {
            from + count(syllable, piece.format)
        };
        let to = to.clamp(from + 1, glyphs.len().max(from + 1));
        let own = (from..to.min(glyphs.len())).collect();
        sources.extend(in_order(own, syllable.chars().count()));
        from = to.min(glyphs.len() - 1);
    }
    sources
}

/// `length` characters on the glyphs `own`, one each; characters without one stand after the last.
fn in_order(own: Vec<usize>, length: usize) -> Vec<Source> {
    let last = own.last().copied().unwrap_or_default();
    let spare = std::iter::repeat(Source {
        glyph: last,
        after: true,
    });
    let own = own.into_iter().map(|glyph| Source {
        glyph,
        after: false,
    });
    own.chain(spare).take(length).collect()
}

fn is_right_to_left(chr: char) -> bool {
    matches!(chr,
        '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

#[cfg(test)]
mod tests;
