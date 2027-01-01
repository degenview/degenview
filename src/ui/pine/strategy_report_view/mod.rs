//! The strategy report panel, docked under a chart tab's charts: the Pine Studio's Report tab for
//! one strategy on one chart, so its figures stay in view while the person changes inputs and
//! draws on the chart.
//!
//! A docked panel's header (what the panel is, the chart's market and timeframe, the choice of
//! strategy when the chart has several, the strategy's properties, close) over the drawer's own
//! report, or a word on why there is none to show. It owns nothing: the run's output is lent for the frame, and what the
//! person asks for (a trade to show included) comes back as a [`ReportAction`].

use crate::i18n::tr;
use crate::pine_studio::drawer::{self, Coverage};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::pine::logs_view::{ScriptEntry, centered, script_picker};
use crate::ui::theme;
use degenview_market_core::market::bucket::Grid;
use degenview_pine::compiler::program::VisualOutput;
use eframe::egui::{self, Rect, Ui};

/// The properties button's side, the close button's beside it.
const BUTTON: f32 = 26.0;

/// The strategy picker's width: names are the user's, so a long one is cut, not the header.
const PICKER_WIDTH: std::ops::RangeInclusive<f32> = 80.0..=220.0;

/// What the header names.
pub struct Header<'a> {
    /// The chart's market and timeframe.
    pub market: &'a str,
    /// The chart's strategies, in the order they were applied.
    pub strategies: &'a [ScriptEntry],
    /// The strategy shown, which may have stopped being one (or be gone).
    pub selected: Option<u64>,
    /// Whether the strategy shown is on the chart, with settings to open.
    pub has_settings: bool,
}

/// What the person asked of the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReportAction {
    Close,
    /// Show the strategy with this instance id.
    Select(u64),
    /// Open the strategy's settings on its Properties page, beside the button at `anchor`.
    Properties {
        anchor: Rect,
    },
    /// Take the chart to the bar of a trade's entry or exit chosen in the list.
    ShowTrade(i64),
    /// Show the hidden strategy on its chart again, so it runs.
    Unhide,
}

/// What the panel's body shows of the chosen strategy.
#[derive(Clone, Copy)]
pub enum Shown<'a> {
    Report {
        visual: &'a VisualOutput,
        /// The bars it covers.
        coverage: Option<Coverage>,
        /// The chart's grid where its bars are days or longer, so a trade is named by its date.
        daily: Option<Grid>,
        /// Whether it is the report of the strategy as it is applied now. Otherwise it is the one
        /// being replaced, kept up faded and untouchable for the moment a quick run takes.
        current: bool,
    },
    /// The strategy is running over what the chart shows now; the last report was of something
    /// else (another market, timeframe or inputs).
    Running,
    /// The chart has no candles and is not loading any: its market could not be read.
    NoBars,
    /// The last run stopped with this error.
    Failed(&'a str),
    /// The strategy is on the chart but hidden, so it does not run.
    Hidden,
    /// The script is still on the chart but no longer declares a strategy.
    NotStrategy,
    /// The strategy was taken off the chart.
    Removed,
}

/// Draws the panel: the header, and under it what `shown` says.
pub fn show(ui: &mut Ui, header: &Header, shown: Shown) -> Option<ReportAction> {
    let mut action = None;
    // The panel is as tall as the person made it; the report fills it rather than hugging its own
    // height.
    ui.set_min_height(ui.available_height());
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    title(ui, header, &mut action);
    kit::divider(ui);
    ui.spacing_mut().item_spacing.y = spacing;
    match shown {
        Shown::Report {
            visual,
            coverage,
            daily,
            current,
        } => {
            // A scope either way, so the report keeps its scroll as it turns current.
            let chosen = ui.scope(|ui| {
                if !current {
                    ui.disable();
                }
                drawer::report(ui, Some(visual), coverage, daily)
            });
            if let Some(time_ms) = chosen.inner {
                action = Some(ReportAction::ShowTrade(time_ms));
            }
        }
        Shown::Running => {
            let area = ui.available_rect_before_wrap();
            kit::loading::message(ui, area, tr!("Running the strategy…"));
        }
        Shown::NoBars => note(
            ui,
            tr!("There are no candles to run the strategy on."),
            |_| {},
        ),
        Shown::Failed(error) => note(
            ui,
            &tr!("The strategy stopped with an error: {error}", error = error),
            |_| {},
        ),
        Shown::Hidden => note(
            ui,
            tr!("This strategy is hidden: show it to see its report."),
            |ui| {
                ui.add_space(8.0);
                if kit::push_button(ui, None, tr!("Show"), true).clicked() {
                    action = Some(ReportAction::Unhide);
                }
            },
        ),
        Shown::NotStrategy => note(ui, tr!("This script is no longer a strategy."), |_| {}),
        Shown::Removed => note(ui, tr!("This strategy is no longer on the chart."), |_| {}),
    }
    action
}

/// A body with no report to show: why, in the middle of what is left of the panel, scrolling when
/// it is longer than that, and what can be done about it under it.
fn note(ui: &mut Ui, text: &str, offer: impl FnOnce(&mut Ui)) {
    centered(ui, |ui| {
        ui.label(kit::text(
            text,
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        offer(ui);
    });
}

/// Whether the header offers a choice of strategy: when there is another to go to.
fn offers_choice(header: &Header) -> bool {
    let shown = header
        .strategies
        .iter()
        .any(|entry| Some(entry.id) == header.selected);
    header.strategies.len() > 1 || (!shown && !header.strategies.is_empty())
}

fn title(ui: &mut Ui, header: &Header, action: &mut Option<ReportAction>) {
    let mut chosen = None;
    let mut properties = None;
    let choice = |ui: &mut Ui| {
        if header.has_settings {
            let tip = tr!("Strategy properties");
            let gear = icons::button(ui, Icon::Gear, BUTTON, theme::text_secondary(), tip);
            properties = gear.clicked().then_some(gear.rect);
        }
        if offers_choice(header) {
            let room =
                (ui.available_width() * 0.4).clamp(*PICKER_WIDTH.start(), *PICKER_WIDTH.end());
            let hint = tr!("Choose a strategy\u{2026}");
            chosen = script_picker(ui, room, header.strategies, header.selected, hint);
        }
    };
    let market = |ui: &mut Ui| {
        let market = kit::text(
            header.market,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        );
        ui.add(egui::Label::new(market).truncate());
    };
    let close_tip = tr!("Close strategy report");
    if kit::panel_header(ui, tr!("Strategy report"), close_tip, choice, market) {
        *action = Some(ReportAction::Close);
    }
    if let Some(anchor) = properties {
        *action = Some(ReportAction::Properties { anchor });
    }
    if let Some(id) = chosen {
        *action = Some(ReportAction::Select(id));
    }
}

#[cfg(test)]
mod tests;
