//! Bringing a place in the text into view: what was asked for since the last frame, the scrolling
//! it takes, and the flash that shows where a jump landed.

use super::page::Page;
use super::{cursor, syntax};
use eframe::egui::{self, Align, Id, Rect, Ui, Vec2, text::CCursor};
use std::ops::Range;
use std::time::{Duration, Instant};

const FLASH: Duration = Duration::from_millis(700);
/// Lines kept in view above and below one that is scrolled to, in points.
const SURROUNDINGS: Vec2 = Vec2::new(0.0, 40.0);

/// A brief highlight of where a jump landed: the character it landed on, or the whole line.
#[derive(Clone, Copy)]
pub(super) struct Flash {
    /// The character offset the jump landed on.
    pub(super) index: usize,
    pub(super) at: Instant,
    pub(super) whole_line: bool,
}

impl Flash {
    pub(super) fn at(index: usize) -> Self {
        Self {
            index,
            at: Instant::now(),
            whole_line: false,
        }
    }

    pub(super) fn line(index: usize) -> Self {
        Self {
            whole_line: true,
            ..Self::at(index)
        }
    }

    pub(super) fn is_over(&self) -> bool {
        self.at.elapsed() >= FLASH
    }

    /// 1 when it starts, 0 when it is over; the line holds its strength before it fades.
    pub(super) fn strength(&self) -> f32 {
        let age = (self.at.elapsed().as_secs_f32() / FLASH.as_secs_f32()).clamp(0.0, 1.0);
        if self.whole_line {
            1.0 - age * age
        } else {
            1.0 - age
        }
    }
}

/// What to bring into view next frame.
#[derive(Default)]
pub(super) struct Reveal {
    /// A UTF-16 offset to move the caret to (a Problems row was clicked).
    pub(super) jump_to: Option<usize>,
    /// A match to select, as a range of characters.
    pub(super) select_to: Option<Range<usize>>,
    /// A zero-based line to centre (stepping between changes).
    pub(super) line: Option<usize>,
    /// The zero-based line a stopped script is at, to centre unless it already is in view.
    pub(super) stop: Option<usize>,
    pub(super) flash: Option<Flash>,
}

impl Reveal {
    /// Forgets what points into a text that is being replaced.
    pub(super) fn drop_positions(&mut self) {
        self.jump_to = None;
        self.select_to = None;
        self.flash = None;
    }

    /// Before the field is drawn: moves its cursor where a jump or a find step wants it, and takes
    /// what this frame has to bring into view.
    pub(super) fn begin(&mut self, ctx: &egui::Context, id: Id, source: &str) -> Targets {
        if let Some(offset) = self.jump_to.take() {
            let index = syntax::compiled_utf16_to_char_index(source, offset);
            cursor::place(ctx, id, index);
            ctx.memory_mut(|memory| memory.request_focus(id));
            self.flash = Some(Flash::at(index));
            ctx.request_repaint();
        }
        if let Some(range) = self.select_to.take() {
            // The find field keeps focus so typing refines the search; the match is selected and
            // scrolled into view.
            cursor::select(ctx, id, range.start, range.end);
            self.flash = Some(Flash::at(range.start));
            ctx.request_repaint();
        }
        Targets {
            line: self.line.take(),
            stop: self.stop.take(),
            flash: self.flash,
        }
    }

    /// Once the text is drawn: lets go of a flash that is over.
    pub(super) fn finish(&mut self) {
        if self.flash.is_some_and(|flash| flash.is_over()) {
            self.flash = None;
        }
    }
}

/// What one frame brings into view.
pub(super) struct Targets {
    line: Option<usize>,
    stop: Option<usize>,
    pub(super) flash: Option<Flash>,
}

impl Targets {
    /// Scrolls to the frame's target. egui keeps the last request of a frame, so the order here is
    /// the order of precedence, weakest first. `caret` is where the caret moved to, if it did.
    pub(super) fn scroll(&self, ui: &Ui, page: &Page, caret: Option<Rect>) {
        let centre = |rect: Rect| ui.scroll_to_rect(rect, Some(Align::Center));
        let around_line = |line: usize| {
            page.line(line).map(|row| {
                Rect::from_x_y_ranges(page.origin.x..=page.origin.x + 1.0, row)
                    .expand2(SURROUNDINGS)
            })
        };
        if let Some(target) = self
            .line
            .and_then(|line| around_line(line.min(page.last_line())))
        {
            centre(target);
        }
        if let Some(target) = self.stop.and_then(around_line)
            && !ui.clip_rect().contains_rect(target)
        {
            centre(target);
        }
        if let Some(caret) = caret {
            ui.scroll_to_rect(caret, None);
        }
        if let Some(flash) = self.flash.filter(|flash| !flash.is_over()) {
            // Only as it starts, so the text can be scrolled away while it fades.
            if flash.at.elapsed() < Duration::from_millis(40) {
                centre(
                    page.caret_rect(CCursor::new(flash.index))
                        .expand2(SURROUNDINGS),
                );
            }
            ui.ctx().request_repaint();
        }
    }
}
