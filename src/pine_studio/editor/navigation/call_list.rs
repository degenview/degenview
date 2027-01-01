//! The list of the lines that call a function, opened by ⌘-clicking its declaration or by "Find
//! Usages".

use crate::i18n::{tr, tr_n};
use crate::model::editor_theme::SurfaceColor;
use crate::pine_studio::editor::call_sites::CallSite;
use crate::pine_studio::editor::{EditorState, text_hash};
use crate::ui::editor_appearance::{Appearance, EditorFont};
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Margin, Modifiers, Painter, Pos2, Rect, Sense, Stroke,
    Ui, Vec2,
};

/// Rows the list shows before it scrolls.
const CALL_ROWS: usize = 10;
const CALL_ROW_HEIGHT: f32 = 28.0;
const CALL_PADDING: f32 = 6.0;

/// The list of calls, where the click was, and the text it was made for (any other text drops it).
pub(super) struct CallList {
    at: Pos2,
    /// The function the calls are of, for the header.
    name: String,
    sites: Vec<CallSite>,
    source_hash: u64,
    /// The row the keyboard (or the pointer) is on.
    selected: usize,
    /// The list scrolls to the selected row on the next frame (after a key).
    scroll_to_selected: bool,
    /// Where the list was drawn last frame: a press outside it closes it.
    rect: Option<Rect>,
    /// Esc and Enter, taken before the text field could see them and acted on when it is drawn.
    escape: bool,
    enter: bool,
}

impl EditorState {
    /// What ⌘-clicking a declaration does with the calls found: one call is jumped to, several are
    /// listed at the click.
    pub(in crate::pine_studio::editor) fn open_call_list(
        &mut self,
        ctx: &egui::Context,
        at: Pos2,
        name: String,
        sites: Vec<CallSite>,
    ) {
        match sites.as_slice() {
            [only] => self.go_to_range(ctx, only.range.clone()),
            _ => {
                self.carets.clear();
                self.nav.calls = Some(CallList {
                    at,
                    name,
                    sites,
                    source_hash: text_hash(&self.source),
                    selected: 0,
                    scroll_to_selected: false,
                    rect: None,
                    escape: false,
                    enter: false,
                });
            }
        }
    }

    /// Closes the call list (tests).
    #[cfg(test)]
    pub fn nav_clear_calls(&mut self) {
        self.nav.calls = None;
    }

    /// The rows of the call list, as shown (tests).
    #[cfg(test)]
    pub fn call_list_rows(&self) -> Vec<String> {
        self.nav
            .calls
            .as_ref()
            .map(|list| list.sites.iter().map(CallSite::label).collect())
            .unwrap_or_default()
    }
}

/// ↑ ↓ Home End Enter and Esc while the call list is open. Taken before the text field is drawn, so
/// the caret does not move and Enter types nothing; `call_list` acts on them.
pub(in crate::pine_studio::editor) fn call_list_keys(ctx: &egui::Context, state: &mut EditorState) {
    let Some(list) = state.nav.calls.as_mut() else {
        return;
    };
    let (escape, up, down, home, end, enter) = ctx.input_mut(|input| {
        let none = Modifiers::NONE;
        (
            input.consume_key(none, Key::Escape),
            input.consume_key(none, Key::ArrowUp),
            input.consume_key(none, Key::ArrowDown),
            input.consume_key(none, Key::Home),
            input.consume_key(none, Key::End),
            input.consume_key(none, Key::Enter),
        )
    });
    let last = list.sites.len().saturating_sub(1);
    let before = list.selected;
    if up {
        list.selected = list.selected.saturating_sub(1);
    }
    if down {
        list.selected = (list.selected + 1).min(last);
    }
    if home {
        list.selected = 0;
    }
    if end {
        list.selected = last;
    }
    list.scroll_to_selected |= list.selected != before;
    list.escape |= escape;
    list.enter |= enter;
}

