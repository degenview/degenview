//! One chart's market data: what it holds, how it fetches, and how older history is paged in.

pub(in crate::workspace) mod collection;
pub(in crate::workspace) mod context;
mod drawing_sets;
pub(in crate::workspace) mod extended;
pub(in crate::workspace) mod listing;
pub(in crate::workspace) mod live;
pub(in crate::workspace) mod settings;
pub(in crate::workspace) mod snapshot;
pub(in crate::workspace) mod symbol_picker;

use super::PersistedChart;
use crate::host::portfolio::card::CardRuntime;
use crate::model::chart::countdown::{Countdown, CountdownInput};
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::drawings::market::MarketDrawings;
use crate::model::overlay::OverlayList;
use crate::model::pine::bundled;
use crate::model::portfolio::card::PortfolioCard;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{Drawing, IndicatorConfig};
use crate::service::{self, preload};
use crate::ui::ReplayGap;
use crate::ui::{ChartCard, SeriesLine};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::feed::SETTLED_POLL;
use degenview_market_core::market::history::OlderHistory;
use degenview_market_core::market::live::{LiveFold, LiveMark};
use degenview_market_core::{DataSource, Kline, PmSeries, Timeframe};
use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(super) const CANDLE_LIMIT: u32 = 500;
pub(super) const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// How often a rate-limited provider (one request every few seconds) is asked again, and how long
/// it is left alone after an error rather than spending the limiter on retries.
const SLOW_REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const SLOW_RETRY_INTERVAL: Duration = Duration::from_secs(45);

/// Whether `source` gives few requests, so that a failure is not asked again at once.
pub(super) fn is_rationed(source: DataSource) -> bool {
    service::is_paced(source) || source.metered_poll(None).is_some()
}

/// A replay that leaves a chart fewer bars than this has it fetch older ones.
const REPLAY_CONTEXT: usize = 200;

/// One chart's runtime state: market data, fetch result, and view.
pub(super) struct Chart {
    pub(super) id: u64,
    pub(super) symbol: String,
    pub(super) source: DataSource,
    /// A timeframe of its own while the layout's are unlinked (see `workspace::timeframe`).
    pub(super) own_timeframe: Option<Timeframe>,
    pub(super) candles: Vec<Kline>,
    pub(super) loading: bool,
    pub(super) error: Option<ProviderError>,
    pub(super) last_fetch: Instant,
    pub(super) inbox: Option<FetchRequest>,
    /// What is known of the history behind the oldest candle, and the request for it, if any.
    pub(super) older: OlderHistory,
    pub(super) older_inbox: Option<OlderRequest>,
    pub(super) fetch_generation: Arc<AtomicU64>,
    pub(super) chart: ChartCard,
    pub(super) scale_mode: PriceScaleMode,
    pub(super) indicators: IndicatorConfig,
    /// The drawings of the market the chart shows ([`drawing_sets`]).
    pub(super) drawings: Vec<Drawing>,
    /// The drawings of the markets the chart showed before, by market key.
    pub(super) parked_drawings: MarketDrawings,
    /// The next id a drawing takes: one counter for every market, ids being unique per chart.
    pub(super) next_drawing_id: u64,
    pub(super) last_paper_quote: Option<(f64, Instant)>,
    /// Wall-clock time (epoch ms) the candles last arrived from the provider or its live feed.
    /// Paper trading stamps its quotes with this, never with the time they are read.
    pub(super) last_data_ms: Option<i64>,
    /// The timeframe the candles held were fetched for. A timeframe chosen since is not theirs
    /// until its answer arrives, and nothing counts down a bar of a length the candles are not.
    data_timeframe: Option<Timeframe>,
    /// The newest bar the live feed delivered: a refresh begun before it keeps it.
    pub(super) live: Option<LiveMark>,
    /// The live klines of the bucket forming, when the timeframe is folded from finer ones.
    pub(super) live_fold: LiveFold,
    /// Prediction markets: the choices charted together as lines, when there are several.
    pub(super) pm_series: Vec<PmSeries>,
    /// Markets compared on this chart, in visual order. Configuration only: their candles live in
    /// the workspace's `OverlayHub`. Nothing a script, alert, drawing or order reads looks here.
    pub(super) overlays: OverlayList,
    /// Provider artwork carried into watchlists without another metadata search.
    pub(super) image_url: Option<String>,
    /// A portfolio card instead of a market: `symbol` is the card's key and `source` a
    /// placeholder nothing reads. Cards never fetch, stream, trade or run scripts.
    pub(super) card: Option<PortfolioCard>,
    /// The card's own price demand and feeds, made the first frame it is drawn with an app that
    /// has portfolios (`ChartWorkspace::set_card_env`). Dropping it releases the demand.
    pub(super) card_runtime: Option<CardRuntime>,
}

/// The market a chart shows, as undo puts it back: what names it and how it is titled, never the
/// candles, which are fetched again.
pub(super) struct MarketState {
    symbol: String,
    source: DataSource,
    title: Option<String>,
    image_url: Option<String>,
    pm_series: Vec<PmSeries>,
}

/// What one fetch brought back: the candles the chart reads, and for a multi-choice prediction
/// market each choice's own history.
pub(super) struct Fetched {
    candles: Vec<Kline>,
    /// The base candles of the newest candle's bucket (see [`service::LiveCandles`]).
    bars: Vec<Kline>,
    series: Vec<(String, Vec<Kline>)>,
}

impl Fetched {
    /// The candles come from the first choice that has any; the rest only draw their lines.
    fn from_choices(
        source: DataSource,
        histories: Vec<(String, Vec<Kline>)>,
    ) -> Result<Self, ProviderError> {
        let candles = histories
            .iter()
            .find(|(_, history)| !history.is_empty())
            .map(|(_, history)| history.clone())
            .ok_or_else(|| ProviderError::new(source, ErrorKind::NoData))?;
        Ok(Self {
            candles,
            bars: Vec::new(),
            series: histories,
        })
    }
}

impl Chart {
    pub(super) fn new(
        id: u64,
        symbol: impl Into<String>,
        source: DataSource,
        timeframe: Timeframe,
        ctx: &egui::Context,
    ) -> Self {
        let mut chart = Self::blank(id, symbol, source);
        chart.fetch(timeframe, ctx);
        chart
    }

    /// A chart that has not fetched yet, for callers that set up its prediction choices first.
    fn blank(id: u64, symbol: impl Into<String>, source: DataSource) -> Self {
        Self {
            id,
            symbol: symbol.into(),
            source,
            own_timeframe: None,
            candles: Vec::new(),
            loading: false,
            error: None,
            last_fetch: Instant::now(),
            inbox: None,
            older: OlderHistory::default(),
            older_inbox: None,
            fetch_generation: Arc::new(AtomicU64::new(0)),
            chart: ChartCard::default(),
            scale_mode: PriceScaleMode::default(),
            indicators: IndicatorConfig::default(),
            drawings: Vec::new(),
            parked_drawings: MarketDrawings::default(),
            next_drawing_id: 1,
            last_paper_quote: None,
            last_data_ms: None,
            data_timeframe: None,
            live: None,
            live_fold: LiveFold::default(),
            pm_series: Vec::new(),
            overlays: OverlayList::new(),
            image_url: None,
            card: None,
            card_runtime: None,
        }
    }

