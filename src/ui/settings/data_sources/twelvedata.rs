//! The sheet that adds Twelve Data: an API key, a few symbols, how long a candle is and how far
//! back. What it comes to is a web API source for each symbol, built by
//! [`crate::model::custom::TwelveDataForm`]; the sources then live and are changed like any other.

use super::preset::{caption, market_picker, note};
use super::{Action, State};
use crate::i18n::tr;
use crate::model::custom::{TwelveDataForm, TwelveDataLength};
use crate::ui::kit::{self, SEMIBOLD, sheet, size};
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use eframe::egui::{self, Id, Vec2};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 640.0;

/// The sheet while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TwelveDataSheet {
    pub form: TwelveDataForm,
    /// Why the last Add did not work, in the user's language.
    pub problem: Option<String>,
}

impl TwelveDataSheet {
    /// Whether there is enough typed to try.
    fn ready(&self) -> bool {
        !self.form.symbols.trim().is_empty() && !self.form.key.0.trim().is_empty()
    }
}

fn length_label(length: TwelveDataLength) -> &'static str {
    // Timeframe codes, as the rest of the app writes them: not interface text.
    match length {
        TwelveDataLength::Minute => "1m",
        TwelveDataLength::Minutes5 => "5m",
        TwelveDataLength::Minutes15 => "15m",
        TwelveDataLength::Minutes30 => "30m",
        TwelveDataLength::Hour => "1h",
        TwelveDataLength::Day => "1D",
    }
}

pub(super) fn show(ctx: &egui::Context, state: &mut State, actions: &mut Vec<Action>) {
    let Some(open) = state.twelvedata.as_mut() else {
        return;
    };
    let screen = ctx.content_rect().size();
    let width = WIDTH.min(screen.x - 40.0);
    // The form is taller than a small window: it scrolls, under a title and above the buttons that
    // stay where they are.
    let height = HEIGHT.min(screen.y - 150.0).max(240.0);
    let (close, escaped) =
        sheet::show_escapable(ctx, Id::unique("twelvedata-sheet"), width, |ui| {
            ui.add_space(18.0);
            sheet::inset(ui, |ui| {
                ui.label(kit::text(
                    tr!("Add Twelve Data"),
                    size::TITLE2 + 1.0,
                    SEMIBOLD,
                    theme::text_primary(),
                ));
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .id_salt("twelvedata-form")
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    sheet::inset(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        form(ui, open);
                        ui.add_space(8.0);
                    });
                });
            // Outside the scroll area, so a refusal is seen without scrolling to the bottom.
            if let Some(problem) = &open.problem {
                sheet::inset(ui, |ui| status_message(ui, problem, true));
                ui.add_space(8.0);
            }

            footer(ui, open, actions)
        });
    if close || escaped {
        state.twelvedata = None;
    }
}

fn form(ui: &mut egui::Ui, open: &mut TwelveDataSheet) {
    let typed = &mut open.form;
    note(
        ui,
        &tr!(
            "Candles from Twelve Data's market data. Each symbol becomes a series called {example}, on charts, in watchlists, scripts and alerts.",
            example = "CUSTOM:TD_AAPL"
        ),
    );
    ui.scope(|ui| {
        kit::field(
            ui,
            "twelvedata-key",
            tr!("API key"),
            Some(tr!(
                "From your Twelve Data account. Kept in the system's password storage."
            )),
            "",
            &mut typed.key.0,
            true,
        );
    });
    ui.scope(|ui| {
        kit::field(
            ui,
            "twelvedata-symbols",
            tr!("Symbols"),
            Some(tr!(
                "Separated by commas or spaces, as Twelve Data writes them. Each is asked for on its own."
            )),
            "AAPL, EUR/USD, BTC/USD",
            &mut typed.symbols,
            false,
        );
    });
    caption(ui, tr!("Candle length"));
    let lengths: Vec<_> = TwelveDataLength::ALL
        .iter()
        .map(|length| (*length, length_label(*length)))
        .collect();
    kit::segmented(
        ui,
        Id::unique("twelvedata-length"),
        &lengths,
        &mut typed.length,
    );
    caption(ui, tr!("Hours of the market"));
    market_picker(ui, &mut typed.market);
    let default_days = typed.length.default_days().to_string();
    ui.scope(|ui| {
        kit::field(
            ui,
            "twelvedata-days",
            tr!("Days of history"),
            Some(tr!(
                "How far back the first read goes. Empty takes the usual for the length."
            )),
            &default_days,
            &mut typed.days,
            false,
        );
    });
    let default_every = typed.length.default_every_secs().to_string();
    ui.scope(|ui| {
        kit::field(
            ui,
            "twelvedata-every",
            tr!("Check every (seconds)"),
            Some(tr!(
                "Each check is one request for each symbol. Empty takes the usual for the length."
            )),
            &default_every,
            &mut typed.every,
            false,
        );
    });
    note(
        ui,
        tr!(
            "The free plan allows 8 requests a minute and 800 a day. Twelve Data refuses more, and the source waits and tries again."
        ),
    );
}

fn footer(ui: &mut egui::Ui, open: &mut TwelveDataSheet, actions: &mut Vec<Action>) -> bool {
    let mut cancelled = false;
    let ready = open.ready();
    sheet::footer_split(
        ui,
        |ui| {
            cancelled = kit::sheet_button(ui, tr!("Cancel"), false, true).clicked();
        },
        |ui| {
            if kit::sheet_button(ui, tr!("Add"), true, ready).clicked() {
                actions.push(Action::SaveTwelveData(Box::new(open.form.clone())));
            }
        },
    );
    cancelled
}
