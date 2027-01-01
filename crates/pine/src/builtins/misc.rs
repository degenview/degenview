//! Small builtins: the `ticker.*` builders, drawing-type casts (`box(na)`), the `log.*` messages,
//! currency conversions, the few functions that are like no other (`table::Misc`) and the
//! `request.*` data feeds this app does not have. The feeds read as `na`, and `ignored_features`
//! warns about every call, so none is silent.

use super::array;
use super::number_format;
use super::strings;
use super::table::{Misc, Ticker};
use crate::logs::LogLevel;
use crate::runtime::call_routes::BuiltinCall;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::Argument;
use crate::syntax::token::{Diagnostic, DiagnosticCategory};
use degenview_bars::session_choice;
use degenview_bars::synthetic::ticker;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::SessionMode;

/// `request.*` functions that return a series from a feed the app has no access to.
pub const UNAVAILABLE_FEEDS: [&str; 7] = [
    "request.seed",
    "request.dividends",
    "request.earnings",
    "request.economic",
    "request.financial",
    "request.quandl",
    "request.splits",
];

/// Functions the engine does not implement: they return `na`, and `ignored_features` warns.
pub const UNIMPLEMENTED_FUNCTIONS: [&str; 0] = [];

/// `strategy.convert_to_*`: no exchange rates are available here, so the amount comes back
/// unchanged, except between a symbol in US cents and a dollar account.
pub const CURRENCY_CONVERSIONS: [&str; 2] =
    ["strategy.convert_to_account", "strategy.convert_to_symbol"];

/// The casts to a drawing's type (`line(na)`), with the type each gives.
pub const DRAWING_CASTS: [(&str, RefKind); 6] = [
    ("line", RefKind::Line),
    ("label", RefKind::Label),
    ("box", RefKind::Box),
    ("table", RefKind::Table),
    ("linefill", RefKind::Linefill),
    ("polyline", RefKind::Polyline),
];

/// The text of a `log.*()` call: the message as given, or the format string filled with the
/// arguments after it, as `str.format()` does.
fn log_message(values: &[RuntimeValue], mintick: f64) -> Result<String, String> {
    let Some(first) = values.first() else {
        return Ok(String::new());
    };
    let template = match first.text_value() {
        Some(text) => text.to_owned(),
        None => number_format::text(first, mintick),
    };
    if values.len() == 1 {
        Ok(template)
    } else {
        strings::format_template(&template, &values[1..])
    }
}

impl Session {
    #[inline(never)]
    pub(crate) fn misc_call(
        &mut self,
        function: Misc,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        match function {
            // The whole history is always kept, so a larger buffer changes nothing.
            Misc::MaxBarsBack => Ok(RuntimeValue::Void),
            Misc::RuntimeError => self.runtime_error(call, context),
            Misc::Random => self.random_call(call, context),
            Misc::Split => self.split(call, context),
            Misc::CurrencyRate => self.currency_rate(call, context),
        }
    }

    /// `box(na)` types an `na`; a handle of the same kind passes through.
    #[inline(never)]
    pub(crate) fn drawing_cast(
        &mut self,
        kind: RefKind,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let value = self.arg_value(call.arguments, 0, None, context)?;
        Ok(match value {
            RuntimeValue::Ref(found, _) if found == kind => value,
            _ => RuntimeValue::Na,
        })
    }

    #[inline(never)]
    pub(crate) fn log_call(
        &mut self,
        level: LogLevel,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let range = call.range;
        let values = self.eval_all(call.arguments, context)?;
        // The arguments are evaluated either way, as they may have effects; only a run
        // somebody reads keeps the message. A template can stop the script, so every run
        // checks it.
        if self.logs.is_enabled() {
            let message = log_message(&self.arrays_as_text(values), self.mintick)
                .map_err(|message| strings::format_error(message, range))?;
            self.logs
                .record(level, message, context.scope.clone(), range);
        } else if let Some((first, rest)) = values.split_first()
            && !rest.is_empty()
            && let Some(template) = first.text_value()
        {
            strings::check_template(template, rest)
                .map_err(|message| strings::format_error(message, range))?;
        }
        Ok(RuntimeValue::Void)
    }

    #[inline(never)]
    pub(crate) fn currency_conversion(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let value = self
            .eval_all(call.arguments, context)?
            .first()
            .cloned()
            .unwrap_or(RuntimeValue::Na);
        let rate = self
            .working
            .broker
            .settings
            .account_point_value(1.0, &self.symbol.currency);
        Ok(match value.number() {
            Some(number) if rate != 1.0 => {
                RuntimeValue::Float(if call.name == "strategy.convert_to_account" {
                    number * rate
                } else {
                    number / rate
                })
            }
            _ => value,
        })
    }

