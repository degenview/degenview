//! The strategy report panel, docked under a chart tab's charts: the Pine Studio's Report tab for
//! one strategy on one chart, so its figures stay in view while the person changes inputs and
//! draws on the chart.
//!
//! A slim header (what the panel is, the chart's market and timeframe, the choice of strategy when
//! the chart has several, close) over the drawer's own report, unchanged, or a line saying why
//! there is none to show. It owns nothing: the run's output is lent for the frame, and what the
//! person asks for (a trade to show included) comes back as a [`ReportAction`].

use crate::i18n::tr;
use crate::pine_studio::drawer::{self, Coverage};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::pine::logs_view::ScriptEntry;
use crate::ui::theme;
use degenview_market_core::market::bucket::Grid;
use degenview_pine::compiler::program::VisualOutput;
use eframe::egui::{self, Align, Layout, Ui, vec2};

const HEADER_HEIGHT: f32 = 36.0;
const BUTTON: f32 = 26.0;
const PAD: f32 = 16.0;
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
}

/// What the person asked of the panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportAction {
    Close,
    /// Show the strategy with this instance id.
    Select(u64),
    /// Take the chart to the bar of a trade's entry or exit chosen in the list.
    ShowTrade(i64),
}

/// What the panel's body shows of the chosen strategy.
#[derive(Clone, Copy)]
pub enum Shown<'a> {
    /// The current run's report, the bars it covers, and the chart's grid where its bars are days
    /// or longer, so a trade is named by its date.
    Report(&'a VisualOutput, Option<Coverage>, Option<Grid>),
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
        Shown::Report(visual, coverage, daily) => {
            if let Some(time_ms) = drawer::report(ui, Some(visual), coverage, daily) {
                action = Some(ReportAction::ShowTrade(time_ms));
            }
        }
        Shown::Running => {
            let area = ui.available_rect_before_wrap();
            kit::loading::message(ui, area, tr!("Running the strategy…"));
        }
        Shown::NoBars => note(ui, tr!("There are no candles to run the strategy on.")),
        Shown::Failed(error) => note(
            ui,
            &tr!("The strategy stopped with an error: {error}", error = error),
        ),
        Shown::Hidden => note(
            ui,
            tr!("This strategy is hidden: show it to see its report."),
        ),
        Shown::NotStrategy => note(ui, tr!("This script is no longer a strategy.")),
        Shown::Removed => note(ui, tr!("This strategy is no longer on the chart.")),
    }
    action
}

/// One line, centred in what is left of the panel, for a body with no report to show.
fn note(ui: &mut Ui, text: &str) {
    let area = ui.available_rect_before_wrap();
    let galley = kit::galley_rows(
        ui,
        text,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_secondary(),
        (area.width() - PAD * 2.0).max(40.0),
        3,
    );
    let at = area.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, theme::text_secondary());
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
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, HEADER_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            // The buttons keep their room; the title and market take what is left and are cut at
            // its edge, however long the words are in the language in use.
            ui.add_space(PAD - 6.0);
            let close = icons::button(
                ui,
                Icon::Xmark,
                BUTTON,
                theme::text_secondary(),
                tr!("Close strategy report"),
            );
            if close.clicked() {
                *action = Some(ReportAction::Close);
            }
            if offers_choice(header) {
                let labels: Vec<String> = header
                    .strategies
                    .iter()
                    .map(|entry| entry.label.clone())
                    .collect();
                let current = header
                    .strategies
                    .iter()
                    .position(|entry| Some(entry.id) == header.selected)
                    .unwrap_or(usize::MAX);
                let room =
                    (ui.available_width() * 0.4).clamp(*PICKER_WIDTH.start(), *PICKER_WIDTH.end());
                if let Some(chosen) = kit::menu_picker_hinted(
                    ui,
                    room,
                    &labels,
                    current,
                    true,
                    tr!("Choose a strategy…"),
                ) && chosen != current
                {
                    *action = Some(ReportAction::Select(header.strategies[chosen].id));
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.shrink_clip_rect(ui.max_rect());
                ui.add_space(PAD);
                ui.label(kit::text(
                    tr!("Strategy report"),
                    kit::size::HEADLINE,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.add(
                    egui::Label::new(kit::text(
                        header.market,
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .truncate(),
                );
            });
        },
    );
}

#[cfg(test)]
mod tests;