    /// A portfolio card. It has no market data, so it never fetches.
    pub(super) fn portfolio_card(id: u64, card: PortfolioCard) -> Self {
        let mut chart = Self::blank(id, card.key(), DataSource::Binance);
        chart.card = Some(card);
        chart
    }

    /// Whether this is a market chart (candles, indicators, alerts, scripts) rather than a
    /// portfolio card. Every loop that reads market data skips the cards.
    pub(super) fn is_market(&self) -> bool {
        self.card.is_none()
    }

    /// Whether the source answered that it lists no such market: nothing to stream, and some
    /// venues close the whole connection that asks.
    pub(super) fn is_unlisted(&self) -> bool {
        self.error
            .as_ref()
            .is_some_and(ProviderError::is_unknown_symbol)
    }

    /// Whether indicators and scripts can be put on this chart: a market chart whose source has
    /// a price to study (not a prediction market or a CoinMarketCap gauge).
    pub(super) fn takes_indicators(&self) -> bool {
        self.is_market() && self.source.takes_indicators()
    }

    /// The name shown for the chart: an explicit display title, else its provider symbol.
    pub(super) fn display_title(&self) -> String {
        if let Some(card) = &self.card {
            return card.kind.display_title().to_owned();
        }
        self.chart
            .title()
            .map_or_else(|| self.source.display_symbol(&self.symbol), str::to_owned)
    }

    /// What the symbol picker searches for when it opens on this chart: the market's own ticker,
    /// or for a DEX pair (whose id is an address) its base token. Nothing for a market the picker
    /// does not list.
    pub(super) fn picker_query(&self) -> String {
        match self.source {
            DataSource::Binance
            | DataSource::Coinbase
            | DataSource::Okx
            | DataSource::Kraken
            | DataSource::Bybit
            | DataSource::Bitget
            | DataSource::Gate
            | DataSource::Mexc
            | DataSource::Bitvavo
            | DataSource::CoinGecko
            | DataSource::Alpaca
            | DataSource::Yahoo
            | DataSource::Oanda
            | DataSource::Tiingo => self.source.display_symbol(&self.symbol),
            DataSource::Hyperliquid if !self.source.is_opaque(&self.symbol) => {
                self.source.display_symbol(&self.symbol)
            }
            DataSource::DexScreener | DataSource::Hyperliquid => {
                self.source.base_asset(&self.display_title())
            }
            DataSource::Polymarket | DataSource::Kalshi | DataSource::CoinMarketCap => {
                String::new()
            }
        }
    }

    /// Titles a prediction market and sets the choices it draws as lines (none for a single one).
    pub(super) fn set_prediction(&mut self, title: String, series: Vec<PmSeries>) {
        self.chart.set_title(Some(title));
        self.pm_series = if series.len() > 1 { series } else { Vec::new() };
    }

    /// Applies the display metadata retained by a watchlist row.
    pub(super) fn apply_watchlist_metadata(&mut self, item: &WatchlistInstrument) {
        let source = item.instrument.source;
        self.chart.set_title(
            (source.is_opaque(&item.instrument.symbol) || source.is_prediction_market()).then(
                || {
                    item.display_name
                        .clone()
                        .unwrap_or_else(|| item.name.clone())
                },
            ),
        );
        self.image_url = item.image_url.clone();
    }

    /// Replaces the market-specific state while preserving this card's presentation settings.
    /// A market that takes no indicators leaves the chart without the ones it had.
    pub(super) fn replace_market(&mut self, item: &WatchlistInstrument) {
        let from = self.drawing_market();
        self.symbol = item.instrument.symbol.clone();
        self.source = item.instrument.source;
        self.apply_watchlist_metadata(item);
        self.clear_market_data();
        self.file_drawings(&from);
        if !self.source.takes_indicators() {
            self.indicators = IndicatorConfig::default();
            self.chart.set_pine_instances(Vec::new());
        }
    }

    /// What names this chart's market, to put back when a replacement is undone.
    pub(super) fn market_state(&self) -> MarketState {
        MarketState {
            symbol: self.symbol.clone(),
            source: self.source,
            title: self.chart.title().map(str::to_owned),
            image_url: self.image_url.clone(),
            pm_series: self.pm_series.clone(),
        }
    }

    /// Puts `state` on the chart, dropping the candles of the market it had, and returns what the
    /// chart showed. The caller reloads the candles.
    pub(super) fn swap_market(&mut self, state: MarketState) -> MarketState {
        let current = self.market_state();
        let from = self.drawing_market();
        self.symbol = state.symbol;
        self.source = state.source;
        self.chart.set_title(state.title);
        self.image_url = state.image_url;
        self.clear_market_data();
        self.file_drawings(&from);
        self.pm_series = state.pm_series;
        current
    }

    /// Drops the candles held and all that came of asking for them: they answer a market or
    /// timeframe the chart is leaving, and so do the error shown and the request still out. The
    /// caller fetches.
    pub(super) fn forget_candles(&mut self) {
        self.candles.clear();
        self.error = None;
        self.inbox = None;
        self.loading = false;
        self.forget_live();
        self.reset_history();
    }

    fn clear_market_data(&mut self) {
        self.chart.set_series(Vec::new());
        self.pm_series.clear();
        self.last_paper_quote = None;
        self.last_data_ms = None;
        self.data_timeframe = None;
        self.forget_candles();
    }

    pub(super) fn restored(
        saved: PersistedChart,
        timeframe: Timeframe,
        ctx: &egui::Context,
    ) -> Self {
        let instances = saved.instances();
        let scale_mode = saved.price_scale_mode();
        let mut chart = Self::blank(saved.id, saved.symbol, saved.source);
        chart.card = saved.card;
        chart.chart.set_title(saved.title);
        chart.pm_series = saved.pm_series;
        chart.overlays = saved.overlays;
        chart.image_url = saved.image_url;
        chart.own_timeframe = saved.timeframe;
        chart.fetch(saved.timeframe.unwrap_or(timeframe), ctx);
        chart.scale_mode = scale_mode;
        chart.chart.set_y_zoom(saved.y_zoom);
        chart.chart.set_appearance(saved.appearance);
        chart.chart.set_pine_instances(instances);
        chart.chart.set_legend_collapsed(saved.legend_collapsed);
        chart.chart.set_visible_candles(saved.candle_count as usize);
        chart.chart.restore_viewport(saved.viewport);
        chart.indicators = saved.indicators;
        chart.adopt_legacy_rsi();
        if !chart.source.takes_indicators() {
            // A layout saved before these charts stopped taking indicators.
            chart.indicators = IndicatorConfig::default();
            chart.chart.set_pine_instances(Vec::new());
        }
        chart.set_stored_drawings(saved.drawings);
        chart
    }