/// The list of calls opened by ⌘-clicking a declaration: one row per calling line, its number and
/// the start of its code with the called name emphasised. ↑ ↓ Home End move, Enter or a click goes
/// there. Esc, a press anywhere outside it, scrolling away, losing the window's focus or any edit
/// closes it; the press that closed it still reaches whatever it was aimed at.
pub(in crate::pine_studio::editor) fn call_list(
    ui: &Ui,
    state: &mut EditorState,
    look: &Appearance,
    code: &EditorFont,
) {
    let ctx = ui.ctx();
    let Some(mut list) = state.nav.calls.take() else {
        return;
    };
    if list.source_hash != text_hash(&state.source) || list.dismissed(ctx) {
        return;
    }
    let style = Style::new(ui, look, code, &list.sites);
    let entered = std::mem::take(&mut list.enter).then_some(list.selected);
    let shown = egui::Area::new(Id::unique("script-call-list"))
        .order(egui::Order::Foreground)
        .fixed_pos(list.at + Vec2::new(0.0, 10.0))
        .show(ctx, |ui| {
            kit::menu_frame()
                .inner_margin(Margin::same(CALL_PADDING as i8))
                .show(ui, |ui| {
                    ui.set_width(style.width);
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    header(ui, &list, &style);
                    ui.add_space(4.0);
                    let clicked = rows(ui, &mut list, &style);
                    ui.add_space(4.0);
                    footer(ui, &style);
                    clicked
                })
                .inner
        });
    list.scroll_to_selected = false;
    list.rect = Some(shown.response.rect);
    let chosen = shown.inner.or(entered);
    match chosen.and_then(|index| list.sites.get(index)) {
        Some(site) => state.go_to_range(ctx, site.range.clone()),
        None => state.nav.calls = Some(list),
    }
}

impl CallList {
    /// Esc was pressed, or the person turned to something else.
    fn dismissed(&self, ctx: &egui::Context) -> bool {
        let outside = |position: Option<Pos2>| {
            self.rect
                .zip(position)
                .is_some_and(|(rect, position)| !rect.contains(position))
        };
        self.escape
            || ctx.input(|input| {
                !input.focused
                    || (input.pointer.any_pressed() && outside(input.pointer.interact_pos()))
                    || (input.smooth_scroll_delta != Vec2::ZERO
                        && outside(input.pointer.hover_pos()))
            })
    }
}

/// The function a call sits in, the same words measured and drawn.
fn in_context(context: &str) -> String {
    tr!("in {context}", context = context)
}

/// The list's fonts, colours and widths, which follow from its rows.
struct Style {
    /// The code of a row.
    mono: FontId,
    /// Its line number.
    small: FontId,
    /// What is said around the code.
    hint: FontId,
    number: Color32,
    number_width: f32,
    /// Of the header, the rows and the footer alike.
    width: f32,
}

impl Style {
    fn new(ui: &Ui, look: &Appearance, code: &EditorFont, sites: &[CallSite]) -> Self {
        let scale = code.chrome_scale();
        let mono = code.at(ui.ctx(), 12.0 * scale);
        let small = code.at(ui.ctx(), 11.0 * scale);
        let hint = FontId::proportional(11.0);
        let painter = ui.painter();
        let code_width = sites
            .iter()
            .map(|site| text_width(painter, site.preview.clone(), &mono))
            .fold(0.0, f32::max);
        let number_width = text_width(painter, "0000".to_owned(), &small);
        let context_width = sites
            .iter()
            .filter_map(|site| site.context.as_deref())
            .map(|context| text_width(painter, in_context(context), &hint))
            .fold(0.0, f32::max);
        let screen = ui.ctx().content_rect();
        Self {
            mono,
            small,
            hint,
            number: look.surface(SurfaceColor::LineNumber),
            number_width,
            width: (number_width + code_width + context_width + 56.0)
                .clamp(340.0, 600.0)
                .min(screen.width() - 2.0 * CALL_PADDING - 24.0),
        }
    }
}

/// Measured in the colour the function names are drawn in, so that their layouts are shared.
fn text_width(painter: &Painter, text: String, font: &FontId) -> f32 {
    painter
        .layout_no_wrap(text, font.clone(), theme::text_tertiary())
        .size()
        .x
}

