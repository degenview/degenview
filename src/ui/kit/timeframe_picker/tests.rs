use super::grid::{COLUMNS, Grid, Step, title};
use super::state::{State, Typed};
use super::*;
use crate::model::picker::timeframe::TimeframeEdit;
use degenview_market_core::{Section, TimeUnit, TimeframeParseError};
use eframe::egui::accesskit::{Action, ActionRequest, NodeId, TreeId};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2};
use std::collections::HashMap;

fn custom(count: u16, unit: TimeUnit) -> Timeframe {
    Timeframe::new(count, unit).expect("in range")
}

fn labels(grid: &Grid, section: Section) -> Vec<String> {
    grid.sections()
        .iter()
        .find(|(shown, _)| *shown == section)
        .map(|(_, timeframes)| {
            timeframes
                .iter()
                .map(|timeframe| timeframe.label())
                .collect()
        })
        .expect("every section is listed")
}

#[test]
fn the_presets_fill_four_sections_of_one_row_each() {
    let grid = Grid::new(&[], &[], &[]);
    assert_eq!(
        labels(&grid, Section::Minutes),
        ["1m", "2m", "3m", "5m", "10m", "15m", "30m"]
    );
    assert_eq!(
        labels(&grid, Section::DaysAndUp),
        ["1D", "2D", "3D", "1W", "1M", "3M", "1Y"]
    );
    assert!(
        grid.sections()
            .iter()
            .all(|(_, shown)| shown.len() <= COLUMNS)
    );
    assert_eq!(title(Section::DaysAndUp), "Days and up");
}

#[test]
fn a_custom_timeframe_joins_its_section_by_duration() {
    let grid = Grid::new(
        &[custom(22, TimeUnit::Minute), custom(5, TimeUnit::Hour)],
        &[],
        &[],
    );
    assert_eq!(
        labels(&grid, Section::Minutes),
        ["1m", "2m", "3m", "5m", "10m", "15m", "22m", "30m"]
    );
    assert_eq!(
        labels(&grid, Section::Hours),
        ["1h", "2h", "3h", "4h", "5h", "6h", "8h", "12h"]
    );
}

#[test]
fn a_preset_or_a_repeat_among_the_custom_ones_is_listed_once() {
    let grid = Grid::new(
        &[
            Timeframe::HOUR_1,
            custom(22, TimeUnit::Minute),
            custom(22, TimeUnit::Minute),
        ],
        &[],
        &[],
    );
    assert_eq!(grid.all().count(), Timeframe::PRESETS.len() + 1);
}

#[test]
fn a_removed_preset_is_left_out_unless_it_is_a_favorite_and_so_is_an_empty_section() {
    let seconds: Vec<Timeframe> = Timeframe::PRESETS
        .into_iter()
        .filter(|timeframe| timeframe.section() == Section::Seconds)
        .collect();
    let grid = Grid::new(&[], &[], &seconds);
    assert!(
        grid.sections()
            .iter()
            .all(|(section, _)| *section != Section::Seconds)
    );
    let starred = Grid::new(&[], &[Timeframe::SECOND_5], &seconds);
    assert_eq!(labels(&starred, Section::Seconds), ["5s"]);
}

#[test]
fn up_and_down_keep_the_column_and_clamp_to_the_row() {
    let grid = Grid::new(&[], &[], &[]);
    assert_eq!(
        grid.step(Timeframe::MINUTE_5, Step::Down),
        Some(Timeframe::HOUR_4)
    );
    assert_eq!(grid.step(Timeframe::YEAR_1, Step::Down), None);
    assert_eq!(
        grid.step(Timeframe::YEAR_1, Step::Up),
        Some(Timeframe::HOUR_12)
    );
    // Seconds has six chips, so the seventh column clamps to its last.
    assert_eq!(
        grid.step(Timeframe::MINUTE_30, Step::Up),
        Some(Timeframe::SECOND_45)
    );
    assert_eq!(grid.step(Timeframe::SECOND_15, Step::Up), None);
}