    /// A layout saved before RSI had a pane of its own holds it as a flag of the built-in
    /// indicators, drawn as a band of the price plot. It becomes the bundled RSI, hidden if its eye
    /// was off, so the chart keeps its RSI where an RSI belongs. A chart that already has the
    /// bundled one (another build wrote the flag back) keeps just that.
    fn adopt_legacy_rsi(&mut self) {
        let Some(hidden) = self.indicators.take_legacy_rsi() else {
            return;
        };
        let Some(rsi) = bundled::find("rsi") else {
            return;
        };
        let script_id = bundled::script_id(rsi);
        let has_it = self
            .chart
            .pine_instances()
            .iter()
            .any(|instance| instance.script_id.as_deref() == Some(script_id.as_str()));
        if !has_it {
            let id = self
                .chart
                .add_pine_instance(Some(script_id), rsi.name.text(), rsi.source);
            self.chart.set_pine_visible(id, !hidden);
        }
    }

    pub(super) fn fetch(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        if !self.is_market() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let symbol = self.symbol.clone();
        let source = self.source;
        self.chart
            .set_market_volume(source.provides_volume(&symbol, timeframe));
        let choices = self.pm_series.clone();
        let repaint = ctx.clone();

        let generation = self.fetch_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let current = Arc::downgrade(&self.fetch_generation);
        service::work_queue::submit_for(source, move || {
            if !current
                .upgrade()
                .is_some_and(|state| state.load(Ordering::Acquire) == generation)
            {
                return;
            }
            let result = if choices.is_empty() {
                service::fetch_klines_live(source, &symbol, timeframe, CANDLE_LIMIT).map(|live| {
                    Fetched {
                        candles: live.candles,
                        bars: live.bars,
                        series: Vec::new(),
                    }
                })
            } else {
                Fetched::from_choices(
                    source,
                    service::fetch_choices(source, &choices, timeframe, CANDLE_LIMIT),
                )
            };
            let _ = sender.send(result);
            repaint.request_repaint();
        });

        self.inbox = Some(FetchRequest {
            receiver,
            source: self.source,
            symbol: self.symbol.clone(),
            timeframe,
            generation,
        });
        self.loading = true;
        self.last_fetch = Instant::now();
        // A preloaded favorite seeds the chart at once, through the same path a fetched answer
        // goes through, so its candles draw while the provider's answer is still on its way.
        if self.candles.is_empty()
            && self.pm_series.is_empty()
            && let Some(live) = preload::shared().lookup(self.source, &self.symbol, timeframe)
        {
            self.apply_fetched(
                timeframe,
                Fetched {
                    candles: live.candles,
                    bars: live.bars,
                    series: Vec::new(),
                },
            );
        }
    }

    /// Puts a fetched answer on the chart: the live fold merges it with what the chart already
    /// holds, so a live tick that arrived meanwhile still wins. A preloaded series goes through
    /// here too — the refresh that is already out replaces it, and when that refresh fails,
    /// these stay visible.
    fn apply_fetched(&mut self, timeframe: Timeframe, fetched: Fetched) {
        let live_open = self.live.and_then(|mark| mark.guard_for(self.last_fetch));
        let fresh = self.live_fold.merge_fetched(
            self.source.market_grid(&self.symbol),
            timeframe,
            fetched.candles,
            fetched.bars,
            &self.candles,
            live_open,
            CANDLE_LIMIT as usize,
        );
        let refreshed = market::history::refreshed(self.source, &self.candles, fresh);
        if refreshed.restarted {
            self.reset_history();
        }
        self.candles = refreshed.candles;
        if !self.pm_series.is_empty() {
            self.chart
                .set_series(SeriesLine::build(&self.pm_series, fetched.series));
        }
        self.error = None;
        self.note_arrival(timeframe, crate::clock::now_ms());
    }

    /// How long after a fetch began the next one is due at `now_ms`.
    pub(super) fn refresh_after(&self, now_ms: i64) -> Duration {
        let cadence = self.refresh_cadence();
        if self.error.is_some() {
            // A failed fetch is asked again as soon as any other, open market or not; where
            // requests are rationed it is left alone rather than spending them on retries.
            return if is_rationed(self.source) {
                cadence.max(SLOW_RETRY_INTERVAL)
            } else {
                cadence
            };
        }
        if self.source.bars_are_settled(&self.symbol, now_ms) {
            cadence.max(SETTLED_POLL)
        } else {
            cadence
        }
    }

    /// Records that candles for `timeframe` have just arrived, from a refresh or the live feed.
    /// The newest candle is what a countdown reads, so a live bar accepted for the timeframe is
    /// a bar of it even while the history behind it is still on its way. The card learns the
    /// timeframe here too: a snapshot of a chart no frame has drawn since reads it.
    pub(super) fn note_arrival(&mut self, timeframe: Timeframe, now_ms: i64) {
        self.chart.set_timeframe(timeframe);
        self.last_data_ms = Some(now_ms);
        self.data_timeframe = Some(timeframe);
    }

    /// How often the source is asked for candles while it answers.
    fn refresh_cadence(&self) -> Duration {
        let since_push = self.live.map(|mark| mark.age());
        match self.source.metered_poll(since_push) {
            Some(poll) => poll,
            None if service::is_paced(self.source) => SLOW_REFRESH_INTERVAL,
            None => REFRESH_INTERVAL,
        }
    }

    /// The time the forming bar has left, for a chart of `timeframe` at `now_ms`, or `None` where
    /// the chart has nothing to promise: the setting is off, a replay cuts it, or the data is not
    /// a live bar of this timeframe (see [`Countdown::resolve`]).
    pub(super) fn bar_countdown(
        &self,
        timeframe: Timeframe,
        replay: bool,
        now_ms: i64,
    ) -> Option<Countdown> {
        let appearance = self.chart.appearance();
        if !appearance.canvas.bar_countdown || self.data_timeframe != Some(timeframe) {
            return None;
        }
        Countdown::resolve(&CountdownInput {
            chart_type: self.chart.effective_chart_type(self.source),
            source: self.source,
            timeframe,
            newest: self.candles.last(),
            now_ms,
            data_age_ms: self.last_data_ms.map(|at| now_ms - at),
            refresh_ms: self.refresh_cadence().as_millis() as i64,
            replay,
        })
    }

    /// Forgets what the live feed delivered: the candles are another market's or timeframe's.
    pub(super) fn forget_live(&mut self) {
        self.live = None;
        self.live_fold.reset();
    }

    /// Whether the refresh loop should fetch again: a request is not out, the time is up, and the
    /// last answer was not that the source has no such timeframe, which asking again cannot
    /// change. The market and the timeframe are fetched when they change, whatever this says.
    pub(super) fn refresh_due(&self) -> bool {
        self.is_market()
            && self.inbox.is_none()
            && self.last_fetch.elapsed() >= self.refresh_after(crate::clock::now_ms())
            && !self
                .error
                .as_ref()
                .is_some_and(ProviderError::is_unsupported_interval)
    }

