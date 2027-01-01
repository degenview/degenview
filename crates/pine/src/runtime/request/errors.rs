//! Why a request cannot be served, in the words the script's author reads.

use crate::runtime::session::Session;
use crate::runtime::support::SecurityKey;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::time;

/// An error that stops the script at the request.
pub(super) fn refusal(code: &str, message: impl Into<String>, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Runtime, message, range)
}

impl Session {
    /// The error of a symbol that has no data, or that no provider is there to ask for.
    pub(super) fn unserved_symbol(&self, name: &str, range: SourceRange) -> Diagnostic {
        refusal(
            "PINE4022",
            if name.is_empty() || !self.requests.source.is_connected() {
                "request.security only supports the chart's own symbol (syminfo.tickerid) here."
                    .to_owned()
            } else {
                unserved_symbol_message(name)
            },
            range,
        )
    }

    /// The error of a series its provider gave nothing for: why, where the provider says, else
    /// that the symbol has no data.
    pub(super) fn unserved_series(&self, key: &SecurityKey, range: SourceRange) -> Diagnostic {
        match self.requests.source.unserved_reason(key) {
            Some(why) => refusal(
                "PINE4022",
                format!("No data was loaded for symbol '{}': {why}", key.symbol),
                range,
            ),
            None => self.unserved_symbol(&key.symbol, range),
        }
    }

    /// A candle that the chart's bars cannot be folded into, and the data source has none of.
    pub(super) fn unfoldable_timeframe(&self, interval: f64, range: SourceRange) -> Diagnostic {
        let label = |seconds: f64| {
            time::timeframe_from_seconds(seconds.round() as i64)
                .unwrap_or_else(|| format!("{seconds}s"))
        };
        refusal(
            "PINE4021",
            format!(
                "request.security cannot build a {} candle from the chart's {} bars, which straddle its boundaries, and the data source has no {} candles for this symbol.",
                label(interval),
                label(self.series.bar_seconds),
                label(interval)
            ),
            range,
        )
    }
}

/// Why a symbol the provider could not serve got no data, with the way to fix the usual cause: a
/// bare `ETH` is read from Binance as written, where only the full pair (`ETHUSDT`) exists.
pub(super) fn unserved_symbol_message(name: &str) -> String {
    if name.contains(':') {
        format!(
            "No data is available for symbol '{name}'. Check that the source before the colon is \
             one DegenView reads (such as BINANCE, COINBASE, ALPACA, NASDAQ or CRYPTOCAP) and that the \
             pair is spelled the way that source names it."
        )
    } else {
        format!(
            "No data is available for symbol '{name}'. A symbol without a source is read from \
             Binance exactly as written (but for the crypto market caps TOTAL, TOTAL2, TOTAL3, \
             BTC.D, ETH.D, USDT.D, OTHERS and OTHERS.D), so give the full pair, such as \"BINANCE:ETHUSDT\" or \
             \"COINBASE:ETH-USD\"."
        )
    }
}
