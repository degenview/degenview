//! The debug panel under the code editor: what the script is doing, its variables, and the lists a
//! debugger keeps (watches, call stack, breakpoints, console).
//!
//! It draws a [`View`] of the [`DebugPanel`] and returns the [`PanelAction`]s the person asked for;
//! of the debugger it changes nothing itself, only what its own controls hold ([`PanelUi`]). On a
//! wide window the variables take the left and the lists stack on the right; on a narrow one
//! everything stacks in one column.

mod bar_break;
mod breakpoint_editor;
mod breakpoints;
mod call_stack;
mod console;
mod controls;
mod toolbar;
mod tree;
mod ui_state;
mod variables;
mod watches;
mod widgets;

use std::cell::RefCell;

use eframe::egui::{
    self, Align, Layout, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::i18n::tr;
use crate::pine_studio::debug::bars::{ChartBars, format_time};
use crate::pine_studio::debug::console::Console;
use crate::pine_studio::debug::lines::ScriptLines;
use crate::pine_studio::debug::run::{Run, Shown};
use crate::pine_studio::debug::state::ScriptDebugState;
use crate::pine_studio::debug::{DebugPanel, Notice, PanelAction, Section};
use crate::pine_studio::library::prefs::LayoutPrefs;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::kit::split::{self, Axis, DefaultLength, SplitSpec, SplitState};
use crate::ui::pine::bar_time;
use crate::ui::theme;
use degenview_pine::debug::{BarBreak, BarContext};

pub use toolbar::panel_button;
#[cfg(test)]
pub use ui_state::HitKind;
pub use ui_state::PanelUi;

use degenview_market_core::market::bucket::Calendar;
use widgets::{icon_button, mono, section_header};

const CONTROLS_HEIGHT: f32 = 36.0;
const STRIP_HEIGHT: f32 = 24.0;
/// Below this width the two columns stack.
const WIDE: f32 = 640.0;

/// The debugger as it is this frame.
#[derive(Clone, Copy)]
struct View<'a> {
    run: Option<&'a Run>,
    state: &'a ScriptDebugState,
    lines: &'a ScriptLines,
    console: &'a Console,
    bars: &'a ChartBars,
    bar_break: Option<BarBreak>,
    picking_bar: bool,
    notice: Option<&'a Notice>,
    /// The editor's text.
    source: &'a str,
    /// The session runs another text than that.
    out_of_date: bool,
}

impl<'a> View<'a> {
    /// The stop the script is at, or the last one it was at.
    fn shown(&self) -> Option<&'a Shown> {
        self.run?.shown()
    }
}

/// What the sections need to draw.
struct Context<'a> {
    view: View<'a>,
    state: &'a mut PanelUi,
    actions: &'a mut Vec<PanelAction>,
    sections: &'a mut u8,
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
    panel.lines.check(panel.kept.state());
    let view = View {
        run: panel.run.as_ref(),
        state: panel.kept.state(),
        lines: &panel.lines,
        console: &panel.console,
        bars: &panel.bars,
        bar_break: panel.bar_break,
        picking_bar: panel.picking_bar,
        notice: panel.notice.as_ref(),
        source,
        out_of_date,
    };
    draw(ui, view, &mut panel.ui, prefs)
}

fn draw(
    ui: &mut Ui,
    view: View<'_>,
    state: &mut PanelUi,
    prefs: &mut LayoutPrefs,
) -> Vec<PanelAction> {
    let mut actions = Vec::new();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter().rect_filled(full, 0.0, theme::background());
    let controls = Rect::from_min_size(full.min, vec2(full.width(), CONTROLS_HEIGHT));
    controls::show(ui, controls, view, &mut actions);
    let mut top = controls.bottom();
    if let Some(run) = view.run
        && let Some(shown) = run.shown()
    {
        let strip = Rect::from_min_max(
            pos2(full.left(), top),
            pos2(full.right(), top + STRIP_HEIGHT),
        );
        bar_strip(ui, strip, &shown.snapshot.bar, &run.label);
        top = strip.bottom();
    }
    let body = Rect::from_min_max(pos2(full.left(), top), full.max);
    let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body));
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));

    let mut context = Context {
        view,
        state,
        actions: &mut actions,
        sections: &mut prefs.debug_sections,
    };
    if body.width() >= WIDE {
        side_by_side(&mut body_ui, &mut context, &mut prefs.debug_side_width);
    } else {
        stacked(&mut body_ui, &mut context);
    }
    actions
}

