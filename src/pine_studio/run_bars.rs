//! The bars a debugging session, a profile or the assistant runs the script on: the preview
//! chart's, or for the editor docked in a chart tab the focused chart's.

use super::debug::DebugFeed;
use crate::host::pine::chart::candles_fingerprint;
use crate::model::ChartType;
use crate::model::chart::synthetic::Construction;
use crate::ui::ChartCard;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::{ChartTheme, InputValue};
use degenview_pine::inputs::values::InputValues;
use std::collections::HashMap;

/// A chart's bars, borrowed from whoever holds them.
pub struct RunBars<'a> {
    pub ticker: &'a str,
    pub source: DataSource,
    pub timeframe: Timeframe,
    pub chart_type: ChartType,
    pub session: SessionMode,
    /// The bars the chart's scripts run over: built ones for a price-based type.
    pub candles: &'a [Kline],
    pub inputs: &'a InputValues,
    /// Open times of the first and last candle the chart shows.
    pub visible_range: Option<(i64, i64)>,
    pub theme: ChartTheme,
    /// The newest open time a replay lets the chart show, `None` outside one.
    pub replay: Option<i64>,
    /// How a price-based type builds its bars.
    pub construction: Option<Construction>,
    /// Where the history starts; `None` for a line, which is a window that slides with every
    /// answer.
    pub history: Option<u64>,
}

/// What the tab hands the docked editor of its focused chart, every frame it asks.
pub struct ChartBars<'a> {
    pub ticker: &'a str,
    pub source: DataSource,
    pub timeframe: Timeframe,
    pub chart_type: ChartType,
    pub session: SessionMode,
    pub candles: &'a [Kline],
    pub visible_range: Option<(i64, i64)>,
    pub theme: ChartTheme,
    pub replay: Option<i64>,
    pub construction: Option<Construction>,
    /// The market's first candle, which a price-based type's first bar is built from.
    pub first: Option<&'a Kline>,
}

/// [`ChartBars`] as the docked editor keeps them: the candles are copied only when they change.
pub(super) struct HeldBars {
    ticker: String,
    source: DataSource,
    timeframe: Timeframe,
    chart_type: ChartType,
    session: SessionMode,
    candles: Vec<Kline>,
    fingerprint: u64,
    inputs: InputValues,
    visible_range: Option<(i64, i64)>,
    theme: ChartTheme,
    replay: Option<i64>,
    construction: Option<Construction>,
    history: Option<u64>,
}

impl HeldBars {
    /// `bars` with the inputs the script runs on there, reusing the candles `previous` holds.
    pub(super) fn take(previous: Option<Self>, bars: ChartBars<'_>, inputs: InputValues) -> Self {
        let fingerprint = candles_fingerprint(bars.candles);
        let candles = previous
            .filter(|held| held.fingerprint == fingerprint)
            .map_or_else(|| bars.candles.to_vec(), |held| held.candles);
        Self {
            ticker: bars.ticker.to_owned(),
            source: bars.source,
            timeframe: bars.timeframe,
            chart_type: bars.chart_type,
            session: bars.session,
            candles,
            fingerprint,
            inputs,
            visible_range: bars.visible_range,
            theme: bars.theme,
            replay: bars.replay,
            construction: bars.construction,
            history: bars
                .first
                .filter(|_| !bars.source.is_line_chart())
                .map(|first| candles_fingerprint(std::slice::from_ref(first))),
        }
    }

    pub(super) fn view(&self) -> RunBars<'_> {
        RunBars {
            ticker: &self.ticker,
            source: self.source,
            timeframe: self.timeframe,
            chart_type: self.chart_type,
            session: self.session,
            candles: &self.candles,
            inputs: &self.inputs,
            visible_range: self.visible_range,
            theme: self.theme,
            replay: self.replay,
            construction: self.construction,
            history: self.history,
        }
    }
}

/// What was chosen for a run, besides the script's text: the market and timeframe, how far back the
/// history goes, where a replay has got to, the inputs and, for a script that reads them, the
/// chart's colours and the visible range. The market moving on is not part of it: ticks, a candle
/// closing and new candles leave a profile current. It is `Copy` and made without allocating, because the Pine editor asks for it
/// every frame while the profiler is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunIdentity {
    history: Option<u64>,
    market: u64,
    construction: Option<Construction>,
    theme: Option<ChartTheme>,
    inputs: u64,
    shown: Option<Shown>,
    replay: Option<i64>,
}