#[test]
fn left_and_right_walk_the_chips_in_reading_order() {
    let grid = Grid::new(&[], &[], &[]);
    assert_eq!(
        grid.step(Timeframe::MINUTE_30, Step::Right),
        Some(Timeframe::HOUR_1)
    );
    assert_eq!(
        grid.step(Timeframe::MINUTE_1, Step::Left),
        Some(Timeframe::SECOND_45)
    );
    assert_eq!(grid.step(Timeframe::SECOND_1, Step::Left), None);
    assert_eq!(grid.step(Timeframe::YEAR_1, Step::Right), None);
}

#[test]
fn from_a_typed_timeframe_down_goes_to_the_first_chip() {
    let grid = Grid::new(&[], &[], &[]);
    let typed = custom(22, TimeUnit::Minute);
    assert_eq!(grid.step(typed, Step::Down), Some(Timeframe::SECOND_1));
    assert_eq!(grid.step(typed, Step::Up), None);
}

#[test]
fn the_field_is_read_as_a_timeframe() {
    assert_eq!(Typed::read(""), Typed::Empty);
    assert_eq!(Typed::read("   "), Typed::Empty);
    assert_eq!(
        Typed::read("22m"),
        Typed::Valid(custom(22, TimeUnit::Minute))
    );
    assert_eq!(Typed::read("60"), Typed::Valid(Timeframe::HOUR_1));
    assert_eq!(
        Typed::read("30s"),
        Typed::Valid(custom(30, TimeUnit::Second))
    );
    assert_eq!(
        Typed::read("60s"),
        Typed::Invalid(TimeframeParseError::OutOfRange {
            unit: TimeUnit::Second,
            max: 59
        })
    );
    assert!(matches!(Typed::read("soon"), Typed::Invalid(_)));
}

#[test]
fn the_highlight_follows_the_arrows_then_the_text_then_the_current_timeframe() {
    let current = Timeframe::HOUR_1;
    let mut state = State::default();
    assert_eq!(state.highlighted(current), Some(current));
    state.query = "22m".to_owned();
    assert_eq!(
        state.highlighted(current),
        Some(custom(22, TimeUnit::Minute))
    );
    state.moved = Some(Timeframe::DAY_1);
    assert_eq!(state.highlighted(current), Some(Timeframe::DAY_1));
    state.moved = None;
    state.query = "60s".to_owned();
    assert_eq!(state.highlighted(current), None);
}

