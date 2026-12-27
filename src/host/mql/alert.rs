//! Independent saved-alert execution of an MQL5 indicator on market bars.
//!
//! The alert worker supplies bars and receives `RuntimeOutput::Alert` lines as alert events;
//! history warm-up and replays are silent, and runtime errors stop the run with a named failure.

use super::compile::map_diagnostic;
use super::inputs::runtime_values;
use super::timeframes::{OtherTimeframes, engine_bar, mql_period};
use crate::model::alert::pine::ScriptFailure;
use degenview_alert_core::PineAlertSignalKind;
use degenview_market_core::{Kline, Timeframe};
use degenview_mql::runtime::{Bar, Host, RuntimeOutput};
use degenview_mql::{
    Diagnostic as MqlDiagnostic, Interpreter, Limits, LoweredProgram, ParseOptions, SourceMap,
    lower, parse,
};
use degenview_pine::builtins::alert::frequency::AlertFrequency;
use degenview_pine::compiler::program::{InputValue, SymbolInfo};
use degenview_pine::runtime::state::AlertEvent;
use degenview_pine::syntax::token::Diagnostic;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, mpsc};

/// A feed catch-up longer than this is treated as a restart, not as live alerts.
const CATCH_UP_MS: i64 = 5 * 60 * 1_000;

struct MqlAlertState {
    source: String,
    source_map: SourceMap,
    libraries: BTreeMap<String, String>,
    inputs: HashMap<String, InputValue>,
    symbol: SymbolInfo,
    timeframe: Timeframe,
    lowered: Option<LoweredProgram>,
    interp: Option<Box<Interpreter<'static>>>,
    failure: Option<ScriptFailure>,
    last_return: i64,
    last_len: usize,
    first_open: Option<i64>,
    last_bars: Vec<Bar>,
    last_closed: bool,
    last_poll_ms: Option<i64>,
    reset_pending: bool,
    event_id: usize,
    other_timeframes: OtherTimeframes,
}

impl MqlAlertState {
    pub fn new(
        source: &str,
        libraries: &BTreeMap<String, String>,
        inputs: HashMap<String, InputValue>,
        symbol: SymbolInfo,
        timeframe: Timeframe,
    ) -> Result<Self, ScriptFailure> {
        let resolver =
            |path: &str, _including: &str| -> Option<String> { library_source(libraries, path) };
        let parsed = parse(
            source,
            &ParseOptions {
                files: &resolver,
                root_name: "indicator.mq5",
                ..ParseOptions::default()
            },
        );
        let checked = parsed.check();
        let first_error = parsed
            .diagnostics
            .iter()
            .chain(checked.diagnostics.iter())
            .find(|diagnostic| diagnostic.is_error())
            .cloned();
        if let Some(error) = first_error {
            return Err(ScriptFailure::Compile(map_diagnostic(
                &error,
                &parsed.source_map,
                source,
            )));
        }
        let lowered = lower(checked.program);
        let other_timeframes = OtherTimeframes::new(
            source,
            |name| library_source(libraries, name),
            &inputs,
            &symbol,
            mql_period(Some(timeframe), None),
        );
        Ok(Self {
            source: source.to_owned(),
            source_map: parsed.source_map,
            libraries: libraries.clone(),
            inputs,
            symbol,
            timeframe,
            lowered: Some(lowered),
            interp: None,
            failure: None,
            last_return: 0,
            last_len: 0,
            first_open: None,
            last_bars: Vec::new(),
            last_closed: false,
            last_poll_ms: None,
            reset_pending: false,
            event_id: 0,
            other_timeframes,
        })
    }

    pub fn failure(&self) -> Option<ScriptFailure> {
        self.failure.clone()
    }

