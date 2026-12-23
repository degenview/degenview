//! Host services the runtime may ask for: clock/cancellation plus the chart series, symbol
//! properties and indicator data supplied by the embedding application (stage 4).

/// One chart bar (OHLCV) supplied by the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub tick_volume: i64,
    pub real_volume: i64,
    pub spread: i32,
}

pub trait Host {
    /// Unix time in milliseconds (UTC).
    fn now_ms(&self) -> i64;
    /// Monotonic tick counter for GetTickCount/GetTickCount64/GetMicrosecondCount.
    fn tick_ms(&self) -> i64 {
        self.now_ms()
    }
    fn microsecond_count(&self) -> u64 {
        u64::try_from(self.tick_ms())
            .unwrap_or(0)
            .saturating_mul(1000)
    }
    /// Host cancellation (IsStopped / script cancellation).
    fn is_stopped(&self) -> bool {
        false
    }

    /// Current chart identifier (`ChartID`).
    fn chart_id(&self) -> i64 {
        0
    }

    /// Current chart symbol name (`_Symbol` / `Symbol()`).
    fn symbol(&self) -> &str {
        ""
    }

    /// Current chart timeframe constant (`_Period` / `Period()`, e.g. `PERIOD_H1 = 16385`).
    fn period(&self) -> i32 {
        0
    }

    /// Current symbol price digits (`_Digits` / `Digits()`).
    fn digits(&self) -> i32 {
        0
    }

    /// Current symbol point size (`_Point` / `Point()`).
    fn point(&self) -> f64 {
        0.0
    }

    /// Bars for the current or requested symbol/timeframe, oldest first. The host owns the
    /// storage; the runtime reads them without mutating the slice.
    fn bars(&self, _symbol: &str, _period: i32) -> Option<&[Bar]> {
        None
    }

    /// `SymbolInfoDouble` lookup.
    fn symbol_info_double(&self, _symbol: &str, _property: i32) -> Option<f64> {
        None
    }

    /// `SymbolInfoInteger` lookup.
    fn symbol_info_integer(&self, _symbol: &str, _property: i32) -> Option<i64> {
        None
    }

    /// `SymbolInfoString` lookup.
    fn symbol_info_string(&self, _symbol: &str, _property: i32) -> Option<String> {
        None
    }

    /// MQL source text for a custom indicator named by `iCustom` (the application supplies
    /// sources it is willing to run; the library never reads the filesystem).
    fn custom_indicator_source(&self, _name: &str) -> Option<&str> {
        None
    }
}

/// Deterministic host for tests: a fixed UTC clock.
#[derive(Clone, Copy, Debug)]
pub struct FixedHost {
    pub now_ms: i64,
    pub stopped: bool,
}

impl FixedHost {
    pub const fn new(now_ms: i64) -> Self {
        Self {
            now_ms,
            stopped: false,
        }
    }
}

impl Default for FixedHost {
    fn default() -> Self {
        Self::new(1_798_000_000_000)
    }
}

impl Host for FixedHost {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }

    fn is_stopped(&self) -> bool {
        self.stopped
    }
}
