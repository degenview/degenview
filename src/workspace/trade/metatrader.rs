//! Native MetaTrader tickets opened only by the chart's live Buy/Sell controls.

use crate::i18n::tr;
use crate::model::broker::chart::Unavailable;
use crate::service::metatrader::{
    bridge,
    trading::{Failure, Order, Preview, Receipt},
};
use crate::service::work_queue::{self, Pending};
use crate::store::metatrader::PendingOrder;
use crate::ui::{
    broker::{badge::LIVE, chart_trading::side_tag},
    icons::Icon,
    kit::dialog,
};
use crate::workspace::{ChartWorkspace, chart::Chart};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::DataSource;
use eframe::egui;

#[derive(Default)]
pub(super) struct Ticket(Option<Phase>);

enum Phase {
    Edit {
        chart: u64,
        symbol: String,
        side: Side,
        lots: String,
    },
    Checking(u64, Pending<Result<Preview, Failure>>),
    Review(u64, Preview),
    Sending(Pending<Result<Receipt, Failure>>),
    Unconfirmed(PendingOrder),
    Acknowledging(Pending<Result<(), Failure>>),
}

fn eligible(chart: &Chart) -> bool {
    chart.source == DataSource::MetaTrader
        && chart.is_market()
        && !ChartWorkspace::prices_are_constructed(chart)
}

