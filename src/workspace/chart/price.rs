//! The price each market's chart shows as the present one. A watchlist row of a charted market
//! shows it too: its own quote is another request, sampled at another moment, and on a fast
//! market the two read dollars apart.

use super::super::*;
use crate::model::watchlist::quote::{Freshness, evaluate_freshness, maximum_age_secs};
use std::collections::HashMap;

/// A chart's newest close and when the provider gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) struct ChartPrice {
    pub price: f64,
    pub provided_ms: i64,
}

impl Chart {
    /// The newest close of the chart's own market, however old. `None` while the candles drawn
    /// are another's.
    pub(in crate::workspace) fn market_close(&self) -> Option<f64> {
        let newest = self.candles.last().filter(|_| !self.borrowed_candles)?;
        Some(newest.close)
    }

    /// Whether the provider gave the candles too long ago to price anything, however recently
    /// they were handed over again from what is held.
    pub(in crate::workspace) fn candles_aged_out(&self, now_ms: i64) -> bool {
        self.provided_ms.is_some_and(|provided_ms| {
            evaluate_freshness((&self.symbol, self.source), provided_ms, now_ms) == Freshness::Stale
        })
    }

    /// The market's price now as this chart has it: `None` while its bars may be late, its newest
    /// bar is over, the provider stopped giving them or the market is shut.
    fn present_price(&self, now_ms: i64) -> Option<ChartPrice> {
        if !self.is_market()
            || !self.source.bars_are_real_time(
                &self.symbol,
                self.data_timeframe?,
                self.shown_session,
            )
        {
            return None;
        }
        let price = self.market_close()?;
        let newest = self.candles.last()?;
        let provided_ms = self.provided_ms?;
        // A market published late has bars that are over by the clock while they still fill, and
        // a prediction line writes the newest ask onto a point stamped when it was sampled.
        let reached_ms = self
            .source
            .market_time_ms(&self.symbol, self.shown_session, now_ms);
        let over = !self.source.is_prediction_market()
            && reached_ms - newest.close_time > maximum_age_secs(self.source) * 1_000;
        let present = !over
            && evaluate_freshness((&self.symbol, self.source), provided_ms, now_ms)
                == Freshness::Live;
        present.then_some(ChartPrice { price, provided_ms })
    }
}

impl ChartWorkspace {
    /// The present price of every charted market, by instrument key. Of several charts of one
    /// market, the one answered last.
    pub(in crate::workspace) fn chart_prices(&self, now_ms: i64) -> HashMap<String, ChartPrice> {
        let mut prices: HashMap<String, ChartPrice> = HashMap::new();
        for chart in &self.charts {
            let Some(price) = chart.present_price(now_ms) else {
                continue;
            };
            let held = prices
                .entry(InstrumentId::new(chart.source, chart.symbol.as_str()).key())
                .or_insert(price);
            if price.provided_ms > held.provided_ms {
                *held = price;
            }
        }
        prices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::{candle, empty_workspace};

    // Monday 2026-12-07 14:41 UTC, 09:41 in New York.
    const NOW: i64 = 1_796_654_460_000;

    fn chart(id: u64, price: f64, provided_ms: i64) -> Chart {
        let mut chart = Chart::blank(id, "TSLA", DataSource::Yahoo);
        let mut newest = candle(NOW - 60_000, price);
        newest.close_time = NOW + 4 * 60_000 - 1;
        chart.candles = vec![newest];
        chart.last_data_ms = Some(provided_ms);
        chart.provided_ms = Some(provided_ms);
        chart.data_timeframe = Some(Timeframe::MINUTE_5);
        chart
    }

    #[test]
    fn a_market_is_priced_by_the_chart_answered_last() {
        let mut workspace = empty_workspace(1);
        workspace.charts = vec![chart(1, 361.0, NOW - 4_000), chart(2, 359.6, NOW - 1_000)];
        let key = InstrumentId::new(DataSource::Yahoo, "TSLA").key();
        assert_eq!(workspace.chart_prices(NOW)[&key].price, 359.6);
    }

    #[test]
    fn a_chart_that_is_not_of_the_present_prices_nothing() {
        let live = chart(1, 359.6, NOW - 1_000);
        assert!(live.present_price(NOW).is_some());

        let quiet = chart(1, 359.6, NOW - 60_000);
        assert_eq!(quiet.present_price(NOW), None, "stopped arriving");

        let mut over = chart(1, 359.6, NOW - 1_000);
        over.candles[0].close_time = NOW - 3_600_000;
        assert_eq!(over.present_price(NOW), None, "the last session's bar");

        // 16:30 in New York.
        let evening = NOW + 7 * 3_600_000 - 11 * 60_000;
        let mut shut = chart(1, 359.6, evening - 1_000);
        shut.candles[0].close_time = evening;
        assert_eq!(shut.present_price(evening), None, "the market is shut");

        let mut other = chart(1, 359.6, NOW - 1_000);
        other.borrowed_candles = true;
        assert_eq!(other.present_price(NOW), None, "another choice's candles");
        assert_eq!(other.market_close(), None);

        let mut late = chart(1, 359.6, NOW - 1_000);
        late.source = DataSource::Alpaca;
        late.data_timeframe = Some(Timeframe::DAY_1);
        assert_eq!(late.present_price(NOW), None, "bars published late");
    }

    #[test]
    fn a_held_answer_is_as_old_as_when_the_provider_gave_it() {
        let mut held = chart(1, 359.6, NOW - 1_000);
        held.provided_ms = Some(NOW - 60_000);
        assert_eq!(held.present_price(NOW), None);
        assert!(held.candles_aged_out(NOW));
    }

    #[test]
    fn a_prediction_ask_is_present_however_old_its_point_is() {
        let mut line = chart(1, 0.79, NOW - 1_000);
        line.source = DataSource::Polymarket;
        line.data_timeframe = Some(Timeframe::HOUR_1);
        line.candles[0].close_time = NOW - 20 * 60_000;
        assert!(line.present_price(NOW).is_some());
    }

    #[test]
    fn a_late_markets_filling_bar_is_its_present_one() {
        // Yahoo's gold is 10 minutes late: its minute bar closed 9 minutes ago by the clock.
        let mut gold = chart(1, 2_650.0, NOW - 1_000);
        gold.symbol = "GC=F".into();
        gold.data_timeframe = Some(Timeframe::MINUTE_1);
        gold.candles[0].close_time = NOW - 9 * 60_000;
        assert!(gold.present_price(NOW).is_some());
        gold.data_timeframe = Some(Timeframe::DAY_1);
        assert_eq!(gold.present_price(NOW), None, "may be the expiring month's");
    }
}
