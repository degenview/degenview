//! The builtins that read a time or a timeframe: `time`, `time_close`, `timestamp`, the parts of a
//! date, `timeframe.*` and `str.format_time`.

use std::collections::HashMap;

use crate::builtins::array::Bound;
use crate::builtins::ta;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::ast::Argument;
use crate::time::bucket::timeframe_of;
use crate::time::timezone::{self, Zone};
use crate::{Diagnostic, DiagnosticCategory, SourceRange};
use degenview_market_core::market::bucket::{Calendar, Grid};

/// The `timezone` argument of a call that gives one, at position `index` or by name: `""` for `na`.
fn given_zone<'a>(arguments: &[Argument], bound: &'a Bound, index: usize) -> Option<&'a str> {
    let given = arguments
        .iter()
        .any(|argument| argument.name.as_deref() == Some("timezone"))
        || arguments
            .iter()
            .filter(|argument| argument.name.is_none())
            .count()
            > index;
    given.then(|| {
        bound
            .get("timezone")
            .and_then(RuntimeValue::text_value)
            .unwrap_or("")
    })
}

/// The zone `function` was given, stopping the script when `name` names none.
fn resolve_zone(function: &str, name: &str, range: SourceRange) -> Result<Zone, Diagnostic> {
    timezone::resolve(name).ok_or_else(|| unknown_zone(function, name, range))
}

/// The zone of `time()` and `time_close()`, where `""` and `na` mean the exchange's, as does a
/// number (the argument of their `bars_back` overloads).
fn session_zone(
    function: &str,
    bound: &Bound,
    range: SourceRange,
) -> Result<Option<Zone>, Diagnostic> {
    match bound.get("timezone") {
        Some(RuntimeValue::String(name)) if !name.is_empty() => {
            resolve_zone(function, name, range).map(Some)
        }
        _ => Ok(None),
    }
}

fn unknown_zone(function: &str, name: &str, range: SourceRange) -> Diagnostic {
    Diagnostic::error(
        "PINE4042",
        DiagnosticCategory::Runtime,
        crate::time::unknown_zone_message(function, name),
        range,
    )
}

/// The length of the timeframe `function` was given, stopping the script when `text` is none.
fn seconds_given(function: &str, text: &str, range: SourceRange) -> Result<f64, Diagnostic> {
    crate::time::seconds_of_timeframe(text).ok_or_else(|| {
        Diagnostic::error(
            "PINE4021",
            DiagnosticCategory::Runtime,
            format!("{function}() needs a timeframe such as \"60\" or \"1D\"."),
            range,
        )
    })
}

impl Session {
    /// The market grid of the series now running: a request's, else the chart's.
    fn running_grid(&self) -> Grid {
        self.request_grid.unwrap_or(self.symbol.grid)
    }

    /// The length of a `timeframe.*` function's argument. `""` is the running series' own
    /// timeframe (inside a request, the requested one); `None` until that is known.
    fn seconds_of_argument(&self, text: &str) -> Option<f64> {
        if text.is_empty() {
            Some(self.bar_seconds).filter(|seconds| *seconds > 0.0)
        } else {
            crate::time::seconds_of_timeframe(text)
        }
    }

    /// Names the period of `seconds` that holds the bar opening at `bar`, for comparing periods: the
    /// start of its bucket on a 24/7 market. A market with closing hours has no bar at the start of
    /// a day, week or month, so there it is the first bar the series has in the bucket: a day and
    /// the week or session period that begin with it are one, after a holiday too.
    fn period_of(&self, bar: i64, seconds: f64) -> i64 {
        let grid = self.running_grid();
        let start = crate::time::bucket::start(grid, bar, seconds);
        if grid == Grid::Utc {
            return start;
        }
        // By each bar's own period: an extended day's evening is past the next one's UTC start.
        let first = self.series_bars.partition_point(|logged| {
            crate::time::bucket::start(grid, logged.bar.open_time, seconds) < start
        });
        self.series_bars
            .get(first)
            .map_or(bar, |logged| logged.bar.open_time.min(bar))
    }

    pub(super) fn timeframe_in_seconds(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let timeframe = self.arg_value(call.arguments, 0, Some("timeframe"), context)?;
        let seconds = match timeframe {
            RuntimeValue::String(text) => self.seconds_of_argument(&text),
            // No argument, or `na`, means what `""` does.
            RuntimeValue::Na => self.seconds_of_argument(""),
            _ => None,
        };
        Ok(match seconds {
            Some(seconds) => RuntimeValue::Int(seconds.round() as i64),
            None => RuntimeValue::Na,
        })
    }

    pub(super) fn timeframe_change(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let timeframe = self.arg_value(call.arguments, 0, Some("timeframe"), context)?;
        let seconds = match timeframe {
            RuntimeValue::String(text) => self.seconds_of_argument(&text),
            _ => None,
        };
        let Some(seconds) = seconds else {
            return Ok(RuntimeValue::Na);
        };
        let bar = context.bar.open_time;
        let period = self.period_of(bar, seconds);
        let state = self.ta_site(call, context);
        Ok(RuntimeValue::Bool(
            ta::previous_period(bar, period, state).is_some_and(|previous| previous != period),
        ))
    }