    fn runtime_error(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let message = self.arg_value(call.arguments, 0, Some("message"), context)?;
        let text = match message {
            RuntimeValue::String(text) => text,
            _ => "runtime.error()".to_owned(),
        };
        Err(Diagnostic::error(
            "PINE4030",
            DiagnosticCategory::Runtime,
            text,
            call.range,
        ))
    }

    /// `math.random(min, max, seed)`, by position or by name: `min` and `max` default to 0 and 1.
    /// Which generator a seed (or none) draws on is in `builtins::random`.
    fn random_call(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        const NAMES: [&str; 3] = ["min", "max", "seed"];
        let mut values = [None, None, None];
        let mut position = 0;
        for argument in call.arguments {
            let slot = match argument.name.as_deref() {
                Some(name) => NAMES.iter().position(|known| *known == name),
                None => {
                    position += 1;
                    Some(position - 1)
                }
            };
            let value = self.eval(&argument.value, context)?;
            if let Some(slot) = slot.filter(|slot| *slot < NAMES.len()) {
                values[slot] = Some(value);
            }
        }
        let [min, max, seed] = values;
        let bound = |value: Option<RuntimeValue>, default: f64| {
            value
                .map_or(Some(default), |value| value.raw_number())
                .filter(|bound| bound.is_finite())
        };
        let (Some(min), Some(max)) = (bound(min, 0.0), bound(max, 1.0)) else {
            return Ok(RuntimeValue::Na);
        };
        // An na seed is seed 0's sequence, a seed of 0 is none.
        let seed = seed.map(|seed| match seed {
            RuntimeValue::Int(seed) => (seed != 0).then_some(seed),
            other => match other.raw_number().filter(|seed| seed.is_finite()) {
                Some(seed) => (seed as i64 != 0).then_some(seed as i64),
                None => Some(0),
            },
        });
        let value = match seed.flatten() {
            Some(seed) => {
                let key = self.site_key(call.site, context);
                self.working.random.draw(key, seed, min, max)
            }
            None => self.unseeded.draw(min, max),
        };
        Ok(RuntimeValue::Float(value))
    }

    /// `str.split`, which makes an array.
    fn split(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let values = self.eval_all(call.arguments, context)?;
        let text = |index: usize| {
            values
                .get(index)
                .and_then(RuntimeValue::text_value)
                .unwrap_or_default()
        };
        let pieces = strings::split(text(0), text(1))
            .into_iter()
            .map(RuntimeValue::String)
            .collect();
        Ok(array::new_array(&mut self.working, pieces))
    }

    fn currency_rate(
        &mut self,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let values = self.eval_all(call.arguments, context)?;
        Ok(match (values.first(), values.get(1)) {
            (Some(from), Some(to)) if from.text_value().is_some() && from == to => {
                RuntimeValue::Float(1.0)
            }
            _ => RuntimeValue::Na,
        })
    }
}

impl Session {
    /// The `ticker.*` builders. `ticker.new`, `ticker.modify`, `ticker.inherit` and
    /// `ticker.standard` give a symbol with its session. Of the modifiers only the session is
    /// modelled: it travels with the symbol ([`session_choice`]), and `request.security` reads those
    /// hours. `adjustment` and the rest are dropped.
    #[inline(never)]
    pub(crate) fn ticker_call(
        &mut self,
        function: Ticker,
        call: &BuiltinCall<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let arguments = call.arguments;
        let text = |value: RuntimeValue| value.text_value().map(str::to_owned);
        let session_of = |value: RuntimeValue| match value.text_value() {
            Some("extended") => Some(SessionMode::Extended),
            Some("regular") => Some(SessionMode::Regular),
            _ => None,
        };
        let (symbol, session) = match function {
            Ticker::New => {
                let prefix = text(self.arg_value(arguments, 0, Some("prefix"), context)?);
                let ticker = text(self.arg_value(arguments, 1, Some("ticker"), context)?);
                let session = session_of(self.arg_value(arguments, 2, Some("session"), context)?);
                // Left out on an extended intraday chart, the chart's own hours are carried. Not
                // so on a 24 hour chart, where TradingView gives the plain symbol (probed
                // 2026-12-08).
                let session = session.or_else(|| {
                    (self.symbol.grid == Grid::UsExtended && self.bar_seconds < 86_400.0)
                        .then_some(SessionMode::Extended)
                });
                let ticker = ticker.unwrap_or_default();
                let symbol = match prefix.filter(|prefix| !prefix.is_empty()) {
                    Some(prefix) => format!("{prefix}:{ticker}"),
                    None => ticker,
                };
                (Some(symbol), session)
            }
            Ticker::Modify => {
                let symbol = text(self.arg_value(arguments, 0, Some("tickerid"), context)?);
                let session = session_of(self.arg_value(arguments, 1, Some("session"), context)?);
                (symbol, session)
            }
            Ticker::Inherit => {
                let from = text(self.arg_value(arguments, 0, Some("from_tickerid"), context)?);
                let symbol = text(self.arg_value(arguments, 1, Some("symbol"), context)?);
                let session = from.map(|from| session_choice::split(ticker::split(&from).0).1);
                (symbol, session)
            }
            Ticker::Standard => (
                text(self.arg_value(arguments, 0, Some("symbol"), context)?),
                Some(SessionMode::Regular),
            ),
            Ticker::HeikinAshi
            | Ticker::Renko
            | Ticker::Kagi
            | Ticker::LineBreak
            | Ticker::PointFigure => return self.chart_type_ticker(function, arguments, context),
        };
        let Some(symbol) = symbol else {
            return Ok(RuntimeValue::Na);
        };
        let Some(session) = session else {
            return Ok(RuntimeValue::String(symbol));
        };
        let (plain, construction) = ticker::split(&symbol);
        let plain = session_choice::encode(plain, session);
        Ok(RuntimeValue::String(match construction {
            Some(construction) => ticker::encode(&plain, &construction),
            None => plain,
        }))
    }

