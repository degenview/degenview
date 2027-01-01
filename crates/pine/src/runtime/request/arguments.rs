//! Reading a call's arguments into the request they make.

use std::sync::Arc;

use crate::logs::LogLevel;
use crate::runtime::session::Session;
use crate::runtime::support::{MAX_SERIES_CANDLES, SecurityKey, SeriesDepth};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::{Argument, Expression};
use crate::syntax::token::{Diagnostic, SourceRange};
use crate::time;
use degenview_bars::session_choice;
use degenview_bars::synthetic::ticker;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::{Calendar, Grid};

use super::errors::refusal;
use super::source::{AskedOn, is_chart_series};
use super::state::RequestOptions;

/// One call's resolved arguments.
pub(super) struct SecurityRequest<'a> {
    pub(super) series: SeriesAsked,
    /// Left unevaluated: it runs on the requested series.
    pub(super) expression: &'a Expression,
    /// The scope of the code that made the request: its expression runs there.
    pub(super) scope: Option<String>,
    pub(super) options: RequestOptions,
    /// The provider's candles, where the chart's bars do not make the series: another symbol's, or
    /// ones they cannot be folded into.
    pub(super) provided: Option<ProvidedCandles>,
}

/// The series a request asks for, and how its market cuts and publishes it.
pub(super) struct SeriesAsked {
    /// The symbol asked for, as the script wrote it (empty for the chart's own).
    pub(super) symbol: String,
    /// The requested bar length in seconds.
    pub(super) interval: f64,
    /// Where the market cuts its buckets (the chart's for its own symbol).
    pub(super) grid: Grid,
    /// How late the market is published (the chart's for its own symbol).
    pub(super) data_delay_ms: i64,
}

impl SeriesAsked {
    /// Where the candle that holds `open_time` opens.
    pub(super) fn bucket_start(&self, open_time: i64) -> i64 {
        time::bucket::start(self.grid, open_time, self.interval)
    }

    /// Where the candle opening at `start` ends, exclusive.
    pub(super) fn bucket_end(&self, start: i64) -> i64 {
        time::bucket::end(self.grid, start, self.interval)
    }

    /// The calendar of a stock's days, weeks or months, whose candles are dated at a midnight rather
    /// than stamped when they open. None for any other series.
    pub(super) fn session_dated(&self) -> Option<Calendar> {
        time::bucket::timeframe_of(self.interval)
            .filter(|timeframe| !timeframe.is_intraday() && self.grid.is_us_session())
            .map(|timeframe| Calendar {
                grid: self.grid,
                timeframe,
            })
    }
}

/// A series as the provider gave it.
#[derive(Clone)]
pub(super) struct ProvidedCandles {
    pub(super) candles: Arc<Vec<Kline>>,
    /// Where the chart ended when they were asked for ([`Self::may_be_half_formed`]). None for a
    /// provider that was not told.
    asked_end: Option<i64>,
}

impl ProvidedCandles {
    /// Whether `candle` of `series` may be only as far as the chart had come when the series was
    /// asked for, the chart then ending inside it: so it stays until an ask past it succeeds.
    pub(super) fn may_be_half_formed(&self, series: &SeriesAsked, candle: &Kline) -> bool {
        self.asked_end.is_some_and(|asked| {
            candle.open_time < asked && asked < series.bucket_end(candle.open_time)
        })
    }
}

/// What a call passed, by parameter name. A name passed twice has its last value.
pub(super) struct Passed<'a>(pub(super) Vec<(&'a str, RuntimeValue)>);

impl Passed<'_> {
    fn get(&self, name: &str) -> Option<&RuntimeValue> {
        self.0
            .iter()
            .rev()
            .find_map(|(passed, value)| (*passed == name).then_some(value))
    }

    pub(super) fn text(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(RuntimeValue::text_value)
    }

    pub(super) fn is_true(&self, name: &str) -> bool {
        self.get(name) == Some(&RuntimeValue::Bool(true))
    }

    /// What `calc_bars_count` asks for, 0 when it is absent or not positive, and never more than a
    /// series may hold.
    pub(super) fn bars_count(&self) -> usize {
        self.get("calc_bars_count")
            .and_then(RuntimeValue::int_value)
            .map_or(0, |count| {
                usize::try_from(count).map_or(0, |count| count.min(MAX_SERIES_CANDLES))
            })
    }

    fn options(&self) -> RequestOptions {
        RequestOptions {
            gaps_on: self.text("gaps") == Some("barmerge.gaps_on"),
            lookahead_on: self.text("lookahead") == Some("barmerge.lookahead_on"),
            recent_bars: self.bars_count(),
        }
    }
}

/// `symbol` over the regular session, with whatever chart construction it carries.
fn regular_hours(symbol: &str) -> String {
    let (plain, construction) = ticker::split(symbol);
    let plain = session_choice::split(plain).0;
    match construction {
        Some(construction) => ticker::encode(plain, &construction),
        None => plain.to_owned(),
    }
}

