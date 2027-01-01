//! "Stop at bar": pause at the start of a chosen bar, whatever the script is running there.
//!
//! The bar is chosen by its index, by clicking a candle on the preview chart, or by its date and
//! time, picked from the bars that exist. Whichever way it was chosen, the other two show it.

use eframe::egui::{self, Align, Layout, Rect, Sense, Ui, Vec2, vec2};

use super::Context;
use super::widgets::text_field;
use crate::i18n::{tr, tr_c};
use crate::pine_studio::debug::bars::{bar_time_text, parse_bar_break};
use crate::pine_studio::debug::{DebugPanel, PanelAction};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::pine::bar_time;
use crate::ui::theme;
use degenview_market_core::market::bucket::Calendar;
use degenview_pine::debug::BarBreak;

/// Where the armed stop lands among the chart's bars.
enum Armed {
    /// The bar it stops at.
    Bar(usize),
    /// It names a bar the chart does not have.
    Missing(String),
}

fn armed(panel: &DebugPanel) -> Option<Armed> {
    let text = panel.bar_break.as_deref()?;
    let times = &panel.bar_times;
    Some(match parse_bar_break(text)? {
        BarBreak::Index(index) => match usize::try_from(index).ok().filter(|i| *i < times.len()) {
            Some(index) => Armed::Bar(index),
            None => Armed::Missing(match times.len().checked_sub(1) {
                Some(last) => tr!(
                    "Bar {index} is past the last bar ({last})",
                    index = index,
                    last = last
                ),
                None => tr!("Bar {index} is past the last bar", index = index),
            }),
        },
        BarBreak::Time(time) => {
            let index = times.partition_point(|open| *open < time);
            if index < times.len() {
                Armed::Bar(index)
            } else {
                Armed::Missing(tr!(
                    "No bar opens at or after {time}",
                    time = missing_text(panel, time)
                ))
            }
        }
    })
}

/// A time no bar reaches, as the list of dates would write it. A date the chart does have (the time
/// is of a shorter bar, picked before the timeframe changed) is written with its time.
fn missing_text(panel: &DebugPanel, time_ms: i64) -> String {
    bar_time::iso_date(panel.bar_calendar, time_ms)
        .filter(|date| panel.day_labels.last() != Some(date))
        .unwrap_or_else(|| bar_time_text(time_ms))
}

pub(super) fn show(ui: &mut Ui, context: &mut Context<'_>) {
    let panel = context.panel;
    let bars = panel.bar_times.len();
    let armed = armed(panel);
    let armed_bar = match &armed {
        Some(Armed::Bar(index)) => Some(*index),
        _ => None,
    };

    ui.add_space(6.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, kit::hairline());
    ui.add_space(10.0);

    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            ui.label(kit::text(
                tr!("Stop at bar"),
                kit::size::SUBHEADLINE,
                kit::SEMIBOLD,
                theme::text_secondary(),
            ));
            ui.label(kit::text(
                tr!("Pauses at the start of a bar, wherever the script is in it."),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_tertiary(),
            ));
            ui.add_space(2.0);
            controls(ui, context, bars, armed_bar);
            if let Some(armed) = &armed {
                ui.add_space(2.0);
                status(ui, context, armed);
            }
        });
    ui.add_space(12.0);
}

/// One line: pick a candle on the chart, type the bar's index, or choose its date and time.
fn controls(ui: &mut Ui, context: &mut Context<'_>, bars: usize, armed_bar: Option<usize>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        select_button(ui, context);
        index_field(ui, context, bars, armed_bar);
        pickers(ui, context, armed_bar);
    });
    let typed = context.state.bar_input.trim();
    if bars > 0
        && typed.parse::<usize>().is_ok_and(|index| index >= bars)
        && ui.memory(|memory| memory.has_focus(ui.scope_id().with("bar-index")))
    {
        ui.label(kit::text(
            tr!("The bars are numbered 0 to {last}.", last = bars - 1),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::syntax::string(),
        ));
    }
}

