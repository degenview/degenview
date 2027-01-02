//! Native MetaTrader tickets opened only by the chart's live Buy/Sell controls.

use crate::i18n::tr;
use crate::model::broker::chart::Unavailable;
use crate::model::metatrader::{PositionAction, PriceSpec, Protection};
use crate::service::metatrader::{
    bridge,
    history::{ReportHistory, ReportTable},
    positions::{self, Completion, PositionChange},
    trading::{Failure, Order, Preview, Receipt},
};
use crate::service::work_queue::{self, Pending};
use crate::store::metatrader::PendingOrder;
use crate::ui::broker::account_report::{self, Action as ReportAction};
use crate::ui::{
    broker::{
        badge::LIVE,
        chart_trading::{MetaTraderAccountSummary, side_tag},
        protection::{self, Overlay},
    },
    icons::Icon,
    kit::{self, dialog},
    theme,
};
use crate::workspace::{ChartWorkspace, chart::Chart};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::DataSource;
use eframe::egui;

#[derive(Default)]
pub(super) struct Ticket(
    pub(super) Option<Phase>,
    pub(super) Option<protection::ProposedLevel>,
    Option<Pending<Result<bool, String>>>,
);

impl Ticket {
    pub(super) fn awaiting_protection_refresh(&self) -> Option<Phase> {
        self.1.map(|_| Phase::RefreshingProtection)
    }
}

pub(super) enum Phase {
    AccountReport(positions::Account, u64),
    ReportExportError(positions::Account, u64, String),
    CloseAllReview(positions::CloseAllReview),
    ClosingAll(positions::Account, u64, Pending<positions::CloseAllReport>),
    CloseAllDone(positions::Account, u64, positions::CloseAllReport),
    Checking(u64, bool, Pending<Result<Preview, Failure>>),
    Review(u64, bool, Preview),
    Sending(Pending<Result<Receipt, Failure>>),
    CheckingProtection(u64, bool, Pending<Result<positions::Review, Failure>>),
    ReviewProtection(u64, bool, positions::Review),
    SendingProtection(Pending<Result<positions::Report, Failure>>),
    Pending(super::mt5_pending::Phase),
    RefreshingProtection,
    Unconfirmed(PendingOrder),
    Acknowledging(Pending<Result<(), Failure>>),
    LevelInfo {
        title: String,
        message: String,
        rows: Vec<(String, String)>,
    },
}

pub(super) fn eligible(chart: &Chart) -> bool {
    chart.source == DataSource::MetaTrader
        && chart.is_market()
        && !ChartWorkspace::prices_are_constructed(chart)
}

