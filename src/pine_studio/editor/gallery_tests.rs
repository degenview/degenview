//! Pictures of the editor in each of its states, for looking at by hand and for comparing two
//! builds: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_editor -- --ignored`.

use super::navigation_tests::{cmd, key};
use super::reveal::Flash;
use super::*;
use crate::pine_studio::debug::marks::{BreakpointMark, DebugMarks, MarkKind, StopMark};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::AppTheme;
use eframe::egui::{PointerButton, Pos2, Vec2};

const SCRIPT: &str = "//@version=6
indicator(\"States\", overlay = true) // a \"note\"

fast = input.int(9, \"Fast\\tlength\")
tint = color.new(#8000C0, 40)

half(x) =>
    y = x / 2

    if y > 10
        y := 10
    y

type Box
    float top = na

level = ta.sma(close, fast)
if close > level and half(level) > 0
    label.new(bar_index, high, str.tostring(half(level)))
plot(level, color = tint)
plot(half(close), color = color.red)
";

/// One editor on a screen of its own, driven by events.
struct Picture {
    screen: Screen,
    state: EditorState,
    name: String,
}

impl Picture {
    fn new(app_theme: AppTheme, name: &str) -> Self {
        let screen = Screen::new(Vec2::new(860.0, 460.0));
        theme::apply(&screen.ctx, app_theme);
        let saved = SCRIPT
            .replace("fast = input.int(9", "fast = input.int(12")
            .replace("    float top = na\n", "")
            .replace("plot(level", "plot(open)\nplot(level");
        let mut picture = Self {
            screen,
            state: EditorState::new("gallery", SCRIPT, &saved),
            name: name.to_owned(),
        };
        let id = picture.state.id;
        picture.screen.ctx.memory_mut(|m| m.request_focus(id));
        picture.frames(3);
        picture
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        theme::sync(&self.screen.ctx);
        let state = &mut self.state;
        self.screen.run(events, |ui| {
            show(ui, state);
        })
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(vec![]);
        }
    }

    fn save(&mut self, state_name: &str) {
        let output = self.frame(vec![]);
        let name = format!("editor-{state_name}-{}", self.name);
        self.screen.save(&name, output);
    }

    /// The character index `after` characters into the `n`th `needle`.
    fn index(&self, needle: &str, n: usize, after: usize) -> usize {
        let byte = self
            .state
            .source
            .match_indices(needle)
            .nth(n)
            .expect("in the script")
            .0;
        self.state.source[..byte].chars().count() + after
    }

    fn select(&mut self, anchor: usize, head: usize) {
        let id = self.state.id;
        let mut edit = TextEditState::load(&self.screen.ctx, id).unwrap_or_default();
        edit.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(anchor),
            CCursor::new(head),
        )));
        edit.store(&self.screen.ctx, id);
        self.screen.ctx.memory_mut(|m| m.request_focus(id));
        self.frames(2);
    }

    /// Where a character is on screen, found by putting the caret there.
    fn place(&mut self, index: usize) -> Pos2 {
        self.select(index, index);
        caret_rect(&self.state).expect("a caret").center()
    }

    fn click(&mut self, pos: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            }]);
        }
        self.frames(2);
    }

    /// Rests the pointer at `pos` until a tooltip shows.
    fn hover(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frames(12);
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.frames(2);
    }

    /// Keeps a flash at its start, so the picture does not depend on how fast it was drawn.
    fn hold_flash(&mut self) {
        let flash = flash_mut(&mut self.state).as_mut().expect("flashing");
        flash.at = Instant::now() + Duration::from_secs(1000);
    }
}

fn caret_rect(state: &EditorState) -> Option<Rect> {
    state.placement.caret
}

fn flash_mut(state: &mut EditorState) -> &mut Option<Flash> {
    &mut state.reveal.flash
}

fn stopped(innermost: bool, error: bool) -> DebugMarks {
    let values = [("level", "101.5", "float"), ("half", "50.75", "float")]
        .map(|(name, value, kind)| (name.to_owned(), (value.to_owned(), kind.to_owned())));
    let mark = |line, kind, enabled| BreakpointMark {
        line,
        kind,
        enabled,
        unverified: false,
    };
    DebugMarks {
        breakpoints: vec![
            mark(4, MarkKind::Line, true),
            mark(8, MarkKind::Conditional, true),
            mark(10, MarkKind::Logpoint, false),
            mark(18, MarkKind::Line, true),
        ],
        stop: Some(StopMark {
            line: 18,
            innermost,
            error,
        }),
        values: values.into_iter().collect(),
    }
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_editor() {
    if gallery_dir().is_none() {
        return;
    }
    for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        text_and_carets(app_theme, name);
        panels(app_theme, name);
        menus(app_theme, name);
        marks(app_theme, name);
    }
}