/// Whose calls these are, and how many.
fn header(ui: &mut Ui, list: &CallList, style: &Style) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(style.width, 30.0), Sense::hover());
    let primary = theme::text_primary();
    let title = ui
        .painter()
        .layout_no_wrap(list.name.clone(), FontId::proportional(12.5), primary);
    let title_size = title.size();
    ui.painter().galley(
        egui::pos2(rect.left() + 8.0, rect.center().y - title_size.y / 2.0),
        title,
        primary,
    );
    let calls = list.sites.len();
    ui.painter().text(
        egui::pos2(rect.left() + 8.0 + title_size.x + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        tr_n!(calls, "{count} call", "{count} calls"),
        style.hint.clone(),
        theme::text_tertiary(),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0, theme::separator()),
    );
}

fn footer(ui: &mut Ui, style: &Style) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(style.width, 26.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        Stroke::new(1.0, theme::separator()),
    );
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        tr!("↑↓  navigate      ↵  open      esc  close"),
        style.hint.clone(),
        theme::text_tertiary(),
    );
}

/// The calls. Moves the selection to the row the pointer moves over, and returns the one clicked.
fn rows(ui: &mut Ui, list: &mut CallList, style: &Style) -> Option<usize> {
    let height = list.sites.len().min(CALL_ROWS) as f32 * CALL_ROW_HEIGHT;
    let pointer_moved = ui.input(|input| input.pointer.delta() != Vec2::ZERO);
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (index, site) in list.sites.iter().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(style.width, CALL_ROW_HEIGHT), Sense::click());
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if pointer_moved {
                        list.selected = index;
                    }
                }
                let on = index == list.selected;
                if on && list.scroll_to_selected {
                    ui.scroll_to_rect(rect, None);
                }
                draw_row(ui, rect, site, on, style);
                if response.clicked() {
                    clicked = Some(index);
                }
            }
        });
    clicked
}

/// One call: its line number, its code with the called name in the strong ink, and the function it
/// is in. `on` is the selected one.
fn draw_row(ui: &Ui, rect: Rect, site: &CallSite, on: bool, style: &Style) {
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, 5.0, theme::ink(18));
        painter.rect_filled(
            Rect::from_min_size(
                rect.min + Vec2::new(0.0, 7.0),
                Vec2::new(2.0, CALL_ROW_HEIGHT - 14.0),
            ),
            1.0,
            theme::ink(150),
        );
    }
    painter.text(
        egui::pos2(rect.left() + 10.0 + style.number_width, rect.center().y),
        Align2::RIGHT_CENTER,
        site.line,
        style.small.clone(),
        if on {
            theme::text_secondary()
        } else {
            style.number
        },
    );
    // The code gets the room the function name on the right leaves; a line that does not fit ends
    // in `…` instead of running under the name.
    let context = site.context.as_deref().map(in_context);
    let context_room = context.as_ref().map_or(0.0, |context| {
        text_width(painter, context.clone(), &style.hint) + 18.0
    });
    let code_left = 22.0 + style.number_width;
    let room = (style.width - code_left - 10.0 - context_room).max(40.0);
    let code = ui.fonts_mut(|fonts| fonts.layout_job(code_job(site, room, &style.mono)));
    painter.galley(
        egui::pos2(
            rect.left() + code_left,
            rect.center().y - code.size().y / 2.0,
        ),
        code,
        theme::text_primary(),
    );
    if let Some(context) = context {
        painter.text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            context,
            style.hint.clone(),
            theme::text_tertiary(),
        );
    }
}

/// A call's code on one line of at most `width`, the called name in the strong ink and the rest
/// quieter.
fn code_job(site: &CallSite, width: f32, mono: &FontId) -> egui::text::LayoutJob {
    let characters: Vec<char> = site.preview.chars().collect();
    let (from, to) = site
        .name
        .as_ref()
        .map_or((characters.len(), characters.len()), |name| {
            (name.start, name.end)
        });
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    for (text, color) in [
        (&characters[..from], theme::text_secondary()),
        (&characters[from..to], theme::text_primary()),
        (&characters[to..], theme::text_secondary()),
    ] {
        let text: String = text.iter().collect();
        job.append(&text, 0.0, egui::TextFormat::simple(mono.clone(), color));
    }
    job
}