impl ChartWorkspace {
    pub(in crate::workspace) fn configure_metatrader_cards(&mut self, ctx: &egui::Context) {
        let bridge = bridge();
        let replay = self.replay_blocks_trading();
        let trading = bridge.chart_trading_enabled();
        let view = trading.then(|| bridge.chart_position_view()).flatten();
        use super::mt5_pending::Phase as PendingPhase;
        if matches!(self.trade.metatrader.0, Some(Phase::RefreshingProtection))
            && view.as_ref().is_none_or(|(_, _, ready)| *ready)
        {
            self.trade.metatrader.0 = None;
        }
        if !matches!(
            self.trade.metatrader.0,
            Some(
                Phase::CheckingProtection(..)
                    | Phase::ReviewProtection(..)
                    | Phase::SendingProtection(..)
                    | Phase::RefreshingProtection
                    | Phase::Pending(
                        PendingPhase::Checking(..)
                            | PendingPhase::Review(..)
                            | PendingPhase::Sending(..)
                    )
            )
        ) {
            self.trade.metatrader.1 = None;
        }
        let show_history = bridge.trade_history_enabled() && !replay;
        let report_open = matches!(self.trade.metatrader.0, Some(Phase::AccountReport(..)));
        if report_open || (show_history && self.charts.iter().any(eligible)) {
            ctx.request_repaint_after(bridge.refresh_trade_history(ctx.into(), report_open));
        }
        let history = show_history
            .then(|| {
                bridge.chart_trade_history(
                    view.as_ref().map(|(snapshot, _, _)| &snapshot.book.account),
                )
            })
            .flatten();
        for chart in &mut self.charts {
            chart.chart.live.metatrader_history = if eligible(chart) {
                history
                    .as_ref()
                    .and_then(|markets| markets.get(&chart.symbol).cloned())
            } else {
                None
            };
        }
        if !trading {
            for chart in &mut self.charts {
                chart.chart.live.protection = None;
                chart.chart.live.metatrader_account = None;
            }
            return;
        }
        let status = bridge.status();
        let focused = self.resolved_focused_id();
        if self
            .charts
            .iter()
            .any(|chart| chart.source == DataSource::MetaTrader && chart.is_market())
        {
            let next = bridge.refresh_chart_positions(
                self.charts
                    .iter()
                    .filter(|chart| chart.source == DataSource::MetaTrader && chart.is_market())
                    .map(|chart| chart.symbol.as_str()),
                ctx.into(),
            );
            ctx.request_repaint_after(next);
        }
        for chart in &mut self.charts {
            let is_mt5 = chart.source == DataSource::MetaTrader && chart.is_market();
            chart.chart.live.metatrader_account = None;
            if let Some((snapshot, fresh, ready)) = view.as_ref().filter(|_| is_mt5) {
                if focused == Some(chart.id) && !replay {
                    chart.chart.live.metatrader_account = Some(MetaTraderAccountSummary {
                        currency: snapshot.book.currency.clone(),
                        totals: snapshot.book.totals,
                        fresh: *fresh,
                    });
                }
                let show_handles = eligible(chart) && !replay && snapshot.book.editable;
                let editable = show_handles && *ready;
                let scope =
                    protection_scope(self.id, chart.id, snapshot).with(chart.symbol.as_str());
                let proposed = self
                    .trade
                    .metatrader
                    .1
                    .filter(|level| show_handles && level.scope == scope);
                let source = std::sync::Arc::downgrade(snapshot);
                let market = degenview_market_core::market::metatrader::find(&chart.symbol);
                if let Some(overlay) = chart.chart.live.protection.as_mut()
                    && overlay.scope == scope
                    && overlay.snapshot.ptr_eq(&source)
                    && overlay.market == market
                {
                    overlay.proposed = proposed;
                    overlay.fresh = *fresh;
                    overlay.editable = editable;
                    overlay.show_handles = show_handles;
                    continue;
                }
                let prices = market
                    .as_deref()
                    .map_or_else(PriceSpec::default, PriceSpec::from);
                let held: Vec<_> = snapshot
                    .book
                    .positions
                    .iter()
                    .filter(|position| position.symbol == chart.symbol)
                    .cloned()
                    .collect();
                chart.chart.live.protection = Some(Overlay {
                    proposed,
                    scope,
                    snapshot: source,
                    profits: held
                        .iter()
                        .map(|position| (position.ticket, snapshot.profit(position)))
                        .collect(),
                    positions: held,
                    labels: Default::default(),
                    orders_available: snapshot.book.orders.is_some(),
                    orders: snapshot
                        .book
                        .orders
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .filter(|order| order.draft.symbol == chart.symbol)
                        .cloned()
                        .collect(),
                    currency: snapshot.book.currency.clone(),
                    market,
                    prices,
                    fresh: *fresh,
                    show_handles,
                    editable,
                });
            } else {
                chart.chart.live.protection = None;
            }
        }
        for chart in self.charts.iter_mut().filter(|chart| eligible(chart)) {
            chart.chart.paper.trading_enabled = false;
            chart.chart.paper.show_markers = false;
            let live = &mut chart.chart.live;
            live.broker_name = "MetaTrader 5".to_owned();
            (live.bid, live.ask) =
                bridge
                    .chart_trade_quote(&chart.symbol)
                    .map_or((None, None), |(bid, ask)| {
                        let format = |price: f64| {
                            (price.is_finite() && price > 0.0).then(|| price.to_string())
                        };
                        (format(bid), format(ask))
                    });
            live.order_entry = Some(if replay {
                Err(Unavailable::InReplay)
            } else if !status.connected || !status.online {
                Err(Unavailable::NotConnected)
            } else if view.as_ref().is_some_and(|(_, _, ready)| !*ready) {
                Err(Unavailable::RefreshingAccount)
            } else {
                Ok(())
            });
        }
    }

