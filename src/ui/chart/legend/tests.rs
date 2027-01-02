use super::*;
use crate::model::BuiltIn;
use crate::model::chart::legend::Value;
use eframe::egui::{Event, ViewportId};

#[test]
fn a_script_row_tooltip_can_open_with_the_visibility_button_present() {
    let ctx = egui::Context::default();
    theme::install_offscreen(&ctx);
    ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
    let row = Row {
        key: IndicatorKey::Script(1),
        title: "Test indicator".to_owned(),
        full_title: "Test indicator".to_owned(),
        inputs: String::new(),
        values: Vec::new(),
        visible: true,
        pending: false,
        mark: None,
        has_settings: true,
        has_source: true,
        removable: true,
    };
    let look = Look {
        text: Color32::GRAY,
        fill: Color32::BLACK,
        up: Color32::GREEN,
        down: Color32::RED,
    };
    let live = Live {
        selected: Some(row.key),
        interactive: true,
        ..Default::default()
    };
    let place = Rect::from_min_size(pos2(8.0, 40.0), vec2(400.0, ROW_HEIGHT));
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let painter = ui.painter().clone();
        show_row(
            ui,
            &painter,
            1,
            &row,
            place,
            look,
            live,
            &mut Outcome::default(),
        );
    });
    output.textures_delta.clear();
    let row_id = Id::unique(("legend-row", 1_u64, row.key));
    assert!(egui::Tooltip::was_tooltip_open_last_frame(&ctx, row_id));
}

#[test]
fn a_long_name_never_pushes_a_rows_buttons_past_the_plot() {
    let ctx = egui::Context::default();
    theme::install_offscreen(&ctx);
    let area = Rect::from_min_size(Pos2::ZERO, vec2(280.0, 200.0));
    let key = IndicatorKey::BuiltIn(BuiltIn::Ema);
    let look = Look {
        text: Color32::GRAY,
        fill: Color32::BLACK,
        up: Color32::GREEN,
        down: Color32::RED,
    };
    // Under the pointer's pill, and a hidden row at rest with the eye it keeps.
    for (visible, selected) in [(true, true), (false, true), (false, false)] {
        let name = "A very long indicator name ".repeat(4);
        let plan = Plan {
            stacks: vec![Stack {
                pane: None,
                area,
                rows: vec![Row {
                    key,
                    title: name.clone(),
                    full_title: name,
                    inputs: "20 close".to_owned(),
                    values: Vec::new(),
                    visible,
                    pending: false,
                    mark: None,
                    has_settings: true,
                    has_source: true,
                    removable: true,
                }],
            }],
            collapsed: false,
        };
        let live = Live {
            selected: selected.then_some(key),
            open: None,
            interactive: true,
        };
        let mut covered = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            covered = show(ui, &painter, 1, &plan, look, live).covered;
        });
        output.textures_delta.clear();
        assert!(!covered.is_empty());
        assert!(
            covered.iter().all(|rect| rect.right() <= area.right()),
            "visible {visible}, selected {selected}: {covered:?}"
        );
    }
}

const AREA: Rect = Rect::from_min_max(pos2(0.0, 40.0), pos2(600.0, 400.0));
const SCRIPT: IndicatorKey = IndicatorKey::Script(1);

/// Two windows of one context, as the app's are, each with a chart of the same id and scripts.
struct Windows {
    ctx: egui::Context,
    other: ViewportId,
    frames: usize,
}

impl Windows {
    fn new() -> Self {
        let ctx = egui::Context::default();
        theme::install_offscreen(&ctx);
        Self {
            ctx,
            other: ViewportId::from_hash_of("other window"),
            frames: 0,
        }
    }

