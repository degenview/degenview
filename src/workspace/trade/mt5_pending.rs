//! The native MetaTrader pending-order ticket and chart actions.

use super::metatrader::{
    Phase as TicketPhase, eligible, protection_scope, review_details, review_row, ticket, wait,
};
use crate::i18n::tr;
use crate::model::broker::chart::Unavailable;
use crate::model::metatrader::parse_positive_decimal;
use crate::model::metatrader::{
    PendingAction, PendingAmendment, PendingDraft, PendingKind, PriceSpec, WorkingOrder,
};
use crate::service::metatrader::{bridge, pending, positions::Snapshot, trading::Failure};
use crate::service::work_queue::{self, Pending};
use crate::ui::kit::dialog;
use crate::workspace::{ChartWorkspace, chart::Chart};
use degenview_brokers::Decimal;
use eframe::egui;

pub(super) enum Phase {
    Edit(Draft),
    EditEntry(EntryEdit),
    Checking(u64, Pending<Result<pending::Review, Failure>>),
    Review(u64, pending::Review),
    Sending(Pending<Result<&'static str, Failure>>),
}

pub(super) struct EntryEdit {
    chart: u64,
    scope: egui::Id,
    order: WorkingOrder,
    price: String,
}

fn entry_price(text: &str, step: Option<Decimal>) -> Option<Decimal> {
    let price = parse_positive_decimal(text)?;
    (price.checked_rem(step?) == Some(Decimal::ZERO)).then_some(price)
}

pub(super) struct Draft {
    chart: u64,
    account: crate::service::metatrader::positions::Account,
    generation: u64,
    symbol: String,
    kind: PendingKind,
    lots: String,
    price: String,
    sl: String,
    tp: String,
}

impl Draft {
    fn order(&self) -> Option<PendingDraft> {
        let optional = |text: &str| {
            if text.trim().is_empty() {
                Some(None)
            } else {
                parse_positive_decimal(text).map(Some)
            }
        };
        Some(PendingDraft {
            symbol: self.symbol.clone(),
            kind: self.kind,
            lots: parse_positive_decimal(&self.lots)?,
            price: parse_positive_decimal(&self.price)?,
            sl: optional(&self.sl)?,
            tp: optional(&self.tp)?,
        })
    }
}

impl ChartWorkspace {
    pub(in crate::workspace) fn mt5_pending_access(
        &self,
        chart: &Chart,
    ) -> Option<Result<Decimal, &'static str>> {
        if !eligible(chart) || !bridge().chart_trading_enabled() {
            return None;
        }
        if self.replay_blocks_trading() {
            return Some(Err(Unavailable::InReplay.text()));
        }
        let access = chart
            .chart
            .live
            .protection
            .as_ref()
            .filter(|overlay| overlay.fresh && overlay.editable && overlay.orders_available)
            .and_then(|overlay| overlay.prices.step)
            .ok_or_else(|| tr!("Pending order data is unavailable or out of date."));
        Some(access)
    }

    pub(in crate::workspace) fn open_mt5_pending(
        &mut self,
        index: usize,
        kind: PendingKind,
        price: Decimal,
    ) {
        let chart = &self.charts[index];
        if self.trade.metatrader.0.is_some()
            || !matches!(self.mt5_pending_access(chart), Some(Ok(_)))
        {
            return;
        }
        let Some((snapshot, true)) = bridge().chart_positions() else {
            return;
        };
        self.trade.metatrader.0 = Some(TicketPhase::Pending(Phase::Edit(Draft {
            chart: chart.id,
            account: snapshot.book.account.clone(),
            generation: snapshot.generation,
            symbol: chart.symbol.clone(),
            kind,
            lots: "0.01".into(),
            price: price.to_string(),
            sl: String::new(),
            tp: String::new(),
        })));
    }

