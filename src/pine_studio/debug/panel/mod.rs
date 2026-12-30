//! The debug panel under the code editor: what the script is doing, its variables, and the lists a
//! debugger keeps (watches, call stack, breakpoints, console).
//!
//! It draws a [`DebugPanel`] and returns the [`PanelAction`]s the person asked for; it changes
//! nothing itself. On a wide window the variables take the left and the lists stack on the right;
//! on a narrow one everything stacks in one column.

mod bar_break;
mod lists;
mod toolbar;
mod tree;
mod widgets;

use std::cell::RefCell;

use eframe::egui::{
    self, Align, Layout, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::i18n::tr;
use crate::pine_studio::debug::{DebugPanel, PanelAction, PanelUi, Section};
use crate::pine_studio::library::prefs::LayoutPrefs;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::kit::split::{self, Axis, DefaultLength, SplitSpec, SplitState};
use crate::ui::pine::bar_time;
use crate::ui::theme;
use degenview_pine::debug::{
    BarContext, BreakpointState, DebugCommand, DebugState, Outcome, StopReason,
};

pub use toolbar::panel_button;

use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::Calendar;
use widgets::{ROW, flat_filter, icon_button, mono, placeholder, section_header};

const CONTROLS_HEIGHT: f32 = 36.0;
const STRIP_HEIGHT: f32 = 24.0;
/// The most of the controls bar a note may take.
const NOTICE_SHARE: f32 = 0.4;
/// Room left of the buttons below which the status is left out, and below which it is a dot.
const DOT_ROOM: f32 = 30.0;
const TEXT_ROOM: f32 = 110.0;
/// Below this width the two columns stack.
const WIDE: f32 = 640.0;

/// What the sections need to draw.
struct Context<'a> {
    panel: &'a DebugPanel,
    state: &'a mut PanelUi,
    actions: &'a mut Vec<PanelAction>,
    sections: &'a mut u8,
    statuses: &'a [(u64, BreakpointState)],
    source: &'a str,
}

impl Context<'_> {
    fn is_open(&self, section: Section) -> bool {
        *self.sections & section as u8 != 0
    }

    fn toggle(&mut self, section: Section) {
        *self.sections ^= section as u8;
    }
}

/// Draws the panel into the space `ui` has left, and returns what was asked of it.
pub fn show(
    ui: &mut Ui,
    panel: &mut DebugPanel,
    prefs: &mut LayoutPrefs,
    source: &str,
    out_of_date: bool,
) -> Vec<PanelAction> {
    // The panel's own state (text being typed, a popover) is lent to the drawing, which reads the
    // rest of the panel.
    let mut state = std::mem::take(&mut panel.ui);
    let statuses: Vec<(u64, BreakpointState)> = panel
        .statuses()
        .iter()
        .map(|status| (status.id, status.state.clone()))
        .collect();
    let actions = draw(ui, panel, &mut state, &statuses, prefs, source, out_of_date);
    panel.ui = state;
    actions
}

fn draw(
    ui: &mut Ui,
    panel: &DebugPanel,
    state: &mut PanelUi,
    statuses: &[(u64, BreakpointState)],
    prefs: &mut LayoutPrefs,
    source: &str,
    out_of_date: bool,
) -> Vec<PanelAction> {
    let mut actions = Vec::new();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter().rect_filled(full, 0.0, theme::background());
    let controls = Rect::from_min_size(full.min, vec2(full.width(), CONTROLS_HEIGHT));
    controls_bar(ui, controls, panel, out_of_date, &mut actions);
    let mut top = controls.bottom();
    if let Some(bar) = panel.bar() {
        let strip = Rect::from_min_max(
            pos2(full.left(), top),
            pos2(full.right(), top + STRIP_HEIGHT),
        );
        bar_strip(ui, strip, bar, &panel.label, panel.shown.is_some());
        top = strip.bottom();
    }
    let body = Rect::from_min_max(pos2(full.left(), top), full.max);
    let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body));
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));

    let mut context = Context {
        panel,
        state,
        actions: &mut actions,
        sections: &mut prefs.debug_sections,
        statuses,
        source,
    };
    if body.width() >= WIDE {
        let spec = SplitSpec {
            axis: Axis::Horizontal,
            secondary_first: false,
            min_primary: 260.0,
            min_secondary: 260.0,
            max_secondary: f32::MAX,
            default: DefaultLength::Fraction(0.46),
        };
        let mut split_state = SplitState {
            length: prefs.debug_side_width,
            visible: true,
        };
        let cell = RefCell::new(&mut context);
        split::show(
            &mut body_ui,
            egui::Id::unique("script-debug-columns"),
            spec,
            &mut split_state,
            |ui| variables_pane(ui, &mut cell.borrow_mut(), true),
            |ui| sections_pane(ui, &mut cell.borrow_mut(), true),
        );
        prefs.debug_side_width = split_state.length;
    } else {
        stacked(&mut body_ui, &mut context);
    }
    actions
}

