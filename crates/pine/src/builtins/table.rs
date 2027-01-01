//! Every builtin function, declared once, with the [`Route`] that says what runs it.
//!
//! A family that computes many functions in one place keeps its names there (`math::SUPPORTED`,
//! `array::KNOWN`, `drawings::NAMESPACES`, …) and has one route. The functions that each have a
//! handler of their own are the variants of an enum here, which their handler matches on: one
//! without a handler does not compile. `compiler::registry` indexes [`declared`] by name, and
//! whoever asks whether a name is a builtin, or what runs it, asks the registry.

use crate::builtins::{array, map, math, matrix, misc, strings, ta};
use crate::footprint::call as footprint;
use crate::inputs::arguments;
use crate::logs::{self, LogLevel};
use crate::outputs::{drawings, visuals};
use crate::runtime::value::RefKind;
use crate::strategy::builtins as strategy;
use crate::{builtins::alert, time};

/// Declares a family as an enum with one variant for each function, and `ALL`, the functions by
/// the names a script calls them.
macro_rules! family {
    ($(#[$note:meta])* $family:ident { $($function:ident = $name:literal,)+ }) => {
        $(#[$note])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $family {
            $($function,)+
        }

        impl $family {
            pub const ALL: &'static [(&'static str, Self)] = &[$(($name, Self::$function),)+];
        }
    };
}

family! {
    /// The builtins that take and return plain values (`runtime::session::scalar`).
    Scalar {
        Na = "na",
        Nz = "nz",
        Int = "int",
        Float = "float",
        Bool = "bool",
        String = "string",
        Color = "color",
        ColorNew = "color.new",
        ColorRgb = "color.rgb",
        ColorFromGradient = "color.from_gradient",
        ColorRed = "color.r",
        ColorGreen = "color.g",
        ColorBlue = "color.b",
        ColorTransparency = "color.t",
        TimeframeInSeconds = "timeframe.in_seconds",
        TimeframeChange = "timeframe.change",
        TimeframeFromSeconds = "timeframe.from_seconds",
        Time = "time",
        TimeClose = "time_close",
        Timestamp = "timestamp",
        FormatTime = "str.format_time",
        ToString = "str.tostring",
    }
}

family! {
    /// The `ta` functions that bind their own parameters (`ta::inline`).
    TaInline {
        Fixnan = "fixnan",
        TrueRange = "ta.tr",
        Atr = "ta.atr",
        Dmi = "ta.dmi",
        Sar = "ta.sar",
        Supertrend = "ta.supertrend",
        BarsSince = "ta.barssince",
        Cum = "ta.cum",
        Correlation = "ta.correlation",
        Vwap = "ta.vwap",
        Macd = "ta.macd",
        StandardDeviation = "ta.stdev",
        Variance = "ta.variance",
        BollingerBands = "ta.bb",
        LinearRegression = "ta.linreg",
        PivotHigh = "ta.pivothigh",
        PivotLow = "ta.pivotlow",
    }
}

family! {
    /// The `ta.*` functions `ta::extra` computes (bound in `ta::call`).
    TaExtra {
        Alma = "ta.alma",
        Cog = "ta.cog",
        Mode = "ta.mode",
        PercentileNearestRank = "ta.percentile_nearest_rank",
        PercentileLinearInterpolation = "ta.percentile_linear_interpolation",
        ValueWhen = "ta.valuewhen",
        Mfi = "ta.mfi",
        Vwma = "ta.vwma",
        Stoch = "ta.stoch",
        Wpr = "ta.wpr",
        Keltner = "ta.kc",
        KeltnerWidth = "ta.kcw",
        BollingerWidth = "ta.bbw",
        Tsi = "ta.tsi",
        Rci = "ta.rci",
        PivotPointLevels = "ta.pivot_point_levels",
    }
}

family! {
    /// The builders of a symbol for `request.security` (`misc`).
    Ticker {
        New = "ticker.new",
        Standard = "ticker.standard",
        Modify = "ticker.modify",
        Inherit = "ticker.inherit",
        HeikinAshi = "ticker.heikinashi",
        Renko = "ticker.renko",
        Kagi = "ticker.kagi",
        LineBreak = "ticker.linebreak",
        PointFigure = "ticker.pointfigure",
    }
}

family! {
    /// The functions that are like no other of their namespace (`misc`).
    Misc {
        MaxBarsBack = "max_bars_back",
        RuntimeError = "runtime.error",
        Random = "math.random",
        Split = "str.split",
        CurrencyRate = "request.currency_rate",
    }
}

family! {
    /// The requests for another series.
    Request {
        Security = "request.security",
        SecurityLowerTf = "request.security_lower_tf",
        Footprint = "request.footprint",
    }
}

/// What runs a call, so that the interpreter goes straight to it (`runtime::call_routes`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Scalar(Scalar),
    /// `hour(time, timezone)` and the other parts of a date.
    CalendarPart,
    /// `line(na)`: an `na` of a drawing's type.
    DrawingCast(RefKind),
    Array,
    Map,
    Matrix,
    Math,
    Strings,
    /// The functions `ta::evaluate` computes from one source and a length.
    TaTable,
    TaInline(TaInline),
    TaExtra(TaExtra),
    Drawings,
    Visuals,
    Strategy,
    /// `strategy.closedtrades.<property>(n)` and `strategy.opentrades.<property>(n)`.
    StrategyTrade,
    /// `strategy.convert_to_account()` and `strategy.convert_to_symbol()`.
    CurrencyConversion,
    Alert,
    Log(LogLevel),
    Ticker(Ticker),
    Misc(Misc),
    /// `input()` and the `input.*` functions.
    Input,
    /// `indicator()`, `strategy()` and `library()`, which are read when the script is compiled.
    Declaration,
    Request(Request),
    /// `footprint.*()` and `volume_row.*()`, which read what `request.footprint()` returns.
    FootprintMember,
    /// A function that always answers `na`, for want of a data feed.
    Stub,
    /// No builtin: a method of the variable at the call's head (`levels.push(x)`).
    Receiver,
}