    pub(in crate::workspace) fn propose_mt5_protection(
        &mut self,
        ctx: &egui::Context,
        chart: u64,
        proposal: protection::Action,
    ) {
        if self.trade.metatrader.0.is_some()
            || !self.metatrader_ticket_matches(chart, &proposal.position.symbol)
        {
            return;
        }
        let Some((snapshot, true)) = bridge().chart_positions() else {
            self.report_mt5_failure(Failure::PositionChanged);
            return;
        };
        if proposal.scope
            != protection_scope(self.id, chart, &snapshot).with(proposal.position.symbol.as_str())
            || !snapshot.book.editable
            || !snapshot.book.positions.contains(&proposal.position)
        {
            self.report_mt5_failure(Failure::PositionChanged);
            return;
        }
        self.trade.metatrader.1 = match proposal.operation {
            PositionAction::Protection { kind, price } => Some(protection::ProposedLevel {
                scope: proposal.scope,
                target: protection::LevelTarget::Position(
                    proposal.position.ticket,
                    proposal.position.identifier,
                ),
                kind: Some(kind),
                price,
            }),
            _ => None,
        };
        let expected_generation = snapshot.generation;
        let change = PositionChange {
            account: snapshot.book.account.clone(),
            position: proposal.position,
            action: proposal.operation,
        };
        let store = self.store.clone();
        self.trade.metatrader.0 = Some(Phase::CheckingProtection(
            chart,
            !bridge().settings().confirm_position_actions,
            work_queue::start(Some(ctx.into()), move || {
                bridge().preview_chart_position_change(change, expected_generation, &store)
            }),
        ));
    }

    pub(in crate::workspace) fn check_metatrader_market_order(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        side: Side,
        lots: Decimal,
    ) {
        let chart = &self.charts[index];
        if self.trade.metatrader.0.is_some()
            || !self.metatrader_ticket_matches(chart.id, &chart.symbol)
        {
            return;
        }
        let Some(snapshot) = chart
            .chart
            .live
            .protection
            .as_ref()
            .and_then(|overlay| overlay.snapshot.upgrade())
        else {
            self.report_mt5_failure(Failure::Expired);
            return;
        };
        let order = Order {
            symbol: chart.symbol.clone(),
            side,
            lots,
        };
        let store = self.store.clone();
        self.trade.metatrader.0 = Some(Phase::Checking(
            chart.id,
            !bridge().settings().confirm_position_actions,
            work_queue::start(Some(ctx.into()), move || {
                bridge().preview_market_order(
                    order,
                    &snapshot.book.account,
                    snapshot.generation,
                    &store,
                )
            }),
        ));
    }

    pub(super) fn metatrader_ticket_matches(&self, id: u64, symbol: &str) -> bool {
        !self.replay_blocks_trading()
            && bridge().chart_trading_enabled()
            && self
                .charts
                .iter()
                .any(|chart| chart.id == id && eligible(chart) && chart.symbol == symbol)
    }

    pub(in crate::workspace) fn open_metatrader_level_info(
        &mut self,
        title: String,
        message: String,
        rows: Vec<(String, String)>,
    ) {
        if bridge().chart_trading_enabled() && self.trade.metatrader.0.is_none() {
            self.trade.metatrader.0 = Some(Phase::LevelInfo {
                title,
                message,
                rows,
            });
        }
    }

    pub(in crate::workspace) fn open_metatrader_report(&mut self, index: usize) {
        let chart = &self.charts[index];
        if self.trade.metatrader.0.is_none()
            && self.metatrader_ticket_matches(chart.id, &chart.symbol)
            && let Some(snapshot) = chart
                .chart
                .live
                .protection
                .as_ref()
                .and_then(|overlay| overlay.snapshot.upgrade())
        {
            self.trade.metatrader.0 = Some(Phase::AccountReport(
                snapshot.book.account.clone(),
                snapshot.generation,
            ));
        }
    }