/// A button with the picker open under it, driven by raw events. What a screen reader would call
/// each widget tells where it is.
struct Harness {
    ctx: egui::Context,
    time: f64,
    button: Rect,
    labels: HashMap<String, Rect>,
    nodes: HashMap<String, NodeId>,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut harness = Self {
            ctx,
            time: 0.0,
            button: Rect::NOTHING,
            labels: HashMap::new(),
            nodes: HashMap::new(),
        };
        harness.frame(Vec::new(), &Self::input(&[], &[]));
        harness
    }

    fn input<'a>(pinned: &'a [Timeframe], sources: &'a [Listing]) -> TimeframePickerInput<'a> {
        TimeframePickerInput {
            current: Timeframe::HOUR_1,
            pinned,
            hidden: &[],
            favorites: &[],
            sources,
        }
    }

    fn frame(&mut self, events: Vec<Event>, input: &TimeframePickerInput) -> Option<TimeframePick> {
        self.time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            )),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut picked = None;
        let mut button = self.button;
        let mut output = self.ctx.run_ui(raw, |ui| {
            let response = ui.button("Timeframe");
            button = response.rect;
            picked = show(ui, &response, input);
        });
        if let Some(update) = &output.platform_output.accesskit_update {
            for (id, node) in &update.nodes {
                if let Some(label) = node.label() {
                    self.nodes.insert(label.to_owned(), *id);
                }
                if let (Some(label), Some(bounds)) = (node.label(), node.bounds()) {
                    self.labels.insert(
                        label.to_owned(),
                        Rect::from_min_max(
                            pos2(bounds.x0 as f32, bounds.y0 as f32),
                            pos2(bounds.x1 as f32, bounds.y1 as f32),
                        ),
                    );
                }
            }
        }
        output.textures_delta.clear();
        self.button = button;
        picked
    }

    fn pointer(
        &mut self,
        at: Pos2,
        button: PointerButton,
        input: &TimeframePickerInput,
    ) -> Option<TimeframePick> {
        let event = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut picked = self.frame(vec![Event::PointerMoved(at)], input);
        picked = picked.or(self.frame(vec![event(true)], input));
        picked.or(self.frame(vec![event(false)], input))
    }

    fn click(&mut self, at: Pos2, input: &TimeframePickerInput) -> Option<TimeframePick> {
        self.pointer(at, PointerButton::Primary, input)
    }

    /// Opens the popover and lets it settle, so its field has the keyboard.
    fn open(&mut self, input: &TimeframePickerInput) {
        self.click(self.button.center(), input);
        for _ in 0..3 {
            self.frame(Vec::new(), input);
        }
    }

    /// What a screen reader would act on to activate the widget called `label`.
    fn node(&self, label: &str) -> NodeId {
        *self
            .nodes
            .get(label)
            .unwrap_or_else(|| panic!("no widget {label:?} in {:?}", self.nodes.keys()))
    }

    fn is_open(&self) -> bool {
        egui::Popup::is_any_open(&self.ctx)
    }

    fn chip(&self, label: &str) -> Pos2 {
        self.labels
            .get(label)
            .unwrap_or_else(|| panic!("no chip {label:?} in {:?}", self.labels.keys()))
            .center()
    }

    fn type_text(&mut self, text: &str, input: &TimeframePickerInput) {
        self.frame(vec![Event::Text(text.to_owned())], input);
        self.frame(Vec::new(), input);
    }

    fn press(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        input: &TimeframePickerInput,
    ) -> Option<TimeframePick> {
        let event = |pressed| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        let picked = self.frame(vec![event(true)], input);
        picked.or(self.frame(vec![event(false)], input))
    }
}

#[test]
fn the_button_opens_the_picker_and_escape_closes_it() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    assert!(!harness.is_open());
    harness.open(&input);
    assert!(harness.is_open());
    assert_eq!(harness.press(Key::Escape, Modifiers::NONE, &input), None);
    harness.frame(Vec::new(), &input);
    assert!(!harness.is_open());
}

#[test]
fn return_charts_the_current_timeframe_while_the_field_is_empty() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Chart(Timeframe::HOUR_1))
    );
}

#[test]
fn a_typed_timeframe_is_charted_with_return_and_added_with_shift_return() {
    let input = Harness::input(&[], &[]);
    let typed = custom(22, TimeUnit::Minute);
    let mut harness = Harness::new();
    harness.open(&input);
    harness.type_text("22m", &input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Chart(typed))
    );

    let mut harness = Harness::new();
    harness.open(&input);
    harness.type_text("22m", &input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::SHIFT, &input),
        Some(TimeframePick::ChartAndKeep(typed))
    );
}

#[test]
fn return_does_nothing_for_text_that_is_no_timeframe() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    harness.type_text("60s", &input);
    assert_eq!(harness.press(Key::Enter, Modifiers::NONE, &input), None);
    assert!(harness.is_open(), "the picker stays for another try");
}

#[test]
fn the_arrows_move_the_highlight_and_return_charts_it() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    // From the current 1h (column 0 of the hours row): Down lands on 1D, Right on 2D.
    assert_eq!(harness.press(Key::ArrowDown, Modifiers::NONE, &input), None);
    assert_eq!(
        harness.press(Key::ArrowRight, Modifiers::NONE, &input),
        None
    );
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Chart(Timeframe::DAY_2))
    );
}

