//! The sheet that closes or protects an open position, and the question before the order is sent.
//!
//! The order can only ever reduce the position. The venue says what it would do before it can be
//! reviewed, and it is sent only if the position is still the one that was reviewed.

use std::time::{Duration, Instant};

use degenview_brokers::model::preview::{PREVIEW_DEBOUNCE, PreviewGate};
use degenview_brokers::model::ticket::parse_decimal;
use degenview_brokers::{Approved, Decimal, PositionSide};
use eframe::egui::{self, Id};

use crate::i18n::{tr, tr_c};
use crate::model::broker::ticket::{display, price_at};
use crate::trading::backend::TradingBackend;
use crate::trading::confirm;
use crate::trading::draft::{DraftCheck, DraftField, SubmitResult, floor_to_increment};
use crate::trading::model::{Binding, VenueKind};
use crate::trading::position::{PositionAction, PositionDraft, PositionFacts, side_word};
use crate::trading::preview::PreviewSlot;
use crate::trading::task::Task;
use crate::ui::broker::badge;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, dialog, sheet};
use crate::ui::trade::fields::{self, NumberInput};
use crate::ui::{paper, theme};

enum Stage {
    Editing,
    /// The question is open, for the account and connection its figures were worked out against.
    Confirming(Binding),
    Sending(Task<SubmitResult>),
}

/// An order on a position that is being typed, reviewed or sent.
pub struct PositionSheet {
    draft: PositionDraft,
    /// The size is still the whole position's: it follows the position until it is typed over.
    whole: bool,
    preview: PreviewSlot,
    stage: Stage,
    error: Option<String>,
}

/// What a sheet ended with: something to say, and whether it is a problem.
pub type Ending = Option<(String, bool)>;

