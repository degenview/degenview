//! The interval quick input, TradingView's "Change interval": type a digit (or a comma) anywhere on
//! the chart and a box opens in the middle of the window with it in the field and under it every
//! unit the number can be read as. Return charts the highlighted one, Up and Down move the
//! highlight, ⇧Return also keeps it among the timeframe picker's chips, Esc or a click away closes
//! it, and the click still does what it was made for. The box lives as long as its field has the
//! keyboard: whatever else takes it (the symbol search, a sheet, another tab) ends the box, which
//! would otherwise sit there deaf to typing and still answer Return. A view only: the workspace
//! owns the state and applies the pick.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::icons::Icon;
use crate::ui::kit::search_box::compact_search_box;
use crate::ui::kit::timeframe_picker::warning;
use crate::ui::kit::{self, MenuRow, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use degenview_market_core::{Listing, TimeUnit, Timeframe, TimeframeParseError};
use eframe::egui::{self, Event, FocusDirection, Id, Key, Modifiers, Ui, vec2};

/// The box's content, inside its margin.
const WIDTH: f32 = 286.0;
const MARGIN: i8 = 14;
/// The box with every unit listed: it is placed for this height, so its top stays put as the list
/// grows and shrinks.
const FULL_HEIGHT: f32 = 238.0;
/// The least room over the box, in a window too short to centre it.
const MIN_TOP: f32 = 40.0;

/// The units a bare number is offered in, in TradingView's order.
const UNITS: [TimeUnit; 6] = [
    TimeUnit::Minute,
    TimeUnit::Second,
    TimeUnit::Hour,
    TimeUnit::Day,
    TimeUnit::Week,
    TimeUnit::Month,
];

/// What the box holds while it is open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntervalJump {
    /// The field's id, the tab's own: a tab's box lives by its field having the keyboard, and
    /// every tab of a window draws into the same context.
    field: Id,
    query: String,
    /// The row Return charts.
    highlighted: usize,
    /// The field still has to be given the keyboard.
    focus: bool,
}

/// What the person did with the box.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Chart(Timeframe),
    /// Chart it and keep it among the picker's chips.
    ChartAndKeep(Timeframe),
    Close,
}

/// What the field's text can be charted as.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Offers {
    Empty,
    /// The timeframes to choose from, never none.
    List(Vec<Timeframe>),
    Refused(TimeframeParseError),
}

impl Offers {
    /// A number alone is offered in every unit that takes it (`60` minutes reading as `1h`, as
    /// elsewhere). A unit letter narrows the list to it; `m` and `M` offer both minutes and months,
    /// the one typed first.
    fn read(query: &str) -> Self {
        let text = query.trim();
        if text.is_empty() {
            return Self::Empty;
        }
        let digits_end = text
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(text.len());
        let (digits, rest) = text.split_at(digits_end);
        let units: &[TimeUnit] = match rest.trim_start() {
            "" => &UNITS,
            "m" => &[TimeUnit::Minute, TimeUnit::Month],
            "M" => &[TimeUnit::Month, TimeUnit::Minute],
            _ => &[],
        };
        // A count too long for u16 is out of range for any unit.
        let count = digits.parse::<u16>().unwrap_or(u16::MAX);
        let mut list: Vec<Timeframe> = Vec::new();
        if !digits.is_empty() {
            for unit in units {
                if let Ok(timeframe) = Timeframe::new(count, *unit)
                    && !list.contains(&timeframe)
                {
                    list.push(timeframe);
                }
            }
        }
        if !list.is_empty() {
            return Self::List(list);
        }
        match Timeframe::parse(text) {
            Ok(timeframe) => Self::List(vec![timeframe]),
            Err(error) => Self::Refused(error),
        }
    }

    fn list(&self) -> &[Timeframe] {
        match self {
            Self::List(list) => list,
            Self::Empty | Self::Refused(_) => &[],
        }
    }
}

impl IntervalJump {
    /// Opens on the tab `tab` with `seed` in the field.
    pub fn new(seed: String, tab: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Self {
            field: Id::unique(("interval-jump-field", tab)),
            query: seed,
            highlighted: 0,
            focus: true,
        }
    }

    /// What opens the box, taken out of `events` so that nothing else sees it: the digits the person
    /// typed with nothing taking the keyboard, or a comma, which opens it empty. A number does not
    /// start with `0`, so that alone opens nothing, as on TradingView; a letter is no timeframe and a
    /// chord's character is not typing. Shift is no chord here: a shifted digit key types a symbol
    /// (`%`, which is no digit), while on an AZERTY keyboard the digits are the shifted keys and must
    /// open the box all the same. Every digit of the frame is taken, so that two keys struck within
    /// one frame are not half lost.
    pub fn take_seed(events: &mut Vec<Event>, modifiers: Modifiers) -> Option<String> {
        if modifiers.command || modifiers.ctrl || modifiers.alt {
            return None;
        }
        let mut seed: Option<String> = None;
        events.retain(|event| {
            let Event::Text(text) = event else {
                return true;
            };
            if text == "," && seed.is_none() {
                seed = Some(String::new());
                return false;
            }
            let number = !text.is_empty()
                && text.chars().all(|c| c.is_ascii_digit())
                && (seed.is_some() || !text.starts_with('0'));
            if number {
                seed.get_or_insert_default().push_str(text);
            }
            !number
        });
        seed
    }

