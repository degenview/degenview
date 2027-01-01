//! Which builtins are *total*: running one cannot fail and changes nothing the script can see, so
//! the session may run it on a bar its branch skips (`hoist`).
//!
//! Whether a call can fail is a fact about its evaluator, so it is decided here for each route, and
//! for each function of a family whose functions differ. The matches are exhaustive: a builtin added
//! to one of those families does not compile until someone has read its evaluator and decided.

use crate::builtins::table::{Route, Scalar, TaExtra, TaInline};
use crate::compiler::registry;

/// Whether running the builtin `name` on a bar its branch skips is harmless.
pub fn is_total(name: &str) -> bool {
    match registry::route_of(name) {
        // Both return a bare `RuntimeValue`: they have no error to raise.
        Some(Route::Math | Route::TaTable) => true,
        Some(Route::Scalar(function)) => scalar_is_total(function),
        Some(Route::TaInline(function)) => ta_inline_is_total(function),
        Some(Route::TaExtra(function)) => ta_extra_is_total(function),
        // These can raise, have an effect (`math.random` draws on the session's generator, so
        // running it early would change every later draw), or have not been read for a failure.
        Some(
            Route::CalendarPart
            | Route::DrawingCast(_)
            | Route::Array
            | Route::Map
            | Route::Matrix
            | Route::Strings
            | Route::Drawings
            | Route::Visuals
            | Route::Strategy
            | Route::StrategyTrade
            | Route::CurrencyConversion
            | Route::Alert
            | Route::Log(_)
            | Route::Ticker(_)
            | Route::Misc(_)
            | Route::Input
            | Route::Declaration
            | Route::Request(_)
            | Route::FootprintMember
            | Route::Stub
            | Route::Receiver,
        )
        | None => false,
    }
}

fn scalar_is_total(function: Scalar) -> bool {
    match function {
        // These only look at their arguments.
        Scalar::Na | Scalar::Nz | Scalar::Int | Scalar::Float | Scalar::Bool => true,
        // `time` and `time_close` raise for a timeframe they cannot read; the others have not been
        // read for a failure yet.
        Scalar::Time
        | Scalar::TimeClose
        | Scalar::Timestamp
        | Scalar::String
        | Scalar::ToString
        | Scalar::FormatTime
        | Scalar::Color
        | Scalar::ColorNew
        | Scalar::ColorRgb
        | Scalar::ColorFromGradient
        | Scalar::ColorRed
        | Scalar::ColorGreen
        | Scalar::ColorBlue
        | Scalar::ColorTransparency
        | Scalar::TimeframeInSeconds
        | Scalar::TimeframeChange
        | Scalar::TimeframeFromSeconds => false,
    }
}

fn ta_inline_is_total(function: TaInline) -> bool {
    match function {
        TaInline::Fixnan
        | TaInline::TrueRange
        | TaInline::Atr
        | TaInline::Dmi
        | TaInline::Sar
        | TaInline::Supertrend
        | TaInline::BarsSince
        | TaInline::Cum
        | TaInline::Correlation
        | TaInline::Vwap
        | TaInline::Macd
        | TaInline::StandardDeviation
        | TaInline::Variance
        | TaInline::BollingerBands
        | TaInline::LinearRegression
        | TaInline::PivotHigh
        | TaInline::PivotLow => true,
    }
}

fn ta_extra_is_total(function: TaExtra) -> bool {
    match function {
        TaExtra::Alma
        | TaExtra::Cog
        | TaExtra::Mode
        | TaExtra::PercentileNearestRank
        | TaExtra::PercentileLinearInterpolation
        | TaExtra::ValueWhen
        | TaExtra::Mfi
        | TaExtra::Vwma
        | TaExtra::Stoch
        | TaExtra::Wpr
        | TaExtra::Keltner
        | TaExtra::KeltnerWidth
        | TaExtra::BollingerWidth
        | TaExtra::Tsi
        | TaExtra::Rci => true,
        // It raises for an unknown type, and it fills an array.
        TaExtra::PivotPointLevels => false,
    }
}