    pub(super) fn timeframe_from_seconds(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let seconds = self.arg_value(call.arguments, 0, Some("seconds"), context)?;
        Ok(
            match seconds
                .int_value()
                .and_then(crate::time::timeframe_from_seconds)
            {
                Some(text) => RuntimeValue::String(text),
                None => RuntimeValue::Na,
            },
        )
    }

    /// `hour(time, timezone)` and the other calendar parts: of `time` (the bar's own when
    /// there are no arguments), read in `timezone` (UTC when omitted).
    #[inline(never)]
    pub(crate) fn calendar_part(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let arguments = call.arguments;
        let bound = self.bind_named(arguments, &["time", "timezone"], context)?;
        let stamp = if arguments.is_empty() {
            Some(context.time)
        } else {
            bound.get("time").and_then(RuntimeValue::int_value)
        };
        let offset = match given_zone(arguments, &bound, 1) {
            Some(zone) => {
                resolve_zone(call.name, zone, call.range)?.offset_at(stamp.unwrap_or_default())
            }
            None => 0,
        };
        Ok(match stamp {
            Some(stamp) => crate::time::part(call.name, stamp, offset),
            None => RuntimeValue::Na,
        })
    }

    /// `time(timeframe, session, timezone)`: the open time of the `timeframe` bar that
    /// contains the current bar. With a `session` it is `na` unless that bar opens inside
    /// the session, read in `timezone` (UTC when omitted). Without a usable timeframe it is
    /// the bar's own `time`.
    pub(super) fn time(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(
            call.arguments,
            &["timeframe", "session", "timezone"],
            context,
        )?;
        let mut start = context.time;
        if let Some(RuntimeValue::String(text)) = bound.get("timeframe")
            && !text.is_empty()
        {
            let seconds = seconds_given(call.name, text, call.range)?;
            // The chart's own timeframe keeps the bar's real open.
            if seconds != self.bar_seconds {
                let grid = self.running_grid();
                start = crate::time::bucket::start(grid, start, seconds);
                // A stock's longer period is dated at a midnight, as its candle is.
                if let Some(timeframe) = timeframe_of(seconds) {
                    start = Calendar { grid, timeframe }.opens_at(start);
                }
            }
        }
        let zone = session_zone(call.name, &bound, call.range)?;
        if let Some(RuntimeValue::String(text)) = bound.get("session")
            && !text.is_empty()
        {
            let Some(session) = crate::time::trading_session::TradingSession::parse(text) else {
                return Ok(RuntimeValue::Na);
            };
            let offset = zone.map_or(0, |zone| zone.offset_at(start));
            if !session.contains(&crate::time::components(start, offset)) {
                return Ok(RuntimeValue::Na);
            }
        }
        Ok(RuntimeValue::Int(start))
    }

    /// `time_close(timeframe)`: the close of the `timeframe` bar that contains the
    /// current bar.
    pub(super) fn time_close(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(
            call.arguments,
            &["timeframe", "session", "timezone"],
            context,
        )?;
        session_zone(call.name, &bound, call.range)?;
        let text = match bound.get("timeframe") {
            Some(RuntimeValue::String(text)) if !text.is_empty() => text,
            _ => {
                return Ok(self
                    .market("time_close", context)
                    .unwrap_or(RuntimeValue::Na));
            }
        };
        let seconds = seconds_given(call.name, text, call.range)?;
        let grid = self.running_grid();
        let open = context.time;
        let start = crate::time::bucket::start(grid, open, seconds);
        Ok(RuntimeValue::Int(crate::time::bucket::end(
            grid, start, seconds,
        )))
    }

    pub(super) fn timestamp(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut positional = Vec::new();
        let mut named = HashMap::new();
        for argument in call.arguments {
            let v = self.eval(&argument.value, context)?;
            if let Some(label) = &argument.name {
                named.insert(label.clone(), v);
            } else {
                positional.push(v);
            }
        }
        let value = crate::time::timestamp::evaluate(&positional, &named)
            .map_err(|zone| unknown_zone(call.name, &zone, call.range))?;
        Ok(value.map_or(RuntimeValue::Na, RuntimeValue::Int))
    }

    pub(super) fn format_time(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bound = self.bind_named(call.arguments, &["time", "format", "timezone"], context)?;
        let text = |key: &str| match bound.get(key) {
            Some(RuntimeValue::String(text)) => Some(text.as_str()),
            _ => None,
        };
        // Checked whether or not there is a time to format.
        if let Some(zone) = given_zone(call.arguments, &bound, 2) {
            resolve_zone(call.name, zone, call.range)?;
        }
        Ok(match bound.get("time").and_then(RuntimeValue::int_value) {
            Some(ms) => {
                RuntimeValue::String(crate::time::formatted(ms, text("format"), text("timezone")))
            }
            None => RuntimeValue::Na,
        })
    }
}
