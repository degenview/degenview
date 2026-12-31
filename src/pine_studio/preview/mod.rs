//! The preview chart: the market and timeframe the script is tried on, the candle fetch, refresh
//! and older history, the debounced apply and the stale-output handling. Ported from
//! `ScriptPreviewViewModel`, `ScriptPreviewPane` and `ScriptPreviewMarketPicker`.
//!
//! The preview never raises alerts: it only ever calls `ChartCard::set_pine_source`, which runs
//! the script for drawing, never the alert path.

use super::inputs::InputsStore;
use crate::model::pine::script::ScriptType;
use crate::service::work_queue::Pending;
use crate::store::SharedStore;
use crate::ui::chart::symbol_picker::SymbolPicker;
use crate::ui::pine::settings_popover::PineSettingsPopover;
use crate::ui::{ChartCard, CrosshairInfo};
use crate::workspace::StockListings;
use degenview_market::error::ProviderError;
use degenview_market_core::market::history::OlderHistory;
use degenview_market_core::{DataSource, InstrumentId, Kline, Listing, Timeframe};
use degenview_pine::compiler::program::InputSchema;
use degenview_pine::inputs::values::InputValues;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub(super) mod chart;
mod fetch;
mod header;
mod history;
pub(super) mod market_picker;
mod settings;
mod source;
mod state;

pub(super) use history::{BacktestRange, Coverage};

const MARKET_KEY: &str = "scriptPreview.market";
const TIMEFRAME_KEY: &str = "scriptPreview.timeRange";
const CANDLE_KEY: &str = "scriptPreview.candleCount";
const YZOOM_KEY: &str = "scriptPreview.yZoom";
const RANGE_KEY: &str = "scriptPreview.range";
/// Quiet time after the last keystroke before the chart takes the new source.
const APPLY_DELAY: Duration = Duration::from_millis(350);
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

/// The newest candles asked for by each fetch, and the whole of the shortest range; what a longer
/// range wants before them is paged in.
const CANDLE_LIMIT: u32 = 500;

/// A market the preview can chart: any a script runs on ([`DataSource::takes_indicators`]).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PreviewMarket {
    /// The symbol as the chart takes it (a search result's `full_symbol`).
    pub ticker: String,
    pub source: DataSource,
}

impl PreviewMarket {
    pub fn default_market() -> Self {
        Self {
            ticker: "BTCUSDT".to_owned(),
            source: DataSource::Binance,
        }
    }

    fn title(&self) -> String {
        self.source.display_symbol(&self.ticker)
    }
}

pub struct PreviewState {
    shared: Option<SharedStore>,
    market: PreviewMarket,
    timeframe: Timeframe,
    candles: Vec<Kline>,
    /// `candles_fingerprint(&candles)`, made when the candles are replaced and not every frame.
    candles_fingerprint: u64,
    loading: bool,
    error: Option<ProviderError>,
    inbox: Option<Pending<Result<Vec<Kline>, ProviderError>>>,
    last_fetch: Option<Instant>,
    /// How often the user's series had been rewritten when the last fetch was asked, and when the
    /// candles held were taken.
    asked_restated: u64,
    candles_restated: u64,
    /// The feed revision noted when the last fetch was asked, and that of the candles held.
    asked_feed: u64,
    candles_feed: Option<u64>,
    /// What the candles on screen were fetched for.
    fetched_for: Option<(PreviewMarket, Timeframe)>,
    range: BacktestRange,
    older: OlderHistory,
    backfill: Option<history::Backfill>,
    card: ChartCard,
    /// The default chart template the card was last given, to restyle it when the choice or the
    /// template changes (see `follow_default_look`).
    followed_look:
        Option<std::sync::Arc<crate::store::chart::template::default_look::DefaultTemplate>>,
    script_id: Option<String>,
    script_type: Option<ScriptType>,
    /// The editor text last seen, and when it last changed.
    latest_source: Option<String>,
    changed_at: Option<Instant>,
    applied_source: Option<String>,
    stale: bool,
    compile_failed: bool,
    drawn_this_frame: bool,
    market_picker: SymbolPicker,
    saved_zoom: (usize, f64),
    script_title: Option<String>,
    pub(super) input_schema: InputSchema,
    pub(super) input_values: InputValues,
    inputs_store: InputsStore,
    inputs_dirty_at: Option<Instant>,
    /// The chart is waiting for a click on a candle, to stop the debugger at its bar.
    picking_bar: bool,
    /// The candle that was clicked (its open time, ms), until the debugger takes it.
    picked_bar: Option<i64>,
    /// The chart is waiting for a drag over bars, to list their log messages.
    picking_range: bool,
    /// The bars that were dragged over (open times, ms), until the Logs tab takes them.
    picked_range: Option<(i64, i64)>,
    /// The crosshair the pointer left on the chart last frame, which this one draws.
    crosshair: Option<CrosshairInfo>,
    /// The script's Inputs and Style popover, opened from its legend row.
    settings: Option<PineSettingsPopover>,
    /// The company names of stock markets, for the header.
    listings: StockListings,
}

fn inputs_path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::paths::data_dir().map(|dir| dir.join("script_preview_inputs.json"))
}

/// What the toolbar shows of the preview chart: its market, the timeframe, and where the candles
/// come from.
pub(super) struct Summary {
    pub title: String,
    pub timeframe: Timeframe,
    pub listing: Listing,
    pub range: BacktestRange,
}

impl PreviewState {
    /// The chart is on screen this frame (the toolbar's market and timeframe act on it).
    pub(super) fn mark_drawn(&mut self) {
        self.drawn_this_frame = true;
    }

    pub(super) fn summary(&self) -> Summary {
        Summary {
            title: self.market.title(),
            timeframe: self.timeframe,
            listing: InstrumentId::new(self.market.source, self.market.ticker.as_str()).listing(),
            range: self.range,
        }
    }
}

#[cfg(test)]
mod tests;