    pub fn advance(
        &mut self,
        bars: &[Kline],
        now_ms: i64,
        as_of_ms: Option<i64>,
        replay: bool,
    ) -> Vec<AlertEvent> {
        if self.failure.is_some() {
            return Vec::new();
        }
        let Some(last_kline) = bars.last() else {
            return Vec::new();
        };
        let engine_bars: Vec<Bar> = bars.iter().map(engine_bar).collect();
        let first_open = engine_bars.first().map(|bar| bar.time);
        let current_ms = as_of_ms.unwrap_or(now_ms);
        let closed = last_kline.close_time <= current_ms;
        let gap = self
            .last_poll_ms
            .is_some_and(|last| now_ms.saturating_sub(last) > CATCH_UP_MS);
        self.last_poll_ms = Some(now_ms);
        if gap {
            self.reset_pending = true;
        }
        let changed = self.interp.is_none() || self.last_bars != engine_bars;
        if !changed && !(closed && !self.last_closed) && !replay {
            return Vec::new();
        }
        let reset = self.interp.is_none()
            || self.last_len == 0
            || first_open != self.first_open
            || engine_bars.len() < self.last_len
            || replay
            || self.reset_pending;
        self.reset_pending = false;
        let suppress = reset;
        self.other_timeframes.refresh();
        let host = MqlAlertHost {
            bars: engine_bars.clone(),
            other_bars: self.other_timeframes.bars(),
            symbol: self.symbol.ticker.clone(),
            period: mql_period(Some(self.timeframe), None),
            digits: self
                .symbol
                .min_tick
                .filter(|tick| tick.is_finite() && *tick > 0.0)
                .map_or(5, |point| (-point.log10()).round().clamp(0.0, 12.0) as i32),
            point: self
                .symbol
                .min_tick
                .filter(|tick| tick.is_finite() && *tick > 0.0)
                .unwrap_or(0.00001),
            now_ms,
            info: self.symbol.clone(),
            custom_files: Arc::new(self.libraries.clone()),
        };
        if self.interp.is_none() {
            let Some(lowered) = self.lowered.take() else {
                return Vec::new();
            };
            let metadata = lowered.indicator.clone();
            let mut interp = Box::new(Interpreter::new_owned(
                lowered,
                Box::new(host),
                Limits::default(),
            ));
            for (id, value) in runtime_values(&metadata, &self.inputs) {
                let _ = interp.set_global_by_name(&id, value);
            }
            match interp.run_on_init() {
                Ok(0) => {}
                Ok(code) => {
                    let error = MqlDiagnostic::error(
                        degenview_mql::diagnostic::Code::RuntimeError,
                        degenview_mql::Span::dummy(),
                        format!("OnInit returned {code} instead of INIT_SUCCEEDED"),
                    );
                    self.failure = Some(ScriptFailure::Runtime(map_diagnostic(
                        &error,
                        &self.source_map,
                        &self.source,
                    )));
                    return Vec::new();
                }
                Err(error) => {
                    self.failure = Some(ScriptFailure::Runtime(map_diagnostic(
                        &error,
                        &self.source_map,
                        &self.source,
                    )));
                    return Vec::new();
                }
            }
            self.interp = Some(interp);
        } else if let Some(interp) = self.interp.as_mut() {
            let _ = interp.set_host(Box::new(host));
        }
        let prev = if reset { 0 } else { self.last_return };
        if reset {
            self.last_return = 0;
        }
        let result = match self
            .interp
            .as_mut()
            .expect("initialized")
            .run_on_calculate(prev)
        {
            Ok(result) => result,
            Err(error) => {
                self.failure = Some(ScriptFailure::Runtime(map_diagnostic(
                    &error,
                    &self.source_map,
                    &self.source,
                )));
                return Vec::new();
            }
        };
        self.last_return = result.return_value;
        self.last_len = engine_bars.len();
        self.first_open = first_open;
        self.last_bars = engine_bars;
        self.last_closed = closed;
        if suppress {
            let _ = self.interp.as_mut().map(|interp| interp.take_outputs());
            return Vec::new();
        }
        let outputs = self
            .interp
            .as_mut()
            .map(|interp| interp.take_outputs())
            .unwrap_or_default();
        let bar = bars.len().saturating_sub(1);
        let mut events = Vec::new();
        for output in outputs {
            let RuntimeOutput::Alert(message) = output else {
                continue;
            };
            let id = self.event_id;
            self.event_id = self.event_id.saturating_add(1);
            events.push(AlertEvent {
                id,
                site: 0,
                kind: PineAlertSignalKind::AlertCall,
                signal_site: 0,
                context: None,
                bar,
                time: last_kline.open_time,
                close_time: last_kline.close_time,
                message,
                frequency: AlertFrequency::All,
                is_realtime: true,
                is_confirmed: closed,
            });
        }
        events
    }
}

struct AlertRequest {
    bars: Vec<Kline>,
    now_ms: i64,
    as_of_ms: Option<i64>,
    replay: bool,
}

struct AlertResponse {
    events: Vec<AlertEvent>,
    failure: Option<ScriptFailure>,
}

/// Handle to a dedicated thread that owns the interpreter (`Interpreter` is single-threaded).
pub struct MqlAlertRun {
    requests: Option<mpsc::Sender<AlertRequest>>,
    responses: mpsc::Receiver<AlertResponse>,
    failure: Option<ScriptFailure>,
}