impl Route {
    /// Whether the function is named like a type, and a call of it casts to that type. Such a name
    /// is a type or a namespace first, so a script may use it for something of its own.
    pub fn is_type_cast(self) -> bool {
        matches!(self, Self::Scalar(Scalar::Color) | Self::DrawingCast(_))
    }
}

/// The functions taken by what their name begins with. The type of an array's items can be anything
/// (`array.new_float`); the others have all their members declared, and a name that only looks like
/// one gets its family's own answer.
const PREFIXES: [(&str, Route); 4] = [
    ("array.new_", Route::Array),
    ("input.", Route::Input),
    ("strategy.closedtrades.", Route::StrategyTrade),
    ("strategy.opentrades.", Route::StrategyTrade),
];

/// The route of an undeclared name that begins like a family's.
pub(crate) fn route_by_prefix(name: &str) -> Option<Route> {
    PREFIXES
        .iter()
        .find(|(prefix, _)| name.starts_with(prefix))
        .map(|(_, route)| *route)
}

/// Every builtin function with its route.
pub(crate) fn declared() -> Vec<(String, Route)> {
    let mut table = Table::default();
    table.functions(Scalar::ALL, Route::Scalar);
    table.functions(TaInline::ALL, Route::TaInline);
    table.functions(TaExtra::ALL, Route::TaExtra);
    table.functions(Ticker::ALL, Route::Ticker);
    table.functions(Misc::ALL, Route::Misc);
    table.functions(Request::ALL, Route::Request);
    table.functions(&logs::FUNCTIONS, Route::Log);
    table.functions(&misc::DRAWING_CASTS, Route::DrawingCast);

    table.names(&time::PART_NAMES, Route::CalendarPart);
    table.names(&array::KNOWN, Route::Array);
    table.names(&map::NAMES, Route::Map);
    table.members("matrix", &matrix::MEMBERS, Route::Matrix);
    table.names(&math::SUPPORTED, Route::Math);
    table.names(&strings::SUPPORTED, Route::Strings);
    table.names(&ta::SUPPORTED, Route::TaTable);
    for (namespace, members) in drawings::NAMESPACES {
        table.members(namespace, members, Route::Drawings);
    }
    table.names(&["chart.point"], Route::Drawings);
    table.names(drawings::CHART_POINT_NAMES, Route::Drawings);
    table.names(&visuals::NAMES, Route::Visuals);
    table.names(&strategy::NAMES, Route::Strategy);
    table.members(
        "strategy.closedtrades",
        &strategy::CLOSED_TRADE_PROPERTIES,
        Route::StrategyTrade,
    );
    table.members(
        "strategy.opentrades",
        &strategy::OPEN_TRADE_PROPERTIES,
        Route::StrategyTrade,
    );
    table.names(&misc::CURRENCY_CONVERSIONS, Route::CurrencyConversion);
    table.names(&alert::NAMES, Route::Alert);
    table.names(&["input"], Route::Input);
    table.names(&arguments::FUNCTIONS, Route::Input);
    table.names(&["indicator", "strategy", "library"], Route::Declaration);
    table.members(
        "footprint",
        &footprint::FOOTPRINT_FUNCTIONS,
        Route::FootprintMember,
    );
    table.members(
        "volume_row",
        &footprint::ROW_FUNCTIONS,
        Route::FootprintMember,
    );
    table.names(&misc::UNAVAILABLE_FEEDS, Route::Stub);
    table.names(&misc::UNIMPLEMENTED_FUNCTIONS, Route::Stub);
    table.0
}

#[derive(Default)]
struct Table(Vec<(String, Route)>);

impl Table {
    /// Functions of one route, by their whole names.
    fn names(&mut self, names: &[&str], route: Route) {
        self.0
            .extend(names.iter().map(|name| ((*name).to_owned(), route)));
    }

    /// Functions of one route, by their names in `namespace`.
    fn members(&mut self, namespace: &str, members: &[&str], route: Route) {
        self.0.extend(
            members
                .iter()
                .map(|member| (format!("{namespace}.{member}"), route)),
        );
    }

    /// Functions whose route names each of them.
    fn functions<F: Copy>(&mut self, functions: &[(&str, F)], route: fn(F) -> Route) {
        self.0.extend(
            functions
                .iter()
                .map(|(name, function)| ((*name).to_owned(), route(*function))),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn every_builtin_is_declared_once() {
        // The index keeps one route for a name, so a second one would be dropped without a word.
        let mut routes: HashMap<String, Route> = HashMap::new();
        for (name, route) in declared() {
            if let Some(other) = routes.insert(name.clone(), route) {
                panic!("{name} is declared as {other:?} and as {route:?}");
            }
        }
    }

    #[test]
    fn a_name_that_begins_like_a_family_has_that_familys_route() {
        // Were a declared name to have another route than its prefix, only the index would know.
        for (name, route) in declared() {
            if let Some(family) = route_by_prefix(&name) {
                assert_eq!(route, family, "{name}");
            }
        }
    }
}
