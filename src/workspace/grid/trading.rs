//! What a card asked of the venues: an order marker or line acted on, or a SELL / BUY pill.

use crate::host::paper::PaperHost;
use crate::model::chart::context::LiveOrderRequest;
use crate::model::paper::PaperOrderSide;
use crate::trading::model::OrderClass;
use crate::ui::ChartCardAction;
use crate::ui::broker::chart_trading::BrokerOverlayAction;
use crate::ui::paper::chart_trading::PaperOverlayAction;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use degenview_brokers::Side;
use degenview_brokers::model::ticket::TicketKind;

#[derive(Default)]
pub(super) struct TradeRequests {
    paper: Vec<PaperOverlayAction>,
    live: Vec<BrokerOverlayAction>,
    /// The side of the paper pill pressed.
    quick: Option<PaperOrderSide>,
    /// The chart and side of the live pill pressed.
    ticket: Option<(u64, Side)>,
}

impl TradeRequests {
    pub(super) fn collect(&mut self, chart: &mut Chart, action: &ChartCardAction) {
        self.paper.append(&mut chart.chart.paper.actions);
        self.live.append(&mut chart.chart.live.actions);
        self.quick = action.quick_trade.or(self.quick);
        if let Some(side) = action.live_trade {
            self.ticket = Some((chart.id, side));
        }
    }
}

impl ChartWorkspace {
    pub(super) fn apply_trade_requests(
        &mut self,
        paper_host: &mut PaperHost,
        requests: TradeRequests,
    ) {
        self.apply_broker_overlay_actions(requests.live);
        if let Some((chart_id, side)) = requests.ticket
            && let Some(index) = self.chart_index(chart_id)
        {
            self.open_live_ticket(
                index,
                LiveOrderRequest {
                    side,
                    kind: TicketKind::Market,
                    price: None,
                },
            );
        }
        let failures = Self::apply_paper_overlay_actions(paper_host, requests.paper);
        self.trade.report_paper_messages(&failures);
        if let Some(side) = requests.quick {
            let side = match side {
                PaperOrderSide::Buy => Side::Buy,
                PaperOrderSide::Sell => Side::Sell,
            };
            self.start_order(side, Some(OrderClass::Market), None);
        }
    }
}
