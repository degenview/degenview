//! Small builtins that carry no state: `max_bars_back`, the `ticker.*` builders and the
//! `syminfo.prefix()` and `syminfo.ticker()` that take a symbol apart, drawing-type casts
//! (`box(na)`), the `log.*` messages and the `request.*` data feeds this app does not have. The
//! feeds read as `na`, and `ignored_features` warns about every call, so none is silent.

use super::market_values::split_ticker_id;
use super::number_format;
use super::strings;
use crate::logs::LogLevel;
use crate::runtime::session::Session;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::Argument;
use crate::syntax::token::{Diagnostic, SourceRange};
use degenview_bars::session_choice;
use degenview_bars::synthetic::ticker;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::SessionMode;

/// `request.*` functions that return a series from a feed the app has no access to.
pub const UNAVAILABLE_FEEDS: [&str; 8] = [
    "request.seed",
    "request.dividends",
    "request.earnings",
    "request.economic",
    "request.financial",
    "request.quandl",
    "request.splits",
    "request.currency_rate",
];

/// Functions the engine does not implement: they return `na`, and `ignored_features` warns.
pub const UNIMPLEMENTED_FUNCTIONS: [&str; 0] = [];

/// `strategy.convert_to_*`: no exchange rates are available here, so the amount comes back
/// unchanged, except between a symbol in US cents and a dollar account.
pub const CURRENCY_CONVERSIONS: [&str; 2] =
    ["strategy.convert_to_account", "strategy.convert_to_symbol"];

fn drawing_kind(name: &str) -> Option<RefKind> {
    Some(match name {
        "line" => RefKind::Line,
        "label" => RefKind::Label,
        "box" => RefKind::Box,
        "table" => RefKind::Table,
        "linefill" => RefKind::Linefill,
        "polyline" => RefKind::Polyline,
        _ => return None,
    })
}

/// Whether `name(x)` casts to a drawing's type (`line(na)`).
pub(crate) fn is_drawing_cast(name: &str) -> bool {
    drawing_kind(name).is_some()
}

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
    pub(crate) fn misc_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        if let Some(kind) = drawing_kind(name) {
            // `box(na)` types an `na`; a handle of the same kind passes through.
            let value = self.arg_value(arguments, 0, None, context)?;
            return Ok(Some(match value {
                RuntimeValue::Ref(found, _) if found == kind => value,
                _ => RuntimeValue::Na,
            }));
        }
        Ok(Some(match name {
            "max_bars_back" => {
                // The whole history is always kept, so a larger buffer changes nothing.
                RuntimeValue::Void
            }
            "log.info" | "log.warning" | "log.error" => {
                let values = self.eval_all(arguments, context)?;
                // The arguments are evaluated either way, as they may have effects; only a run
                // somebody reads keeps the message. A template can stop the script, so every run
                // checks it.
                if let Some(level) =
                    LogLevel::from_function(name).filter(|_| self.logs.is_enabled())
                {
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
                RuntimeValue::Void
            }
            "ticker.new" | "ticker.standard" | "ticker.modify" | "ticker.inherit" => {
                self.session_ticker(name, arguments, context)?
            }
            "syminfo.prefix" | "syminfo.ticker" => {
                let symbol = self.arg_value(arguments, 0, Some("symbol"), context)?;
                let parts = symbol.text_value().map(split_ticker_id);
                match (name, parts) {
                    ("syminfo.ticker", Some((_, ticker))) => {
                        RuntimeValue::String(ticker.to_owned())
                    }
                    (_, Some((Some(prefix), _))) => RuntimeValue::String(prefix),
                    _ => RuntimeValue::Na,
                }
            }
            "ticker.heikinashi" | "ticker.renko" | "ticker.kagi" | "ticker.linebreak"
            | "ticker.pointfigure" => self.chart_type_ticker(name, arguments, context)?,
            "request.currency_rate" => {
                let values = self.eval_all(arguments, context)?;
                match (values.first(), values.get(1)) {
                    (Some(from), Some(to)) if from.text_value().is_some() && from == to => {
                        RuntimeValue::Float(1.0)
                    }
                    _ => RuntimeValue::Na,
                }
            }
            _ if UNAVAILABLE_FEEDS.contains(&name) || UNIMPLEMENTED_FUNCTIONS.contains(&name) => {
                RuntimeValue::Na
            }
            _ if CURRENCY_CONVERSIONS.contains(&name) => {
                let value = self
                    .eval_all(arguments, context)?
                    .first()
                    .cloned()
                    .unwrap_or(RuntimeValue::Na);
                let rate = self
                    .working
                    .broker
                    .settings
                    .account_point_value(1.0, &self.symbol.currency);
                match value.number() {
                    Some(number) if rate != 1.0 => {
                        RuntimeValue::Float(if name == "strategy.convert_to_account" {
                            number * rate
                        } else {
                            number / rate
                        })
                    }
                    _ => value,
                }
            }
            _ => return Ok(None),
        }))
    }
}

impl Session {
    /// `ticker.heikinashi()`, `.renko()`, `.kagi()`, `.linebreak()` and `.pointfigure()`: the
    /// symbol with the construction attached, for `request.security()` to serve through the same
    /// provider as any other symbol. An argument the builder cannot use gives `na`, the way
    /// TradingView's own ticker builders refuse one.
    /// `ticker.new`, `ticker.modify`, `ticker.inherit` and `ticker.standard`. Of the modifiers only
    /// the session is modelled: it travels with the symbol ([`session_choice`]), and
    /// `request.security` reads those hours. `adjustment` and the rest are dropped.
    fn session_ticker(
        &mut self,
        name: &str,
        arguments: &[Argument],
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let text = |value: RuntimeValue| value.text_value().map(str::to_owned);
        let session_of = |value: RuntimeValue| match value.text_value() {
            Some("extended") => Some(SessionMode::Extended),
            Some("regular") => Some(SessionMode::Regular),
            _ => None,
        };
        let (symbol, session) = match name {
            "ticker.new" => {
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
            "ticker.modify" => {
                let symbol = text(self.arg_value(arguments, 0, Some("tickerid"), context)?);
                let session = session_of(self.arg_value(arguments, 1, Some("session"), context)?);
                (symbol, session)
            }
            "ticker.inherit" => {
                let from = text(self.arg_value(arguments, 0, Some("from_tickerid"), context)?);
                let symbol = text(self.arg_value(arguments, 1, Some("symbol"), context)?);
                let session = from.map(|from| session_choice::split(ticker::split(&from).0).1);
                (symbol, session)
            }
            _ => (
                text(self.arg_value(arguments, 0, Some("symbol"), context)?),
                Some(SessionMode::Regular),
            ),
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

    fn chart_type_ticker(
        &mut self,
        name: &str,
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
        let modifier = match name {
            "ticker.heikinashi" => Some(TickerModifier::HeikinAshi),
            "ticker.renko" => {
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
            "ticker.kagi" => self
                .arg_value(arguments, 1, Some("reversal"), context)?
                .number()
                .and_then(|reversal| ticker::size_rule("Traditional", reversal))
                .map(|size| TickerModifier::Kagi { size }),
            "ticker.linebreak" => self
                .arg_value(arguments, 1, Some("number_of_lines"), context)?
                .number()
                .filter(|lines| *lines >= 1.0)
                .map(|lines| TickerModifier::LineBreak {
                    lines: lines.round().min(20.0) as u8,
                }),
            _ => {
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
        };
        Ok(modifier
            .map(|modifier| RuntimeValue::String(ticker::encode(&symbol, &modifier)))
            .unwrap_or(RuntimeValue::Na))
    }
}
