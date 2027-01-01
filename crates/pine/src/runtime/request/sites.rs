//! What a call site remembers of each series it asks for, and the bars it was not reached on.

use crate::runtime::fast_hash::FastMap;
use crate::runtime::session::Session;
use crate::runtime::state::{SecuritySite, SiteId};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;

use super::arguments::SecurityRequest;

impl Session {
    /// The state `site` keeps for what `request` asks for.
    pub(super) fn site_id(
        &mut self,
        site: usize,
        request: &SecurityRequest,
        context: &RuntimeContext,
    ) -> SiteId {
        SiteId {
            site: self.site_key(site, context),
            context: self
                .requests
                .asked
                .series_index(&request.symbol, request.interval),
        }
    }

    /// Runs `evaluate` on what the call site `site` remembers of `request`'s series, taken out of the chart's state
    /// meanwhile and put back however it ends: a rewind keeps only the sites it finds. A second
    /// call on one chart bar gets the first one's answer.
    pub(super) fn through_site(
        &mut self,
        site: usize,
        request: &SecurityRequest,
        context: &mut RuntimeContext,
        evaluate: impl FnOnce(
            &mut Self,
            &mut SecuritySite,
            &mut RuntimeContext,
        ) -> Result<RuntimeValue, Diagnostic>,
    ) -> Result<RuntimeValue, Diagnostic> {
        let key = self.site_id(site, request, context);
        let mut state = self.working.securities.remove(&key).unwrap_or_default();
        self.requests.path.push(key);
        let value = if state.processed_bar == Some(context.bar.open_time) {
            Ok(state.bar_result.hand_out(&mut self.working))
        } else {
            evaluate(self, &mut state, context)
        };
        self.requests.path.pop();
        self.working.securities.insert(key, state);
        value
    }

    /// Where among the series' logged bars those before `before` lie that `state`'s call was not reached on.
    pub(super) fn skipped_bars(&self, state: &SecuritySite, before: i64) -> std::ops::Range<usize> {
        let start = state.processed_bar.map_or(0, |seen| {
            self.series
                .bars
                .partition_point(|logged| logged.bar.open_time <= seen)
        });
        let end = self
            .series
            .bars
            .partition_point(|logged| logged.bar.open_time < before);
        start..end
    }

    /// The chart variables (those the expression reads through `Requested::globals`) as they stood on
    /// the confirmed bar `back` bars before the latest one, from their histories. A variable that did
    /// not exist yet is `na`. The values are the ones the bar ended with, so a variable assigned
    /// after the request in the script reads one bar fresher than a call that ran there would see.
    pub(super) fn variables_as_of(&self, back: usize) -> FastMap<String, RuntimeValue> {
        self.working
            .variables
            .keys()
            .map(|name| {
                let value = self
                    .working
                    .histories
                    .get(name)
                    .and_then(|history| {
                        history
                            .len()
                            .checked_sub(back + 1)
                            .and_then(|at| history.get(at))
                    })
                    .cloned()
                    .unwrap_or(RuntimeValue::Na);
                (name.clone(), value)
            })
            .collect()
    }

    /// Whether the chart bar carries the higher-timeframe value under `gaps_on` (every other bar is
    /// `na`): the one that closes the candle, which on the live bar is the developing candle's value;
    /// with `lookahead_on` the one that opens it (TradingView probe S6b, BTCUSDT 1h and a 120 request:
    /// `-60 / na / -60` and `na / 0 / na` over the last three bars, own symbol and another alike).
    /// `fresh` is a candle completed on the bar, including one the chart skipped the last bar of.
    pub(super) fn owns_value(
        &self,
        request: &SecurityRequest,
        fresh: bool,
        opens: bool,
        closes_bucket: bool,
    ) -> bool {
        if request.lookahead_on {
            opens
        } else {
            fresh || closes_bucket
        }
    }
}