impl Session {
    /// Reads a `request.security` call's arguments. None when the symbol or timeframe cannot be
    /// served and the script passed `ignore_invalid_*`.
    pub(super) fn security_request<'a>(
        &mut self,
        arguments: &'a [Argument],
        site: usize,
        context: &mut RuntimeContext,
        range: SourceRange,
    ) -> Result<Option<SecurityRequest<'a>>, Diagnostic> {
        const NAME: &str = "request.security";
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
        let (passed, expression) =
            self.request_arguments(NAME, arguments, &PARAMETERS, context, range)?;
        let mut options = self.hold_options(NAME, site, &passed, context, range)?;
        let ignores_symbol = passed.is_true("ignore_invalid_symbol");
        let symbol = match passed.text("symbol") {
            Some("") => self.symbol.ticker_id.clone(),
            Some(name) => name.to_owned(),
            None if ignores_symbol => return Ok(None),
            None => return Err(self.unserved_symbol("", range)),
        };
        let interval = match self.security_interval(passed.text("timeframe"), range) {
            Ok(interval) => interval,
            Err(_) if passed.is_true("ignore_invalid_timeframe") => return Ok(None),
            Err(error) => return Err(error),
        };
        // A day or more is the regular session's candles whatever hours the ticker shows, as on
        // TradingView (probed 2026-12-08): the chart's extended bars are not folded into it.
        let symbol = if interval >= 86_400.0 {
            regular_hours(&symbol)
        } else {
            symbol
        };
        let is_chart_symbol = is_chart_series(&self.symbol, &symbol);
        // Chart bars that straddle the requested candle's boundaries cannot be folded into it: the
        // candle comes from the data source, as another symbol's does.
        let straddles = is_chart_symbol
            && interval > self.series.bar_seconds
            && self.series.bar_seconds > 0.0
            && !time::bucket::nests(interval, self.series.bar_seconds);
        if !is_chart_symbol && !self.requests.source.is_connected() {
            if ignores_symbol {
                return Ok(None);
            }
            return Err(self.unserved_symbol(&symbol, range));
        }
        let provided = if is_chart_symbol && !straddles {
            None
        } else {
            let key = SecurityKey {
                symbol: symbol.clone(),
                interval,
                depth: SeriesDepth::of(options.recent_bars),
            };
            match self.provider_candles(key.clone(), AskedOn::bar(&context.flags)) {
                Some(candles) => Some(ProvidedCandles {
                    candles,
                    asked_end: self.requests.source.asked_end(&key, &self.chart_extent()),
                }),
                None if straddles => return Err(self.unfoldable_timeframe(interval, range)),
                None if ignores_symbol => return Ok(None),
                None => return Err(self.unserved_series(&key, range)),
            }
        };
        let grid = self.requests.source.grid(&self.symbol, &symbol);
        let data_delay_ms = self.requests.source.delay_ms(&self.symbol, &symbol);
        options.lookahead_on = options.lookahead_on && !self.published_later(&symbol, range);
        Ok(Some(SecurityRequest {
            series: SeriesAsked {
                symbol: if is_chart_symbol {
                    String::new()
                } else {
                    symbol
                },
                interval,
                grid,
                data_delay_ms,
            },
            expression,
            scope: context.scope.clone(),
            options,
            provided,
        }))
    }

    /// The call's arguments by parameter name, and its `expression`, which stays unevaluated.
    pub(super) fn request_arguments<'a>(
        &mut self,
        function: &str,
        arguments: &'a [Argument],
        parameters: &[&'static str],
        context: &mut RuntimeContext,
        range: SourceRange,
    ) -> Result<(Passed<'a>, &'a Expression), Diagnostic> {
        let mut passed = Passed(Vec::with_capacity(arguments.len()));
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
                expression = Some(&argument.value);
            } else {
                passed.0.push((name, self.eval(&argument.value, context)?));
            }
        }
        match expression {
            Some(expression) => Ok((passed, expression)),
            None => Err(refusal(
                "PINE4024",
                format!("{function} needs a symbol, a timeframe and an expression."),
                range,
            )),
        }
    }

    /// The `simple` arguments of a call. Refuses a call site whose own change, which TradingView
    /// refuses when it compiles: a state per value would replay the whole history on every new one.
    pub(super) fn hold_options(
        &mut self,
        function: &str,
        site: usize,
        passed: &Passed<'_>,
        context: &RuntimeContext,
        range: SourceRange,
    ) -> Result<RequestOptions, Diagnostic> {
        let options = passed.options();
        let key = self.site_key(site, context);
        match self.requests.asked.changed_option(key, options) {
            None => Ok(options),
            Some(changed) => Err(refusal(
                "PINE4046",
                format!(
                    "Cannot call \"{function}\" with a \"{changed}\" that changes between calls. A \"simple\" value is expected."
                ),
                range,
            )),
        }
    }

    /// Whether `symbol`'s values are published after the times they describe, where looking ahead
    /// would hand a bar a figure nobody had yet. Says so in the Pine Logs, once a run.
    fn published_later(&mut self, symbol: &str, range: SourceRange) -> bool {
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

    /// The bar length `timeframe` names, the running series' own when it names none.
    fn security_interval(
        &self,
        timeframe: Option<&str>,
        range: SourceRange,
    ) -> Result<f64, Diagnostic> {
        let interval = match timeframe {
            Some(text) if !text.is_empty() => {
                time::seconds_of_timeframe(text).ok_or_else(|| {
                    refusal(
                        "PINE4021",
                        "request.security needs a timeframe such as \"60\" or \"1D\".",
                        range,
                    )
                })?
            }
            _ => self.series.bar_seconds,
        };
        if interval <= 0.0 {
            return Err(refusal(
                "PINE4021",
                "The chart's bar length is not known yet.",
                range,
            ));
        }
        Ok(interval)
    }
}
