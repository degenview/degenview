//! Fixtures for running a script over bars in a test: a fixed-seed walk of bars, the limits and
//! symbol a test script runs with, and a session that has run a script. The engine's own tests use
//! them (`tests::bench` and the rest), and so do the app's, through the `test-support` feature.

use std::collections::HashMap;

use crate::compiler::program::SymbolInfo;
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use crate::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::syntax::token::Limits;
use crate::time::bucket;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

pub const START_MS: i64 = 1_700_000_000_000;
pub const MINUTE_MS: i64 = 60_000;

/// A fixed-seed random walk, so every build runs the same data.
pub fn bars(count: usize, spacing_ms: i64) -> Vec<Kline> {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut close = 100.0;
    (0..count)
        .map(|index| {
            let open = close;
            close = (open * (1.0 + (next() - 0.5) * 0.04)).max(1.0);
            Kline {
                open_time: START_MS + index as i64 * spacing_ms,
                close_time: START_MS + (index as i64 + 1) * spacing_ms,
                open,
                high: open.max(close) * (1.0 + next() * 0.01),
                low: open.min(close) * (1.0 - next() * 0.01),
                close,
                volume: 100.0 + next() * 900.0,
            }
        })
        .collect()
}

/// Serves the requested symbol as a walk at the requested interval, its candles opening where an
/// exchange opens them: months and weeks on the calendar, not every 30 or 7 days from the chart's
/// first bar.
pub(crate) struct WalkData {
    pub(crate) start_ms: i64,
    pub(crate) end_ms: i64,
}

impl SecurityDataProvider for WalkData {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        let seconds = key.interval;
        if (seconds * 1000.0) as i64 <= 0 {
            return None;
        }
        let mut spans = Vec::new();
        let mut open = bucket::start(Grid::Utc, self.start_ms, seconds);
        loop {
            let end = bucket::end(Grid::Utc, open, seconds);
            spans.push((open, end));
            // One candle past the chart's last bar.
            if open > self.end_ms {
                break;
            }
            open = end;
        }
        let mut walk = bars(spans.len(), MINUTE_MS);
        for (bar, (open, end)) in walk.iter_mut().zip(spans) {
            bar.open_time = open;
            bar.close_time = end;
        }
        Some(walk)
    }
}

pub fn limits() -> Limits {
    Limits {
        deadline_seconds: 600.0,
        ..Limits::default()
    }
}

pub fn symbol() -> SymbolInfo {
    SymbolInfo {
        ticker: "BTCUSDT".to_owned(),
        ticker_id: "BINANCE:BTCUSDT".to_owned(),
        currency: "USD".to_owned(),
        kind: "crypto".to_owned(),
        ..SymbolInfo::default()
    }
}

pub fn compile(source: &str) -> crate::compiler::program::CompiledProgram {
    let program = compiler::compile(source, limits(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    program
}

/// Runs `source` over `bars` on a session that `configure` may adjust first (a test attaches a
/// debugger there), and returns the session so its output can be read.
pub fn run_script(
    source: &str,
    bars: &[Kline],
    security: bool,
    configure: impl FnOnce(&mut Session),
) -> Session {
    let provider = security.then(|| {
        Box::new(WalkData {
            start_ms: bars[0].open_time,
            end_ms: bars[bars.len() - 1].close_time,
        }) as Box<dyn SecurityDataProvider>
    });
    let mut session = Session::new(
        compile(source),
        HashMap::new(),
        limits(),
        Some(0.01),
        symbol(),
        provider,
        None,
    );
    configure(&mut session);
    session.evaluate(bars).expect("script runs");
    session
}
