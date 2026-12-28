//! Other-timeframe bars for MQL5 indicators on a chart or in a saved alert.
//!
//! A script's standard `PERIOD_*` references (and timeframe input overrides) are discovered from
//! the source and its includes, then fetched for the chart/alert's own symbol. Fetched series are
//! cached briefly so a live worker does not ask the provider on every tick.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use degenview_mql::runtime::Bar;
use degenview_pine::compiler::program::{InputValue, SymbolInfo};

/// Bars handed to MQL scripts. The chart can warm ten thousand bars, but interpreting long
/// histories on every live tick is slow; outputs are rebased onto the chart's bars by `BarMap`.
pub(super) const MQL_HISTORY_BARS: usize = 1_000;

/// How long another-timeframe bars are reused before a worker asks the provider again.
const OTHER_TIMEFRAMES_REFRESH: Duration = Duration::from_secs(30);

/// `_Period` for a chart's interval, in MQL5's encoding: minutes as their number, and hours, weeks
/// and months flagged in the high bits. An interval MT5 does not have (45 minutes, a year) gets
/// its own code in the same scheme, never a standard one, so `PERIOD_H1` still means one hour.
/// Seconds use a flag MT5 leaves free; a chart with no interval of time (ticks, ranges) is 0.
pub(super) fn mql_period(timeframe: Option<Timeframe>, bar_seconds: Option<f64>) -> i32 {
    const SECONDS: i32 = 0x2000;
    const HOURS: i32 = 0x4000;
    const WEEKS: i32 = 0x8000;
    const MONTHS: i32 = 0xC000;
    let of_minutes = |minutes: i32| {
        if minutes % 60 == 0 {
            HOURS | (minutes / 60)
        } else {
            minutes
        }
    };
    if let Some(timeframe) = timeframe {
        let count = i32::from(timeframe.count());
        return match timeframe.unit() {
            TimeUnit::Second => SECONDS | count,
            TimeUnit::Minute => of_minutes(count),
            TimeUnit::Hour => HOURS | count,
            TimeUnit::Day => HOURS | (count * 24),
            TimeUnit::Week => WEEKS | count,
            TimeUnit::Month => MONTHS | count,
        };
    }
    match bar_seconds.map_or(0, |seconds| seconds.round() as i64) {
        seconds @ 1..60 => SECONDS | seconds as i32,
        604_800 => WEEKS | 1,
        2_592_000 => MONTHS | 1,
        seconds if seconds >= 60 => of_minutes((seconds / 60) as i32),
        _ => 0,
    }
}

/// The chart timeframe for an MQL5 standard timeframe constant name.
pub(super) fn timeframe_for_mql_name(name: &str) -> Option<Timeframe> {
    Some(match name {
        "PERIOD_M1" => Timeframe::MINUTE_1,
        "PERIOD_M2" => Timeframe::MINUTE_2,
        "PERIOD_M3" => Timeframe::MINUTE_3,
        "PERIOD_M4" => Timeframe::new(4, TimeUnit::Minute).ok()?,
        "PERIOD_M5" => Timeframe::MINUTE_5,
        "PERIOD_M6" => Timeframe::new(6, TimeUnit::Minute).ok()?,
        "PERIOD_M10" => Timeframe::MINUTE_10,
        "PERIOD_M12" => Timeframe::new(12, TimeUnit::Minute).ok()?,
        "PERIOD_M15" => Timeframe::MINUTE_15,
        "PERIOD_M20" => Timeframe::new(20, TimeUnit::Minute).ok()?,
        "PERIOD_M30" => Timeframe::MINUTE_30,
        "PERIOD_H1" => Timeframe::HOUR_1,
        "PERIOD_H2" => Timeframe::HOUR_2,
        "PERIOD_H3" => Timeframe::HOUR_3,
        "PERIOD_H4" => Timeframe::HOUR_4,
        "PERIOD_H6" => Timeframe::HOUR_6,
        "PERIOD_H8" => Timeframe::HOUR_8,
        "PERIOD_H12" => Timeframe::HOUR_12,
        "PERIOD_D1" => Timeframe::DAY_1,
        "PERIOD_W1" => Timeframe::WEEK_1,
        "PERIOD_MN1" => Timeframe::MONTH_1,
        _ => return None,
    })
}

