//! The sheet that changes a market's leverage or margin mode. It is a setting of the market on the
//! account and applies to an open position at once, so it has its own question and never goes along
//! with an order.

use std::time::Duration;

use eframe::egui::{self, Id};

use super::position_sheet::{Ending, footer, rows};
use crate::i18n::tr;
use crate::trading::backend::TradingBackend;
use crate::trading::model::{Binding, VenueKind};
use crate::trading::position::{LeverageTerms, LeverageView, PositionVenue, mode_word};
use crate::trading::task::Task;
use crate::ui::broker::badge;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, dialog, sheet};
use crate::ui::theme;
use crate::ui::trade::fields;

type Reading = Task<Result<LeverageView, String>>;

enum Stage {
    Reading(Reading),
    Editing,
    /// The question is open, for the account and connection the terms were read from.
    Confirming(Binding),
    Sending(Reading),
}

/// A change of leverage that is being chosen, confirmed or made.
pub struct LeverageSheet {
    product: String,
    market: String,
    /// The account and connection the terms were read from.
    binding: Binding,
    seen: Option<LeverageView>,
    text: String,
    isolated: bool,
    stage: Stage,
    /// Why the last change was not made.
    error: Option<String>,
    /// Why what is in force could not be read. Nothing can be changed until it is.
    unread: Option<String>,
}

impl LeverageSheet {
    /// Opens the sheet on a market and reads what is in force. `None` where it cannot be changed.
    pub fn open(product: String, market: String, backend: &dyn TradingBackend) -> Option<Self> {
        let task = backend.position_venue()?.leverage(&product);
        Some(Self {
            product,
            market,
            binding: backend.binding(),
            seen: None,
            text: String::new(),
            isolated: false,
            stage: Stage::Reading(task),
            error: None,
            unread: None,
        })
    }

    /// Reads what is in force, at the connection there is now.
    fn read_again(&mut self, backend: &dyn TradingBackend, venue: &dyn PositionVenue) {
        self.unread = None;
        self.binding = backend.binding();
        self.stage = Stage::Reading(venue.leverage(&self.product));
    }

    /// Whether a change is on its way to the venue.
    pub fn is_sending(&self) -> bool {
        matches!(self.stage, Stage::Sending(_))
    }

    /// Shows what was read as the starting point.
    fn take(&mut self, view: LeverageView) {
        self.text = view.now.leverage.to_string();
        self.isolated = view.now.isolated;
        self.seen = Some(view);
    }

    /// The change that is typed, or why there is none to make.
    fn change(&self) -> Result<(LeverageTerms, LeverageTerms), Option<String>> {
        let Some(view) = self.seen else {
            return Err(None);
        };
        wanted(&view, &self.text, self.isolated).map(|to| (view.now, to))
    }
}

/// What is asked for, or why it cannot be. `None` when it is what is in force already.
fn wanted(
    view: &LeverageView,
    text: &str,
    isolated: bool,
) -> Result<LeverageTerms, Option<String>> {
    let leverage = text
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|leverage| (1..=view.max).contains(leverage))
        .ok_or_else(|| {
            Some(tr!(
                "Leverage in this market is a whole number from 1 to {max}.",
                max = view.max
            ))
        })?;
    let to = LeverageTerms { leverage, isolated };
    if to == view.now { Err(None) } else { Ok(to) }
}

/// Draws the open sheet, if any, and moves it on. Answers what it ended with once it has.
pub fn show(
    ctx: &egui::Context,
    slot: &mut Option<LeverageSheet>,
    backend: &dyn TradingBackend,
) -> Ending {
    let state = slot.as_mut()?;
    let kind = backend.info().kind;
    let Some(venue) = backend.position_venue() else {
        *slot = None;
        return None;
    };
    if let Stage::Reading(task) = &mut state.stage {
        ctx.request_repaint_after(Duration::from_millis(100));
        if let Some(answer) = task.poll().cloned() {
            state.stage = Stage::Editing;
            match answer {
                // Read again after an outage: what was typed meanwhile stays.
                Ok(view) if state.seen.is_some() => state.seen = Some(view),
                Ok(view) => state.take(view),
                Err(text) => {
                    state.seen = None;
                    state.unread = Some(text);
                }
            }
        }
    } else if let Stage::Sending(task) = &mut state.stage {
        ctx.request_repaint_after(Duration::from_millis(100));
        match task.poll().cloned() {
            Some(Ok(view)) => {
                let text = tr!(
                    "Leverage in {market} is now {terms}.",
                    market = state.market,
                    terms = view.now.text()
                );
                *slot = None;
                return Some((text, false));
            }
            Some(Err(text)) => {
                // What is in force may be something else than was seen: it is read again.
                state.error = Some(text);
                state.seen = None;
                state.read_again(backend, venue);
            }
            None => {}
        }
    }
    if let Stage::Confirming(reviewed) = &state.stage {
        let reviewed = reviewed.clone();
        let Ok((from, to)) = state.change() else {
            state.stage = Stage::Editing;
            return None;
        };
        // What is in force may be something else by the time the connection is back.
        if reviewed != backend.binding() || !backend.state().is_ready() {
            *slot = None;
            let text = tr!("The connection changed. Nothing was sent. Open the leverage again.");
            return Some((text.to_owned(), true));
        }
        match question(ctx, state, from, to, kind) {
            Some(dialog::Outcome::Accepted) => {
                state.error = None;
                state.stage =
                    Stage::Sending(venue.set_leverage(&state.product, from, to, &reviewed));
            }
            Some(_) => state.stage = Stage::Editing,
            None => {}
        }
        return None;
    }
    let is_ready = backend.state().is_ready();
    if is_ready && matches!(state.stage, Stage::Editing) && state.binding != backend.binding() {
        // The connection was lost and is back: the leverage may have been changed elsewhere.
        state.read_again(backend, venue);
    }
    match form(ctx, state, kind, is_ready) {
        Some(Pressed::Close) => *slot = None,
        Some(Pressed::Review) => state.stage = Stage::Confirming(state.binding.clone()),
        Some(Pressed::Retry) => state.read_again(backend, venue),
        None => {}
    }
    None
}