    pub(in crate::workspace) fn show_metatrader_ticket(&mut self, ctx: &egui::Context) {
        self.poll_mt5_report_export();
        let Some(phase) = self.trade.metatrader.0.take() else {
            return;
        };
        let id = egui::Id::unique(("mt5-market-order", self.id));
        self.trade.metatrader.0 = match phase {
            Phase::AccountReport(account, generation) => {
                let bridge = bridge();
                let Some((snapshot, fresh, ready)) =
                    bridge.chart_position_view().filter(|(snapshot, _, _)| {
                        snapshot.generation == generation && snapshot.book.account == account
                    })
                else {
                    return;
                };
                let history = bridge.account_trade_history(&account);
                let can_close = ready && snapshot.book.editable && !self.replay_blocks_trading();
                match account_report::show(
                    ctx,
                    id.with("account-report").with(&account),
                    &snapshot.book,
                    fresh,
                    can_close,
                    &history,
                    self.trade.metatrader.2.is_some(),
                ) {
                    ReportAction::None => Some(Phase::AccountReport(account, generation)),
                    ReportAction::Close => None,
                    ReportAction::CloseAll => Some(Phase::CloseAllReview(
                        positions::CloseAllReview::new(snapshot),
                    )),
                    ReportAction::Export(selection) => {
                        if let ReportHistory::Ready(history) = history {
                            let currency = snapshot.book.currency.code.clone();
                            self.trade.metatrader.2 =
                                Some(work_queue::SNAPSHOTS.start(Some(ctx.into()), move || {
                                    let filename = match selection.table {
                                        ReportTable::Executions => "degenview-mt5-executions.csv",
                                        ReportTable::Positions => "degenview-mt5-positions.csv",
                                    };
                                    let Some(path) =
                                        crate::service::system::file_dialog::choose_save_path(
                                            tr!("Export"),
                                            filename,
                                        )?
                                    else {
                                        return Ok(false);
                                    };
                                    let csv = history
                                        .window(selection.period, selection.symbol.as_deref())
                                        .csv(selection.table, &currency);
                                    crate::service::snapshot::export::write_atomic(
                                        &path,
                                        csv.as_bytes(),
                                    )
                                    .map_err(|error| error.message())?;
                                    Ok(true)
                                }));
                        }
                        Some(Phase::AccountReport(account, generation))
                    }
                }
            }
            Phase::ReportExportError(account, generation, message) => {
                let mut spec = ticket(tr!("Export CSV…"), &message, tr!("Close"));
                spec.dismiss = "";
                spec.cautious = false;
                if dialog::show(ctx, id.with("report-export-error"), &spec, |_| {}).is_some() {
                    Some(Phase::AccountReport(account, generation))
                } else {
                    Some(Phase::ReportExportError(account, generation, message))
                }
            }
            Phase::CloseAllReview(review) => {
                let snapshot = review.snapshot();
                let account = snapshot.book.account.clone();
                let generation = snapshot.generation;
                if !review.fresh()
                    || self.replay_blocks_trading()
                    || !bridge().chart_positions().is_some_and(|(current, ready)| {
                        ready && current.generation == generation && current.book.account == account
                    })
                {
                    self.report_mt5_failure(Failure::PositionChanged);
                    Some(Phase::AccountReport(account, generation))
                } else {
                    match close_all_dialog(ctx, id.with("close-all"), snapshot) {
                        Some(dialog::Outcome::Accepted) => {
                            let store = self.store.clone();
                            Some(Phase::ClosingAll(
                                account,
                                generation,
                                work_queue::start(Some(ctx.into()), move || {
                                    bridge().submit_reviewed_close_all(review, &store)
                                }),
                            ))
                        }
                        Some(_) => Some(Phase::AccountReport(account, generation)),
                        None => Some(Phase::CloseAllReview(review)),
                    }
                }
            }
            Phase::ClosingAll(account, generation, mut work) => {
                match work.poll_or(|| positions::CloseAllReport {
                    closed: 0,
                    total: 0,
                    partial: false,
                    error: Some(Failure::Unknown),
                }) {
                    Some(positions::CloseAllReport {
                        error: Some(Failure::Pending(order)),
                        ..
                    }) => Some(Phase::Unconfirmed(*order)),
                    Some(result) => Some(Phase::CloseAllDone(account, generation, result)),
                    None => {
                        let mut spec = ticket(tr!("Close All"), tr!("Sending…"), tr!("Close"));
                        spec.dismiss = "";
                        spec.accept_enabled = false;
                        dialog::show(ctx, id.with("closing-all"), &spec, |_| {});
                        Some(Phase::ClosingAll(account, generation, work))
                    }
                }
            }
            Phase::CloseAllDone(account, generation, result) => {
                let detail = if let Some(error) = result.error.as_ref() {
                    mt5_failure_words(error)
                } else if result.partial {
                    tr!("Position partially closed.").to_owned()
                } else {
                    String::new()
                };
                let summary = if result.total == 0 {
                    detail
                } else if detail.is_empty() {
                    tr!(
                        "Closed {done} of {total} positions.",
                        done = result.closed,
                        total = result.total
                    )
                } else {
                    tr!(
                        "Closed {done} of {total} positions. {error}",
                        done = result.closed,
                        total = result.total,
                        error = detail
                    )
                };
                let mut spec = ticket(tr!("Close All"), &summary, tr!("Close"));
                spec.dismiss = "";
                spec.cautious = false;
                if dialog::show(ctx, id.with("close-all-result"), &spec, |_| {}).is_some() {
                    Some(Phase::AccountReport(account, generation))
                } else {
                    Some(Phase::CloseAllDone(account, generation, result))
                }
            }
            Phase::LevelInfo {
                title,
                message,
                rows,
            } => {
                let mut spec = ticket(&title, &message, tr!("Close"));
                spec.dismiss = "";
                spec.cautious = false;
                match dialog::show(ctx, id.with("level-info"), &spec, |ui| {
                    review_details(ui, |ui| {
                        for (label, value) in &rows {
                            review_row(ui, label, value.clone());
                        }
                    });
                }) {
                    None => Some(Phase::LevelInfo {
                        title,
                        message,
                        rows,
                    }),
                    _ => None,
                }
            }
            Phase::Checking(chart, skip_confirmation, mut pending) => {
                match pending.poll_or(|| Err(Failure::Unavailable)) {
                    Some(Ok(review)) => Some(Phase::Review(chart, skip_confirmation, review)),
                    Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(*order)),
                    Some(Err(error)) => {
                        self.report_mt5_failure(error);
                        None
                    }
                    None => wait(ctx, id, tr!("Checking…")).then_some(Phase::Checking(
                        chart,
                        skip_confirmation,
                        pending,
                    )),
                }
            }
            Phase::Review(chart, skip_confirmation, review) => {
                if !review.fresh() || !self.metatrader_ticket_matches(chart, &review.order().symbol)
                {
                    self.report_mt5_failure(Failure::Expired);
                    return;
                }
                let outcome = if skip_confirmation && !bridge().settings().confirm_position_actions
                {
                    Some(dialog::Outcome::Accepted)
                } else {
                    let (server, login, demo) = review.account();
                    let mode = if demo {
                        tr!("Demo")
                    } else {
                        tr!("Live trading")
                    };
                    let account = format!("{mode} · {server} #{login}");
                    review_dialog(
                        ctx,
                        id.with("review"),
                        &account,
                        review.order(),
                        review.price(),
                    )
                };
                match outcome {
                    Some(dialog::Outcome::Accepted) => {
                        let store = self.store.clone();
                        self.say(tr!("Sending…"), false);
                        Some(Phase::Sending(work_queue::start(
                            Some(ctx.into()),
                            move || bridge().submit_reviewed_market_order(review, &store),
                        )))
                    }
                    None => Some(Phase::Review(chart, false, review)),
                    _ => None,
                }
            }
            Phase::Sending(mut pending) => match pending.poll_or(|| Err(Failure::Unknown)) {
                Some(Ok(receipt)) => {
                    self.report_mt5_receipt(receipt);
                    None
                }
                Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(*order)),
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => Some(Phase::Sending(pending)),
            },
            Phase::CheckingProtection(chart, skip_confirmation, mut pending) => {
                match pending.poll_or(|| Err(Failure::Unavailable)) {
                    Some(Ok(review)) => {
                        Some(Phase::ReviewProtection(chart, skip_confirmation, review))
                    }
                    Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(*order)),
                    Some(Err(error)) => {
                        self.report_mt5_failure(error);
                        None
                    }
                    None => wait(ctx, id, tr!("Checking…")).then_some(Phase::CheckingProtection(
                        chart,
                        skip_confirmation,
                        pending,
                    )),
                }
            }
            Phase::ReviewProtection(chart, skip_confirmation, review) => {
                let change = review.change();
                if !review.fresh()
                    || !self.metatrader_ticket_matches(chart, &change.position.symbol)
                    || !bridge().chart_positions().is_some_and(|(snapshot, fresh)| {
                        fresh && review.matches_snapshot(&snapshot)
                    })
                {
                    self.report_mt5_failure(Failure::PositionChanged);
                    return;
                }
                let outcome = if skip_confirmation && !bridge().settings().confirm_position_actions
                {
                    Some(dialog::Outcome::Accepted)
                } else {
                    position_dialog(ctx, id.with("protection"), &review)
                };
                match outcome {
                    Some(dialog::Outcome::Accepted) => {
                        let store = self.store.clone();
                        self.say(tr!("Sending…"), false);
                        Some(Phase::SendingProtection(work_queue::start(
                            Some(ctx.into()),
                            move || bridge().submit_chart_position_change(review, &store),
                        )))
                    }
                    None => Some(Phase::ReviewProtection(chart, false, review)),
                    _ => None,
                }
            }
            Phase::SendingProtection(mut pending) => {
                match pending.poll_or(|| Err(Failure::Unknown)) {
                    Some(Ok(result)) => {
                        let amount = result
                            .realized
                            .and_then(|(currency, value)| currency.signed(value));
                        match (result.completion, amount.as_deref()) {
                            (Completion::Closed, Some(amount)) => self
                                .say_pnl(tr!("Position closed: {amount}", amount = amount), amount),
                            (Completion::PartialClose, Some(amount)) => self.say_pnl(
                                tr!("Position partially closed: {amount}", amount = amount),
                                amount,
                            ),
                            (completion, _) => self.say(
                                match completion {
                                    Completion::Protection => tr!("Position protection updated."),
                                    Completion::Closed => tr!("Position closed."),
                                    Completion::PartialClose => tr!("Position partially closed."),
                                },
                                false,
                            ),
                        }
                        self.trade.metatrader.awaiting_protection_refresh()
                    }
                    Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(*order)),
                    Some(Err(error)) => {
                        self.report_mt5_failure(error);
                        None
                    }
                    None => Some(Phase::SendingProtection(pending)),
                }
            }
            Phase::RefreshingProtection => Some(Phase::RefreshingProtection),
            Phase::Pending(pending) => self.show_mt5_pending(ctx, id.with("pending"), pending),
            Phase::Unconfirmed(order) => {
                let spec = ticket(
                    "MetaTrader 5",
                    tr!("Order status is unknown. Check MetaTrader 5 before sending again."),
                    tr!("I checked MetaTrader 5"),
                );
                match dialog::show(ctx, id.with("unconfirmed"), &spec, |ui| {
                    ui.label(format!(
                        "{} #{} · {}",
                        order.server, order.account, order.symbol
                    ));
                    if let Some(entry) = &order.pending_entry {
                        let ticket_id = entry
                            .ticket
                            .map_or_else(String::new, |id| format!(" · #{id}"));
                        ui.label(format!(
                            "{} · {}{ticket_id}",
                            if entry.cancel {
                                tr!("Cancel order")
                            } else {
                                tr!("Pending order")
                            },
                            entry.price
                        ));
                        for (label, level) in [
                            (tr!("Stop loss"), &entry.sl),
                            (tr!("Take profit"), &entry.tp),
                        ] {
                            if let Some(level) = level {
                                ui.label(format!("{label} · {level}"));
                            }
                        }
                        if let Some(level) = order
                            .protection
                            .as_ref()
                            .filter(|level| level.price.is_none())
                        {
                            ui.label(protection::remove_label(if level.stop_loss {
                                Protection::StopLoss
                            } else {
                                Protection::TakeProfit
                            }));
                        }
                    } else if let Some(level) = &order.protection {
                        ui.label(format!(
                            "#{} · {} · {}",
                            level.ticket,
                            protection::level_name(if level.stop_loss {
                                Protection::StopLoss
                            } else {
                                Protection::TakeProfit
                            }),
                            level.price.as_deref().unwrap_or("—")
                        ));
                    } else if let Some(ticket_id) = order.close_ticket {
                        ui.label(format!(
                            "#{} · {} · {}",
                            ticket_id,
                            tr!("Close position"),
                            order.lots
                        ));
                    } else {
                        ui.label(format!(
                            "{} · {} · {}",
                            side_tag(if order.buy { Side::Buy } else { Side::Sell }),
                            tr!("Volume in lots"),
                            order.lots
                        ));
                    }
                }) {
                    Some(dialog::Outcome::Accepted) => {
                        let store = self.store.clone();
                        Some(Phase::Acknowledging(work_queue::start(
                            Some(ctx.into()),
                            move || bridge().acknowledge_market_order(&store, &order),
                        )))
                    }
                    None => Some(Phase::Unconfirmed(order)),
                    _ => None,
                }
            }
            Phase::Acknowledging(mut pending) => match pending.poll_or(|| Err(Failure::Journal)) {
                Some(Ok(())) => None,
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => Some(Phase::Acknowledging(pending)),
            },
        };
    }

    fn poll_mt5_report_export(&mut self) {
        let Some(job) = self.trade.metatrader.2.as_mut() else {
            return;
        };
        let Some(result) = job.poll_or(|| Err(tr!("CSV export failed.").to_owned())) else {
            return;
        };
        self.trade.metatrader.2 = None;
        match result {
            Ok(true) => self.say(tr!("Saved"), false),
            Ok(false) => {}
            Err(message) => match self.trade.metatrader.0.take() {
                Some(Phase::AccountReport(account, generation)) => {
                    self.trade.metatrader.0 =
                        Some(Phase::ReportExportError(account, generation, message));
                }
                phase => {
                    self.trade.metatrader.0 = phase;
                    self.say(message, true);
                }
            },
        }
    }

    pub(super) fn report_mt5_failure(&mut self, error: Failure) {
        self.say(mt5_failure_words(&error), true);
    }

    fn report_mt5_receipt(&mut self, receipt: Receipt) {
        let details = format!(
            "{} · {} · #{} / #{} · {}",
            receipt.code, receipt.comment, receipt.order, receipt.deal, receipt.volume
        );
        let (status, error) = match receipt.code {
            10008 => (tr!("Order placed"), false),
            10009 => (tr!("Order filled"), false),
            10010 => (tr!("Order partially filled"), false),
            _ => (tr!("Order rejected"), true),
        };
        self.say(format!("MetaTrader 5 · {status} · {details}"), error);
    }
}

