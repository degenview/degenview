//! The sheet that adds dxFeed: a few symbols, how long a candle is and how far back, and the
//! public demo or an account. What it comes to is a stream source, built by
//! [`crate::model::custom::DxFeedForm`]; the source then lives and is changed like any other.

use super::{Action, State};
use crate::i18n::tr;
use crate::model::custom::{DxFeedForm, DxFeedLength, DxFeedMarket};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::settings::window::{status_message, status_message_height};
use crate::ui::theme;
use eframe::egui::{self, Id, Vec2};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 640.0;
/// Above and below the refusal.
const PROBLEM_GAP: f32 = 8.0;

/// The sheet while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DxFeedSheet {
    pub form: DxFeedForm,
    /// What the last Add was refused for, in the user's language, and the form it was asked with.
    refused: Option<(DxFeedForm, String)>,
}

impl DxFeedSheet {
    /// A sheet filled with `form`, with nothing refused yet.
    #[cfg(test)]
    pub fn filled(form: DxFeedForm) -> Self {
        Self {
            form,
            refused: None,
        }
    }

    /// Says why Add did not work with what the form holds now.
    pub fn fail(&mut self, said: String) {
        self.refused = Some((self.form.clone(), said));
    }

    /// Why the last Add did not work, for as long as the form still asks the same: a changed one
    /// has not been refused yet.
    pub fn problem(&self) -> Option<&str> {
        self.refused
            .as_ref()
            .filter(|(asked, _)| *asked == self.form)
            .map(|(_, said)| said.as_str())
    }

    /// Whether there is enough typed to try.
    fn ready(&self) -> bool {
        let form = &self.form;
        !form.symbols.trim().is_empty()
            && (!form.account || (!form.address.trim().is_empty() && !form.token.0.is_empty()))
    }
}

fn length_label(length: DxFeedLength) -> &'static str {
    // Timeframe codes, as the rest of the app writes them: not interface text.
    match length {
        DxFeedLength::Minute => "1m",
        DxFeedLength::Minutes5 => "5m",
        DxFeedLength::Minutes15 => "15m",
        DxFeedLength::Hour => "1h",
        DxFeedLength::Day => "1D",
    }
}

fn market_label(market: DxFeedMarket) -> &'static str {
    match market {
        DxFeedMarket::UsStocks => tr!("US stocks"),
        DxFeedMarket::Forex => tr!("Forex"),
        DxFeedMarket::Futures => tr!("Futures"),
        DxFeedMarket::AroundTheClock => tr!("Around the clock"),
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(kit::text(
        text,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_primary(),
    ));
}

pub(super) fn show(ctx: &egui::Context, state: &mut State, actions: &mut Vec<Action>) {
    let Some(open) = state.dxfeed.as_mut() else {
        return;
    };
    let screen = ctx.content_rect().size();
    let width = WIDTH.min(screen.x - 40.0);
    // The form is taller than a small window: it scrolls, under a title and above the buttons that
    // stay where they are, with what is wrong right above them.
    let height = HEIGHT.min(screen.y - 150.0).max(240.0);
    let (close, escaped) = sheet::show_escapable(ctx, Id::unique("dxfeed-sheet"), width, |ui| {
        ui.add_space(18.0);
        sheet::inset(ui, |ui| {
            ui.label(kit::text(
                tr!("Add dxFeed"),
                size::TITLE2 + 1.0,
                SEMIBOLD,
                theme::text_primary(),
            ));
        });
        ui.add_space(8.0);
        // A form that scrolls gives up what the message takes, so the sheet stays in the window.
        let height = height - problem_height(ui, open);
        egui::ScrollArea::vertical()
            .id_salt("dxfeed-form")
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
        problem(ui, open);
        footer(ui, open, actions)
    });
    if close || escaped {
        state.dxfeed = None;
    }
}