enum Pressed {
    Close,
    Review,
    /// Read what is in force once more.
    Retry,
}

fn form(
    ctx: &egui::Context,
    state: &mut LeverageSheet,
    kind: VenueKind,
    is_ready: bool,
) -> Option<Pressed> {
    let sending = matches!(state.stage, Stage::Sending(_));
    let reading = matches!(state.stage, Stage::Reading(_));
    let mut pressed = None;
    let ((), escaped) = sheet::show_escapable(ctx, Id::unique("broker-leverage"), 440.0, |ui| {
        badge::rule_at(ui, kind);
        sheet::inset(ui, |ui| {
            ui.add_space(20.0);
            ui.label(kit::text(
                tr!("Leverage and margin mode"),
                kit::size::TITLE2 + 1.0,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.add_space(2.0);
            ui.label(kit::text(
                &state.market,
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            ui.add_space(16.0);
            if let Some(view) = state.seen {
                terms(ui, state, &view);
            } else if reading {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(kit::loading::LoadingIndicator::new().size(16.0));
                    ui.label(kit::text(
                        tr!("Reading what is in force…"),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            let change = state.change();
            if let Err(Some(text)) = &change {
                ui.add_space(6.0);
                ui.label(kit::text(
                    text,
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    kit::RED,
                ));
            }
            if let Some(error) = &state.error {
                ui.add_space(10.0);
                kit::notice_card(
                    ui,
                    Icon::TriangleFill,
                    kit::RED,
                    tr!("Leverage not changed"),
                    Some(error),
                    None,
                );
            }
            if let Some(why) = &state.unread {
                ui.add_space(10.0);
                if kit::notice_card(
                    ui,
                    Icon::TriangleFill,
                    kit::RED,
                    tr!("Leverage not read"),
                    Some(why),
                    Some(tr!("Try again")),
                ) {
                    pressed = Some(Pressed::Retry);
                }
            }
            ui.add_space(16.0);
            footer(ui, |ui| {
                if sending {
                    ui.add(kit::loading::LoadingIndicator::new().size(16.0));
                } else if kit::sheet_button(
                    ui,
                    tr!("Review change"),
                    true,
                    is_ready && change.is_ok() && !reading,
                )
                .clicked()
                {
                    pressed = Some(Pressed::Review);
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, !sending).clicked() {
                    pressed = Some(Pressed::Close);
                }
            });
            ui.add_space(20.0);
        });
    });
    if escaped && !sending {
        return Some(Pressed::Close);
    }
    pressed
}

fn terms(ui: &mut egui::Ui, state: &mut LeverageSheet, view: &LeverageView) {
    if view.allows_cross && view.allows_isolated {
        let width = ui.available_width();
        kit::segmented_filling(
            ui,
            Id::unique("broker-leverage-mode"),
            &[(false, mode_word(false)), (true, mode_word(true))],
            &mut state.isolated,
            width,
        );
    } else {
        let only = if view.allows_isolated {
            tr!("This market allows isolated margin only.")
        } else {
            tr!("This market allows cross margin only.")
        };
        ui.label(kit::text(
            only,
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    }
    ui.add_space(14.0);
    let most = tr!("At most {max}×", max = view.max);
    fields::label_row(ui, tr!("Leverage"), Some(&most));
    fields::number_field(
        ui,
        &mut state.text,
        &fields::NumberInput {
            scope: "leverage",
            placeholder: "1",
            unit: "×",
            step: Some(degenview_brokers::Decimal::ONE),
            start: Some(degenview_brokers::Decimal::from(view.now.leverage)),
        },
        false,
    );
}

fn question(
    ctx: &egui::Context,
    state: &LeverageSheet,
    from: LeverageTerms,
    to: LeverageTerms,
    kind: VenueKind,
) -> Option<dialog::Outcome> {
    let mut spec = dialog::Dialog::new(
        Icon::Gauge,
        badge::tint(kind),
        tr!("Change the leverage?"),
        tr!(
            "It applies to this market on your account, to an open position at once: its margin and liquidation price change with it. Higher leverage means liquidation closer to the price."
        ),
        tr!("Change leverage"),
    );
    spec.dismiss = tr!("Back");
    spec.cautious = true;
    let lines = [
        (tr!("Market").to_owned(), state.market.clone()),
        (tr!("In force now").to_owned(), from.text()),
        (tr!("Afterwards").to_owned(), to.text()),
    ];
    dialog::show(ctx, Id::unique("broker-leverage-confirm"), &spec, |ui| {
        ui.add_space(14.0);
        rows(ui, &lines);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_a_whole_number_the_market_allows_and_not_what_is_in_force() {
        let view = LeverageView {
            now: LeverageTerms {
                leverage: 20,
                isolated: false,
            },
            max: 40,
            allows_cross: true,
            allows_isolated: true,
        };
        for text in ["0", "41", "2.5", "", "x"] {
            let why = wanted(&view, text, false).unwrap_err();
            assert!(why.is_some_and(|why| why.contains("40")), "{text}");
        }
        assert_eq!(wanted(&view, "20", false), Err(None));
        let isolated = LeverageTerms {
            leverage: 20,
            isolated: true,
        };
        assert_eq!(wanted(&view, " 20 ", true), Ok(isolated));
    }
}