/// The chart timeframe for an MQL5 timeframe constant value, or none for an unsupported value.
pub(super) fn timeframe_of_mql_period(period: i32) -> Option<Timeframe> {
    Some(match period {
        1 => Timeframe::MINUTE_1,
        2 => Timeframe::MINUTE_2,
        3 => Timeframe::MINUTE_3,
        4 => Timeframe::new(4, TimeUnit::Minute).ok()?,
        5 => Timeframe::MINUTE_5,
        6 => Timeframe::new(6, TimeUnit::Minute).ok()?,
        10 => Timeframe::MINUTE_10,
        12 => Timeframe::new(12, TimeUnit::Minute).ok()?,
        15 => Timeframe::MINUTE_15,
        20 => Timeframe::new(20, TimeUnit::Minute).ok()?,
        30 => Timeframe::MINUTE_30,
        16385 => Timeframe::HOUR_1,
        16386 => Timeframe::HOUR_2,
        16387 => Timeframe::HOUR_3,
        16388 => Timeframe::HOUR_4,
        16390 => Timeframe::HOUR_6,
        16392 => Timeframe::HOUR_8,
        16396 => Timeframe::HOUR_12,
        16408 => Timeframe::DAY_1,
        32769 => Timeframe::WEEK_1,
        49153 => Timeframe::MONTH_1,
        _ => return None,
    })
}

pub(super) fn source_of_symbol(info: &SymbolInfo) -> Option<DataSource> {
    let (ticker_id, _) = crate::model::chart::session_choice::split(&info.ticker_id);
    let (slug, _) = ticker_id.split_once(':')?;
    DataSource::from_watchlist_slug(slug)
}

fn collect_timeframes_from_text(text: &str, out: &mut Vec<i32>) {
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if let Some(timeframe) = timeframe_for_mql_name(token) {
            out.push(mql_period(Some(timeframe), None));
        }
    }
}

fn collect_timeframes_from_source(
    text: &str,
    include: &mut impl FnMut(&str) -> Option<String>,
    out: &mut Vec<i32>,
    visited: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 16 {
        return;
    }
    collect_timeframes_from_text(text, out);
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("#include") else {
            continue;
        };
        let rest = rest.trim();
        let name = if let Some(inner) = rest.strip_prefix('"') {
            inner.split('"').next()
        } else if let Some(inner) = rest.strip_prefix('<') {
            inner.split('>').next()
        } else {
            None
        };
        let Some(name) = name else {
            continue;
        };
        if !visited.insert(name.to_ascii_lowercase()) {
            continue;
        }
        if let Some(included) = include(name) {
            collect_timeframes_from_source(&included, include, out, visited, depth + 1);
        }
    }
}

/// Timeframes another series in the script reads: period constants in the source/includes and
/// stored input overrides that carry a timeframe constant. The current timeframe is omitted.
pub(super) fn requested_timeframes(
    source_text: &str,
    mut include: impl FnMut(&str) -> Option<String>,
    inputs: &HashMap<String, InputValue>,
    current_period: i32,
) -> Vec<(i32, Timeframe)> {
    let mut codes = Vec::new();
    let mut visited = HashSet::new();
    collect_timeframes_from_source(source_text, &mut include, &mut codes, &mut visited, 0);
    for value in inputs.values() {
        if let InputValue::Int(code) = value
            && timeframe_of_mql_period(*code as i32).is_some()
        {
            codes.push(*code as i32);
        }
    }
    codes.sort_unstable();
    codes.dedup();
    codes
        .into_iter()
        .filter(|code| *code != current_period)
        .filter_map(|code| timeframe_of_mql_period(code).map(|timeframe| (code, timeframe)))
        .collect()
}

pub(super) fn engine_bar(bar: &Kline) -> Bar {
    Bar {
        time: bar.open_time / 1000,
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        tick_volume: bar.volume.max(0.0) as i64,
        real_volume: 0,
        spread: 0,
    }
}

/// Other-timeframe bars fetched for the script's `iMA`/`iRSI`/... calls on the host's own market.
pub(super) struct OtherTimeframes {
    source: Option<DataSource>,
    symbol: String,
    wanted: Vec<(i32, Timeframe)>,
    bars: Arc<HashMap<i32, Vec<Bar>>>,
    refreshed_at: Option<Instant>,
}

impl OtherTimeframes {
    pub(super) fn new(
        source_text: &str,
        include: impl FnMut(&str) -> Option<String>,
        inputs: &HashMap<String, InputValue>,
        symbol: &SymbolInfo,
        current_period: i32,
    ) -> Self {
        let source = source_of_symbol(symbol);
        let wanted = if source.is_some() {
            requested_timeframes(source_text, include, inputs, current_period)
        } else {
            Vec::new()
        };
        Self {
            source,
            symbol: symbol.ticker.clone(),
            wanted,
            bars: Arc::default(),
            refreshed_at: None,
        }
    }

    pub(super) fn bars(&self) -> Arc<HashMap<i32, Vec<Bar>>> {
        Arc::clone(&self.bars)
    }

    #[cfg(test)]
    pub(super) fn wanted_timeframes(&self) -> &[(i32, Timeframe)] {
        &self.wanted
    }

    pub(super) fn refresh(&mut self) {
        if self.source.is_none() || self.wanted.is_empty() {
            return;
        }
        if self
            .refreshed_at
            .is_some_and(|at| at.elapsed() < OTHER_TIMEFRAMES_REFRESH)
        {
            return;
        }
        self.refresh_with(|source, symbol, timeframe, limit| {
            crate::service::fetch_klines(source, symbol, timeframe, limit)
        });
    }

