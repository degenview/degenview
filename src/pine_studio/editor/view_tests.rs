//! What a frame brings into view, and text that arrives through an input method, in an editor too
//! small for its script.

use super::*;
use eframe::egui::{ImeEvent, Vec2};

struct Small {
    ctx: egui::Context,
    state: EditorState,
    time: f64,
}

impl Small {
    fn new(source: &str) -> Self {
        let mut small = Self {
            ctx: egui::Context::default(),
            state: EditorState::new("small", source, source),
            time: 0.0,
        };
        small.ctx.memory_mut(|m| m.request_focus(small.state.id));
        small.settle();
        small
    }

    fn frame(&mut self, events: Vec<Event>) {
        // Scrolling animates over the frames' time.
        self.time += 1.0;
        let raw = egui::RawInput {
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(600.0, 300.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(raw, |ui| {
            show(ui, &mut self.state);
        });
        output.textures_delta.clear();
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    fn scrolled_to(&mut self) -> f32 {
        self.settle();
        self.state.scroll_y()
    }
}

fn long_script() -> String {
    (1..=200).map(|n| format!("line{n} = {n}\n")).collect()
}

#[test]
fn a_stopped_line_is_brought_into_view_only_when_it_is_out_of_it() {
    let mut small = Small::new(&long_script());
    let caret = small.state.caret_line();
    small.state.reveal_stop_line(6);
    assert_eq!(small.scrolled_to(), 0.0, "line 6 was in view already");
    small.state.reveal_stop_line(120);
    let far = small.scrolled_to();
    assert!(far > 0.0, "line 120 was not");
    small.state.reveal_stop_line(121);
    assert_eq!(small.scrolled_to(), far, "its neighbour came with it");
    assert_eq!(small.state.caret_line(), caret, "the caret is not moved");
}

#[test]
fn stepping_through_matches_scrolls_to_each_and_leaves_the_find_bar_the_keyboard() {
    let mut small = Small::new(&long_script());
    small.state.find.open = true;
    small.state.find.needs_focus = true;
    small.settle();
    small.state.find.query = "line150".into();
    step_match(&mut small.state, true);
    assert!(small.scrolled_to() > 0.0, "the match was far down");
    let start = small.state.source.find("line150").expect("there");
    assert_eq!(
        cursor::caret(&small.ctx, small.state.id),
        Some(start + "line150".len())
    );
    assert!(
        !small.ctx.memory(|m| m.has_focus(small.state.id)),
        "typing still refines the search"
    );
}

#[test]
fn text_composed_by_an_input_method_replaces_its_preview_and_is_analysed() {
    let mut small = Small::new("x = 1\n");
    small.state.place_caret(&small.ctx, 0);
    small.frame(vec![]);
    let compose = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.to_owned(),
            active_range_chars: None,
        })
    };
    small.frame(vec![compose("に")]);
    small.frame(vec![compose("にほ")]);
    small.frame(vec![Event::Ime(ImeEvent::Commit("日本".to_owned()))]);
    assert_eq!(
        small.state.source, "日本x = 1\n",
        "no preview is left behind"
    );
    let analysis = small.state.analysis.as_ref().expect("analysed");
    assert!(analysis.is_of(text_hash(&small.state.source)));
    assert_eq!(cursor::caret(&small.ctx, small.state.id), Some(2));
}