/// What of the bars the chart shows: the newest so many, which stays so as candles arrive, or a
/// stretch of the past.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shown {
    Newest(usize),
    Past(i64, i64),
}

#[cfg(test)]
impl RunIdentity {
    /// Some identity, for a test that needs a key and not what it describes.
    pub(crate) fn for_test() -> Self {
        Self {
            history: None,
            market: 0,
            construction: None,
            theme: None,
            inputs: 0,
            shown: None,
            replay: None,
        }
    }
}

/// The inputs as one number, whatever order the map holds them in: each entry hashes by itself and
/// the results are added.
fn inputs_fingerprint(inputs: &HashMap<String, InputValue>) -> u64 {
    use std::hash::{Hash, Hasher};
    inputs
        .iter()
        .map(|(name, value)| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            name.hash(&mut hasher);
            match value {
                InputValue::Int(value) => (0u8, *value).hash(&mut hasher),
                InputValue::Float(value) => (1u8, value.to_bits()).hash(&mut hasher),
                InputValue::Bool(value) => (2u8, *value).hash(&mut hasher),
                InputValue::String(value) => (3u8, value).hash(&mut hasher),
                InputValue::Color(value) => (4u8, *value).hash(&mut hasher),
                InputValue::Source(value) => (5u8, value).hash(&mut hasher),
            }
            hasher.finish()
        })
        .fold(0u64, u64::wrapping_add)
}

impl RunBars<'_> {
    /// What the bars are, cheaply: how many, and the first and last open times.
    pub fn bar_key(&self) -> Option<(usize, i64, i64)> {
        Some((
            self.candles.len(),
            self.candles.first()?.open_time,
            self.candles.last()?.open_time,
        ))
    }

    /// The calendar the bars follow.
    pub fn calendar(&self) -> degenview_market_core::market::bucket::Calendar {
        degenview_market_core::market::bucket::Calendar {
            grid: self.source.session_grid(self.ticker, self.session),
            timeframe: self.timeframe,
        }
    }

    /// The open times of the bars, oldest first.
    pub fn open_times(&self) -> Vec<i64> {
        self.candles.iter().map(|bar| bar.open_time).collect()
    }

    fn shown(&self) -> Option<Shown> {
        let (left, right) = self.visible_range?;
        let newest = self.candles.last()?.open_time;
        Some(if right >= newest {
            let before = self.candles.partition_point(|bar| bar.open_time < left);
            Shown::Newest(self.candles.len() - before)
        } else {
            Shown::Past(left, right)
        })
    }

    /// What a profile of `source_text` has to be of, besides the text, to be current now. The
    /// visible range and the chart's colours are part of it only for a script that reads them, as
    /// for the chart's own runs.
    pub fn identity(&self, source_text: &str) -> RunIdentity {
        use std::hash::{Hash, Hasher};
        let mut market = std::collections::hash_map::DefaultHasher::new();
        self.ticker.hash(&mut market);
        self.source.hash(&mut market);
        self.timeframe.label().hash(&mut market);
        std::mem::discriminant(&self.chart_type).hash(&mut market);
        std::mem::discriminant(&self.session).hash(&mut market);
        RunIdentity {
            history: self.history,
            market: market.finish(),
            construction: self.construction,
            theme: crate::host::pine::chart::reads_chart_colors(source_text).then_some(self.theme),
            inputs: inputs_fingerprint(self.inputs),
            shown: crate::host::pine::chart::reads_visible_range(source_text)
                .then(|| self.shown())
                .flatten(),
            replay: self.replay,
        }
    }

    /// The bars as a debugging session receives them: frozen, with the symbol and inputs the
    /// script runs on now. `None` until there are candles.
    pub fn feed(&self, now_ms: i64) -> Option<DebugFeed> {
        if self.candles.is_empty() {
            return None;
        }
        Some(DebugFeed {
            bars: self.candles.to_vec(),
            symbol: ChartCard::symbol_info_on(
                self.ticker,
                self.source,
                self.chart_type,
                self.session,
            ),
            inputs: self.inputs.clone(),
            now_ms,
            visible_range: self.visible_range,
            theme: self.theme,
            timeframe: Some(self.timeframe),
            label: format!("{} · {}", self.ticker, self.timeframe.label()),
        })
    }
}