fn text_and_carets(app_theme: AppTheme, name: &str) {
    let mut p = Picture::new(app_theme, name);
    p.save("plain");
    let at = p.index("level", 1, 2);
    p.place(at);
    p.save("word");
    let at = p.index("(level) >", 0, 1);
    p.place(at);
    p.save("brackets");
    p.state.source = SCRIPT.replace("half(level) >", "half(level >");
    p.place(at);
    p.save("unmatched");

    let mut p = Picture::new(app_theme, name);
    let (from, to) = (p.index("half", 0, 0), p.index("type", 0, 3));
    p.select(from, to);
    p.save("selection");
    let at = p.index("level", 0, 1);
    p.place(at);
    for _ in 0..3 {
        p.frame(vec![key(Key::D, cmd())]);
    }
    p.save("carets");
    let (from, to) = (p.index("label", 0, 2), p.index("plot", 1, 9));
    let (from, to) = (p.place(from), p.place(to));
    let middle = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    p.frame(vec![Event::PointerMoved(from)]);
    p.frame(vec![middle(from, true)]);
    p.frame(vec![Event::PointerMoved(to)]);
    p.save("column");
    p.frame(vec![middle(to, false)]);

    let mut p = Picture::new(app_theme, name);
    p.state.show_line(12);
    p.frame(vec![]);
    p.hold_flash();
    p.save("flash-line");
    let at = p.index("sma", 0, 0);
    p.state.reveal_offset(at);
    p.frame(vec![]);
    p.hold_flash();
    p.save("flash-spot");
}

fn panels(app_theme: AppTheme, name: &str) {
    let mut p = Picture::new(app_theme, name);
    let (from, to) = (p.index("level", 0, 0), p.index("level", 0, 5));
    p.select(from, to);
    p.frame(vec![key(Key::F, cmd())]);
    p.frames(2);
    p.state.request_edit(EditAction::FindNext);
    p.frame(vec![]);
    p.hold_flash();
    p.save("find");

    let mut p = Picture::new(app_theme, name);
    let end = p.state.source.chars().count();
    p.place(end);
    p.type_text("x = color.");
    p.save("suggestions");
    for _ in 0..12 {
        p.frame(vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    p.frames(12);
    p.save("suggestions-scrolled");
    p.type_text("new(#00FF00, ");
    let end = p.state.source.chars().count();
    p.place(end);
    p.save("signature");

    let mut p = Picture::new(app_theme, name);
    let at = p.index("half", 0, 1);
    let at = p.place(at);
    p.click(at, PointerButton::Primary, cmd());
    p.save("calls");
    p.frame(vec![key(Key::ArrowDown, Modifiers::NONE)]);
    p.save("calls-second");
    p.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    let at = p.index("half", 0, 1);
    p.place(at);
    p.frame(vec![key(Key::F2, Modifiers::NONE)]);
    p.frames(3);
    p.save("rename");
    p.state.rename_text("level");
    p.frames(2);
    p.save("rename-refused");
}

fn menus(app_theme: AppTheme, name: &str) {
    let mut p = Picture::new(app_theme, name);
    let at = p.index("half", 1, 1);
    let at = p.place(at);
    p.click(at, PointerButton::Secondary, Modifiers::NONE);
    p.save("menu");

    let mut p = Picture::new(app_theme, name);
    p.click(
        egui::pos2(40.0, at.y),
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    p.save("breakpoint-menu");

    let mut p = Picture::new(app_theme, name);
    let at = p.index("fast", 0, 0);
    let at = p.place(at);
    p.click(
        egui::pos2(4.0, at.y),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    p.save("change");
}

fn marks(app_theme: AppTheme, name: &str) {
    let mut p = Picture::new(app_theme, name);
    p.state.source = SCRIPT.replace("high, str", "hihg, str");
    crate::pine_studio::compile_into(&mut p.state);
    assert!(!p.state.diagnostics.is_empty());
    let at = p.index("hihg", 0, 2);
    let at = p.place(at);
    p.hover(at);
    p.save("problem");

    let mut p = Picture::new(app_theme, name);
    p.state.set_debug_marks(stopped(true, false));
    let at = p.index("level and", 0, 2);
    let at = p.place(at);
    p.hover(at);
    p.save("stopped");
    p.state.set_debug_marks(stopped(false, false));
    p.save("stopped-caller");
    p.state.set_debug_marks(stopped(true, true));
    p.save("stopped-error");

    let mut p = Picture::new(app_theme, name);
    let at = p.index("half", 1, 2);
    let at = p.place(at);
    let id = p.state.id;
    p.screen.ctx.memory_mut(|m| m.surrender_focus(id));
    p.frame(vec![Event::PointerMoved(at)]);
    p.save("unfocused");
}
