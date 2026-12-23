//! Whether the markets of the workspace's charts are trading, from the watchlist quote book, for
//! the sources whose countdown waits for their provider to say so.

use super::super::*;
use crate::model::watchlist::quote::Freshness;

/// The quote-demand owner of workspace `workspace_id`'s market states: clear of the sidebar's (the
/// tab id), the extended-hours prices (`1 << 58`), the paper pricing (`1 << 60`), the symbol picker
/// (`1 << 61`) and the alert sheet (`1 << 62`).
pub(in crate::workspace) fn market_state_owner(workspace_id: u64) -> u64 {
    (1 << 57) + workspace_id
}

impl ChartWorkspace {
    /// Tells every chart that counts down whether its market is trading, and asks for those
    /// markets. A quote reads `Live` only while the provider says so and keeps answering. Renewed
    /// every frame, so the demand lapses with a background tab.
    pub(in crate::workspace) fn sync_market_states(&mut self) {
        let mut demand = Vec::new();
        for chart in &mut self.charts {
            chart.said_open = false;
            if !chart.is_market()
                || !chart.source.counts_down_only_while_said_open()
                || !chart.chart.appearance().canvas.bar_countdown
            {
                continue;
            }
            let market = InstrumentId::new(chart.source, chart.symbol.as_str());
            chart.said_open = self
                .quote_book
                .get(&market)
                .is_some_and(|quote| quote.freshness == Freshness::Live);
            demand.push(market);
        }
        self.quote_coordinator
            .set_sidebar_demand(market_state_owner(self.id), demand, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::watchlist::quote::WatchlistQuote;
    use crate::workspace::test_support::empty_workspace;
    use std::collections::HashMap;

    #[test]
    fn a_chart_is_said_open_only_while_its_quote_reads_live() {
        let mut workspace = empty_workspace(1);
        workspace
            .charts
            .push(Chart::blank(1, "EURUSD", DataSource::Biquote));
        let key = InstrumentId::new(DataSource::Biquote, "EURUSD").key();
        let mut said = |freshness| {
            let quote = WatchlistQuote {
                freshness,
                ..WatchlistQuote::default()
            };
            workspace
                .quote_book
                .apply(HashMap::from([(key.clone(), quote)]));
            workspace.sync_market_states();
            workspace.charts[0].said_open
        };
        assert!(said(Freshness::Live));
        assert!(!said(Freshness::MarketClosed));
        assert!(!said(Freshness::Stale), "the polls stopped answering");
    }
}
