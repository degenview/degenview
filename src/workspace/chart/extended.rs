//! The extended-hours price of the workspace's stock charts, from the watchlist quote book.

use super::super::*;
use degenview_market_core::market::quote::ExtendedQuote;
use degenview_market_core::market::session;

/// The quote-demand owner of workspace `workspace_id`'s stock charts: clear of the sidebar's (the
/// tab id) and of the market states (`1 << 57`), the paper pricing (`1 << 60`), the symbol picker
/// (`1 << 61`) and the alert sheet (`1 << 62`).
pub(in crate::workspace) fn extended_quote_owner(workspace_id: u64) -> u64 {
    (1 << 58) + workspace_id
}

impl ChartWorkspace {
    /// Gives every stock chart the extended-hours price of its market while there is one, and asks
    /// for those markets. Renewed every frame, so the demand lapses with a background tab.
    pub(in crate::workspace) fn sync_extended_quotes(&mut self) {
        let mut demand = Vec::new();
        let now_ms = crate::clock::now_ms();
        // Inside the regular session there is no such price, and nothing is asked for one.
        let shut = !session::is_trading(now_ms);
        for chart in &mut self.charts {
            let mut extended: Option<ExtendedQuote> = None;
            // A chart whose candles are of those hours shows the price in them, as TradingView
            // does.
            if shut
                && chart.is_market()
                && chart.shown_session.is_regular()
                && chart.source.has_extended_hours(&chart.symbol)
            {
                let market = InstrumentId::new(chart.source, chart.symbol.as_str());
                extended = self
                    .quote_book
                    .get(&market)
                    .filter(|quote| quote.freshness.is_current())
                    .and_then(|quote| quote.extended)
                    .filter(|extended| extended.holds_at(now_ms));
                demand.push(market);
            }
            chart.chart.set_extended_quote(extended);
        }
        self.quote_coordinator
            .set_sidebar_demand(extended_quote_owner(self.id), demand, true);
    }
}
