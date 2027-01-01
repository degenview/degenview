//! What a call site remembers of each series it asks for, and the bars it was not reached on.

use crate::runtime::fast_hash::FastMap;
use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{SecuritySite, SiteId};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;

use super::arguments::SecurityRequest;

/// What a request answers a chart bar with.
pub(super) struct Answer {
    /// What the script gets: its own copy of a collection or object.
    pub(super) handed: RuntimeValue,
    /// What the site keeps of it for a second call on the bar.
    pub(super) kept: SiteValue,
}

impl Session {
    /// The state `site` keeps for what `request` asks for.
    fn site_id(
        &mut self,
        site: usize,
        request: &SecurityRequest<'_>,
        context: &RuntimeContext,
    ) -> SiteId {
        SiteId {
            site: self.site_key(site, context),
            context: self
                .requests
                .asked
                .series_index(&request.series.symbol, request.series.interval),
        }
    }

    /// Answers the request with what `evaluate` makes of the state the call site `site` keeps for it,
    /// which is out of the chart's state meanwhile and goes back however it ends: a rewind keeps only
    /// the sites it finds. A second call on one chart bar gets the first one's answer.
    pub(super) fn through_site(
        &mut self,
        site: usize,
        request: &SecurityRequest<'_>,
        context: &RuntimeContext,
        evaluate: impl FnOnce(&mut Self, &mut SecuritySite) -> Result<Answer, Diagnostic>,
    ) -> Result<RuntimeValue, Diagnostic> {
        let key = self.site_id(site, request, context);
        let mut state = self.working.securities.remove(&key).unwrap_or_default();
        self.requests.path.push(key);
        let value = if state.processed_bar == Some(context.bar.open_time) {
            Ok(state.bar_result.hand_out(&mut self.working))
        } else {
            evaluate(self, &mut state).map(|answer| {
                state.processed_bar = Some(context.bar.open_time);
                state.bar_result = answer.kept;
                answer.handed
            })
        };
        self.requests.path.pop();
        self.working.securities.insert(key, state);
        value
    }

    /// `value`, of a site's state, as the chart bar's answer.
    pub(super) fn answer(&mut self, value: SiteValue) -> Answer {
        Answer {
            handed: value.hand_out(&mut self.working),
            kept: value,
        }
    }

    /// The confirmed bars of the running series before `before` that `state`'s call was not reached on,
    /// by index.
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
}