    /// Takes this frame's Esc and says whether the box was open to take it. Ask before anything
    /// else of the frame reads keys: egui takes the focus off the field on the very press of Esc,
    /// so the chart under the box (a selected drawing, an armed tool, a draft) would otherwise
    /// answer the same press that was meant to close the box.
    pub fn take_escape(ctx: &egui::Context) -> bool {
        ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    }

    /// One frame of the box. `sources` are the markets a pick would reach, for the line that warns
    /// of one that cannot draw the highlighted timeframe.
    pub fn show(&mut self, ctx: &egui::Context, sources: &[Listing]) -> Option<Outcome> {
        let field_id = self.field;
        if !self.focus && !ctx.memory(|memory| memory.has_focus(field_id)) {
            return Some(Outcome::Close);
        }
        self.read_navigation(ctx);
        let mut outcome = None;
        let screen = ctx.content_rect();
        let top = ((screen.height() - FULL_HEIGHT) / 2.0).max(MIN_TOP);
        let area = egui::Area::new(Id::unique("interval-jump"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, top))
            .show(ctx, |ui| {
                kit::menu_frame()
                    .inner_margin(egui::Margin::same(MARGIN))
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        outcome = self.body(ui, field_id, sources);
                    });
            });
        let (pressed, held, position) = ctx.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.any_pressed(),
                pointer.any_down() || pointer.any_released(),
                pointer.interact_pos(),
            )
        });
        if outcome.is_none()
            && let Some(position) = position
        {
            if !area.response.rect.contains(position) {
                // A click anywhere else puts the box away, but one on the field's own menu.
                if pressed && !crate::ui::kit::focus::any_menu_open(ctx) {
                    outcome = Some(Outcome::Close);
                }
            } else if held && !ctx.memory(|memory| memory.has_focus(field_id)) {
                // A press on the box itself takes the keyboard off the field: give it back.
                self.focus = true;
            }
        }
        outcome
    }

    /// Up and Down move the highlight, and no key moves egui's focus off the field: the box has
    /// nowhere else to take it and would close. Cancelling egui's navigation holds from the first
    /// frame on, where the field's own focus filter only does from the second.
    fn read_navigation(&mut self, ctx: &egui::Context) {
        ctx.memory_mut(|memory| memory.move_focus(FocusDirection::None));
        let (up, down) = ctx.input_mut(|input| {
            // Before the field sees them: Up and Down would move its caret.
            (
                input.consume_key(Modifiers::NONE, Key::ArrowUp),
                input.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        if up {
            self.highlighted = self.highlighted.saturating_sub(1);
        }
        if down {
            let last = Offers::read(&self.query).list().len().saturating_sub(1);
            self.highlighted = (self.highlighted + 1).min(last);
        }
    }

    /// Return, read once the field has taken in the frame's typing, so that a digit and Return
    /// arriving together chart the whole number. With nothing to chart it leaves the box up, with
    /// its reason if it has one.
    fn read_return(&self, ui: &Ui, offers: &Offers) -> Option<Outcome> {
        let (keep, chart) = ui.input_mut(|input| {
            // Shift first: a plain Return is matched whatever is held with it.
            let keep = input.consume_key(Modifiers::SHIFT, Key::Enter);
            (keep, input.consume_key(Modifiers::NONE, Key::Enter))
        });
        let timeframe = offers.list().get(self.highlighted).copied()?;
        if keep {
            Some(Outcome::ChartAndKeep(timeframe))
        } else {
            chart.then_some(Outcome::Chart(timeframe))
        }
    }

    /// The title, the field and what it offers. Returns what was picked, by key or click.
    fn body(&mut self, ui: &mut Ui, field_id: Id, sources: &[Listing]) -> Option<Outcome> {
        ui.label(kit::text(
            tr!("Change interval"),
            size::HEADLINE,
            SEMIBOLD,
            theme::text_primary(),
        ));
        ui.add_space(10.0);
        let focus = std::mem::take(&mut self.focus);
        if focus {
            // Before the field is drawn, so that it takes in what this very frame holds.
            ui.memory_mut(|memory| memory.request_focus(field_id));
            // The field remembers its caret from the last time the box was up: typing goes on
            // after what is in it now.
            let mut state = egui::text_edit::TextEditState::default();
            let end = egui::text::CCursor::new(self.query.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), field_id);
        }
        let field = compact_search_box(
            ui,
            Icon::Clock,
            &mut self.query,
            false,
            tr!("22m, 3h, 2D"),
            field_id,
            focus,
        );
        if field.cleared {
            self.query.clear();
        }
        if field.changed || field.cleared {
            self.highlighted = 0;
        }
        let offers = Offers::read(&self.query);
        self.highlighted = self.highlighted.min(offers.list().len().saturating_sub(1));
        let mut picked = self.read_return(ui, &offers);
        match offers {
            Offers::Empty => {}
            Offers::Refused(error) => {
                ui.add_space(8.0);
                note(ui, &labels::timeframe_error(error));
            }
            Offers::List(list) => {
                ui.add_space(8.0);
                for (index, timeframe) in list.iter().enumerate() {
                    let name = labels::timeframe_length(*timeframe);
                    let row = MenuRow {
                        focused: index == self.highlighted,
                        reserve_icon: false,
                        ..MenuRow::new(&name)
                    };
                    if kit::menu_row(ui, row).clicked() {
                        picked = Some(Outcome::Chart(*timeframe));
                    }
                }
                if let Some(warning) = warning::cannot_chart(sources, list[self.highlighted]) {
                    ui.add_space(6.0);
                    note(ui, &warning);
                }
            }
        }
        picked
    }
}

/// A line under the field or the list: why the text is refused, or what cannot draw it.
fn note(ui: &mut Ui, message: &str) {
    ui.add(
        egui::Label::new(kit::text(
            message,
            size::CAPTION,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Event {
        Event::Text(value.to_owned())
    }

    fn offered(query: &str) -> Vec<String> {
        Offers::read(query)
            .list()
            .iter()
            .map(|timeframe| timeframe.label())
            .collect()
    }

    #[test]
    fn a_typed_digit_opens_the_box_and_is_taken_from_the_input() {
        let mut events = vec![text("5"), text("x")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::NONE),
            Some("5".to_owned())
        );
        assert_eq!(events, vec![text("x")]);
    }

    #[test]
    fn a_comma_opens_it_empty() {
        let mut events = vec![text(",")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::NONE),
            Some(String::new())
        );
        assert!(events.is_empty());
    }

    #[test]
    fn letters_symbols_and_a_leading_zero_do_not_open_it() {
        for typed in ["h", "D", "+", "5m", "", "0", "."] {
            let mut events = vec![text(typed)];
            assert_eq!(IntervalJump::take_seed(&mut events, Modifiers::NONE), None);
            assert_eq!(events.len(), 1, "{typed:?} must stay for the others");
        }
    }

    #[test]
    fn a_digit_held_with_a_chord_modifier_is_a_shortcut_not_typing() {
        for modifiers in [Modifiers::COMMAND, Modifiers::CTRL, Modifiers::ALT] {
            let mut events = vec![text("5")];
            assert_eq!(IntervalJump::take_seed(&mut events, modifiers), None);
            assert_eq!(events.len(), 1);
        }
    }

    #[test]
    fn a_digit_typed_with_shift_opens_it_as_on_an_azerty_keyboard() {
        let mut events = vec![text("5")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::SHIFT),
            Some("5".to_owned())
        );
        // On a QWERTY keyboard the same key types a symbol, which is left alone.
        let mut events = vec![text("%")];
        assert_eq!(IntervalJump::take_seed(&mut events, Modifiers::SHIFT), None);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn digits_struck_within_one_frame_are_all_taken() {
        let mut events = vec![text("1"), text("0")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::NONE),
            Some("10".to_owned())
        );
        assert!(events.is_empty());
    }

    #[test]
    fn a_number_is_offered_in_every_unit_that_takes_it() {
        assert_eq!(offered("5"), ["5m", "5s", "5h", "5D", "5W", "5M"]);
        assert_eq!(offered("15"), ["15m", "15s", "15h", "15D", "15W"]);
        // Sixty minutes are an hour, and there is no sixtieth second or hour.
        assert_eq!(offered("60"), ["1h", "60D"]);
        assert_eq!(offered("1440"), ["24h"]);
    }

    #[test]
    fn a_unit_letter_narrows_the_list() {
        assert_eq!(offered("5h"), ["5h"]);
        assert_eq!(offered("2 d"), ["2D"]);
        assert_eq!(offered("5m"), ["5m", "5M"]);
        assert_eq!(offered("5M"), ["5M", "5m"]);
        assert_eq!(offered("90m"), ["90m"]);
        assert_eq!(offered("1y"), ["1Y"]);
    }

    #[test]
    fn what_no_unit_takes_is_refused_with_its_reason() {
        assert_eq!(Offers::read("  "), Offers::Empty);
        for query in ["0", "5x", "x", "5000", "25h"] {
            assert_eq!(
                Offers::read(query),
                Offers::Refused(Timeframe::parse(query).unwrap_err()),
                "{query}"
            );
        }
    }
}