/// The bar's index, typed or taken from a click on the chart.
fn index_field(ui: &mut Ui, context: &mut Context<'_>, bars: usize, armed_bar: Option<usize>) {
    let id = ui.scope_id().with("bar-index");
    let editing = ui.memory(|memory| memory.has_focus(id));
    if !editing {
        // Not being typed in, the field shows the bar the stop is on.
        context.state.bar_input = armed_bar.map_or_else(String::new, |index| index.to_string());
    }
    let response = ui
        .add_enabled_ui(bars > 0, |ui| {
            text_field(
                ui,
                id,
                &mut context.state.bar_input,
                tr_c!("bar index", "Index"),
                58.0,
                true,
            )
        })
        .inner
        .on_hover_text(match bars {
            0 => tr!("No bars on the chart yet").to_owned(),
            1 => tr!("The bar's index: 0").to_owned(),
            _ => tr!("The bar's index, 0 to {last}", last = bars - 1),
        });
    context.state.bar_input.retain(|c| c.is_ascii_digit());
    if response.lost_focus() && !ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        let text = context.state.bar_input.trim();
        if text.is_empty() {
            if armed_bar.is_some() {
                context.actions.push(PanelAction::ClearBarBreak);
            }
        } else if let Some(index) = text.parse::<usize>().ok().filter(|i| *i < bars)
            && armed_bar != Some(index)
        {
            context
                .actions
                .push(PanelAction::BreakOnBar(index.to_string()));
        }
    }
}