impl PositionSheet {
    pub fn new(product: String, long: bool, action: PositionAction) -> Self {
        Self {
            draft: PositionDraft {
                product,
                long,
                action,
                size_text: String::new(),
                price_text: String::new(),
                approved: Approved::default(),
            },
            whole: true,
            preview: PreviewSlot::default(),
            stage: Stage::Editing,
            error: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn draft_mut(&mut self) -> &mut PositionDraft {
        self.whole = false;
        &mut self.draft
    }

    /// Whether the question before sending is open.
    #[cfg(test)]
    pub(crate) fn is_confirming(&self) -> bool {
        matches!(self.stage, Stage::Confirming(_))
    }

    /// Whether the order is on its way to the venue.
    pub fn is_sending(&self) -> bool {
        matches!(self.stage, Stage::Sending(_))
    }

    /// The order that is on its way, if one is, for whoever tells its answer when the sheet is gone.
    pub fn into_sending(self) -> Option<Task<SubmitResult>> {
        match self.stage {
            Stage::Sending(task) => Some(task),
            _ => None,
        }
    }

    /// Puts an order on its way, as the question does.
    #[cfg(test)]
    pub(crate) fn send_for_test(&mut self, task: Task<SubmitResult>) {
        self.stage = Stage::Sending(task);
    }

    fn side(&self) -> PositionSide {
        if self.draft.long {
            PositionSide::Long
        } else {
            PositionSide::Short
        }
    }

    /// The order as it is sent: what is typed, with what the venue said it would do.
    fn approved(&self) -> PositionDraft {
        PositionDraft {
            approved: self
                .preview
                .result()
                .map(|preview| preview.approves)
                .unwrap_or_default(),
            ..self.draft.clone()
        }
    }
}

/// Draws the open sheet, if any, and moves it on. Answers what it ended with once it has.
pub fn show(
    ctx: &egui::Context,
    slot: &mut Option<PositionSheet>,
    backend: &dyn TradingBackend,
) -> Ending {
    let state = slot.as_mut()?;
    let Some(venue) = backend.position_venue() else {
        *slot = None;
        return None;
    };
    if let Stage::Sending(task) = &mut state.stage {
        ctx.request_repaint_after(Duration::from_millis(100));
        match task.poll().cloned() {
            Some(Ok(_)) => {
                *slot = None;
                return Some((tr!("Order placed.").to_owned(), false));
            }
            Some(Err(text)) => {
                state.error = Some(text);
                state.stage = Stage::Editing;
                // Whatever it said, the position may be another one now.
                state.preview.retry(Instant::now());
            }
            None => {}
        }
    }
    let facts = venue.position(&state.draft.product, state.draft.long);
    let Some(facts) = facts else {
        if matches!(state.stage, Stage::Sending(_)) {
            // The order itself may have closed it: its answer is still to come.
            return None;
        }
        // Why the last order was not placed goes on being said: the sheet it stood in goes away.
        let refused = state.error.take();
        *slot = None;
        let closed = tr!("That position is closed.");
        return Some(match refused {
            Some(text) => (format!("{text} {closed}"), true),
            None => (closed.to_owned(), false),
        });
    };
    if state.whole {
        state.draft.size_text = facts.size.normalize().to_string();
    }

    let now = Instant::now();
    let check = venue.check_position_order(&state.draft);
    let binding = backend.binding();
    let key = asked_of(&binding, facts.size, &state.draft);
    let ready = backend.state().is_ready();
    let waiting = {
        let draft = &state.draft;
        state.preview.sync(
            &key,
            check.is_complete() && ready,
            now,
            PREVIEW_DEBOUNCE,
            || venue.preview_position_order(draft, &binding),
        )
    };
    if waiting {
        ctx.request_repaint_after(Duration::from_millis(100));
    } else if let Some(wait) = state.preview.asks_again_in(now) {
        ctx.request_repaint_after(wait + Duration::from_millis(100));
    }
    let gate = state.preview.gate(now);
    // A question stands only while its figures do.
    if let Stage::Confirming(reviewed) = &state.stage
        && (*reviewed != binding || !gate.allows_review())
    {
        state.stage = Stage::Editing;
        state.error = Some(
            tr!("The check of this order is out of date. Nothing was sent. Check the order again.")
                .to_owned(),
        );
    }

    if let Stage::Confirming(reviewed) = &state.stage {
        let reviewed = reviewed.clone();
        match question(ctx, state, backend, &facts) {
            Some(dialog::Outcome::Accepted) => {
                let task = venue.submit_position_order(&state.approved(), &reviewed);
                state.stage = Stage::Sending(task);
            }
            Some(_) => state.stage = Stage::Editing,
            None => {}
        }
        return None;
    }
    let kind = backend.info().kind;
    match form(ctx, state, &facts, &check, &gate, ready, kind) {
        Some(Pressed::Close) => *slot = None,
        Some(Pressed::Review) => {
            state.error = None;
            state.stage = Stage::Confirming(binding);
        }
        Some(Pressed::Retry) => state.preview.retry(now),
        None => {}
    }
    None
}

/// What the venue is asked about, exactly. The position's size is a part of it: the same order closes
/// a part of one and the whole of another, and the venue judges those differently.
fn asked_of(binding: &Binding, held: Decimal, draft: &PositionDraft) -> String {
    format!("{binding:?}|{held}|{draft:?}")
}

enum Pressed {
    Close,
    Review,
    Retry,
}

fn title_of(action: PositionAction) -> &'static str {
    if action.is_protection() {
        tr!("Protect position")
    } else {
        tr!("Close position")
    }
}

fn form(
    ctx: &egui::Context,
    state: &mut PositionSheet,
    facts: &PositionFacts,
    check: &DraftCheck,
    gate: &PreviewGate,
    ready: bool,
    kind: VenueKind,
) -> Option<Pressed> {
    let sending = matches!(state.stage, Stage::Sending(_));
    let mut pressed = None;
    let ((), escaped) = sheet::show_escapable(ctx, Id::unique("broker-position"), 440.0, |ui| {
        badge::rule_at(ui, kind);
        sheet::inset(ui, |ui| {
            ui.add_space(20.0);
            ui.label(kit::text(
                title_of(state.draft.action),
                kit::size::TITLE2 + 1.0,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.add_space(2.0);
            ui.label(kit::text(
                tr!(
                    "{market} {side} {size} {asset} from {entry}",
                    market = facts.market,
                    side = side_word(state.side()),
                    size = display(facts.size),
                    asset = facts.base_asset,
                    entry = facts.entry
                ),
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            ui.add_space(16.0);
            actions(ui, state);
            if state.draft.action.needs_price() {
                price_field(ui, state, facts, check);
                ui.add_space(12.0);
            }
            size_field(ui, state, facts, check);
            ui.add_space(12.0);
            pressed = answer(ui, state, facts, check, gate);
            ui.add_space(16.0);
            footer(ui, |ui| {
                if sending {
                    ui.add(kit::loading::LoadingIndicator::new().size(16.0));
                } else if kit::sheet_button(
                    ui,
                    tr!("Review order"),
                    true,
                    ready && check.is_complete() && gate.allows_review(),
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

/// The two ways to close, or the two protections.
fn actions(ui: &mut egui::Ui, state: &mut PositionSheet) {
    let options = if state.draft.action.is_protection() {
        [PositionAction::StopLoss, PositionAction::TakeProfit]
    } else {
        [PositionAction::CloseAtMarket, PositionAction::CloseAtLimit]
    };
    let labels = options.map(|action| (action, action.label()));
    let before = state.draft.action;
    let width = ui.available_width();
    kit::segmented_filling(
        ui,
        Id::unique("broker-position-action"),
        &labels,
        &mut state.draft.action,
        width,
    );
    if state.draft.action != before {
        // A stop's price is on the other side of the market from a target's.
        state.draft.price_text.clear();
        state.error = None;
    }
    ui.add_space(14.0);
}

fn price_field(
    ui: &mut egui::Ui,
    state: &mut PositionSheet,
    facts: &PositionFacts,
    check: &DraftCheck,
) {
    let is_protection = state.draft.action.is_protection();
    let hint = facts.mark.map(|mark| {
        tr!(
            "Mark {price}",
            price = price_at(mark, facts.price_precision)
        )
    });
    fields::label_row(
        ui,
        if is_protection {
            tr!("Trigger price")
        } else {
            tr!("Limit price")
        },
        hint.as_deref(),
    );
    let near = parse_decimal(&state.draft.price_text)
        .ok()
        .flatten()
        .or(facts.start_price());
    let field = if is_protection {
        DraftField::StopPrice
    } else {
        DraftField::Price
    };
    number(
        ui,
        &mut state.draft.price_text,
        &NumberInput {
            scope: "position-price",
            placeholder: "0.00",
            unit: &facts.quote_asset,
            step: Some(near.map_or(facts.price_step.near(), |price| facts.price_step.at(price))),
            start: facts.start_price(),
        },
        check.issue_for(field),
    );
}

fn size_field(
    ui: &mut egui::Ui,
    state: &mut PositionSheet,
    facts: &PositionFacts,
    check: &DraftCheck,
) {
    let whole = format!("{} {}", display(facts.size), facts.base_asset);
    fields::label_row(ui, tr_c!("order size", "Amount"), Some(&whole));
    let before = state.draft.size_text.clone();
    number(
        ui,
        &mut state.draft.size_text,
        &NumberInput {
            scope: "position-size",
            placeholder: "0.00",
            unit: &facts.base_asset,
            step: Some(facts.size_increment),
            start: Some(facts.size),
        },
        check.issue_for(DraftField::Size),
    );
    if state.draft.size_text != before {
        state.whole = false;
    }
    ui.add_space(8.0);
    if let Some(percent) = fields::percent_row(ui) {
        state.whole = percent == 100;
        state.draft.size_text = part_of(facts.size, percent, facts.size_increment)
            .normalize()
            .to_string();
    }
}

/// `percent` of a position, rounded down to a size that can be sent; all of it is all of it.
fn part_of(size: Decimal, percent: u32, increment: Decimal) -> Decimal {
    if percent >= 100 {
        return size;
    }
    floor_to_increment(
        size * Decimal::from(percent) / Decimal::ONE_HUNDRED,
        increment,
    )
}

fn number(ui: &mut egui::Ui, text: &mut String, input: &NumberInput, issue: Option<&str>) {
    let error = issue.map(str::to_owned);
    fields::number_field(ui, text, input, error.is_some());
    paper::form::field_footer(ui, error.as_ref(), None);
}

/// What the venue said the order would do, or why it cannot be sent.
fn answer(
    ui: &mut egui::Ui,
    state: &PositionSheet,
    facts: &PositionFacts,
    check: &DraftCheck,
    gate: &PreviewGate,
) -> Option<Pressed> {
    let mut pressed = None;
    let line = |ui: &mut egui::Ui, text: &str, color| {
        ui.label(kit::text(
            text,
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            color,
        ));
        ui.add_space(4.0);
    };
    if let Some(error) = &state.error {
        kit::notice_card(
            ui,
            Icon::TriangleFill,
            kit::RED,
            tr!("Order not placed"),
            Some(error),
            None,
        );
        ui.add_space(8.0);
    }
    if let Some(issue) = check.issue_for(DraftField::Order) {
        line(ui, issue, kit::RED);
    }
    if let Some(preview) = state.preview.result() {
        for problem in &preview.problems {
            line(ui, problem, kit::RED);
        }
        if preview.accepted {
            if let Some(position) = &preview.position {
                rows(ui, &confirm::position_rows(position, &facts.base_asset));
            }
            for warning in &preview.warnings {
                line(ui, warning, theme::text_secondary());
            }
        }
    } else if let PreviewGate::Failed(error) = gate {
        line(ui, error, kit::RED);
        if kit::push_button(ui, None, tr!("Try again"), true).clicked() {
            pressed = Some(Pressed::Retry);
        }
    } else if check.is_complete() {
        line(
            ui,
            tr!("Asking the broker to check this order…"),
            theme::text_tertiary(),
        );
    }
    pressed
}

/// The sheet's buttons at its right edge. The row is as tall as they are: laid out from the right in
/// the sheet itself they would be centred in all the room below, and the sheet, which is as tall as
/// what is in it, would grow with every frame.
pub(super) fn footer(ui: &mut egui::Ui, buttons: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons);
    });
}

/// Labels on the left, values on the right.
pub(super) fn rows(ui: &mut egui::Ui, lines: &[(String, String)]) {
    for (name, value) in lines {
        ui.horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.label(kit::text(
                name,
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(kit::text(
                        value,
                        kit::size::BODY,
                        kit::MEDIUM,
                        theme::text_primary(),
                    ))
                    .wrap(),
                );
            });
        });
        ui.add_space(4.0);
    }
}

/// Every line of the order, in the order a person checks it.
fn review_lines(
    state: &PositionSheet,
    account: Option<String>,
    facts: &PositionFacts,
) -> Vec<(String, String)> {
    let draft = &state.draft;
    let mut lines = Vec::new();
    if let Some(account) = account {
        lines.push((tr!("Account").to_owned(), account));
    }
    lines.extend([
        (tr!("Market").to_owned(), facts.market.clone()),
        (tr!("Type").to_owned(), draft.action.label().to_owned()),
        (
            tr!("Size").to_owned(),
            format!("{} {}", draft.size_text.trim(), facts.base_asset),
        ),
    ]);
    if draft.action.needs_price() {
        let price = parse_decimal(&draft.price_text).ok().flatten().map_or_else(
            || draft.price_text.trim().to_owned(),
            |price| price_at(price, facts.price_precision),
        );
        let label = if draft.action.is_protection() {
            tr!("Trigger price")
        } else {
            tr!("Limit price")
        };
        lines.push((label.to_owned(), format!("{price} {}", facts.quote_asset)));
    }
    lines.push(confirm::reduce_only_row());
    let Some(preview) = state.preview.result() else {
        return lines;
    };
    if let Some(position) = &preview.position {
        lines.extend(confirm::position_rows(position, &facts.base_asset));
    }
    if let Some(fee) = preview.fee {
        lines.push((
            tr!("Fee (estimate)").to_owned(),
            format!("≈ {} {}", display(fee), facts.quote_asset),
        ));
    }
    for warning in &preview.warnings {
        lines.push((tr_c!("warning row", "Note").to_owned(), warning.clone()));
    }
    lines
}

fn question(
    ctx: &egui::Context,
    state: &PositionSheet,
    backend: &dyn TradingBackend,
    facts: &PositionFacts,
) -> Option<dialog::Outcome> {
    let info = backend.info();
    let account = backend.account().map(|account| account.label);
    let lines = review_lines(state, account, facts);
    let message = if info.kind.is_real_money() {
        tr!(
            "This sends a real order to {name}. Check every line.",
            name = info.name
        )
    } else {
        tr!(
            "This sends an order to {name}. No real money is used.",
            name = info.name
        )
    };
    let title = if state.draft.action.is_protection() {
        tr!("Place this protection?")
    } else {
        tr!("Close this position?")
    };
    let mut spec = dialog::Dialog::new(
        Icon::ArrowLeftRight,
        badge::tint(info.kind),
        title,
        &message,
        tr!("Place order"),
    );
    spec.dismiss = tr!("Back");
    spec.cautious = true;
    dialog::show(ctx, Id::unique("broker-position-confirm"), &spec, |ui| {
        ui.add_space(14.0);
        rows(ui, &lines);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_is_asked_about_again_when_the_position_is_another_size() {
        let draft = PositionSheet::new("BTC".to_owned(), true, PositionAction::CloseAtMarket).draft;
        let asked = |held: &str| {
            let held = held.parse().expect("a number");
            asked_of(&Binding::default(), held, &draft)
        };
        assert_eq!(asked("0.0003"), asked("0.0003"));
        assert_ne!(asked("0.0003"), asked("0.00015"));
    }

    #[test]
    fn a_part_of_a_position_can_be_sent_and_all_of_it_leaves_nothing() {
        let d = |text: &str| text.parse::<Decimal>().unwrap();
        assert_eq!(part_of(d("0.333"), 50, d("0.001")), d("0.166"));
        assert_eq!(part_of(d("0.333"), 25, d("0.1")), d("0"));
        // A size off the market's step still closes whole.
        assert_eq!(part_of(d("0.3335"), 100, d("0.001")), d("0.3335"));
    }
}