    pub(in crate::workspace) fn propose_mt5_pending(
        &mut self,
        ctx: &egui::Context,
        chart: u64,
        scope: egui::Id,
        action: PendingAction,
    ) {
        if self.trade.metatrader.0.is_some() {
            return;
        }
        let Some(snapshot) = action
            .target()
            .and_then(|order| self.pending_target(chart, scope, order))
        else {
            self.report_mt5_failure(Failure::PositionChanged);
            return;
        };
        use crate::ui::broker::protection::{LevelTarget, ProposedLevel};
        self.trade.metatrader.1 = match &action {
            PendingAction::Cancel(order) => Some(ProposedLevel {
                scope,
                target: LevelTarget::Limit(order.ticket),
                kind: None,
                price: None,
            }),
            PendingAction::Amend {
                order,
                edit: PendingAmendment::Entry(price),
            } => Some(ProposedLevel {
                scope,
                target: LevelTarget::Limit(order.ticket),
                kind: None,
                price: Some(*price),
            }),
            PendingAction::Amend {
                order,
                edit: PendingAmendment::Level(kind, Some(price)),
            } => Some(ProposedLevel {
                scope,
                target: LevelTarget::Limit(order.ticket),
                kind: Some(*kind),
                price: Some(*price),
            }),
            PendingAction::Amend {
                order,
                edit: PendingAmendment::Level(kind, None),
            } => Some(ProposedLevel {
                scope,
                target: LevelTarget::Limit(order.ticket),
                kind: Some(*kind),
                price: None,
            }),
            _ => None,
        };
        let change = pending::Change {
            account: snapshot.book.account.clone(),
            action,
        };
        self.trade.metatrader.0 =
            Some(self.check_mt5_pending(ctx, chart, change, snapshot.generation));
    }

    pub(in crate::workspace) fn edit_mt5_pending(
        &mut self,
        chart: u64,
        scope: egui::Id,
        order: WorkingOrder,
    ) {
        if self.trade.metatrader.0.is_some() || !order.draft.kind.is_limit() {
            return;
        }
        if self.pending_target(chart, scope, &order).is_none() {
            self.report_mt5_failure(Failure::PositionChanged);
            return;
        }
        let price = PriceSpec::for_symbol(&order.draft.symbol).edit_text(order.draft.price);
        self.trade.metatrader.0 = Some(TicketPhase::Pending(Phase::EditEntry(EntryEdit {
            chart,
            scope,
            order,
            price,
        })));
    }

    fn pending_target(
        &self,
        chart: u64,
        scope: egui::Id,
        order: &WorkingOrder,
    ) -> Option<std::sync::Arc<Snapshot>> {
        let symbol = &order.draft.symbol;
        let (snapshot, true) = bridge().chart_positions()? else {
            return None;
        };
        (order.editable()
            && self.metatrader_ticket_matches(chart, symbol)
            && scope == protection_scope(self.id, chart, &snapshot).with(symbol.as_str())
            && snapshot.book.editable
            && snapshot
                .book
                .orders
                .as_ref()
                .is_some_and(|orders| orders.contains(order)))
        .then_some(snapshot)
    }

    fn check_mt5_pending(
        &self,
        ctx: &egui::Context,
        chart: u64,
        change: pending::Change,
        generation: u64,
    ) -> TicketPhase {
        let store = self.store.clone();
        TicketPhase::Pending(Phase::Checking(
            chart,
            work_queue::start(Some(ctx.into()), move || {
                bridge().preview_chart_pending(change, generation, &store)
            }),
        ))
    }

