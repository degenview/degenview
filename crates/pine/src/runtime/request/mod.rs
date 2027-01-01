//! `request.security` and `request.security_lower_tf`, ported from
//! `PineRuntimeSession+Security.swift` + `+ForeignSecurity.swift`. These are the one Pine builtin
//! family that is not a pure `RuntimeState` handler: the `expression` argument is kept unevaluated
//! and runs against a higher (or foreign, or finer) series by swapping `working` for the call site's
//! own `SecuritySite.state` and calling `Session::eval`. The `SecurityDataProvider` supplies the
//! other symbol's / finer-timeframe candles; the chart's own higher timeframe is folded from the
//! chart's bars.

mod arguments;
mod chart_bar;
mod errors;
mod evaluate;
mod fold;
mod folded;
mod foreign;
mod history;
mod intrabars;
mod plan;
mod series;
mod sites;
mod source;
mod state;
mod window;

use crate::runtime::security_slice;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::Argument;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

pub(crate) use self::history::LoadedHistory;
pub(crate) use self::series::RunningSeries;
pub(crate) use self::source::AskedOn;
pub(crate) use self::state::Requests;

/// How many `request.*` expressions may contain one another.
const SECURITY_NESTING_LIMIT: usize = 3;

impl Session {
    /// `request.security(symbol, timeframe, expression, ...)`.
    pub(crate) fn security_call(
        &mut self,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.check_nesting("request.security", range)?;
        let Some(request) = self.security_request(arguments, site, context, range)? else {
            // An invalid symbol/timeframe the script asked to ignore: na, shaped like the expression.
            return Ok(RuntimeValue::Na);
        };
        if let Some(candles) = request.foreign.clone() {
            // A finer series is read through the chart bar's intrabars, whichever symbol it is of:
            // the last one stands for the bar, the first with `lookahead_on` (TradingView probe S5:
            // ETHUSDT `"5"` on a live BTCUSDT 1h bar reads its 13:15 candle, and 13:00 with
            // `lookahead_on`, as the chart's own symbol does).
            if request.interval < self.series.bar_seconds {
                return self.serve_finer_series(&request, &candles, site, context);
            }
            return self.serve_foreign(&request, &candles, site, context);
        }
        if request.interval < self.series.bar_seconds {
            return self.serve_finer_security(&request, site, range, context);
        }
        self.serve_security(&request, site, context)
    }

    /// A request inside another request's expression (`dynamic_requests`) runs against the outer
    /// series; the depth is bounded so a function that requests itself cannot run away.
    fn check_nesting(&self, name: &str, range: SourceRange) -> Result<(), Diagnostic> {
        if self.series.depth() >= SECURITY_NESTING_LIMIT {
            return Err(Diagnostic::error(
                "PINE4023",
                DiagnosticCategory::Runtime,
                format!("{name} is nested more than {SECURITY_NESTING_LIMIT} requests deep."),
                range,
            ));
        }
        Ok(())
    }

    /// The chart's own run of a request's expression that changes a collection or object, after the
    /// request has its value. TradingView does this at every call that runs, whatever the symbol
    /// and timeframe (an invalid symbol too): the chart's objects change with the chart's values,
    /// the result is dropped, `log.*()` writes nothing and `runtime.error()` still stops the
    /// script. An expression that changes nothing does not run here.
    pub(crate) fn run_on_chart(
        &mut self,
        arguments: &[Argument],
        context: &mut RuntimeContext,
    ) -> Result<(), Diagnostic> {
        // Keys are source positions, so each program has its own.
        let Some(expression) = security_slice::request_expression(arguments).filter(|expression| {
            self.requests
                .plan
                .changing
                .get(&context.scope)
                .is_some_and(|changing| changing.contains(&security_slice::key(expression)))
        }) else {
            return Ok(());
        };
        self.logs.mute();
        let evaluated = self.eval(expression, context);
        self.logs.unmute();
        evaluated.map(drop)
    }
}

#[cfg(test)]
mod tests;
