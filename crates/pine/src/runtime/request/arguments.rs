//! Reading a call's arguments into the request they make.

use std::collections::HashMap;
use std::sync::Arc;

use crate::logs::LogLevel;
use crate::runtime::session::Session;
use crate::runtime::support::{MAX_SERIES_CANDLES, SecurityKey, SeriesDepth};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::{Argument, Expression};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::time;
use degenview_bars::session_choice;
use degenview_bars::synthetic::ticker;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

use super::source::{AskedOn, is_chart_series};
use super::state::RequestOptions;

/// One `request.security` call's resolved arguments. `foreign` holds another symbol's series; it is
/// None for the chart's own symbol.
pub(super) struct SecurityRequest {
    /// The symbol asked for, as the script wrote it (empty for the chart's own).
    pub(super) symbol: String,
    pub(super) interval: f64,
    pub(super) expression: Expression,
    /// The scope of the code that made the request: its expression runs there.
    pub(super) scope: Option<String>,
    pub(super) lookahead_on: bool,
    pub(super) gaps_on: bool,
    /// `calc_bars_count`: the newest candles of the requested timeframe the request evaluates. 0 is
    /// every one.
    pub(super) recent_bars: usize,
    pub(super) foreign: Option<Arc<Vec<Kline>>>,
    /// Where the chart ended when `foreign` was asked for ([`SecurityRequest::may_be_half_formed`]).
    /// None for the chart's own symbol, and for a provider that was not told.
    pub(super) asked_end: Option<i64>,
    /// Where the series' market cuts its buckets (the chart's for its own symbol).
    pub(super) grid: Grid,
    /// How late the series' market is published (the chart's for its own symbol).
    pub(super) data_delay_ms: i64,
}

impl SecurityRequest {
    /// Whether `candle` of `foreign` may be only as far as the chart had come when the series was
    /// asked for, the chart then ending inside it: so it stays until an ask past it succeeds.
    pub(super) fn may_be_half_formed(&self, candle: &Kline) -> bool {
        self.asked_end.is_some_and(|asked| {
            candle.open_time < asked
                && asked < time::bucket::end(self.grid, candle.open_time, self.interval)
        })
    }
}

impl Session {
    /// Reads the call's arguments; `expression` stays unevaluated. None when the symbol or timeframe
    /// cannot be served and the script passed `ignore_invalid_*`.
    pub(super) fn security_request(
        &mut self,
        arguments: &[Argument],
        site: usize,
        context: &mut RuntimeContext,
        range: SourceRange,
    ) -> Result<Option<SecurityRequest>, Diagnostic> {
        const PARAMETERS: [&str; 9] = [
            "symbol",
            "timeframe",
            "expression",
            "gaps",
            "lookahead",
            "ignore_invalid_symbol",
            "currency",
            "ignore_invalid_timeframe",
            "calc_bars_count",
        ];
        let (values, expression) = self.security_arguments(arguments, &PARAMETERS, context)?;
        let Some(expression) = expression else {
            return Err(Diagnostic::error(
                "PINE4024",
                DiagnosticCategory::Runtime,
                "request.security needs a symbol, a timeframe and an expression.",
                range,
            ));
        };
        self.hold_options("request.security", site, &values, context, range)?;
        let ignore_symbol = values.get("ignore_invalid_symbol") == Some(&RuntimeValue::Bool(true));
        let symbol_name = match values.get("symbol") {
            Some(RuntimeValue::String(name)) => name.clone(),
            _ => {
                if ignore_symbol {
                    return Ok(None);
                }
                return Err(self.unserved_symbol("", range));
            }
        };
        let symbol_name = if symbol_name.is_empty() {
            self.symbol.ticker_id.clone()
        } else {
            symbol_name
        };
        let interval = match self.security_interval(values.get("timeframe"), range) {
            Ok(interval) => interval,
            Err(error) => {
                if values.get("ignore_invalid_timeframe") == Some(&RuntimeValue::Bool(true)) {
                    return Ok(None);
                }
                return Err(error);
            }
        };
        // A day or more is the regular session's candles whatever hours the ticker shows, as on
        // TradingView (probed 2026-12-08): the chart's extended bars are not folded into it.
        let symbol_name = if interval >= 86_400.0 {
            regular_hours(&symbol_name)
        } else {
            symbol_name
        };
        let is_chart_symbol = is_chart_series(&self.symbol, &symbol_name);
        if !is_chart_symbol && !self.requests.source.is_connected() {
            if ignore_symbol {
                return Ok(None);
            }
            return Err(self.unserved_symbol(&symbol_name, range));
        }
        // Chart bars that straddle the requested candle's boundaries cannot be folded into it: the
        // candle comes from the data source, as another symbol's does.
        let straddles = is_chart_symbol
            && interval > self.series.bar_seconds
            && self.series.bar_seconds > 0.0
            && !time::bucket::nests(interval, self.series.bar_seconds);
        let recent_bars = calc_bars_count(&values);
        let mut asked_end = None;
        let foreign = if !is_chart_symbol || straddles {
            let key = SecurityKey {
                symbol: symbol_name.clone(),
                interval,
                depth: SeriesDepth::of(recent_bars),
            };
            match self.provider_candles(key.clone(), AskedOn::bar(&context.flags)) {
                Some(candles) => {
                    asked_end = self.requests.source.asked_end(&key, &self.chart_extent());
                    Some(candles)
                }
                None if straddles => {
                    return Err(self.unfoldable_timeframe(interval, range));
                }
                None => {
                    if ignore_symbol {
                        return Ok(None);
                    }
                    return Err(self.unserved_series(&key, range));
                }
            }
        } else {
            None
        };
        let grid = self.requests.source.grid(&self.symbol, &symbol_name);
        let data_delay_ms = self.requests.source.delay_ms(&self.symbol, &symbol_name);
        let asked_ahead = values.get("lookahead").and_then(RuntimeValue::text_value)
            == Some("barmerge.lookahead_on");
        let lookahead_on = asked_ahead && !self.published_later(&symbol_name, range);
        Ok(Some(SecurityRequest {
            symbol: if is_chart_symbol {
                String::new()
            } else {
                symbol_name
            },
            interval,
            expression,
            scope: context.scope.clone(),
            lookahead_on,
            gaps_on: values.get("gaps").and_then(RuntimeValue::text_value)
                == Some("barmerge.gaps_on"),
            recent_bars,
            foreign,
            asked_end,
            grid,
            data_delay_ms,
        }))
    }