fn mt5_failure_words(error: &Failure) -> String {
    match error {
            Failure::Unavailable => tr!("The broker is not connected.").to_owned(),
            Failure::Busy => tr!("MetaTrader 5 is busy. Try again.").to_owned(),
            Failure::Permission => {
                tr!("Allow external trading in MetaTrader 5 and sign in with trading permission.")
                    .to_owned()
            }
            Failure::Expired => tr!("Review expired. Open a new order.").to_owned(),
            Failure::PositionChanged => tr!("The position or account changed. Start the edit again.").to_owned(),
            Failure::CloseWorking => tr!("A close order is already working for this position.").to_owned(),
            Failure::InvalidProtection => tr!("This price is outside the broker’s stop or freeze limits.").to_owned(),
            Failure::InvalidPending => tr!("Check the pending order price, stop levels and broker rules.").to_owned(),
            Failure::Volume => tr!("Volume must match the symbol’s lot size rules.").to_owned(),
            Failure::Terminal(error) => tr!("MetaTrader 5 did not answer: {error}", error = error),
            Failure::Rejected(reason) => {
                format!("MetaTrader 5 · {} · {reason}", tr!("Order rejected"))
            }
            Failure::Unknown | Failure::Pending(_) => {
                tr!("Order status is unknown. Check MetaTrader 5 before sending again.").to_owned()
            }
            Failure::Journal => tr!("Could not update the MetaTrader 5 order record. Check MetaTrader 5 before sending again.").to_owned(),
        }
}