impl ChartWorkspace {
    pub(in crate::workspace) fn configure_metatrader_cards(&mut self) {
        let bridge = bridge();
        if !bridge.chart_trading_enabled() {
            return;
        }
        let replay = self.replay_blocks_trading();
        let status = bridge.status();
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
            } else {
                Ok(())
            });
        }
    }

    pub(in crate::workspace) fn open_metatrader_ticket(&mut self, index: usize, side: Side) {
        let chart = &self.charts[index];
        if self.trade.metatrader.0.is_none()
            && eligible(chart)
            && !self.replay_blocks_trading()
            && bridge().chart_trading_enabled()
        {
            self.trade.metatrader.0 = Some(Phase::Edit {
                chart: chart.id,
                symbol: chart.symbol.clone(),
                side,
                lots: String::new(),
            });
        }
    }

    fn metatrader_ticket_matches(&self, id: u64, symbol: &str) -> bool {
        !self.replay_blocks_trading()
            && bridge().chart_trading_enabled()
            && self
                .charts
                .iter()
                .any(|chart| chart.id == id && eligible(chart) && chart.symbol == symbol)
    }

    pub(in crate::workspace) fn show_metatrader_ticket(&mut self, ctx: &egui::Context) {
        let Some(phase) = self.trade.metatrader.0.take() else {
            return;
        };
        let id = egui::Id::unique(("mt5-market-order", self.id));
        self.trade.metatrader.0 = match phase {
            Phase::Edit {
                chart,
                symbol,
                side,
                mut lots,
            } => {
                if !self.metatrader_ticket_matches(chart, &symbol) {
                    return;
                }
                let title = format!("{} · {symbol}", side_tag(side));
                let mut spec = ticket(&title, tr!("Market order · MetaTrader 5"), tr!("Review"));
                let initial = parse_lots(&lots);
                spec.accept_enabled = initial.is_some();
                match dialog::show(ctx, id.with("edit"), &spec, |ui| {
                    ui.label(tr!("Volume in lots"));
                    ui.text_edit_singleline(&mut lots);
                }) {
                    Some(dialog::Outcome::Accepted) => parse_lots(&lots).map(|lots| {
                        let order = Order { symbol, side, lots };
                        let store = self.store.clone();
                        Phase::Checking(
                            chart,
                            work_queue::start(Some(ctx.into()), move || {
                                bridge().preview_market_order(order, &store)
                            }),
                        )
                    }),
                    None => Some(Phase::Edit {
                        chart,
                        symbol,
                        side,
                        lots,
                    }),
                    _ => None,
                }
            }
            Phase::Checking(chart, mut pending) => match pending
                .poll_or(|| Err(Failure::Unavailable))
            {
                Some(Ok(review)) => Some(Phase::Review(chart, review)),
                Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(order)),
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => wait(ctx, id, tr!("Checking…")).then_some(Phase::Checking(chart, pending)),
            },
            Phase::Review(chart, review) => {
                if !review.fresh() || !self.metatrader_ticket_matches(chart, &review.order().symbol)
                {
                    self.report_mt5_failure(Failure::Expired);
                    return;
                }
                let (server, login, demo) = review.account();
                let mode = if demo {
                    tr!("Demo")
                } else {
                    tr!("Live trading")
                };
                let account = format!("{mode} · {server} #{login}");
                match review_dialog(
                    ctx,
                    id.with("review"),
                    &account,
                    review.order(),
                    review.price(),
                ) {
                    Some(dialog::Outcome::Accepted) => {
                        let store = self.store.clone();
                        self.say(tr!("Sending…"), false);
                        Some(Phase::Sending(work_queue::start(
                            Some(ctx.into()),
                            move || bridge().submit_reviewed_market_order(review, &store),
                        )))
                    }
                    None => Some(Phase::Review(chart, review)),
                    _ => None,
                }
            }
            Phase::Sending(mut pending) => match pending.poll_or(|| Err(Failure::Unknown)) {
                Some(Ok(receipt)) => {
                    self.report_mt5_receipt(receipt);
                    None
                }
                Some(Err(Failure::Pending(order))) => Some(Phase::Unconfirmed(order)),
                Some(Err(error)) => {
                    self.report_mt5_failure(error);
                    None
                }
                None => Some(Phase::Sending(pending)),
            },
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
                    ui.label(format!(
                        "{} · {} · {}",
                        side_tag(if order.buy { Side::Buy } else { Side::Sell }),
                        tr!("Volume in lots"),
                        order.lots
                    ));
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

    fn report_mt5_failure(&mut self, error: Failure) {
        let words = match error {
            Failure::Unavailable => tr!("The broker is not connected.").to_owned(),
            Failure::Busy => tr!("MetaTrader 5 is busy. Try again.").to_owned(),
            Failure::Permission => {
                tr!("Allow external trading in MetaTrader 5 and sign in with trading permission.")
                    .to_owned()
            }
            Failure::Expired => tr!("Review expired. Open a new order.").to_owned(),
            Failure::Volume => tr!("Volume must match the symbol’s lot size rules.").to_owned(),
            Failure::Terminal(error) => tr!("MetaTrader 5 did not answer: {error}", error = error),
            Failure::Rejected(reason) => {
                format!("MetaTrader 5 · {} · {reason}", tr!("Order rejected"))
            }
            Failure::Unknown | Failure::Pending(_) => {
                tr!("Order status is unknown. Check MetaTrader 5 before sending again.").to_owned()
            }
            Failure::Journal => tr!("Could not update the MetaTrader 5 order record. Check MetaTrader 5 before sending again.").to_owned(),
        };
        self.say(words, true);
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
        ui.label(format!("{} · {}", tr!("Volume in lots"), order.lots));
        ui.label(format!("{} · {price}", tr!("Reference price")));
        ui.label(tr!(
            "A Buy or Sell can reduce or reverse an existing position on a netting account."
        ));
    })
}

fn parse_lots(lots: &str) -> Option<Decimal> {
    Decimal::from_str_exact(lots.trim())
        .ok()
        .filter(|lots| *lots > Decimal::ZERO)
}

fn ticket<'a>(title: &'a str, message: &'a str, accept: &'a str) -> dialog::Dialog<'a> {
    let mut spec = dialog::Dialog::new(Icon::BarChart, LIVE, title, message, accept);
    spec.cautious = true;
    spec
}

fn wait(ctx: &egui::Context, id: egui::Id, message: &str) -> bool {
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