    /// Forgets what was learnt of the history behind the candles: they are another market's or
    /// timeframe's now.
    pub(super) fn reset_history(&mut self) {
        self.older = OlderHistory::default();
        self.older_inbox = None;
    }

    /// Whether paging back could give a replay cut at `cut` its bars before the chart is full.
    fn reaches_back_to(&self, timeframe: Timeframe, cut: i64) -> bool {
        let Some(oldest) = market::history::page_end(&self.candles) else {
            return false;
        };
        let gap = (oldest - cut).max(0) / timeframe.nominal_ms();
        // A market with closing hours trades a part of the clock, so it needs that much less:
        // US equities six and a half hours of five days in seven, currencies five days in seven.
        let (trading, clock) = match self.source.market_grid(&self.symbol) {
            Grid::UsEquities if timeframe.is_intraday() => (13 * 5, 48 * 7),
            // `^VIX` trades thirteen hours of its five days.
            Grid::CboeFull if timeframe.is_intraday() => (13 * 5, 24 * 7),
            Grid::Utc => (1, 1),
            _ => (5, 7),
        };
        let needed = usize::try_from(gap.saturating_mul(trading) / clock).unwrap_or(usize::MAX);
        needed.saturating_add(self.candles.len()) < market::history::FULL_CANDLES
    }

    /// Whether a replay cut at `cut` leaves the chart too little to show, and older candles
    /// would help: the history a chart first loads covers far less on a short timeframe than on
    /// a long one, so a replay may start before all of it.
    fn replay_wants_older(&self, timeframe: Timeframe, cut: Option<i64>) -> bool {
        cut.is_some_and(|cut| {
            displayed_candles(&self.candles, Some(cut)).len() < REPLAY_CONTEXT
                && self.reaches_back_to(timeframe, cut)
        })
    }

    /// Why a replay leaves the chart with no bar at all, if it does.
    pub(super) fn replay_gap(&self, timeframe: Timeframe, cut: Option<i64>) -> Option<ReplayGap> {
        let cut = cut?;
        if self.candles.is_empty() || !displayed_candles(&self.candles, Some(cut)).is_empty() {
            return None;
        }
        let coming = self.pm_series.is_empty()
            && crate::service::pages_back(self.source, timeframe)
            && !self.older.is_exhausted()
            && self.reaches_back_to(timeframe, cut);
        Some(if coming {
            ReplayGap::Loading
        } else {
            ReplayGap::Unavailable
        })
    }

    /// Asks the provider for the page before the oldest candle once the view has come near it,
    /// or a replay cut at `replay_cut` needs the bars before it.
    pub(super) fn request_older(
        &mut self,
        timeframe: Timeframe,
        replay_cut: Option<i64>,
        ctx: &egui::Context,
    ) {
        if !self.is_market() || !self.pm_series.is_empty() {
            return;
        }
        let Some(end) = market::history::page_end(&self.candles) else {
            return;
        };
        // Near the oldest candle, ahead of the user once, while the scripts on the chart have
        // fewer candles than they are meant to run over, or for a replay that starts further back.
        let short_for_replay = self.replay_wants_older(timeframe, replay_cut);
        let wanted = self.older.should_request(
            crate::service::pages_back(self.source, timeframe),
            self.chart.near_oldest_bar()
                || self.older.untouched()
                || market::history::short_for_scripts(
                    self.chart.runs_scripts(),
                    self.candles.len(),
                )
                || short_for_replay,
            self.candles.len(),
            Instant::now(),
        );
        if !wanted {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let (source, symbol) = (self.source, self.symbol.clone());
        let repaint = ctx.clone();
        let asked = symbol.clone();
        service::work_queue::submit_for(source, move || {
            let page =
                service::fetch_candles(&degenview_market::venue::candles::CandleRequest::between(
                    &degenview_market_core::VenueSymbol::new(source, &asked),
                    timeframe,
                    0,
                    end,
                    market::history::PAGE,
                ));
            let _ = sender.send(page);
            repaint.request_repaint();
        });
        self.older.started();
        self.older_inbox = Some(OlderRequest {
            receiver,
            source,
            symbol,
            timeframe,
        });
    }

    pub(super) fn receive_older(&mut self, timeframe: Timeframe) {
        let Some(request) = &self.older_inbox else {
            return;
        };
        let result = match request.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(ProviderError::interrupted(request.source))
            }
        };
        let current = request.source == self.source
            && request.symbol == self.symbol
            && request.timeframe == timeframe;
        self.older_inbox = None;
        if !current {
            self.older.abandoned();
            return;
        }
        match result {
            Ok(page) => {
                let added = market::history::prepend(&mut self.candles, page);
                self.older.arrived(added);
            }
            Err(_) => self.older.failed(Instant::now()),
        }
    }

    pub(super) fn receive_fetch(&mut self, timeframe: Timeframe) {
        let Some(request) = &self.inbox else {
            return;
        };
        // An answer for a market, timeframe or fetch the chart has left is dropped: switching
        // quickly from one market to another must never apply the first one's late result to the
        // second.
        let stale = request.source != self.source
            || request.symbol != self.symbol
            || request.timeframe != timeframe
            || request.generation != self.fetch_generation.load(Ordering::Acquire);
        if stale {
            self.inbox = None;
            self.loading = false;
            return;
        }
        let result = match request.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(ProviderError::interrupted(self.source)),
        };

        self.loading = false;
        self.inbox = None;
        match result {
            Ok(fetched) => self.apply_fetched(timeframe, fetched),
            Err(error) => self.error = Some(error),
        }
    }
}

/// A fetch in flight, with what it was asked for: an answer for a market, timeframe or generation
/// the chart has left is dropped (see [`Chart::receive_fetch`]).
pub(super) struct FetchRequest {
    pub(super) receiver: Receiver<Result<Fetched, ProviderError>>,
    pub(super) source: DataSource,
    pub(super) symbol: String,
    pub(super) timeframe: Timeframe,
    pub(super) generation: u64,
}

/// A request for the candles before the oldest one, with what it was asked for: an answer for a
/// market or timeframe the chart has left is dropped.
pub(super) struct OlderRequest {
    receiver: Receiver<Result<Vec<Kline>, ProviderError>>,
    source: DataSource,
    symbol: String,
    timeframe: Timeframe,
}