impl MqlAlertRun {
    pub fn new(
        source: &str,
        libraries: &BTreeMap<String, String>,
        inputs: HashMap<String, InputValue>,
        symbol: SymbolInfo,
        timeframe: Timeframe,
    ) -> Result<Self, ScriptFailure> {
        let source = source.to_owned();
        let libraries = libraries.clone();
        let (ready_sender, ready_receiver) = mpsc::channel::<Result<(), ScriptFailure>>();
        let (request_sender, request_receiver) = mpsc::channel::<AlertRequest>();
        let (response_sender, response_receiver) = mpsc::channel::<AlertResponse>();
        std::thread::Builder::new()
            .name("mql-alert-run".into())
            .spawn(move || {
                let state = MqlAlertState::new(&source, &libraries, inputs, symbol, timeframe);
                let mut state = match state {
                    Ok(state) => {
                        if ready_sender.send(Ok(())).is_err() {
                            return;
                        }
                        state
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                while let Ok(request) = request_receiver.recv() {
                    let events = state.advance(
                        &request.bars,
                        request.now_ms,
                        request.as_of_ms,
                        request.replay,
                    );
                    let failure = state.failure();
                    if response_sender
                        .send(AlertResponse {
                            events,
                            failure: failure.clone(),
                        })
                        .is_err()
                    {
                        break;
                    }
                    if failure.is_some() {
                        break;
                    }
                }
            })
            .map_err(|_| {
                ScriptFailure::Runtime(Diagnostic::error(
                    "MQL9999",
                    degenview_pine::DiagnosticCategory::Runtime,
                    "The MQL5 alert worker could not start.",
                    degenview_pine::SourceRange::ZERO,
                ))
            })?;
        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(Self {
                requests: Some(request_sender),
                responses: response_receiver,
                failure: None,
            }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(worker_stopped()),
        }
    }

    pub fn failure(&self) -> Option<ScriptFailure> {
        self.failure.clone()
    }

    pub fn advance(
        &mut self,
        bars: &[Kline],
        now_ms: i64,
        as_of_ms: Option<i64>,
        replay: bool,
    ) -> Vec<AlertEvent> {
        if self.failure.is_some() {
            return Vec::new();
        }
        let Some(sender) = &self.requests else {
            return Vec::new();
        };
        if sender
            .send(AlertRequest {
                bars: bars.to_vec(),
                now_ms,
                as_of_ms,
                replay,
            })
            .is_err()
        {
            self.failure = Some(worker_stopped());
            return Vec::new();
        }
        match self.responses.recv() {
            Ok(response) => {
                if let Some(failure) = response.failure {
                    self.failure = Some(failure);
                }
                response.events
            }
            Err(_) => {
                self.failure = Some(worker_stopped());
                Vec::new()
            }
        }
    }
}

fn worker_stopped() -> ScriptFailure {
    ScriptFailure::Runtime(Diagnostic::error(
        "MQL9999",
        degenview_pine::DiagnosticCategory::Runtime,
        "The MQL5 alert worker stopped unexpectedly.",
        degenview_pine::SourceRange::ZERO,
    ))
}

fn library_source(libraries: &BTreeMap<String, String>, path: &str) -> Option<String> {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())?;
    libraries.get(name).cloned().or_else(|| {
        libraries
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, source)| source.clone())
    })
}

struct MqlAlertHost {
    bars: Vec<Bar>,
    other_bars: Arc<HashMap<i32, Vec<Bar>>>,
    symbol: String,
    period: i32,
    digits: i32,
    point: f64,
    now_ms: i64,
    info: SymbolInfo,
    custom_files: Arc<BTreeMap<String, String>>,
}

impl MqlAlertHost {
    fn symbol_matches(&self, symbol: &str) -> bool {
        symbol.is_empty() || symbol == self.symbol
    }
}