fn close_all_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    snapshot: &positions::Snapshot,
) -> Option<dialog::Outcome> {
    let book = &snapshot.book;
    let mode = if book.account.mode == 0 {
        tr!("Demo")
    } else {
        tr!("Live trading")
    };
    let account = format!("{mode} · {} #{}", book.account.server, book.account.login);
    let mut spec = ticket(
        tr!("Close all positions?"),
        tr!("Each position is closed at market."),
        tr!("Close All"),
    );
    spec.destructive = true;
    dialog::show(ctx, id, &spec, |ui| {
        review_details(ui, |ui| {
            review_row(ui, tr!("Account"), account);
            review_row(ui, tr!("Open positions"), book.positions.len().to_string());
        });
    })
}

pub(super) fn protection_scope(
    workspace: u64,
    chart: u64,
    snapshot: &positions::Snapshot,
) -> egui::Id {
    egui::Id::unique((
        "metatrader-protection",
        workspace,
        chart,
        snapshot.generation,
        &snapshot.book.account,
    ))
}

fn position_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    review: &positions::Review,
) -> Option<dialog::Outcome> {
    let change = review.change();
    let position = &change.position;
    let mode = if change.account.mode == 0 {
        tr!("Demo")
    } else {
        tr!("Live trading")
    };
    let account = format!(
        "{mode} · {} #{}",
        change.account.server, change.account.login
    );
    let (title, accept, detail) = match change.action {
        PositionAction::Close => (
            tr!("Close position"),
            tr!("Close position"),
            review
                .reference()
                .map(|price| (tr!("Reference price"), price.to_string())),
        ),
        PositionAction::Protection { kind, price } => {
            let label = if price.is_some() {
                protection::level_name(kind)
            } else {
                protection::remove_label(kind)
            };
            let prices = PriceSpec::for_symbol(&position.symbol);
            let format = |price: Option<Decimal>| {
                price.map_or_else(|| "—".to_owned(), |price| prices.format(price))
            };
            let old = format(position.level(kind));
            let new = format(price);
            (
                label,
                tr!("Apply"),
                Some((protection::level_name(kind), format!("{old} → {new}"))),
            )
        }
    };
    let spec = ticket(title, &account, accept);
    dialog::show(ctx, id, &spec, |ui| {
        if change.action == PositionAction::Close {
            ui.label(tr!("Market order · MetaTrader 5"));
        }
        review_details(ui, |ui| {
            review_row(
                ui,
                tr!("Position"),
                format!(
                    "{} · {} · #{}",
                    side_tag(position.side),
                    position.symbol,
                    position.ticket
                ),
            );
            review_row(ui, tr!("Volume in lots"), position.lots.to_string());
            if let Some((label, value)) = detail {
                review_row(ui, label, value);
            }
        });
    })
}