pub(super) fn displayed_candles(candles: &[Kline], replay_ms: Option<i64>) -> &[Kline] {
    let Some(replay_ms) = replay_ms else {
        return candles;
    };
    let end = candles.partition_point(|candle| candle.open_time <= replay_ms);
    &candles[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine::compiler::NoLibraries;
    use crate::pine::runtime::execution::ExecutionController;
    use crate::workspace::test_support::{candle, inbox_of};

    /// A chart holding `times`, with a request for older candles outstanding that answers `page`.
    fn chart_awaiting_older(times: &[i64], page: Result<Vec<Kline>, ProviderError>) -> Chart {
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = times.iter().map(|time| candle(*time, 1.0)).collect();
        let (sender, receiver) = mpsc::channel();
        sender.send(page).unwrap();
        chart.older.started();
        chart.older_inbox = Some(OlderRequest {
            receiver,
            source: DataSource::Binance,
            symbol: "BTCUSDT".into(),
            timeframe: Timeframe::HOUR_1,
        });
        chart
    }

    const NOW: i64 = 1_800_000_000_000;

    /// A Binance chart of 5-minute bars whose newest candle is the bar of `NOW`, answered a
    /// second ago.
    fn live_chart() -> Chart {
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_5, NOW);
        let mut newest = candle(open, 1.0);
        newest.close_time = open + 5 * 60_000 - 1;
        chart.candles = vec![newest];
        chart.last_data_ms = Some(NOW - 1_000);
        chart.data_timeframe = Some(Timeframe::MINUTE_5);
        chart
    }

    fn seconds_left(chart: &Chart, timeframe: Timeframe, replay: bool) -> Option<i64> {
        chart
            .bar_countdown(timeframe, replay, NOW)
            .map(|countdown| countdown.remaining_ms / 1_000)
    }

    #[test]
    fn a_live_chart_counts_down_to_the_close_of_its_bar() {
        let chart = live_chart();
        let left = seconds_left(&chart, Timeframe::MINUTE_5, false).expect("counts");
        assert!((0..=300).contains(&left), "{left}");
    }

    #[test]
    fn a_countdown_belongs_to_the_timeframe_the_candles_were_fetched_for() {
        let mut chart = live_chart();
        assert_eq!(seconds_left(&chart, Timeframe::MINUTE_1, false), None);
        // The answer for the new timeframe arrives: candles of one minute.
        chart.data_timeframe = Some(Timeframe::MINUTE_1);
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_1, NOW);
        let mut minute = candle(open, 1.0);
        minute.close_time = open + 60_000 - 1;
        chart.candles = vec![minute];
        assert!(seconds_left(&chart, Timeframe::MINUTE_1, false).is_some());
        chart.clear_market_data();
        assert_eq!(seconds_left(&chart, Timeframe::MINUTE_1, false), None);
    }

    #[test]
    fn a_countdown_is_off_in_a_replay_and_when_the_setting_is_off() {
        let mut chart = live_chart();
        assert_eq!(seconds_left(&chart, Timeframe::MINUTE_5, true), None);
        chart.chart.appearance_mut().canvas.bar_countdown = false;
        assert_eq!(seconds_left(&chart, Timeframe::MINUTE_5, false), None);
    }

    #[test]
    fn a_failed_refresh_alone_does_not_hide_a_countdown_but_silence_does() {
        let mut chart = live_chart();
        chart.error = Some(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "down",
        ));
        assert!(seconds_left(&chart, Timeframe::MINUTE_5, false).is_some());
        chart.last_data_ms = Some(NOW - 16_000);
        assert_eq!(
            seconds_left(&chart, Timeframe::MINUTE_5, false),
            None,
            "three refreshes without an answer"
        );
    }

    #[test]
    fn a_chart_of_a_session_market_has_no_countdown() {
        let mut chart = live_chart();
        chart.source = DataSource::Alpaca;
        assert_eq!(seconds_left(&chart, Timeframe::MINUTE_5, false), None);
    }

    /// 11:00 New York on Monday 30 November 2026, and the Saturday before it.
    const MIDSESSION: i64 = 1_796_054_400_000;
    const SATURDAY: i64 = 1_795_881_600_000;

    #[test]
    fn a_stock_chart_asks_less_often_while_the_market_is_shut() {
        let mut chart = Chart::blank(1, "AAPL", DataSource::Alpaca);
        assert_eq!(chart.refresh_after(MIDSESSION), REFRESH_INTERVAL);
        assert_eq!(chart.refresh_after(SATURDAY), SETTLED_POLL);
        // A failed fetch is not left for half a minute.
        chart.error = Some(ProviderError::refused(DataSource::Alpaca, "down"));
        assert_eq!(chart.refresh_after(SATURDAY), REFRESH_INTERVAL);
        let binance = Chart::blank(2, "BTCUSDT", DataSource::Binance);
        assert_eq!(binance.refresh_after(SATURDAY), REFRESH_INTERVAL);
    }

    #[test]
    fn rate_limited_sources_refresh_less_often_and_back_off_after_an_error() {
        let mut binance = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        let mut dex = Chart::blank(2, "0xpool", DataSource::DexScreener);
        assert_eq!(binance.refresh_after(MIDSESSION), REFRESH_INTERVAL);
        assert_eq!(dex.refresh_after(MIDSESSION), SLOW_REFRESH_INTERVAL);
        binance.error = Some(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "down",
        ));
        dex.error = Some(ProviderError::http(
            DataSource::DexScreener,
            degenview_market::ports::http::Error::Status(429),
        ));
        assert_eq!(binance.refresh_after(MIDSESSION), REFRESH_INTERVAL);
        assert_eq!(dex.refresh_after(MIDSESSION), SLOW_RETRY_INTERVAL);
    }

    #[test]
    fn a_metered_chart_asks_seldom_while_its_socket_delivers() {
        let mut chart = Chart::blank(1, "BTC", DataSource::Hyperliquid);
        let quiet = chart.refresh_after(MIDSESSION);
        assert_eq!(Some(quiet), DataSource::Hyperliquid.metered_poll(None));
        chart.live = Some(LiveMark::new(0, Instant::now()));
        assert!(chart.refresh_after(MIDSESSION) >= Duration::from_secs(60));
        chart.live = Some(LiveMark::new(0, Instant::now() - Duration::from_secs(30)));
        assert_eq!(chart.refresh_after(MIDSESSION), quiet);
        chart.error = Some(ProviderError::refused(DataSource::Hyperliquid, "down"));
        assert_eq!(chart.refresh_after(MIDSESSION), SLOW_RETRY_INTERVAL);
    }

    #[test]
    fn kraken_charts_refresh_slowly_because_the_socket_keeps_them_live() {
        let mut kraken = Chart::blank(1, "BTC/USD", DataSource::Kraken);
        assert_eq!(kraken.refresh_after(MIDSESSION), SLOW_REFRESH_INTERVAL);
        kraken.error = Some(ProviderError::http(
            DataSource::Kraken,
            degenview_market::ports::http::Error::Status(429),
        ));
        assert_eq!(kraken.refresh_after(MIDSESSION), SLOW_RETRY_INTERVAL);
    }

    #[test]
    fn a_source_with_no_such_timeframe_is_not_refreshed_until_something_changes() {
        let mut chart = Chart::blank(1, "bitcoin", DataSource::CoinGecko);
        chart.last_fetch = Instant::now() - SLOW_REFRESH_INTERVAL - Duration::from_secs(1);
        assert!(chart.refresh_due());

        let (sender, receiver) = mpsc::channel();
        let unsupported = ProviderError::unsupported(DataSource::CoinGecko, Timeframe::MINUTE_1);
        sender.send(Err(unsupported.clone())).unwrap();
        chart.inbox = Some(inbox_of(&chart, Timeframe::HOUR_1, receiver));
        chart.receive_fetch(Timeframe::HOUR_1);
        // The chart says why, in the slot every error uses.
        assert_eq!(chart.error, Some(unsupported));
        assert_eq!(
            chart
                .error
                .as_ref()
                .map(crate::service::provider_message::message)
                .as_deref(),
            Some("CoinGecko has no 1m history")
        );
        chart.last_fetch = Instant::now() - Duration::from_secs(3_600);
        assert!(
            !chart.refresh_due(),
            "asking again cannot change the answer"
        );

        // Any other failure is retried as before, and a fetch for another timeframe or market
        // (which does not wait for this check) replaces the error with its own answer.
        chart.error = Some(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "down",
        ));
        assert!(chart.refresh_due());
    }

    fn open_times(chart: &Chart) -> Vec<i64> {
        chart.candles.iter().map(|bar| bar.open_time).collect()
    }

    #[test]
    fn an_older_page_goes_in_front_and_a_refresh_does_not_lose_it() {
        let mut chart =
            chart_awaiting_older(&[10, 11, 12], Ok(vec![candle(7, 1.0), candle(8, 1.0)]));
        chart.receive_older(Timeframe::HOUR_1);
        assert_eq!(open_times(&chart), vec![7, 8, 10, 11, 12]);
        assert!(chart.older_inbox.is_none());

        // The next refresh brings only the newest candles.
        refresh(
            &mut chart,
            vec![candle(11, 2.0), candle(12, 2.0), candle(13, 2.0)],
        );
        assert_eq!(open_times(&chart), vec![7, 8, 10, 11, 12, 13]);
    }

    /// Delivers `candles` to `chart` as the answer to a refresh.
    fn refresh(chart: &mut Chart, candles: Vec<Kline>) {
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(Fetched {
                candles,
                bars: Vec::new(),
                series: Vec::new(),
            }))
            .unwrap();
        chart.inbox = Some(inbox_of(chart, Timeframe::HOUR_1, receiver));
        chart.receive_fetch(Timeframe::HOUR_1);
    }

    #[test]
    fn a_refresh_keeps_the_candles_it_did_not_bring() {
        let mut chart = Chart::blank(1, "bitcoin", DataSource::CoinGecko);
        refresh(&mut chart, vec![candle(1, 1.0), candle(2, 1.0)]);
        refresh(&mut chart, vec![candle(2, 2.0), candle(3, 2.0)]);
        assert_eq!(open_times(&chart), vec![1, 2, 3]);
    }

    #[test]
    fn a_refresh_that_leaves_a_gap_starts_the_history_again() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(Vec::new()));
        chart.receive_older(Timeframe::HOUR_1);
        assert!(!chart.older.should_request(true, true, 2, Instant::now()));
        refresh(&mut chart, vec![candle(20, 1.0), candle(21, 1.0)]);
        assert_eq!(open_times(&chart), vec![20, 21]);
        assert!(
            chart.older.should_request(true, true, 2, Instant::now()),
            "what was behind the old candles says nothing about these"
        );
    }

    /// A source that answers a window of its newest candles leaves one out for each that opens.
    /// The scripts must go on running over the same history: a replay raises no alert, and it
    /// takes the new bar's `alert()`, once per bar unless the script says otherwise, with it.
    #[test]
    fn a_new_bar_raises_its_alert_while_the_source_slides_its_window() {
        const HOUR: i64 = 3_600_000;
        let window = |from: i64| -> Vec<Kline> {
            (from..from + 5)
                .map(|hour| Kline {
                    close_time: (hour + 1) * HOUR - 1,
                    ..candle(hour * HOUR, 1.0)
                })
                .collect()
        };
        let mut script = ExecutionController::new(
            "//@version=6\nindicator(\"S\")\nalert(\"hi\")",
            Default::default(),
            Default::default(),
            None,
            Default::default(),
            &NoLibraries,
            None,
            None,
        )
        .expect("compiles")
        .with_alert_mode();
        let mut chart = Chart::blank(1, "bitcoin", DataSource::CoinGecko);
        refresh(&mut chart, window(0));
        script.update(&chart.candles, None, 4 * HOUR + 1);
        // The app ticks several times a second: one passes the close before the next candle comes.
        script.update(&chart.candles, None, 5 * HOUR);

        refresh(&mut chart, window(1));
        let update = script.update(&chart.candles, None, 5 * HOUR + 5_000);
        assert!(!update.rebuilt, "the same history, one candle longer");
        assert_eq!(update.alerts.len(), 1);
    }

    /// A chart holding live bar 2 (closing 9.0), refreshing since `begun` with a fetch that
    /// answers bar 2 closing 2.0; the live bar arrived `live_after` after the fetch began.
    fn refreshed_over_live_bar(live_after: Duration, quiet: bool) -> Chart {
        let begun = Instant::now();
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = vec![candle(1, 1.0), candle(2, 9.0)];
        chart.last_fetch = begun;
        let arrived = if quiet {
            begun - live_after
        } else {
            begun + live_after
        };
        chart.live = Some(LiveMark::new(2, arrived));
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(Fetched {
                candles: vec![candle(1, 1.0), candle(2, 2.0)],
                bars: Vec::new(),
                series: Vec::new(),
            }))
            .unwrap();
        chart.inbox = Some(inbox_of(&chart, Timeframe::HOUR_1, receiver));
        chart.receive_fetch(Timeframe::HOUR_1);
        chart
    }

    #[test]
    fn a_refresh_keeps_a_live_bar_that_arrived_while_it_was_out() {
        let chart = refreshed_over_live_bar(Duration::from_millis(200), false);
        assert_eq!(chart.candles[1].close, 9.0);
    }

    #[test]
    fn a_refresh_updates_the_forming_bar_once_the_socket_went_quiet() {
        let chart = refreshed_over_live_bar(Duration::from_secs(30), true);
        assert_eq!(chart.candles[1].close, 2.0);
    }

    #[test]
    fn an_older_page_for_a_timeframe_the_chart_left_is_dropped() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(vec![candle(7, 1.0)]));
        chart.receive_older(Timeframe::DAY_1);
        assert_eq!(open_times(&chart), vec![10, 11]);
        assert!(chart.older_inbox.is_none());
    }

    #[test]
    fn a_failed_older_page_is_not_retried_at_once() {
        let mut chart = chart_awaiting_older(
            &[10, 11],
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Binance,
                "offline",
            )),
        );
        chart.receive_older(Timeframe::HOUR_1);
        assert_eq!(open_times(&chart), vec![10, 11]);
        assert!(
            !chart.older.should_request(true, true, 2, Instant::now()),
            "it waits before asking again"
        );
    }

    #[test]
    fn an_empty_older_page_is_the_start_of_history() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(Vec::new()));
        chart.receive_older(Timeframe::HOUR_1);
        assert!(!chart.older.should_request(true, true, 2, Instant::now()));
    }

    #[test]
    fn changing_the_market_forgets_the_history_behind_the_old_one() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(Vec::new()));
        chart.receive_older(Timeframe::HOUR_1);
        chart.reset_history();
        assert!(chart.older.should_request(true, true, 2, Instant::now()));
    }

    #[test]
    fn a_new_market_is_not_told_what_the_old_one_answered() {
        let mut chart = Chart::blank(1, "GONE", DataSource::Binance);
        chart.error = Some(ProviderError::new(
            DataSource::Binance,
            ErrorKind::UnknownSymbol,
        ));
        let (_sender, receiver) = mpsc::channel();
        chart.inbox = Some(inbox_of(&chart, Timeframe::HOUR_1, receiver));
        chart.loading = true;

        chart.replace_market(&WatchlistInstrument::from_market(
            DataSource::Binance,
            "BTCUSDT",
            "BTCUSDT",
        ));

        assert_eq!(chart.error, None);
        assert!(!chart.is_unlisted(), "the new market is streamed at once");
        assert!(chart.inbox.is_none() && !chart.loading);
    }

    #[test]
    fn replacing_a_chart_from_a_watchlist_updates_its_market_metadata() {
        let mut chart = Chart::blank(1, "OldPairAddress", DataSource::DexScreener);
        chart.chart.set_title(Some("OLD/USDC".into()));
        chart.pm_series.push(PmSeries {
            token_id: "old-choice".into(),
            label: "Old choice".into(),
        });

        let mut prediction = WatchlistInstrument::from_market(
            DataSource::Polymarket,
            "Will it rain?",
            "CaseSensitiveToken",
        );
        prediction.image_url = Some("https://img/rain.png".into());
        chart.replace_market(&prediction);

        assert_eq!(chart.symbol, "CaseSensitiveToken");
        assert_eq!(chart.source, DataSource::Polymarket);
        assert_eq!(chart.display_title(), "Will it rain?");
        assert_eq!(chart.image_url, prediction.image_url);
        assert!(chart.pm_series.is_empty());

        let bitcoin = WatchlistInstrument::from_market(DataSource::Binance, "BTCUSDT", "BTCUSDT");
        chart.replace_market(&bitcoin);
        assert_eq!(chart.symbol, "BTCUSDT");
        assert_eq!(chart.display_title(), "BTCUSDT");
        assert_eq!(chart.chart.title(), None);
        assert_eq!(chart.image_url, None);
    }

    #[test]
    fn a_multi_choice_fetch_reads_candles_from_the_first_choice_with_history() {
        let bar = |time: i64| Kline {
            open_time: time,
            close_time: time + 1,
            open: 0.5,
            high: 0.5,
            low: 0.5,
            close: 0.5,
            volume: 0.0,
        };
        let fetched = Fetched::from_choices(
            DataSource::Polymarket,
            vec![
                ("a".into(), Vec::new()),
                ("b".into(), vec![bar(1), bar(2)]),
                ("c".into(), vec![bar(3)]),
            ],
        )
        .expect("some history");
        assert_eq!(fetched.candles.len(), 2);
        assert_eq!(fetched.series.len(), 3);
        let none = Fetched::from_choices(DataSource::Polymarket, vec![("a".into(), Vec::new())]);
        assert_eq!(
            none.err(),
            Some(ProviderError::new(
                DataSource::Polymarket,
                ErrorKind::NoData
            ))
        );
    }

    #[test]
    fn a_prediction_chart_keeps_its_title_and_choices_through_a_save() {
        let mut saved = PersistedChart {
            timeframe: None,
            id: 1,
            symbol: "111".into(),
            source: DataSource::Polymarket,
            log_scale: false,
            scale_mode: None,
            y_zoom: 1.0,
            indicators: IndicatorConfig::default(),
            appearance: crate::model::ChartAppearance::default(),
            drawings: Default::default(),
            pine_instances: Vec::new(),
            candle_count: 0,
            viewport: Default::default(),
            title: Some("Fed decision".into()),
            card: None,
            pm_series: vec![
                PmSeries {
                    token_id: "111".into(),
                    label: "Cut".into(),
                },
                PmSeries {
                    token_id: "222".into(),
                    label: "Hold".into(),
                },
            ],
            image_url: Some("https://img/fed.png".into()),
            overlays: Default::default(),
            legend_collapsed: false,
        };
        let encoded = serde_json::to_value(&saved).expect("serialize");
        assert_eq!(encoded["pm_series"][0]["tokenID"], "111");
        let decoded: PersistedChart = serde_json::from_value(encoded.clone()).expect("round trip");
        assert_eq!(decoded.title.as_deref(), Some("Fed decision"));
        assert_eq!(decoded.pm_series, saved.pm_series);
        // A row from before prediction titles decodes with neither.
        let mut old = encoded;
        old.as_object_mut().unwrap().remove("title");
        old.as_object_mut().unwrap().remove("pm_series");
        old.as_object_mut().unwrap().remove("image_url");
        saved.title = None;
        saved.pm_series.clear();
        saved.image_url = None;
        let decoded: PersistedChart = serde_json::from_value(old).expect("old row");
        assert_eq!(decoded.title, None);
        assert!(decoded.pm_series.is_empty());
        assert_eq!(decoded.image_url, None);
    }

    // MARK: Preloaded favorites

    use crate::service::LiveCandles;
    use crate::service::preload;
    use crate::workspace::ChartWorkspace;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::InstrumentId;

    /// A preloaded series of hourly bars for a test market.
    fn preloaded(symbol: &str, count: usize) -> (InstrumentId, LiveCandles) {
        let instrument = InstrumentId::new(DataSource::Binance, symbol);
        let live = LiveCandles {
            candles: (0..count)
                .map(|index| candle(index as i64 * 3_600_000, 100.0 + index as f64))
                .collect(),
            bars: Vec::new(),
        };
        (instrument, live)
    }

    fn favorite_item(symbol: &str) -> WatchlistInstrument {
        WatchlistInstrument::from_market(DataSource::Binance, symbol, symbol)
    }

    /// A workspace on 1h whose focused chart shows ETHUSDT, with `chart_id` on it.
    fn workspace_on_eth(id: u64) -> (ChartWorkspace, u64, egui::Context) {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(id);
        workspace.shared_timeframe = Timeframe::HOUR_1;
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        (workspace, chart_id, ctx)
    }

    #[test]
    fn a_warm_switch_seeds_the_chart_while_the_provider_response_is_pending() {
        let (instrument, live) = preloaded("WARMUSDT", 120);
        preload::shared().testing_store(&instrument, Timeframe::HOUR_1, live.clone());
        let (mut workspace, chart_id, ctx) = workspace_on_eth(21);

        assert!(workspace.switch_chart(chart_id, &favorite_item("WARMUSDT"), &ctx));
        let chart = workspace
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        assert_eq!(
            chart.candles, live.candles,
            "the preloaded OHLCV renders at once, through the normal market-switch path"
        );
        assert!(
            chart.inbox.is_some() && chart.loading,
            "the provider response is still pending"
        );
        assert_eq!(chart.data_timeframe, Some(Timeframe::HOUR_1));
        assert_eq!(chart.error, None);
    }

    #[test]
    fn a_cold_switch_uses_the_existing_loading_flow() {
        let (mut workspace, chart_id, ctx) = workspace_on_eth(22);
        assert!(
            preload::shared()
                .lookup(DataSource::Binance, "COLDUSDT", Timeframe::HOUR_1)
                .is_none()
        );

        assert!(workspace.switch_chart(chart_id, &favorite_item("COLDUSDT"), &ctx));
        let chart = workspace
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        assert!(chart.candles.is_empty(), "nothing to seed from: it waits");
        assert!(chart.inbox.is_some() && chart.loading);

        // The provider answers, as the frame's receive does.
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(Fetched {
                candles: vec![candle(1, 1.0), candle(2, 2.0)],
                bars: Vec::new(),
                series: Vec::new(),
            }))
            .unwrap();
        let request = inbox_of(chart, Timeframe::HOUR_1, receiver);
        let chart = workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        chart.inbox = Some(request);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert_eq!(open_times(chart), vec![1, 2]);
        assert!(!chart.loading);
    }

    #[test]
    fn a_failed_refresh_keeps_the_seeded_candles_visible() {
        let (instrument, live) = preloaded("FAILUSDT", 60);
        preload::shared().testing_store(&instrument, Timeframe::HOUR_1, live.clone());
        let (mut workspace, chart_id, ctx) = workspace_on_eth(23);
        assert!(workspace.switch_chart(chart_id, &favorite_item("FAILUSDT"), &ctx));

        // The refresh that went out with the switch comes back with an error.
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Err(ProviderError::interrupted(DataSource::Binance)))
            .unwrap();
        let chart = workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        let request = inbox_of(chart, Timeframe::HOUR_1, receiver);
        chart.inbox = Some(request);
        chart.receive_fetch(Timeframe::HOUR_1);

        assert_eq!(chart.candles, live.candles, "the cached candles stay");
        assert!(chart.error.is_some());
        assert!(!chart.loading);
    }

    #[test]
    fn a_late_result_for_another_market_timeframe_or_fetch_is_never_applied() {
        let (instrument, live) = preloaded("LATEUSDT", 30);
        preload::shared().testing_store(&instrument, Timeframe::HOUR_1, live.clone());
        let (mut workspace, chart_id, ctx) = workspace_on_eth(24);
        assert!(workspace.switch_chart(chart_id, &favorite_item("LATEUSDT"), &ctx));

        let answer = || {
            let (sender, receiver) = mpsc::channel();
            sender
                .send(Ok(Fetched {
                    candles: vec![candle(1, 9.0), candle(2, 9.0)],
                    bars: Vec::new(),
                    series: Vec::new(),
                }))
                .unwrap();
            receiver
        };
        // A result for another market, arriving on the chart that switched to LATEUSDT.
        let chart = workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        let mut request = inbox_of(chart, Timeframe::HOUR_1, answer());
        request.symbol = "ETHUSDT".into();
        chart.inbox = Some(request);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert_eq!(
            chart.candles, live.candles,
            "A's late result is not applied to B"
        );
        assert!(chart.inbox.is_none());

        // A result for another timeframe.
        let chart = workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        let mut request = inbox_of(chart, Timeframe::HOUR_1, answer());
        request.timeframe = Timeframe::DAY_1;
        chart.inbox = Some(request);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert_eq!(
            chart.candles, live.candles,
            "another timeframe's result is dropped"
        );

        // A result from an older fetch of the same market (the generation moved on).
        let chart = workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap();
        let mut request = inbox_of(chart, Timeframe::HOUR_1, answer());
        request.generation = chart.fetch_generation.load(Ordering::Acquire) + 100;
        chart.inbox = Some(request);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert_eq!(
            chart.candles, live.candles,
            "a stale generation's result is dropped"
        );
        assert!(chart.inbox.is_none());
    }

    #[test]
    fn two_windows_switching_to_one_favorite_share_the_one_preloaded_series() {
        let (instrument, live) = preloaded("DUPUSDT", 40);
        preload::shared().testing_store(&instrument, Timeframe::HOUR_1, live.clone());
        let (mut first, first_chart, ctx) = workspace_on_eth(25);
        let (mut second, second_chart, _) = workspace_on_eth(26);

        // The same market, spelled two ways the provider takes as one.
        assert!(first.switch_chart(first_chart, &favorite_item("DUPUSDT"), &ctx));
        assert!(second.switch_chart(second_chart, &favorite_item("dup"), &ctx));
        let seeded = |workspace: &ChartWorkspace, id: u64| {
            workspace
                .charts
                .iter()
                .find(|chart| chart.id == id)
                .unwrap()
                .candles
                .clone()
        };
        assert_eq!(seeded(&first, first_chart), live.candles);
        assert_eq!(seeded(&second, second_chart), live.candles);
    }

    /// The history a chart first loads covers days on a short timeframe and years on a long one:
    /// a replay that starts before it has the chart fetch back, or say why it cannot.
    #[test]
    fn a_replay_before_the_loaded_history_asks_for_older_candles() {
        let quarter = Timeframe::parse("15m").unwrap();
        let step = quarter.nominal_ms();
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        let start = 2_000_000 * step;
        chart.candles = (0..1_000).map(|n| candle(start + n * step, 1.0)).collect();

        // Live, or replaying well inside the history: nothing to fetch.
        assert!(!chart.replay_wants_older(quarter, None));
        assert!(!chart.replay_wants_older(quarter, Some(start + 600 * step)));
        assert_eq!(chart.replay_gap(quarter, Some(start + 600 * step)), None);
        // A few bars in, or before all of them.
        assert!(chart.replay_wants_older(quarter, Some(start + 10 * step)));
        assert_eq!(chart.replay_gap(quarter, Some(start + 10 * step)), None);
        let before = Some(start - 3_000 * step);
        assert!(chart.replay_wants_older(quarter, before));
        assert_eq!(chart.replay_gap(quarter, before), Some(ReplayGap::Loading));

        // Further back than a chart ever holds: not worth a page.
        let out_of_reach = Some(start - 200_000 * step);
        assert!(!chart.replay_wants_older(quarter, out_of_reach));
        assert_eq!(
            chart.replay_gap(quarter, out_of_reach),
            Some(ReplayGap::Unavailable)
        );
        // The provider has nothing older.
        chart.older.started();
        chart.older.arrived(0);
        assert_eq!(
            chart.replay_gap(quarter, before),
            Some(ReplayGap::Unavailable)
        );
    }
}