    /// `ticker.heikinashi()`, `.renko()`, `.kagi()`, `.linebreak()` and `.pointfigure()`: the
    /// symbol with the construction attached, for `request.security()` to serve through the same
    /// provider as any other symbol. An argument the builder cannot use gives `na`, the way
    /// TradingView's own ticker builders refuse one.
    fn chart_type_ticker(
        &mut self,
        function: Ticker,
        arguments: &[Argument],
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        use degenview_bars::kind::{ConstructionSource, SizeRule};
        use degenview_bars::synthetic::ticker::TickerModifier;

        let symbol = match self.arg_value(arguments, 0, Some("symbol"), context)? {
            RuntimeValue::String(symbol) => symbol,
            _ => return Ok(RuntimeValue::Na),
        };
        let text = |value: &RuntimeValue| value.text_value().map(str::to_owned);
        let source_of = |value: &RuntimeValue, fallback: ConstructionSource| match value {
            RuntimeValue::Na => Some(fallback),
            other => match text(other)?.to_ascii_lowercase().as_str() {
                "close" => Some(ConstructionSource::Close),
                "ohlc" | "hl" | "highlow" => Some(ConstructionSource::HighLow),
                _ => None,
            },
        };
        let modifier = match function {
            Ticker::HeikinAshi => Some(TickerModifier::HeikinAshi),
            Ticker::Renko => {
                let style = self.arg_value(arguments, 1, Some("style"), context)?;
                let param = self.arg_value(arguments, 2, Some("param"), context)?;
                let wicks = self.arg_value(arguments, 3, Some("request_wicks"), context)?;
                let source = self.arg_value(arguments, 4, Some("source"), context)?;
                text(&style)
                    .zip(param.number())
                    .and_then(|(style, param)| ticker::size_rule(&style, param))
                    .zip(source_of(&source, ConstructionSource::Close))
                    .map(|(size, source)| TickerModifier::Renko {
                        size,
                        wicks: matches!(wicks, RuntimeValue::Bool(true)),
                        source,
                    })
            }
            Ticker::Kagi => self
                .arg_value(arguments, 1, Some("reversal"), context)?
                .number()
                .and_then(|reversal| ticker::size_rule("Traditional", reversal))
                .map(|size| TickerModifier::Kagi { size }),
            Ticker::LineBreak => self
                .arg_value(arguments, 1, Some("number_of_lines"), context)?
                .number()
                .filter(|lines| *lines >= 1.0)
                .map(|lines| TickerModifier::LineBreak {
                    lines: lines.round().min(20.0) as u8,
                }),
            Ticker::PointFigure => {
                let source = self.arg_value(arguments, 1, Some("source"), context)?;
                let style = self.arg_value(arguments, 2, Some("style"), context)?;
                let param = self.arg_value(arguments, 3, Some("param"), context)?;
                let reversal = self.arg_value(arguments, 4, Some("reversal"), context)?;
                let size: Option<SizeRule> = text(&style)
                    .zip(param.number())
                    .and_then(|(style, param)| ticker::size_rule(&style, param));
                size.zip(source_of(&source, ConstructionSource::HighLow))
                    .zip(reversal.number().filter(|boxes| *boxes >= 1.0))
                    .map(|((size, source), boxes)| TickerModifier::PointFigure {
                        size,
                        reversal: boxes.round().min(20.0) as u8,
                        source,
                    })
            }
            Ticker::New | Ticker::Standard | Ticker::Modify | Ticker::Inherit => None,
        };
        Ok(modifier
            .map(|modifier| RuntimeValue::String(ticker::encode(&symbol, &modifier)))
            .unwrap_or(RuntimeValue::Na))
    }
}