    pub(super) fn show_mt5_pending(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        phase: Phase,
    ) -> Option<TicketPhase> {
        match phase {
            Phase::EditEntry(mut edit) => {
                let Some(snapshot) = self.pending_target(edit.chart, edit.scope, &edit.order)
                else {
                    self.report_mt5_failure(Failure::PositionChanged);
                    return None;
                };
                match edit_entry_dialog(ctx, id.with("edit-entry"), &mut edit) {
                    Some(dialog::Outcome::Accepted) => {
                        let step = PriceSpec::for_symbol(&edit.order.draft.symbol).step;
                        let price = entry_price(&edit.price, step)
                            .filter(|price| *price != edit.order.draft.price)?;
                        Some(self.check_mt5_pending(
                            ctx,
                            edit.chart,
                            pending::Change {
                                account: snapshot.book.account.clone(),
                                action: PendingAction::Amend {
                                    order: edit.order,
                                    edit: PendingAmendment::Entry(price),
                                },
                            },
                            snapshot.generation,
                        ))
                    }
                    None => Some(TicketPhase::Pending(Phase::EditEntry(edit))),
                    _ => None,
                }
            }
            Phase::Edit(mut draft) => {
                if !self.metatrader_ticket_matches(draft.chart, &draft.symbol)
                    || !bridge().chart_positions().is_some_and(|(snapshot, _)| {
                        snapshot.generation == draft.generation
                            && snapshot.book.account == draft.account
                    })
                {
                    self.report_mt5_failure(Failure::PositionChanged);
                    return None;
                }
                let title = format!("{} · {}", draft.kind.label(), draft.symbol);
                let confirm = bridge().settings().confirm_position_actions;
                let accept = if confirm {
                    tr!("Review")
                } else {
                    tr!("Place Order")
                };
                let mut spec = ticket(&title, tr!("Pending order"), accept);
                spec.accept_enabled = draft.order().is_some()
                    && bridge().chart_positions().is_some_and(|(snapshot, fresh)| {
                        fresh && snapshot.book.editable && snapshot.book.orders.is_some()
                    });
                match dialog::show(ctx, id.with("edit"), &spec, |ui| {
                    for (label, text) in [
                        (tr!("Volume in lots"), &mut draft.lots),
                        (tr!("Price"), &mut draft.price),
                        (tr!("Stop loss"), &mut draft.sl),
                        (tr!("Take profit"), &mut draft.tp),
                    ] {
                        ui.label(label);
                        ui.add(crate::ui::kit::TextEdit::singleline(text));
                    }
                }) {
                    Some(dialog::Outcome::Accepted) => draft.order().map(|order| {
                        self.check_mt5_pending(
                            ctx,
                            draft.chart,
                            pending::Change {
                                account: draft.account.clone(),
                                action: PendingAction::Place(order),
                            },
                            draft.generation,
                        )
                    }),
                    None => Some(TicketPhase::Pending(Phase::Edit(draft))),
                    _ => None,
                }
            }
            Phase::Checking(chart, mut work) => match work.poll_or(|| Err(Failure::Unavailable)) {
                Some(Ok(review)) => Some(TicketPhase::Pending(Phase::Review(chart, review))),
                Some(Err(Failure::Pending(record))) => Some(TicketPhase::Unconfirmed(*record)),
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => wait(ctx, id, tr!("Checking…"))
                    .then_some(TicketPhase::Pending(Phase::Checking(chart, work))),
            },
            Phase::Review(chart, review) => {
                if !self.metatrader_ticket_matches(chart, &review.change.action.draft().symbol)
                    || !bridge()
                        .chart_positions()
                        .is_some_and(|(snapshot, fresh)| fresh && review.valid_on(&snapshot))
                {
                    self.report_mt5_failure(Failure::PositionChanged);
                    return None;
                }
                let action = &review.change.action;
                let outcome = if bridge().settings().confirm_position_actions {
                    review_dialog(ctx, id.with("review"), &review)
                } else {
                    Some(dialog::Outcome::Accepted)
                };
                match outcome {
                    Some(dialog::Outcome::Accepted) => {
                        let done = match action {
                            PendingAction::Place(_) => tr!("Order placed"),
                            PendingAction::Amend { .. } => tr!("Order updated"),
                            PendingAction::Cancel(_) => tr!("Order cancelled"),
                        };
                        let store = self.store.clone();
                        self.say(tr!("Sending…"), false);
                        Some(TicketPhase::Pending(Phase::Sending(work_queue::start(
                            Some(ctx.into()),
                            move || bridge().submit_chart_pending(review, &store).map(|()| done),
                        ))))
                    }
                    None => Some(TicketPhase::Pending(Phase::Review(chart, review))),
                    _ => None,
                }
            }
            Phase::Sending(mut work) => match work.poll_or(|| Err(Failure::Unknown)) {
                Some(Ok(done)) => {
                    self.say(done, false);
                    self.trade.metatrader.awaiting_protection_refresh()
                }
                Some(Err(Failure::Pending(record))) => Some(TicketPhase::Unconfirmed(*record)),
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => Some(TicketPhase::Pending(Phase::Sending(work))),
            },
        }
    }
}