    /// Refuses a call site whose `simple` arguments change, which TradingView refuses when it
    /// compiles. A state per value would replay the whole history on every new one.
    pub(super) fn hold_options(
        &mut self,
        name: &str,
        site: usize,
        values: &HashMap<String, RuntimeValue>,
        context: &RuntimeContext,
        range: SourceRange,
    ) -> Result<(), Diagnostic> {
        let asks = |argument: &str, value: &str| {
            values.get(argument).and_then(RuntimeValue::text_value) == Some(value)
        };
        let passed = RequestOptions {
            gaps_on: asks("gaps", "barmerge.gaps_on"),
            lookahead_on: asks("lookahead", "barmerge.lookahead_on"),
            recent_bars: calc_bars_count(values),
        };
        let key = self.site_key(site, context);
        let Some(changed) = self.requests.asked.changed_option(key, passed) else {
            return Ok(());
        };
        Err(Diagnostic::error(
            "PINE4046",
            DiagnosticCategory::Runtime,
            format!(
                "Cannot call \"{name}\" with a \"{changed}\" that changes between calls. A \"simple\" value is expected."
            ),
            range,
        ))
    }

    /// Whether `symbol`'s values are published after the times they describe, where looking ahead
    /// would hand a bar a figure nobody had yet. Says so in the Pine Logs, once a run.
    pub(super) fn published_later(&mut self, symbol: &str, range: SourceRange) -> bool {
        let later = self.requests.source.is_point_in_time(&self.symbol, symbol);
        if later && !self.requests.lookahead_warned {
            self.requests.lookahead_warned = true;
            let named = if symbol.is_empty() {
                &self.symbol.ticker_id
            } else {
                symbol
            };
            let message = format!(
                "barmerge.lookahead_on is ignored for {named}: its values are published after the \
                 times they describe."
            );
            self.logs.record(LogLevel::Warning, message, None, range);
        }
        later
    }

    pub(super) fn security_interval(
        &self,
        value: Option<&RuntimeValue>,
        range: SourceRange,
    ) -> Result<f64, Diagnostic> {
        let interval = match value {
            Some(RuntimeValue::String(text)) if !text.is_empty() => {
                time::seconds_of_timeframe(text).ok_or_else(|| {
                    Diagnostic::error(
                        "PINE4021",
                        DiagnosticCategory::Runtime,
                        "request.security needs a timeframe such as \"60\" or \"1D\".",
                        range,
                    )
                })?
            }
            _ => self.series.bar_seconds,
        };
        if interval <= 0.0 {
            return Err(Diagnostic::error(
                "PINE4021",
                DiagnosticCategory::Runtime,
                "The chart's bar length is not known yet.",
                range,
            ));
        }
        Ok(interval)
    }

    /// The call's arguments by parameter name; the `expression` stays unevaluated.
    pub(super) fn security_arguments(
        &mut self,
        arguments: &[Argument],
        parameters: &[&str],
        context: &mut RuntimeContext,
    ) -> Result<(HashMap<String, RuntimeValue>, Option<Expression>), Diagnostic> {
        let mut values = HashMap::new();
        let mut expression = None;
        let mut position = 0usize;
        for argument in arguments {
            let name = argument.name.as_deref().or_else(|| {
                let name = parameters.get(position).copied();
                position += 1;
                name
            });
            let Some(name) = name else { continue };
            if name == "expression" {
                expression = Some(argument.value.clone());
            } else {
                values.insert(name.to_owned(), self.eval(&argument.value, context)?);
            }
        }
        Ok((values, expression))
    }
}

/// What `calc_bars_count` asks for, 0 when it is absent or not positive, and never more than a
/// series may hold.
pub(super) fn calc_bars_count(values: &HashMap<String, RuntimeValue>) -> usize {
    values
        .get("calc_bars_count")
        .and_then(RuntimeValue::int_value)
        .map_or(0, |count| {
            usize::try_from(count).map_or(0, |count| count.min(MAX_SERIES_CANDLES))
        })
}

/// `symbol` over the regular session, with whatever chart construction it carries.
pub(super) fn regular_hours(symbol: &str) -> String {
    let (plain, construction) = ticker::split(symbol);
    let plain = session_choice::split(plain).0;
    match construction {
        Some(construction) => ticker::encode(plain, &construction),
        None => plain.to_owned(),
    }
}