/// The variables at the left, and the other sections in a column of `side_width` at the right.
fn side_by_side(ui: &mut Ui, context: &mut Context<'_>, side_width: &mut f32) {
    let spec = SplitSpec {
        axis: Axis::Horizontal,
        secondary_first: false,
        min_primary: 260.0,
        min_secondary: 260.0,
        max_secondary: f32::MAX,
        default: DefaultLength::Fraction(0.46),
    };
    let mut split_state = SplitState {
        length: *side_width,
        visible: true,
    };
    let cell = RefCell::new(context);
    split::show(
        ui,
        egui::Id::unique("script-debug-columns"),
        spec,
        &mut split_state,
        |ui| {
            let context = &mut *cell.borrow_mut();
            variables::header(ui, context.view.shown(), &mut context.state.filter);
            variables::list(ui, context);
        },
        |ui| {
            ScrollArea::vertical()
                .id_salt("script-debug-sections")
                .auto_shrink([false, false])
                .show(ui, |ui| sections(ui, &mut cell.borrow_mut()));
        },
    );
    *side_width = split_state.length;
}

/// Everything in one column.
fn stacked(ui: &mut Ui, context: &mut Context<'_>) {
    ScrollArea::vertical()
        .id_salt("script-debug-stacked")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let count = context
                .view
                .shown()
                .map(|shown| shown.variables.iter().map(|g| g.variables.len()).sum());
            section_header(ui, tr!("Variables"), count, true, |_| {});
            ui.allocate_ui(vec2(ui.available_width(), 190.0), |ui| {
                variables::list(ui, context);
            });
            sections(ui, context);
        });
}

fn bar_strip(ui: &mut Ui, rect: Rect, bar: &BarContext, label: &str) {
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

// MARK: The other sections

fn sections(ui: &mut Ui, context: &mut Context<'_>) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    section(ui, context, Section::Watches);
    section(ui, context, Section::Stack);
    section(ui, context, Section::Breakpoints);
    section(ui, context, Section::Console);
}

fn section(ui: &mut Ui, context: &mut Context<'_>, which: Section) {
    let view = context.view;
    let open = context.is_open(which);
    let (title, count) = match which {
        Section::Watches => (tr!("Watches"), Some(view.state.watches.len())),
        Section::Stack => {
            let depth = view.shown().map_or(0, |shown| shown.snapshot.stack.len());
            (tr!("Call Stack"), Some(depth))
        }
        Section::Breakpoints => (tr!("Breakpoints"), Some(view.state.breakpoints.len())),
        Section::Console => (tr!("Console"), None),
    };
    let toggled = section_header(ui, title, count, open, |ui| {
        section_buttons(ui, which, view, context.actions);
    });
    if toggled {
        context.toggle(which);
    }
    if !open {
        return;
    }
    match which {
        Section::Watches => watches::show(ui, context),
        Section::Stack => call_stack::show(ui, view.shown(), context.actions),
        Section::Breakpoints => {
            breakpoints::show(ui, context);
            bar_break::show(ui, context);
        }
        Section::Console => console::show(ui, context),
    }
}

/// The buttons at the right of a section's header.
fn section_buttons(ui: &mut Ui, which: Section, view: View<'_>, actions: &mut Vec<PanelAction>) {
    match which {
        Section::Breakpoints if !view.state.breakpoints.is_empty() => {
            if icon_button(ui, Icon::Trash, true, tr!("Remove all breakpoints")) {
                actions.push(PanelAction::RemoveAllBreakpoints);
            }
            let all_on = view.state.breakpoints.iter().all(|b| b.spec.enabled);
            let (icon, tip) = if all_on {
                (Icon::EyeSlash, tr!("Disable all breakpoints"))
            } else {
                (Icon::Eye, tr!("Enable all breakpoints"))
            };
            if icon_button(ui, icon, true, tip) {
                actions.push(PanelAction::EnableAllBreakpoints(!all_on));
            }
        }
        Section::Console if !view.console.is_empty() => clear_console_button(ui, actions),
        _ => {}
    }
}

fn clear_console_button(ui: &mut Ui, actions: &mut Vec<PanelAction>) {
    if icon_button(ui, Icon::Trash, true, tr!("Clear the console")) {
        actions.push(PanelAction::ClearConsole);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