fn edit_entry_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    edit: &mut EntryEdit,
) -> Option<dialog::Outcome> {
    let order = &edit.order;
    let title = format!("{} · {}", order.draft.kind.label(), order.draft.symbol);
    let prices = PriceSpec::for_symbol(&order.draft.symbol);
    let value = entry_price(&edit.price, prices.step);
    let mut spec = ticket(&title, tr!("Edit order"), tr!("Review"));
    spec.accept_enabled = value.is_some_and(|price| price != order.draft.price);
    dialog::show(ctx, id, &spec, |ui| {
        ui.label(format!("#{}", order.ticket));
        ui.label(tr!("Price"));
        ui.add(crate::ui::kit::TextEdit::singleline(&mut edit.price));
        if value.is_none()
            && let Some(step) = prices.step
        {
            ui.label(format!(
                "{} · {}",
                tr!("Smallest price step"),
                prices.format(step)
            ));
        }
    })
}

fn review_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    review: &pending::Review,
) -> Option<dialog::Outcome> {
    let change = &review.change;
    let action = &change.action;
    let draft = action.requested();
    let prices = PriceSpec::for_symbol(&draft.symbol);
    let title = format!("{} · {}", draft.kind.label(), draft.symbol);
    let mode = if change.account.mode == 0 {
        tr!("Demo")
    } else {
        tr!("Live trading")
    };
    let account = format!(
        "{mode} · {} #{}",
        change.account.server, change.account.login
    );
    let accept = match action {
        PendingAction::Place(_) => tr!("Place Order"),
        PendingAction::Amend { .. } => tr!("Apply"),
        PendingAction::Cancel(_) => tr!("Cancel order"),
    };
    let spec = ticket(&title, &account, accept);
    dialog::show(ctx, id, &spec, |ui| {
        review_details(ui, |ui| {
            if let Some(order) = action.target() {
                review_row(ui, tr!("Order"), format!("#{}", order.ticket));
            }
            review_row(ui, tr!("Volume in lots"), draft.lots.to_string());
            let old = action.draft();
            for (label, before, after) in [
                (tr!("Price"), Some(old.price), Some(draft.price)),
                (tr!("Stop loss"), old.sl, draft.sl),
                (tr!("Take profit"), old.tp, draft.tp),
            ] {
                if before.is_some() || after.is_some() {
                    let format = |value: Option<Decimal>| {
                        value.map_or_else(|| "—".to_owned(), |price| prices.format(price))
                    };
                    let formatted = format(after);
                    let detail = if before == after {
                        formatted
                    } else {
                        let previous = format(before);
                        format!("{previous} → {formatted}")
                    };
                    review_row(ui, label, detail);
                }
            }
            if matches!(action, PendingAction::Place(_)) {
                review_row(
                    ui,
                    tr!("Expiration"),
                    if review.terms.time == 0 {
                        tr!("Good till cancelled")
                    } else {
                        tr!("Day order")
                    },
                );
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metatrader_limit_entry_edit_requires_an_exact_tick() {
        let step = Some(Decimal::new(5, 4));
        assert_eq!(
            entry_price("100.3005", step),
            Some(Decimal::new(1003005, 4))
        );
        assert_eq!(entry_price("100.3001", step), None);
        assert_eq!(entry_price("0", step), None);
        assert_eq!(entry_price("", step), None);
        assert_eq!(entry_price("100.3005", None), None);
    }
}