/// "Select bar": wait for a click on a candle of the preview chart.
fn select_button(ui: &mut Ui, context: &mut Context<'_>) {
    let picking = context.panel.picking_bar;
    let button = kit::push_button(
        ui,
        Some(Icon::ScrollToBar),
        if picking {
            tr!("Click a candle…")
        } else {
            tr!("Select bar")
        },
        true,
    )
    .on_hover_text(if picking {
        tr!("Click a candle on the preview chart, or press Esc to cancel")
    } else {
        tr!("Click a candle on the preview chart to stop at its bar")
    });
    if picking {
        ui.painter().rect_stroke(
            button.rect,
            6.0,
            egui::Stroke::new(1.5, kit::ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    if button.clicked() {
        context.actions.push(if picking {
            PanelAction::CancelPickBar
        } else {
            PanelAction::PickBar
        });
    }
}

/// The date and the time of day, each a list of the ones that have a bar.
fn pickers(ui: &mut Ui, context: &mut Context<'_>, armed_bar: Option<usize>) {
    let panel = context.panel;
    let times = &panel.bar_times;
    let days = &panel.bar_days;
    let day = armed_bar.and_then(|bar| {
        days.iter()
            .position(|day| (day.first..day.end).contains(&bar))
    });
    let dated = panel.bar_calendar.is_some_and(Calendar::holds_sessions);
    // A chart of daily bars has one a day; the time of day would only ever say 00:00.
    let intraday = days.iter().any(|day| day.end - day.first > 1);
    {
        let chosen = kit::menu_picker_hinted(
            ui,
            if intraday { 112.0 } else { 150.0 },
            &panel.day_labels,
            day.unwrap_or(usize::MAX),
            !days.is_empty(),
            if dated {
                tr!("Date")
            } else {
                tr!("Date (UTC)")
            },
        );
        if let Some(chosen) = chosen {
            // Keep the time of day when the new date has a bar at it, else take the first.
            let wanted = armed_bar.map(|bar| times[bar].rem_euclid(86_400_000));
            let range = days[chosen].first..days[chosen].end;
            let bar = wanted
                .and_then(|wanted| {
                    range
                        .clone()
                        .find(|bar| times[*bar].rem_euclid(86_400_000) == wanted)
                })
                .unwrap_or(range.start);
            context
                .actions
                .push(PanelAction::BreakOnBar(bar_time_text(times[bar])));
        }
        if intraday {
            let range = day.map(|day| days[day].first..days[day].end);
            let labels: Vec<String> = range
                .clone()
                .into_iter()
                .flatten()
                .map(|bar| bar_time_text(times[bar])[11..].to_owned())
                .collect();
            let selected = armed_bar
                .zip(range.as_ref())
                .map_or(usize::MAX, |(bar, range)| bar - range.start);
            if let Some(chosen) =
                kit::menu_picker_hinted(ui, 86.0, &labels, selected, day.is_some(), tr!("Time"))
            {
                let range = range.expect("a time is chosen from a day's list");
                context.actions.push(PanelAction::BreakOnBar(bar_time_text(
                    times[range.start + chosen],
                )));
            }
        }
    }
}

/// When the bar stamped `open_ms` is: its trading date, or the moment it opens.
fn bar_open_text(calendar: Option<Calendar>, open_ms: i64) -> String {
    bar_time::iso_date(calendar, open_ms)
        .unwrap_or_else(|| tr!("{time} UTC", time = bar_time_text(open_ms)))
}

/// What is armed, in words, and a way to take it back.
fn status(ui: &mut Ui, context: &mut Context<'_>, armed: &Armed) {
    let (accent, headline, detail) = match armed {
        Armed::Bar(index) => (
            true,
            tr!("Stops at bar {index}", index = index),
            bar_open_text(context.panel.bar_calendar, context.panel.bar_times[*index]),
        ),
        Armed::Missing(reason) => (false, reason.clone(), String::new()),
    };
    let tint = if accent {
        kit::ACCENT
    } else {
        theme::syntax::string()
    };
    egui::Frame::new()
        .fill(theme::with_alpha(tint, 0.12))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.horizontal(|ui| {
                let (slot, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(slot.center(), Vec2::splat(12.0)),
                    if accent {
                        Icon::ScrollToBar
                    } else {
                        Icon::XmarkCircleFill
                    },
                    tint,
                );
                ui.label(kit::text(
                    headline,
                    kit::size::BODY,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                if !detail.is_empty() {
                    ui.label(kit::text(
                        detail,
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if super::icon_button(ui, Icon::Xmark, true, tr!("Don't stop at this bar")) {
                        context.actions.push(PanelAction::ClearBarBreak);
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{SharedStore, Store};
    use degenview_market_core::{Timeframe, market::bucket::Grid};
    use std::sync::{Arc, Mutex};

    const HOUR: i64 = 3_600_000;
    /// 22 December 2026, 00:00 UTC.
    const TUESDAY: i64 = 1_797_897_600_000;

    /// What the panel says of a stop at `time_ms` past its only bar, stamped `TUESDAY`.
    fn missing(grid: Grid, time_ms: i64) -> String {
        let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let mut panel = DebugPanel::load(&shared);
        let timeframe = Timeframe::DAY_1;
        panel.set_bars(vec![TUESDAY], Some(Calendar { grid, timeframe }), None);
        panel.bar_break = Some(bar_time_text(time_ms));
        match armed(&panel) {
            Some(Armed::Missing(reason)) => reason,
            _ => panic!("the stop lands on a bar"),
        }
    }

    #[test]
    fn a_stop_past_the_last_bar_names_a_stocks_day_by_its_date() {
        // Wednesday's stamp at New York midnight.
        assert_eq!(
            missing(Grid::UsEquities, TUESDAY + 29 * HOUR),
            "No bar opens at or after 2026-12-23"
        );
        // Tuesday has a bar: only the time says why the stop misses it.
        assert_eq!(
            missing(Grid::UsEquities, TUESDAY + 18 * HOUR),
            "No bar opens at or after 2026-12-22 18:00"
        );
        assert_eq!(
            missing(Grid::Utc, TUESDAY + 24 * HOUR),
            "No bar opens at or after 2026-12-23 00:00"
        );
    }
}