fn review_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    account: &str,
    order: &Order,
    price: f64,
) -> Option<dialog::Outcome> {
    let title = format!("{} · {}", side_tag(order.side), order.symbol);
    let spec = ticket(&title, account, tr!("Place Order"));
    dialog::show(ctx, id, &spec, |ui| {
        ui.label(tr!("Market order · MetaTrader 5"));
        review_details(ui, |ui| {
            review_row(ui, tr!("Volume in lots"), order.lots.to_string());
            review_row(ui, tr!("Reference price"), price.to_string());
        });
        ui.add_space(6.0);
        ui.label(tr!(
            "A Buy or Sell can reduce or reverse an existing position on a netting account."
        ));
    })
}

/// Aligns review labels across rows without guessing a width for translated text.
pub(super) fn review_details(ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(8.0);
    egui::Grid::new("mt5-review-details")
        .num_columns(2)
        .spacing(egui::vec2(16.0, 6.0))
        .show(ui, rows);
}

pub(super) fn review_row(ui: &mut egui::Ui, label: &str, value: impl Into<String>) {
    ui.label(kit::text(
        label,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_secondary(),
    ));
    ui.label(kit::text(
        value,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_primary(),
    ));
    ui.end_row();
}

pub(super) fn ticket<'a>(title: &'a str, message: &'a str, accept: &'a str) -> dialog::Dialog<'a> {
    let mut spec = dialog::Dialog::new(Icon::BarChart, LIVE, title, message, accept);
    spec.cautious = true;
    spec
}

pub(super) fn wait(ctx: &egui::Context, id: egui::Id, message: &str) -> bool {
    let mut spec = ticket("MetaTrader 5", message, tr!("Review"));
    spec.accept_enabled = false;
    dialog::show(ctx, id.with("wait"), &spec, |_| {}).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;

    #[test]
    fn metatrader_review_ignores_enter_until_a_button_gets_focus() {
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let order = Order {
            symbol: "EURUSD.a".into(),
            side: Side::Sell,
            lots: Decimal::new(1, 2),
        };
        let mut show = |ui: &mut egui::Ui| {
            assert_ne!(
                review_dialog(
                    ui.ctx(),
                    egui::Id::unique("mt5-test"),
                    "Demo · Broker #1234",
                    &order,
                    1.18
                ),
                Some(dialog::Outcome::Accepted)
            );
        };
        screen.run(Vec::new(), &mut show);
        let output = screen.run(
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut show,
        );
        screen.save("metatrader-review", output);
    }
}