    pub(super) fn refresh_with(
        &mut self,
        mut fetch: impl FnMut(DataSource, &str, Timeframe, u32) -> Result<Vec<Kline>, ProviderError>,
    ) {
        let Some(source) = self.source else {
            return;
        };
        let mut map = (*self.bars).clone();
        let mut fetched_any = false;
        for &(period, timeframe) in &self.wanted {
            if let Ok(klines) = fetch(source, &self.symbol, timeframe, MQL_HISTORY_BARS as u32) {
                let skip = klines.len().saturating_sub(MQL_HISTORY_BARS);
                let bars = klines[skip..].iter().map(engine_bar).collect();
                map.insert(period, bars);
                fetched_any = true;
            }
        }
        if fetched_any || self.refreshed_at.is_none() {
            self.bars = Arc::new(map);
        }
        self.refreshed_at = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use degenview_market_core::{DataSource, Kline, Timeframe};
    use degenview_pine::compiler::program::{InputValue, SymbolInfo};

    use super::{OtherTimeframes, mql_period, requested_timeframes, timeframe_of_mql_period};
    use degenview_market_core::TimeUnit;

    fn config_parts() -> (
        String,
        HashMap<String, String>,
        HashMap<String, InputValue>,
        SymbolInfo,
        i32,
    ) {
        let files = HashMap::from([(
            "Deps.mqh".to_owned(),
            "int h = iMA(_Symbol, PERIOD_H4, 14, 0, MODE_EMA, PRICE_CLOSE);\n".to_owned(),
        )]);
        let source = "#include \"Deps.mqh\"\nint a = iMA(_Symbol, PERIOD_M15, 14, 0, MODE_EMA, PRICE_CLOSE);\nint b = iMA(_Symbol, PERIOD_CURRENT, 14, 0, MODE_EMA, PRICE_CLOSE);\n".to_owned();
        let inputs = HashMap::from([("TF".to_owned(), InputValue::Int(16_388))]);
        let symbol = SymbolInfo {
            ticker: "BTCUSDT".into(),
            ticker_id: "BINANCE:BTCUSDT".into(),
            ..SymbolInfo::default()
        };
        (source, files, inputs, symbol, 16_385)
    }

    #[test]
    fn a_chart_interval_never_reports_another_intervals_period() {
        let period = |count, unit| mql_period(Timeframe::new(count, unit).ok(), None);
        for (count, unit) in [
            (45, TimeUnit::Minute),
            (45, TimeUnit::Second),
            (2, TimeUnit::Day),
            (3, TimeUnit::Month),
        ] {
            assert_eq!(
                timeframe_of_mql_period(period(count, unit)),
                None,
                "{count}"
            );
        }
        assert_eq!(period(60, TimeUnit::Minute), 16_385);
        assert_eq!(period(1, TimeUnit::Day), 16_408);
        assert_eq!(period(1, TimeUnit::Month), 49_153);
        assert_eq!(
            mql_period(None, Some(2_700.0)),
            period(45, TimeUnit::Minute)
        );
        assert_eq!(mql_period(None, None), 0);
    }

    #[test]
    fn other_timeframes_are_collected_from_source_includes_and_inputs() {
        let (source, files, inputs, _symbol, current) = config_parts();
        let include = |name: &str| {
            files.get(name).filter(|_| false).cloned().or_else(|| {
                files
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, source)| source.clone())
            })
        };
        assert_eq!(
            requested_timeframes(&source, include, &inputs, current),
            vec![(15, Timeframe::MINUTE_15), (16_388, Timeframe::HOUR_4)]
        );
    }

    #[test]
    fn other_timeframe_fetch_fills_the_other_series() {
        let (source, files, inputs, symbol, current) = config_parts();
        let include = |name: &str| {
            files
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, source)| source.clone())
        };
        let mut other = OtherTimeframes::new(&source, include, &inputs, &symbol, current);
        let mut calls = Vec::new();
        other.refresh_with(|source, symbol, timeframe, limit| {
            calls.push((source, symbol.to_owned(), timeframe, limit));
            Ok(vec![Kline {
                open_time: 0,
                close_time: timeframe.nominal_ms() - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: timeframe.nominal_ms() as f64,
                volume: 1.0,
            }])
        });
        assert_eq!(
            calls,
            vec![
                (
                    DataSource::Binance,
                    "BTCUSDT".to_owned(),
                    Timeframe::MINUTE_15,
                    1_000
                ),
                (
                    DataSource::Binance,
                    "BTCUSDT".to_owned(),
                    Timeframe::HOUR_4,
                    1_000
                ),
            ]
        );
        let bars = other.bars();
        assert_eq!(
            bars.get(&15).map(|bars| bars[0].close),
            Some(Timeframe::MINUTE_15.nominal_ms() as f64)
        );
        assert_eq!(bars.get(&16_388).map(Vec::len), Some(1));
    }
}
