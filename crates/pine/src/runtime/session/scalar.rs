//! `scalar_call`: the builtins that take and return plain values, matched by name: `na`, `nz`,
//! the type casts, `color.*`, `timeframe.*`, `time`, `time_close`, `timestamp` and `str.tostring`.

use std::collections::HashMap;

use super::Session;
use crate::builtins::array::Bound;
use crate::builtins::{number_format, strings, ta};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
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

impl Session {
    /// The market grid of the series now running: a request's, else the chart's.
    fn running_grid(&self) -> Grid {
        self.series.requested_grid().unwrap_or(self.symbol.grid)
    }

    /// The length of a `timeframe.*` function's argument. `""` is the running series' own
    /// timeframe (inside a request, the requested one); `None` until that is known.
    fn seconds_of_argument(&self, text: &str) -> Option<f64> {
        if text.is_empty() {
            Some(self.series.bar_seconds).filter(|seconds| *seconds > 0.0)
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
        let first = self.series.bars.partition_point(|logged| {
            crate::time::bucket::start(grid, logged.bar.open_time, seconds) < start
        });
        self.series
            .bars
            .get(first)
            .map_or(bar, |logged| logged.bar.open_time.min(bar))
    }

    pub(crate) fn scalar_call(
        &mut self,
        name: &str,
        arguments: &[crate::syntax::ast::Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        match name {
            "na" => Ok(Some(RuntimeValue::Bool(
                self.arg_value(arguments, 0, None, context)?.is_na(),
            ))),
            "nz" => {
                let v = self.arg_value(arguments, 0, Some("source"), context)?;
                if !v.is_na() {
                    return Ok(Some(v));
                }
                let replacement = self.arg_value(arguments, 1, Some("replacement"), context)?;
                if !replacement.is_na() {
                    return Ok(Some(replacement));
                }
                // Sites are numbered per source: a library's are looked up under the library.
                let int_sites = match &context.scope {
                    None => Some(&self.program.int_nz),
                    Some(library) => self.linkage.int_nz.get(library),
                };
                Ok(Some(
                    if int_sites.is_some_and(|sites| sites.contains(&site)) {
                        RuntimeValue::Int(0)
                    } else {
                        RuntimeValue::Float(0.0)
                    },
                ))
            }
            // `int(x)` truncates toward zero; only `na` and non-finite values have no integer.
            "int" => Ok(Some(
                self.arg_value(arguments, 0, None, context)?.truncated(),
            )),
            // `float(x)` is a cast, not arithmetic: it hands an infinity on as it is.
            "float" => Ok(Some(
                self.arg_value(arguments, 0, None, context)?
                    .raw_number()
                    .map_or(RuntimeValue::Na, RuntimeValue::ieee),
            )),
            "bool" => {
                let v = self.arg_value(arguments, 0, None, context)?;
                Ok(Some(match &v {
                    RuntimeValue::Bool(_) => v,
                    _ => RuntimeValue::Bool(v.number().is_some_and(|n| n != 0.0)),
                }))
            }
            "string" | "color" => {
                let v = self.arg_value(arguments, 0, None, context)?;
                let keeps = matches!(
                    (&v, name),
                    (RuntimeValue::String(_), "string") | (RuntimeValue::Color(_), "color")
                );
                Ok(Some(if keeps { v } else { RuntimeValue::Na }))
            }
            "color.new" => {
                let c = self.arg_value(arguments, 0, None, context)?;
                let transparency = self.arg_value(arguments, 1, None, context)?.number();
                Ok(Some(match (&c, transparency) {
                    (RuntimeValue::Color(c), Some(t)) => {
                        RuntimeValue::Color(crate::builtins::with_transparency(*c, t))
                    }
                    _ => RuntimeValue::Na,
                }))
            }
            "str.format_time" => {
                let bound = self.bind_named(arguments, &["time", "format", "timezone"], context)?;
                let text = |key: &str| match bound.get(key) {
                    Some(RuntimeValue::String(text)) => Some(text.clone()),
                    _ => None,
                };
                // Checked whether or not there is a time to format.
                if let Some(zone) = given_zone(arguments, &bound, 2) {
                    resolve_zone(name, zone, range)?;
                }
                Ok(Some(
                    match bound.get("time").and_then(RuntimeValue::int_value) {
                        Some(ms) => RuntimeValue::String(crate::time::formatted(
                            ms,
                            text("format").as_deref(),
                            text("timezone").as_deref(),
                        )),
                        None => RuntimeValue::Na,
                    },
                ))
            }
            "color.r" | "color.g" | "color.b" | "color.t" => {
                let color = self.arg_value(arguments, 0, Some("color"), context)?;
                Ok(Some(match color {
                    RuntimeValue::Color(c) => RuntimeValue::Float(
                        crate::builtins::color_component(c, name.chars().last().unwrap_or('r')),
                    ),
                    _ => RuntimeValue::Na,
                }))
            }
            "color.from_gradient" => {
                let value = self.arg_value(arguments, 0, Some("value"), context)?;
                let bottom = self.arg_value(arguments, 1, Some("bottom_value"), context)?;
                let top = self.arg_value(arguments, 2, Some("top_value"), context)?;
                let from = self.arg_value(arguments, 3, Some("bottom_color"), context)?;
                let to = self.arg_value(arguments, 4, Some("top_color"), context)?;
                Ok(Some(
                    match (value.number(), bottom.number(), top.number(), from, to) {
                        (
                            Some(v),
                            Some(b),
                            Some(t),
                            RuntimeValue::Color(f),
                            RuntimeValue::Color(c),
                        ) => RuntimeValue::Color(crate::builtins::gradient(v, b, t, f, c)),
                        _ => RuntimeValue::Na,
                    },
                ))
            }
            "timeframe.in_seconds" => {
                let timeframe = self.arg_value(arguments, 0, Some("timeframe"), context)?;
                let seconds = match timeframe {
                    RuntimeValue::String(text) => self.seconds_of_argument(&text),
                    // No argument, or `na`, means what `""` does.
                    RuntimeValue::Na => self.seconds_of_argument(""),
                    _ => None,
                };
                Ok(Some(match seconds {
                    Some(seconds) => RuntimeValue::Int(seconds.round() as i64),
                    None => RuntimeValue::Na,
                }))
            }
            "timeframe.change" => {
                let timeframe = self.arg_value(arguments, 0, Some("timeframe"), context)?;
                let seconds = match timeframe {
                    RuntimeValue::String(text) => self.seconds_of_argument(&text),
                    _ => None,
                };
                Ok(Some(match seconds {
                    Some(seconds) => {
                        let bar = context.bar.open_time;
                        let period = self.period_of(bar, seconds);
                        let key = self.site_key(site, context);
                        let state = self.ta_state(key);
                        RuntimeValue::Bool(
                            ta::previous_period(bar, period, state)
                                .is_some_and(|previous| previous != period),
                        )
                    }
                    None => RuntimeValue::Na,
                }))
            }
            "timeframe.from_seconds" => {
                let seconds = self.arg_value(arguments, 0, Some("seconds"), context)?;
                Ok(Some(
                    match seconds
                        .int_value()
                        .and_then(crate::time::timeframe_from_seconds)
                    {
                        Some(text) => RuntimeValue::String(text),
                        None => RuntimeValue::Na,
                    },
                ))
            }
            "color.rgb" => {
                let r = self
                    .arg_value(arguments, 0, None, context)?
                    .number()
                    .unwrap_or(0.0);
                let g = self
                    .arg_value(arguments, 1, None, context)?
                    .number()
                    .unwrap_or(0.0);
                let b = self
                    .arg_value(arguments, 2, None, context)?
                    .number()
                    .unwrap_or(0.0);
                let transparency = self
                    .arg_value(arguments, 3, None, context)?
                    .number()
                    .unwrap_or(0.0);
                Ok(Some(RuntimeValue::Color(crate::builtins::rgb(
                    r,
                    g,
                    b,
                    transparency,
                ))))
            }
            // `hour(time, timezone)` and the other calendar parts: of `time` (the bar's own when
            // there are no arguments), read in `timezone` (UTC when omitted).
            _ if crate::time::PART_NAMES.contains(&name) => {
                let bound = self.bind_named(arguments, &["time", "timezone"], context)?;
                let stamp = if arguments.is_empty() {
                    Some(context.time)
                } else {
                    bound.get("time").and_then(RuntimeValue::int_value)
                };
                let offset = match given_zone(arguments, &bound, 1) {
                    Some(zone) => {
                        resolve_zone(name, zone, range)?.offset_at(stamp.unwrap_or_default())
                    }
                    None => 0,
                };
                Ok(Some(match stamp {
                    Some(stamp) => crate::time::part(name, stamp, offset),
                    None => RuntimeValue::Na,
                }))
            }
            // `time(timeframe, session, timezone)`: the open time of the `timeframe` bar that
            // contains the current bar. With a `session` it is `na` unless that bar opens inside
            // the session, read in `timezone` (UTC when omitted). Without a usable timeframe it is
            // the bar's own `time`.
            "time" => {
                let bound =
                    self.bind_named(arguments, &["timeframe", "session", "timezone"], context)?;
                let mut start = context.time;
                if let Some(RuntimeValue::String(text)) = bound.get("timeframe")
                    && !text.is_empty()
                {
                    let Some(seconds) = crate::time::seconds_of_timeframe(text) else {
                        return Err(Diagnostic::error(
                            "PINE4021",
                            DiagnosticCategory::Runtime,
                            "time() needs a timeframe such as \"60\" or \"1D\".",
                            range,
                        ));
                    };
                    // The chart's own timeframe keeps the bar's real open.
                    if seconds != self.series.bar_seconds {
                        let grid = self.running_grid();
                        start = crate::time::bucket::start(grid, start, seconds);
                        // A stock's longer period is dated at a midnight, as its candle is.
                        if let Some(timeframe) = timeframe_of(seconds) {
                            start = Calendar { grid, timeframe }.opens_at(start);
                        }
                    }
                }
                let zone = session_zone(name, &bound, range)?;
                if let Some(RuntimeValue::String(text)) = bound.get("session")
                    && !text.is_empty()
                {
                    let Some(session) = crate::time::trading_session::TradingSession::parse(text)
                    else {
                        return Ok(Some(RuntimeValue::Na));
                    };
                    let offset = zone.map_or(0, |zone| zone.offset_at(start));
                    if !session.contains(&crate::time::components(start, offset)) {
                        return Ok(Some(RuntimeValue::Na));
                    }
                }
                Ok(Some(RuntimeValue::Int(start)))
            }
            // `time_close(timeframe)`: the close of the `timeframe` bar that contains the
            // current bar.
            "time_close" => {
                let bound =
                    self.bind_named(arguments, &["timeframe", "session", "timezone"], context)?;
                session_zone(name, &bound, range)?;
                let Some(RuntimeValue::String(text)) = bound.get("timeframe") else {
                    return Ok(Some(
                        self.market("time_close", context)
                            .unwrap_or(RuntimeValue::Na),
                    ));
                };
                if text.is_empty() {
                    return Ok(Some(
                        self.market("time_close", context)
                            .unwrap_or(RuntimeValue::Na),
                    ));
                }
                let Some(seconds) = crate::time::seconds_of_timeframe(text) else {
                    return Err(Diagnostic::error(
                        "PINE4021",
                        DiagnosticCategory::Runtime,
                        "time_close() needs a timeframe such as \"60\" or \"1D\".",
                        range,
                    ));
                };
                let grid = self.running_grid();
                let open = context.time;
                let start = crate::time::bucket::start(grid, open, seconds);
                Ok(Some(RuntimeValue::Int(crate::time::bucket::end(
                    grid, start, seconds,
                ))))
            }
            "timestamp" => {
                let mut positional = Vec::new();
                let mut named = HashMap::new();
                for argument in arguments {
                    let v = self.eval(&argument.value, context)?;
                    if let Some(label) = &argument.name {
                        named.insert(label.clone(), v);
                    } else {
                        positional.push(v);
                    }
                }
                let value = crate::time::timestamp::evaluate(&positional, &named)
                    .map_err(|zone| unknown_zone(name, &zone, range))?;
                Ok(Some(value.map_or(RuntimeValue::Na, RuntimeValue::Int)))
            }
            "str.tostring" => {
                let v = self.arg_value(arguments, 0, None, context)?;
                let pattern = self
                    .arg_value(arguments, 1, Some("format"), context)?
                    .text_value()
                    .map(str::to_owned);
                let text = match &v {
                    RuntimeValue::Ref(RefKind::Array, id) => number_format::format_items(
                        self.working.arrays.items(*id).unwrap_or_default(),
                        pattern.as_deref(),
                        self.mintick,
                    )
                    .map_err(|message| strings::format_error(message, range))?,
                    RuntimeValue::Ref(RefKind::Matrix, id) => {
                        let text = self.working.matrices.get(id).map_or_else(
                            || Ok(Some(String::new())),
                            |m| {
                                number_format::format_rows(
                                    (0..m.rows()).map(|row| {
                                        &m.all_elements()[row * m.columns()..][..m.columns()]
                                    }),
                                    pattern.as_deref(),
                                    self.mintick,
                                )
                            },
                        );
                        let text = text.map_err(|message| strings::format_error(message, range))?;
                        text.ok_or_else(|| {
                            Diagnostic::error(
                                "PINE4043",
                                DiagnosticCategory::Runtime,
                                format!(
                                    "String is too long, max allowed length is {}.",
                                    number_format::MAX_STRING_LENGTH
                                ),
                                range,
                            )
                        })?
                    }
                    _ => number_format::format(&v, pattern.as_deref(), self.mintick)
                        .map_err(|message| strings::format_error(message, range))?,
                };
                Ok(Some(RuntimeValue::String(text)))
            }
            _ => Ok(None),
        }
    }
}

impl Session {
    /// Arguments of `str.format()` and `log.*()` with each array as the text TradingView writes
    /// there (`[2.0, 0.3333333333333333]`, see [`number_format::message_items`]).
    pub(crate) fn arrays_as_text(&self, values: Vec<RuntimeValue>) -> Vec<RuntimeValue> {
        values
            .into_iter()
            .map(|value| match value {
                RuntimeValue::Ref(RefKind::Array, id) => RuntimeValue::String(
                    number_format::message_items(self.working.arrays.items(id).unwrap_or_default()),
                ),
                other => other,
            })
            .collect()
    }
}