// MARK: Controls

/// The transport buttons, then what the session is doing, and at the right a note, what renews the
/// session and the close button.
fn controls_bar(
    ui: &mut Ui,
    rect: Rect,
    panel: &DebugPanel,
    out_of_date: bool,
    actions: &mut Vec<PanelAction>,
) {
    ui.painter().rect_filled(rect, 0.0, theme::chrome());
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    let inner = rect.shrink2(vec2(8.0, 0.0));
    // The right side is drawn first so the status text on the left knows where to stop.
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 8.0;
    if icons::button(
        &mut right,
        Icon::Xmark,
        22.0,
        theme::text_secondary(),
        tr!("Close the debugger panel"),
    )
    .clicked()
    {
        actions.push(PanelAction::Close);
    }
    if out_of_date && panel.has_session() {
        let response = kit::push_button(
            &mut right,
            Some(Icon::Restart),
            tr!("Restart on the new code"),
            true,
        )
        .on_hover_text(tr!(
            "The script was edited after this session began; it is still running the old text."
        ));
        if response.clicked() {
            actions.push(PanelAction::Command(DebugCommand::Restart));
        }
    }
    if let Some(notice) = &panel.notice {
        right.scope(|ui| {
            ui.set_max_width(inner.width() * NOTICE_SHARE);
            ui.add(
                egui::Label::new(kit::text(
                    notice.text.clone(),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    if notice.error {
                        theme::syntax::string()
                    } else {
                        theme::text_secondary()
                    },
                ))
                .truncate(),
            )
            .on_hover_text(notice.text.clone());
        });
    }
    let limit = right.min_rect().left() - 8.0;

    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                inner.min,
                pos2(limit.max(inner.min.x), inner.max.y),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.spacing_mut().item_spacing.x = 4.0;
    for command in toolbar::transport(&mut left, panel) {
        actions.push(PanelAction::Command(command));
    }
    let room = limit - left.next_widget_position().x;
    if room < DOT_ROOM {
        return;
    }
    left.add_space(6.0);
    let (separator, _) = left.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
    left.painter().line_segment(
        [separator.center_top(), separator.center_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    left.add_space(6.0);
    let (color, text) = headline(panel);
    let (dot, response) = left.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    left.painter().circle_filled(dot.center(), 4.0, color);
    // Too narrow for words: the dot alone, and the words on hover.
    if room < TEXT_ROOM {
        response.on_hover_text(text);
        return;
    }
    left.add_space(2.0);
    left.add(
        egui::Label::new(kit::text(
            text.clone(),
            kit::size::BODY - 0.5,
            kit::MEDIUM,
            theme::text_primary(),
        ))
        .truncate(),
    )
    .on_hover_text(text);
}

fn headline(panel: &DebugPanel) -> (eframe::egui::Color32, String) {
    let resting = theme::text_tertiary();
    match panel.state_of_session() {
        DebugState::Idle => (
            resting,
            tr!(
                "Not debugging — press ▶ to run to a breakpoint, or step to start at the first line"
            )
            .to_owned(),
        ),
        DebugState::Preparing => (resting, tr!("Starting…").to_owned()),
        DebugState::Running => (kit::GREEN, tr!("Running").to_owned()),
        DebugState::Pausing => (theme::editor_debug_line(), tr!("Pausing…").to_owned()),
        DebugState::Stopping => (resting, tr!("Stopping…").to_owned()),
        DebugState::Paused => match panel.shown.as_ref().map(|shown| &shown.snapshot) {
            Some(snapshot) => {
                let line = snapshot.stop.location.map(|location| location.line);
                let paused = theme::editor_debug_line();
                match &snapshot.stop.reason {
                    StopReason::Breakpoint(_) => (
                        paused,
                        match line {
                            Some(line) => tr!("Paused on a breakpoint at line {line}", line = line),
                            None => tr!("Paused on a breakpoint").to_owned(),
                        },
                    ),
                    StopReason::Step => (
                        paused,
                        match line {
                            Some(line) => tr!("Paused at line {line}", line = line),
                            None => tr!("Paused").to_owned(),
                        },
                    ),
                    StopReason::Pause => (
                        paused,
                        match line {
                            Some(line) => tr!("Paused by request at line {line}", line = line),
                            None => tr!("Paused by request").to_owned(),
                        },
                    ),
                    StopReason::Bar => (
                        paused,
                        tr!(
                            "Paused at the start of bar {bar}",
                            bar = snapshot.stop.bar_index
                        ),
                    ),
                    StopReason::Exception(error) => (
                        theme::editor_breakpoint(),
                        match line {
                            Some(line) => tr!(
                                "{code} at line {line}: {message}",
                                code = error.code,
                                line = line,
                                message = error.message
                            ),
                            None => tr!(
                                "{code}: {message}",
                                code = error.code,
                                message = error.message
                            ),
                        },
                    ),
                }
            }
            None => (theme::editor_debug_line(), tr!("Paused").to_owned()),
        },
        DebugState::Completed => match &panel.outcome {
            Some(Outcome::Stopped) => (resting, tr!("Stopped").to_owned()),
            _ => (
                kit::GREEN,
                tr!("Finished — the script ran to the end of the bars").to_owned(),
            ),
        },
        DebugState::Failed => match panel.failure() {
            Some(error) => (
                theme::editor_breakpoint(),
                tr!(
                    "{code}: {message}",
                    code = error.code,
                    message = error.message
                ),
            ),
            None => (
                theme::editor_breakpoint(),
                tr!("The script failed").to_owned(),
            ),
        },
    }
}

fn bar_strip(ui: &mut Ui, rect: Rect, bar: &BarContext, label: &str, stopped: bool) {
    ui.painter().rect_filled(rect, 0.0, theme::ink(4));
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(12.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    let dim = |text: String| {
        kit::text(
            text,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        )
    };
    let strong = |text: String| {
        kit::text(
            text,
            kit::size::SUBHEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        )
    };
    match &bar.request {
        Some(request) => {
            row.label(strong(
                tr!("Request bar {bar}", bar = bar.bar_index).to_uppercase(),
            ));
            row.label(dim(format!(
                "{} / {}",
                request.symbol,
                degenview_pine::debug::timeframe_label(request.interval_seconds)
            )));
            row.label(dim(tr!("chart bar {bar}", bar = request.chart_bar_index)));
        }
        None => {
            row.label(strong(tr!("Bar {bar}", bar = bar.bar_index).to_uppercase()));
            if !label.is_empty() {
                row.label(dim(label.to_owned()));
            }
            row.label(dim(if bar.historical {
                tr!("Historical")
            } else {
                tr!("Realtime")
            }
            .to_owned()));
            row.label(dim(if bar.confirmed {
                tr!("Confirmed")
            } else {
                tr!("Unconfirmed")
            }
            .to_owned()));
        }
    }
    row.label(dim(bar_when(bar.calendar, bar.time_ms)));
    if row.available_width() > 300.0 {
        row.label(mono(
            format!(
                "O {}  H {}  L {}  C {}  V {}",
                number(bar.open),
                number(bar.high),
                number(bar.low),
                number(bar.close),
                number(bar.volume)
            ),
            10.5,
            theme::text_secondary(),
        ));
    }
    if !stopped {
        row.label(dim(tr!("last stop").to_owned()));
    }
}

fn number(value: f64) -> String {
    degenview_pine::builtins::number_format::text(
        &degenview_pine::runtime::value::RuntimeValue::Float(value),
        0.01,
    )
}

/// When a bar is: the trading date of a stock's day or longer, else the moment it opens (UTC).
fn bar_when(calendar: Option<Calendar>, time_ms: i64) -> String {
    bar_time::iso_date(calendar, time_ms).unwrap_or_else(|| format_time(time_ms))
}

/// `2026-10-24 12:00` (UTC).
fn format_time(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60
    )
}

// MARK: Variables

fn variables_pane(ui: &mut Ui, context: &mut Context<'_>, with_header: bool) {
    let panel = context.panel;
    if with_header {
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        ui.painter().rect_filled(header, 0.0, theme::ink(6));
        ui.painter().line_segment(
            [header.left_bottom(), header.right_bottom()],
            Stroke::new(1.0, kit::hairline()),
        );
        let mut row = ui.new_child(
            UiBuilder::new()
                .max_rect(header.shrink2(vec2(12.0, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        row.label(kit::text(
            tr!("Variables").to_uppercase(),
            kit::size::CAPTION + 0.5,
            kit::SEMIBOLD,
            theme::text_secondary(),
        ));
        if let Some(shown) = panel.shown.as_ref()
            && let Some(frame) = shown
                .snapshot
                .stack
                .iter()
                .find(|frame| frame.index == shown.frame)
            && shown.frame != shown.snapshot.frame
        {
            row.label(kit::text(
                tr!("in {frame}", frame = frame.label),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_tertiary(),
            ));
        }
        row.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let id = egui::Id::unique("script-debug-filter");
            flat_filter(
                ui,
                id,
                &mut context.state.filter,
                tr!("Filter variables"),
                190.0,
            );
        });
    }
    let Some(shown) = panel.shown.as_ref() else {
        placeholder(
            ui,
            tr!("Nothing to inspect"),
            tr!("Variables appear here when the script is stopped at a breakpoint or a step."),
        );
        return;
    };
    let lines = tree::variable_lines(shown, &context.state.filter);
    if lines.is_empty() {
        placeholder(
            ui,
            if context.state.filter.trim().is_empty() {
                tr!("No variables in scope")
            } else {
                tr!("No matches")
            },
            "",
        );
        return;
    }
    let stale = !panel.is_paused();
    // The list takes the keyboard once a row is picked: arrows move, Right and Left open and close.
    let list_id = egui::Id::unique("script-debug-variables-list");
    let focused = ui.memory(|memory| memory.has_focus(list_id));
    if focused {
        // The arrows are this list's: egui would otherwise move the focus with them.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                list_id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let navigation = tree::navigate(
            ui,
            &lines,
            shown,
            context.state.cursor.as_deref(),
            context.actions,
        );
        context.state.cursor = navigation.cursor;
        if let Some(index) = navigation.reveal {
            context.state.reveal = Some(index);
        }
    }
    let mut area = ScrollArea::vertical()
        .id_salt("script-debug-variables")
        .auto_shrink([false, false]);
    if let Some(offset) = context.state.scroll_to.take() {
        area = area.vertical_scroll_offset(offset);
    }
    let before = context.actions.len();
    let cursor = context.state.cursor.clone();
    let output = ui
        .add_enabled_ui(!stale, |ui| {
            // `show_rows` sizes the content from this ui's row spacing; the rows are laid out with
            // none, so the spacing left on would add a blank strip below the last row that the
            // scroll bar counts but no row ever reaches.
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            area.show_rows(ui, ROW, lines.len(), |ui, range| {
                tree::show_rows(
                    ui,
                    &lines[range],
                    shown,
                    context.actions,
                    true,
                    cursor.as_deref(),
                );
            })
        })
        .inner;
    context.state.list_extent = output.content_size.y;
    if context.actions[before..]
        .iter()
        .any(|action| matches!(action, PanelAction::Cursor(_)))
    {
        ui.memory_mut(|memory| memory.request_focus(list_id));
    }
    // The list is a stop on the Tab order, and says so while it has the keys.
    let response = ui.interact(
        output.inner_rect,
        list_id,
        Sense::focusable_noninteractive(),
    );
    if focused {
        ui.painter().rect_stroke(
            output.inner_rect.shrink(1.0),
            0.0,
            Stroke::new(1.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            egui::StrokeKind::Inside,
        );
    }
    let _ = response;
    if let Some(index) = context.state.reveal.take() {
        let top = index as f32 * ROW;
        let height = output.inner_rect.height();
        let offset = output.state.clamped_offset().y;
        if top < offset {
            context.state.scroll_to = Some(top);
        } else if top + ROW > offset + height {
            context.state.scroll_to = Some(top + ROW - height);
        }
        ui.ctx().request_repaint();
    }
}

// MARK: The other sections

fn sections_pane(ui: &mut Ui, context: &mut Context<'_>, scroll: bool) {
    let body = |ui: &mut Ui, context: &mut Context<'_>| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        section(ui, context, Section::Watches);
        section(ui, context, Section::Stack);
        section(ui, context, Section::Breakpoints);
        section(ui, context, Section::Console);
    };
    if scroll {
        ScrollArea::vertical()
            .id_salt("script-debug-sections")
            .auto_shrink([false, false])
            .show(ui, |ui| body(ui, context));
    } else {
        body(ui, context);
    }
}

fn stacked(ui: &mut Ui, context: &mut Context<'_>) {
    ScrollArea::vertical()
        .id_salt("script-debug-stacked")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let count = context
                .panel
                .shown
                .as_ref()
                .map(|shown| shown.variables.iter().map(|g| g.variables.len()).sum());
            section_header(ui, tr!("Variables"), count, true, |_| {});
            ui.allocate_ui(vec2(ui.available_width(), 190.0), |ui| {
                variables_pane(ui, context, false);
            });
            sections_pane(ui, context, false);
        });
}

fn section(ui: &mut Ui, context: &mut Context<'_>, which: Section) {
    let panel = context.panel;
    let open = context.is_open(which);
    let (title, count) = match which {
        Section::Watches => (tr!("Watches"), Some(panel.state.watches.len())),
        Section::Stack => (tr!("Call Stack"), Some(panel.stack().len())),
        Section::Breakpoints => (tr!("Breakpoints"), Some(panel.state.breakpoints.len())),
        Section::Console => (tr!("Console"), None),
    };
    let mut trailing_actions = Vec::new();
    let toggled = section_header(ui, title, count, open, |ui| match which {
        Section::Breakpoints if !panel.state.breakpoints.is_empty() => {
            if icon_button(ui, Icon::Trash, true, tr!("Remove all breakpoints")) {
                trailing_actions.push(PanelAction::RemoveAllBreakpoints);
            }
            let all_on = panel.state.breakpoints.iter().all(|b| b.spec.enabled);
            if icon_button(
                ui,
                if all_on { Icon::EyeSlash } else { Icon::Eye },
                true,
                if all_on {
                    tr!("Disable all breakpoints")
                } else {
                    tr!("Enable all breakpoints")
                },
            ) {
                trailing_actions.push(PanelAction::EnableAllBreakpoints(!all_on));
            }
        }
        Section::Console
            if !panel.console.is_empty()
                && icon_button(ui, Icon::Trash, true, tr!("Clear the console")) =>
        {
            trailing_actions.push(PanelAction::ClearConsole);
        }
        _ => {}
    });
    context.actions.append(&mut trailing_actions);
    if toggled {
        context.toggle(which);
    }
    if !open {
        return;
    }
    match which {
        Section::Watches => lists::watches(ui, panel, context.state, context.actions),
        Section::Stack => lists::call_stack(ui, panel, context.actions),
        Section::Breakpoints => {
            lists::breakpoints(
                ui,
                panel,
                context.statuses,
                context.source,
                context.state,
                context.actions,
            );
            bar_break::show(ui, context);
        }
        Section::Console => lists::console(ui, panel, context.state, context.actions),
    }
}

/// A bar's open time as a person types it: `2026-10-24 12:00`, with seconds only when it has them.
pub(in crate::pine_studio) fn bar_time_text(ms: i64) -> String {
    let base = format_time(ms);
    match ms.div_euclid(1000).rem_euclid(60) {
        0 => base,
        seconds => format!("{base}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_792_843_200_000), "2026-10-24 12:00");
        assert_eq!(
            format_time(951_868_800_000 + 3_600_000 * 5 + 60_000 * 7),
            "2000-03-01 05:07"
        );
        assert_eq!(format_time(-1000), "1969-12-31 23:59");
    }

    #[test]
    fn a_stocks_day_is_written_as_its_trading_date() {
        use degenview_market_core::{Timeframe, market::bucket::Grid};
        let on = |grid, timeframe| Some(Calendar { grid, timeframe });
        let open = 1_797_949_800_000;
        let midnight = open - 52_200_000;
        let daily = on(Grid::UsEquities, Timeframe::DAY_1);
        assert_eq!(bar_when(daily, open), "2026-12-22");
        assert_eq!(bar_when(daily, midnight), "2026-12-22");
        let hourly = on(Grid::UsEquities, Timeframe::HOUR_1);
        assert_eq!(bar_when(hourly, open), "2026-12-22 14:30");
        let crypto = on(Grid::Utc, Timeframe::DAY_1);
        assert_eq!(bar_when(crypto, midnight), "2026-12-22 00:00");
    }

    #[test]
    fn a_picked_bar_round_trips_through_the_text_the_break_parses() {
        use degenview_pine::debug::BarBreak;
        for ms in [
            0,
            1_792_843_200_000,
            1_792_843_230_000,
            951_868_800_000 + 60_000 * 7,
        ] {
            let text = bar_time_text(ms);
            assert_eq!(
                crate::pine_studio::debug::parse_bar_break(&text),
                Some(BarBreak::Time(ms)),
                "{text}"
            );
        }
    }
}