    /// Draws one window's legend. Every frame is a tick: the values are of another width.
    fn draw(&mut self, window: ViewportId, events: Vec<Event>) -> Outcome {
        self.frames += 1;
        let value = ["-", "7.5", "1234567.89"][self.frames % 3];
        let row = |id: u64| Row {
            key: IndicatorKey::Script(id),
            title: "Test indicator".to_owned(),
            full_title: "Test indicator".to_owned(),
            inputs: String::new(),
            values: vec![Value {
                text: value.to_owned(),
                ink: Ink::Up,
            }],
            visible: true,
            pending: false,
            mark: None,
            has_settings: true,
            has_source: true,
            removable: true,
        };
        let plan = Plan {
            stacks: vec![Stack {
                pane: None,
                area: AREA,
                rows: vec![row(1), row(2)],
            }],
            collapsed: false,
        };
        let look = Look {
            text: Color32::GRAY,
            fill: Color32::BLACK,
            up: Color32::GREEN,
            down: Color32::RED,
        };
        let live = Live {
            interactive: true,
            ..Default::default()
        };
        let input = egui::RawInput {
            viewport_id: window,
            viewports: std::iter::once((window, egui::ViewportInfo::default())).collect(),
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, AREA.max)),
            time: Some(self.frames as f64 * 0.1),
            events,
            ..Default::default()
        };
        let mut outcome = Outcome::default();
        let mut output = self.ctx.run_ui(input, |ui| {
            let painter = ui.painter().clone();
            outcome = show(ui, &painter, 1, &plan, look, live);
        });
        output.textures_delta.clear();
        outcome
    }

    /// Where the first row stands in `window` once the pointer has come to `at`.
    fn point(&mut self, window: ViewportId, at: Pos2) -> Rect {
        self.draw(window, vec![Event::PointerMoved(at)]);
        self.draw(window, Vec::new()).covered[0]
    }
}

/// On the first row's name.
fn on_name() -> Pos2 {
    pos2(AREA.left() + LEFT + 2.0, AREA.top() + ROW_HEIGHT / 2.0)
}

/// The middle of button `at` of the five at the end of `pill`.
fn on_button(pill: Rect, at: usize) -> Pos2 {
    pos2(pill.right() - (4.5 - at as f32) * BUTTON.x, pill.center().y)
}

#[test]
fn a_row_keeps_its_buttons_as_the_pointer_crosses_to_them_while_another_window_draws() {
    let mut windows = Windows::new();
    let other = windows.other;
    let pill = windows.point(ViewportId::ROOT, on_name());
    let mut at = on_name();
    while at.x < pill.right() - 1.0 {
        windows.draw(other, Vec::new());
        assert_eq!(windows.point(ViewportId::ROOT, at), pill, "at {at:?}");
        at.x += 3.0;
    }

    // Down from the last button, off the row: it closes.
    let last = on_button(pill, 4);
    assert!(windows.point(ViewportId::ROOT, last).contains(last));
    let closed = windows.point(ViewportId::ROOT, last + vec2(0.0, ROW_HEIGHT));
    assert!(closed.right() < last.x, "{closed:?}");
}

#[test]
fn every_button_answers_a_click_while_another_window_draws() {
    let all = [
        Button::Eye,
        Button::Settings,
        Button::Source,
        Button::Remove,
        Button::More,
    ];
    for (at, button) in all.into_iter().enumerate() {
        let mut windows = Windows::new();
        let other = windows.other;
        let pill = windows.point(ViewportId::ROOT, on_name());
        let spot = on_button(pill, at);
        windows.point(ViewportId::ROOT, spot);
        windows.draw(other, Vec::new());
        let click = [true, false].map(|pressed| Event::PointerButton {
            pos: spot,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        let outcome = windows.draw(ViewportId::ROOT, click.to_vec());
        let answered = match button {
            Button::Eye => outcome.action == Some(Action::ToggleVisible(SCRIPT)),
            Button::Settings => matches!(outcome.action, Some(Action::ConfigureScript(1, _))),
            Button::Source => outcome.source == Some(1),
            Button::Remove => outcome.action == Some(Action::RemoveScript(1)),
            Button::More => outcome.menu.is_some_and(|(key, _)| key == SCRIPT),
        };
        assert!(answered, "{button:?}");
    }
}

#[test]
fn a_row_open_in_one_window_does_not_open_the_same_one_in_another() {
    let mut windows = Windows::new();
    let other = windows.other;
    let pill = windows.point(other, on_name());
    let last = on_button(pill, 4);
    assert!(pill.contains(last), "{pill:?} is open");
    // This window's pointer is past the row's text, where no buttons have come up.
    let row = windows
        .draw(ViewportId::ROOT, vec![Event::PointerMoved(last)])
        .covered[0];
    assert!(row.right() < last.x, "{row:?} is closed");
}