#[test]
fn sideways_arrows_belong_to_the_field_once_it_has_text() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    harness.type_text("15", &input);
    harness.press(Key::ArrowRight, Modifiers::NONE, &input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Chart(Timeframe::MINUTE_15)),
        "the highlight stayed on what is typed"
    );
}

#[test]
fn typing_takes_the_highlight_back_from_the_arrows() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    harness.press(Key::ArrowDown, Modifiers::NONE, &input);
    harness.type_text("15", &input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Chart(Timeframe::MINUTE_15))
    );
}

#[test]
fn a_click_on_a_chip_charts_it_and_closes_the_picker() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    let at = harness.chip("15m");
    assert_eq!(
        harness.click(at, &input),
        Some(TimeframePick::Chart(Timeframe::MINUTE_15))
    );
    harness.frame(Vec::new(), &input);
    assert!(!harness.is_open());
}

/// A click that no pointer makes.
fn accesskit_click(target: NodeId) -> Event {
    Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    })
}

/// Where the star of the chip `label` takes clicks.
fn star_of(harness: &Harness, label: &str) -> Pos2 {
    let chip = harness.labels[label];
    pos2(chip.right() - 12.0, chip.center().y)
}

#[test]
fn a_click_on_a_star_asks_to_star_and_keeps_the_picker_open() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    assert_eq!(
        harness.click(star_of(&harness, "15m"), &input),
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(
            Timeframe::MINUTE_15
        )))
    );
    harness.frame(Vec::new(), &input);
    assert!(harness.is_open());
}

/// A click that no pointer made (a screen reader, the keyboard) is the chip's own, wherever the
/// pointer rests.
#[test]
fn activating_a_chip_charts_it_even_with_the_pointer_on_its_star() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    let star = star_of(&harness, "15m");
    harness.frame(vec![Event::PointerMoved(star)], &input);
    let chip = harness.node("15m");
    assert_eq!(
        harness.frame(vec![accesskit_click(chip)], &input),
        Some(TimeframePick::Chart(Timeframe::MINUTE_15))
    );
}

#[test]
fn a_star_can_be_activated_without_a_pointer() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    let star = harness.node("Favorite 15m");
    assert_eq!(
        harness.frame(vec![accesskit_click(star)], &input),
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(
            Timeframe::MINUTE_15
        )))
    );
}

#[test]
fn a_favorite_that_is_not_pinned_still_has_its_chip() {
    let favorite = custom(22, TimeUnit::Minute);
    let input = TimeframePickerInput {
        favorites: std::slice::from_ref(&favorite),
        ..Harness::input(&[], &[])
    };
    let mut harness = Harness::new();
    harness.open(&input);
    assert_eq!(
        harness.click(star_of(&harness, "22m"), &input),
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(favorite)))
    );
}

#[test]
fn any_chip_can_be_removed_from_its_menu() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    let at = harness.chip("5m");
    assert_eq!(harness.pointer(at, PointerButton::Secondary, &input), None);
    harness.frame(Vec::new(), &input);
    let remove = harness.chip("Remove");
    assert_eq!(
        harness.click(remove, &input),
        Some(TimeframePick::Edit(TimeframeEdit::Remove(
            Timeframe::MINUTE_5
        )))
    );
    harness.frame(Vec::new(), &input);
    assert!(harness.is_open(), "removing leaves the picker open");
}

/// Opens the picker and its sidebar.
fn customizing(input: &TimeframePickerInput) -> Harness {
    let mut harness = Harness::new();
    harness.open(input);
    let at = harness.chip("Customize");
    assert_eq!(harness.click(at, input), None);
    for _ in 0..3 {
        harness.frame(Vec::new(), input);
    }
    harness
}

