//! The form that adds dxFeed, drawn on its card of the Market Data page: a few symbols, how long
//! a candle is and how far back, and the public demo or an account. What it comes to is a stream
//! source, built by [`crate::model::custom::DxFeedForm`]; the source then lives and is changed like
//! any other, on the Custom Sources page.

use super::{Action, Refused};
use crate::i18n::tr;
use crate::model::custom::{DxFeedForm, DxFeedLength, DxFeedMarket};
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use eframe::egui::{self, Id, Vec2};

/// What is typed, and what the last Add was refused for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DxFeedDraft {
    pub form: DxFeedForm,
    /// What the last Add was refused for, in the user's language.
    refused: Option<Refused<DxFeedForm>>,
}

impl DxFeedDraft {
    /// A form filled with `form`, with nothing refused yet.
    #[cfg(test)]
    pub fn filled(form: DxFeedForm) -> Self {
        Self {
            form,
            refused: None,
        }
    }

    /// Says why Add did not work with what the form holds now.
    pub fn fail(&mut self, said: String) {
        self.refused = Some(Refused::new(self.form.clone(), said));
    }

    /// Why the last Add did not work, for as long as the form still asks the same: a changed one
    /// has not been refused yet.
    pub fn problem(&self) -> Option<&str> {
        self.refused.as_ref()?.of(&self.form)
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

/// The fields, why the last Add was refused, and Add.
pub(in crate::ui) fn show(ui: &mut egui::Ui, open: &mut DxFeedDraft, actions: &mut Vec<Action>) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        form(ui, open);
        if let Some(problem) = open.problem() {
            status_message(ui, problem, true);
        }
        if kit::sheet_button(ui, tr!("Add"), true, open.ready()).clicked() {
            actions.push(Action::SaveDxFeed(Box::new(open.form.clone())));
        }
    });
}

fn form(ui: &mut egui::Ui, open: &mut DxFeedDraft) {
    let typed = &mut open.form;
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