impl Host for MqlAlertHost {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }
    fn tick_ms(&self) -> i64 {
        super::session::monotonic_ms()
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
    fn custom_indicator_file(&self, path: &str) -> Option<String> {
        library_source(&self.custom_files, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Kline;

    fn bars(count: usize, _closed: bool) -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                open_time: index as i64 * 3_600_000,
                close_time: (index as i64 + 1) * 3_600_000 - 1,
                open: 100.0 + index as f64,
                high: 101.0 + index as f64,
                low: 99.0 + index as f64,
                close: 100.5 + index as f64,
                volume: 10.0,
            })
            .collect()
    }

    const ALERT_INDICATOR: &str = r#"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    Out[0] = close[rates_total - 1];
    if(prev_calculated < rates_total) Alert("bar ", rates_total);
    return rates_total;
}
"#;

    fn symbol() -> SymbolInfo {
        SymbolInfo {
            ticker: "TEST".into(),
            min_tick: Some(0.0001),
            ..SymbolInfo::default()
        }
    }

    #[test]
    fn history_warmup_is_silent_and_later_bars_emit_alerts() {
        let mut run = MqlAlertRun::new(
            ALERT_INDICATOR,
            &BTreeMap::new(),
            HashMap::new(),
            symbol(),
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert!(run.advance(&bars(1, false), 1_000, None, false).is_empty());
        let events = run.advance(&bars(2, false), 2_000, None, false);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].message, "bar 2");
        assert_eq!(events[0].kind, PineAlertSignalKind::AlertCall);
        assert!(events[0].is_realtime);
        assert!(run.failure().is_none());
    }

    #[test]
    fn mql_alert_applies_input_overrides_and_reports_compile_errors() {
        let source = r#"
#property indicator_chart_window
input string Tag = "default";
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    Alert(Tag, " ", rates_total);
    return rates_total;
}
"#;
        let inputs = HashMap::from([("Tag".to_owned(), InputValue::String("custom".to_owned()))]);
        let mut run = MqlAlertRun::new(
            source,
            &BTreeMap::new(),
            inputs,
            symbol(),
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert!(run.advance(&bars(1, false), 1_000, None, false).is_empty());
        let events = run.advance(&bars(2, false), 2_000, None, false);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].message, "custom 2");
        assert!(matches!(
            MqlAlertRun::new(
                "int Broken( {",
                &BTreeMap::new(),
                HashMap::new(),
                symbol(),
                Timeframe::HOUR_1,
            ),
            Err(ScriptFailure::Compile(_))
        ));
    }

    #[test]
    fn included_alert_code_resolves_and_replays_are_silent() {
        let source = r#"
#include "Alerts.mqh"
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    if(prev_calculated < rates_total) Announce(rates_total);
    return rates_total;
}
"#;
        let libraries = BTreeMap::from([(
            "Alerts.mqh".to_owned(),
            "void Announce(int count) { Alert(\"included \", count); }\n".to_owned(),
        )]);
        let mut run = MqlAlertRun::new(
            source,
            &libraries,
            HashMap::new(),
            symbol(),
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert!(run.advance(&bars(1, false), 1_000, None, false).is_empty());
        assert!(run.advance(&bars(2, false), 2_000, None, true).is_empty());
        let events = run.advance(&bars(3, false), 3_000, None, false);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].message, "included 3");
    }

    #[test]
    fn multi_timeframe_alert_runs_end_to_end_on_fetched_series() {
        let source = r#"
#property indicator_chart_window
int h4;
int OnInit()
{
    h4 = iRSI(_Symbol, PERIOD_H4, 3, PRICE_CLOSE);
    return h4 == INVALID_HANDLE ? INIT_FAILED : INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    double values[];
    if(CopyBuffer(h4, 0, 0, 1, values) > 0 && prev_calculated < rates_total)
        Alert("h4 ", DoubleToString(values[0], 1));
    return rates_total;
}
"#;
        let symbol = SymbolInfo {
            ticker: "BTCUSDT".into(),
            ticker_id: "BINANCE:BTCUSDT".into(),
            ..SymbolInfo::default()
        };
        let mut state = MqlAlertState::new(
            source,
            &BTreeMap::new(),
            HashMap::new(),
            symbol,
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert_eq!(
            state.other_timeframes.wanted_timeframes(),
            &[(16_388, Timeframe::HOUR_4)]
        );
        state
            .other_timeframes
            .refresh_with(|source, symbol, timeframe, limit| {
                assert_eq!(source, degenview_market_core::DataSource::Binance);
                assert_eq!(symbol, "BTCUSDT");
                assert_eq!(timeframe, Timeframe::HOUR_4);
                assert_eq!(limit, 1_000);
                Ok((0..20)
                    .map(|index| Kline {
                        open_time: index as i64 * 4 * 3_600_000,
                        close_time: (index as i64 + 1) * 4 * 3_600_000 - 1,
                        open: 100.0 + index as f64,
                        high: 101.0 + index as f64,
                        low: 99.0 + index as f64,
                        close: 100.5 + index as f64,
                        volume: 10.0,
                    })
                    .collect())
            });
        assert!(
            state
                .advance(&bars(1, false), 1_000, None, false)
                .is_empty()
        );
        let events = state.advance(&bars(2, false), 2_000, None, false);
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(events[0].message.starts_with("h4 "), "{events:?}");
        assert!(state.failure().is_none());
    }
}