#[test]
fn the_sidebar_is_hidden_until_customize_and_every_opening_starts_without_it() {
    let input = Harness::input(&[], &[]);
    let mut harness = Harness::new();
    harness.open(&input);
    assert!(!harness.nodes.contains_key("Remove 5m"));
    assert!(!harness.nodes.contains_key("Add timeframe"));
    let mut harness = customizing(&input);
    assert!(harness.nodes.contains_key("Add timeframe"));
    harness.press(Key::Escape, Modifiers::NONE, &input);
    harness.frame(Vec::new(), &input);
    harness.nodes.clear();
    harness.open(&input);
    assert!(!harness.nodes.contains_key("Add timeframe"));
}

#[test]
fn customizing_removes_a_chip_and_brings_a_removed_one_back() {
    let hidden = [Timeframe::MINUTE_2];
    let input = TimeframePickerInput {
        hidden: &hidden,
        ..Harness::input(&[], &[])
    };
    let mut harness = customizing(&input);
    let at = harness.chip("Remove 5m");
    assert_eq!(
        harness.click(at, &input),
        Some(TimeframePick::Edit(TimeframeEdit::Remove(
            Timeframe::MINUTE_5
        )))
    );
    let at = harness.chip("Add 2m");
    assert_eq!(
        harness.click(at, &input),
        Some(TimeframePick::Edit(TimeframeEdit::Keep(
            Timeframe::MINUTE_2
        )))
    );
}

#[test]
fn the_form_adds_a_favorite_with_return_and_charts_nothing() {
    let input = Harness::input(&[], &[]);
    let mut harness = customizing(&input);
    let at = harness.chip("Number of the timeframe");
    harness.click(at, &input);
    harness.type_text("22", &input);
    assert_eq!(
        harness.press(Key::Enter, Modifiers::NONE, &input),
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(custom(
            22,
            TimeUnit::Minute
        ))))
    );
    assert!(harness.is_open());
}

#[test]
fn removing_timeframes_narrows_the_picker_but_not_below_a_minimum() {
    let right_edge = |hidden: &[Timeframe]| {
        let input = TimeframePickerInput {
            hidden,
            ..Harness::input(&[], &[])
        };
        let mut harness = Harness::new();
        harness.open(&input);
        harness.labels["Customize"].right()
    };
    let full = right_edge(&[]);
    let most: Vec<Timeframe> = Timeframe::PRESETS
        .into_iter()
        .filter(|timeframe| ![Timeframe::MINUTE_1, Timeframe::HOUR_1].contains(timeframe))
        .collect();
    let few = right_edge(&most);
    let some: Vec<Timeframe> = Timeframe::PRESETS[..3].to_vec();
    assert!(few < full, "{few} against {full}");
    assert_eq!(
        few,
        right_edge(&most[..most.len() - 1]),
        "a floor, not a fit"
    );
    assert_eq!(
        right_edge(&some),
        full,
        "the fullest section still has seven"
    );
}

#[test]
fn a_unit_typed_in_the_number_field_picks_the_unit() {
    let typed = |text: &str| {
        let mut form = state::Form {
            count: text.to_owned(),
            ..Default::default()
        };
        form.type_in();
        (form.count, form.unit)
    };
    assert_eq!(typed("22m"), ("22".to_owned(), TimeUnit::Minute));
    assert_eq!(typed("3h"), ("3".to_owned(), TimeUnit::Hour));
    assert_eq!(typed("2D"), ("2".to_owned(), TimeUnit::Day));
    assert_eq!(typed("1M"), ("1".to_owned(), TimeUnit::Month));
    assert_eq!(typed("45s"), ("45".to_owned(), TimeUnit::Second));
    assert_eq!(
        typed("12"),
        ("12".to_owned(), TimeUnit::Minute),
        "no letter keeps the unit"
    );
    assert_eq!(typed("x7"), ("7".to_owned(), TimeUnit::Minute));
    assert_eq!(typed("123456").0, "1234");
}