/// Why the last Add did not work, where there is something to say.
fn problem(ui: &mut egui::Ui, open: &DxFeedSheet) {
    if let Some(problem) = open.problem() {
        sheet::inset(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(PROBLEM_GAP);
            status_message(ui, problem, true);
            ui.add_space(PROBLEM_GAP);
        });
    }
}

/// How tall `problem` is at this width: it wraps, and more so in a longer language.
fn problem_height(ui: &egui::Ui, open: &DxFeedSheet) -> f32 {
    open.problem().map_or(0.0, |problem| {
        let width = ui.available_width() - 2.0 * f32::from(sheet::INSET);
        2.0 * PROBLEM_GAP + status_message_height(ui, problem, width)
    })
}

fn form(ui: &mut egui::Ui, open: &mut DxFeedSheet) {
    let typed = &mut open.form;
    note(
        ui,
        &tr!(
            "Candles from dxFeed's market data. Each symbol becomes a series called {example}, on charts, in watchlists, scripts and alerts.",
            example = "CUSTOM:DX_SPY"
        ),
    );
    kit::segmented(
        ui,
        Id::unique("dxfeed-account"),
        &[(false, tr!("Public demo")), (true, tr!("My account"))],
        &mut typed.account,
    );
    if typed.account {
        ui.scope(|ui| {
            kit::field(
                ui,
                "dxfeed-address",
                tr!("WebSocket address"),
                Some(tr!("From your dxFeed welcome letter.")),
                "wss://your-endpoint.dxfeed.com/…",
                &mut typed.address,
                false,
            );
        });
        ui.scope(|ui| {
            kit::field(
                ui,
                "dxfeed-token",
                tr!("Token"),
                Some(tr!("Kept in the system's password storage.")),
                "",
                &mut typed.token.0,
                true,
            );
        });
    } else {
        note(
            ui,
            tr!(
                "The public demo has US stocks and ETFs, about 15 minutes late. It needs no account."
            ),
        );
    }
    ui.scope(|ui| {
        kit::field(
            ui,
            "dxfeed-symbols",
            tr!("Symbols"),
            Some(tr!(
                "Separated by commas or spaces, as dxFeed writes them. One it does not know shows nothing."
            )),
            "SPY, AAPL, /ES:XCME",
            &mut typed.symbols,
            false,
        );
    });
    caption(ui, tr!("Candle length"));
    let lengths: Vec<_> = DxFeedLength::ALL
        .iter()
        .map(|length| (*length, length_label(*length)))
        .collect();
    kit::segmented(ui, Id::unique("dxfeed-length"), &lengths, &mut typed.length);
    caption(ui, tr!("Hours of the market"));
    let labels: Vec<String> = DxFeedMarket::ALL
        .iter()
        .map(|market| market_label(*market).to_owned())
        .collect();
    let at = DxFeedMarket::ALL
        .iter()
        .position(|market| *market == typed.market)
        .unwrap_or_default();
    if let Some(picked) = kit::menu_picker_fitted(ui, 160.0, &labels, at, true) {
        typed.market = DxFeedMarket::ALL[picked];
    }
    let default_days = typed.length.default_days().to_string();
    ui.scope(|ui| {
        kit::field(
            ui,
            "dxfeed-days",
            tr!("Days of history"),
            Some(tr!(
                "How far back the first read goes. Empty takes the usual for the length."
            )),
            &default_days,
            &mut typed.days,
            false,
        );
    });
}

fn footer(ui: &mut egui::Ui, open: &mut DxFeedSheet, actions: &mut Vec<Action>) -> bool {
    let mut cancelled = false;
    let ready = open.ready();
    sheet::footer_split(
        ui,
        |ui| {
            cancelled = kit::sheet_button(ui, tr!("Cancel"), false, true).clicked();
        },
        |ui| {
            if kit::sheet_button(ui, tr!("Add"), true, ready).clicked() {
                actions.push(Action::SaveDxFeed(Box::new(open.form.clone())));
            }
        },
    );
    cancelled
}
