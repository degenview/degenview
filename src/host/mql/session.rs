//! The shared MQL runtime host and helpers for debugging and profiling sessions.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use degenview_market_core::{Kline, Timeframe};
use degenview_mql::runtime::{Bar, Host};
use degenview_pine::compiler::program::{InputValue, SymbolInfo};

use super::timeframes::{OtherTimeframes, engine_bar, mql_period};

/// A frozen host for an MQL run, chart worker, debugger or profiler.
pub(super) struct MqlHost {
    bars: Vec<Bar>,
    other_bars: Arc<HashMap<i32, Vec<Bar>>>,
    symbol: String,
    period: i32,
    digits: i32,
    point: f64,
    now_ms: i64,
    cancelled: Arc<AtomicBool>,
    info: SymbolInfo,
    custom_sources: Arc<HashMap<String, String>>,
    custom_files: Arc<HashMap<String, String>>,
}

#[allow(clippy::too_many_arguments)]
impl MqlHost {
    pub(super) fn new(
        bars: Vec<Bar>,
        other_bars: Arc<HashMap<i32, Vec<Bar>>>,
        symbol: SymbolInfo,
        period: i32,
        now_ms: i64,
        cancelled: Arc<AtomicBool>,
        custom_sources: Arc<HashMap<String, String>>,
        custom_files: Arc<HashMap<String, String>>,
    ) -> Self {
        let point = symbol
            .min_tick
            .filter(|tick| tick.is_finite() && *tick > 0.0)
            .unwrap_or(0.00001);
        let digits = (-point.log10()).round().clamp(0.0, 12.0) as i32;
        Self {
            bars,
            other_bars,
            symbol: symbol.ticker.clone(),
            period,
            digits,
            point,
            now_ms,
            cancelled,
            info: symbol,
            custom_sources,
            custom_files,
        }
    }

    fn symbol_matches(&self, symbol: &str) -> bool {
        symbol.is_empty() || symbol == self.symbol
    }
}

/// Milliseconds on a clock that only runs forward, for the engine's per-call deadline. The
/// script's `now_ms` is the bar data's time and stands still during a call.
pub(super) fn monotonic_ms() -> i64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let elapsed = START.get_or_init(std::time::Instant::now).elapsed();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

impl Host for MqlHost {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }

    fn tick_ms(&self) -> i64 {
        monotonic_ms()
    }

    fn is_stopped(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn chart_id(&self) -> i64 {
        0
    }

    fn symbol(&self) -> &str {
        &self.symbol
    }

    fn period(&self) -> i32 {
        self.period
    }

    fn digits(&self) -> i32 {
        self.digits
    }

    fn point(&self) -> f64 {
        self.point
    }

    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        if period == self.period || period == 0 {
            Some(&self.bars)
        } else {
            self.other_bars.get(&period).map(Vec::as_slice)
        }
    }

    fn symbol_info_double(&self, symbol: &str, property: i32) -> Option<f64> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            16 | 27 => Some(self.info.min_tick.unwrap_or(self.point)),
            17 => Some(f64::from(self.digits)),
            18 => self.bars.last().map(|bar| f64::from(bar.spread)),
            _ => None,
        }
    }

    fn symbol_info_integer(&self, symbol: &str, property: i32) -> Option<i64> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            17 => Some(i64::from(self.digits)),
            18 => self.bars.last().map(|bar| i64::from(bar.spread)),
            0 | 76 | 88 => Some(1),
            20 => Some(self.info.ticker.len() as i64),
            _ => None,
        }
    }

    fn custom_indicator_source(&self, name: &str) -> Option<&str> {
        self.custom_sources.get(name).map(String::as_str)
    }

    fn custom_indicator_file(&self, path: &str) -> Option<String> {
        lookup_file(&self.custom_files, path)
    }

    fn symbol_info_string(&self, symbol: &str, property: i32) -> Option<String> {
        if !self.symbol_matches(symbol) {
            return None;
        }
        match property {
            20 => Some(self.info.ticker.clone()),
            22 => Some(
                self.info
                    .base_currency
                    .clone()
                    .unwrap_or_else(|| self.info.ticker.clone()),
            ),
            23 => Some(self.info.currency.clone()),
            24 => Some(self.info.currency.clone()),
            _ => None,
        }
    }
}

fn lookup_file(files: &HashMap<String, String>, path: &str) -> Option<String> {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())?;
    files.get(name).cloned().or_else(|| {
        files
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, source)| source.clone())
    })
}

/// Builds a frozen host for a debugger or profiler session, fetching other-timeframe series the
/// script asks for once before the run.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_session_host(
    bars: &[Kline],
    source: &str,
    symbol: &SymbolInfo,
    timeframe: Option<Timeframe>,
    now_ms: i64,
    inputs: &HashMap<String, InputValue>,
    custom_sources: HashMap<String, String>,
    custom_files: HashMap<String, String>,
) -> Box<dyn Host + Send> {
    let period = mql_period(timeframe, None);
    let include_files = custom_files.clone();
    let mut other = OtherTimeframes::new(
        source,
        |name| lookup_file(&include_files, name),
        inputs,
        symbol,
        period,
    );
    other.refresh();
    let host = MqlHost::new(
        bars.iter().map(engine_bar).collect(),
        other.bars(),
        symbol.clone(),
        period,
        now_ms,
        Arc::new(AtomicBool::new(false)),
        Arc::new(custom_sources),
        Arc::new(custom_files),
    );
    Box::new(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deadline_clock_runs_while_the_bar_time_stands_still() {
        let host = MqlHost::new(
            Vec::new(),
            Arc::default(),
            SymbolInfo::default(),
            0,
            1_000,
            Arc::default(),
            Arc::default(),
            Arc::default(),
        );
        let start = host.tick_ms();
        crate::service::work_queue::wait_until("the clock moves", || host.tick_ms() > start);
        assert_eq!(host.now_ms(), 1_000);
    }
}
