//! One chart's market data: what it holds, how it fetches, and how older history is paged in.

pub(in crate::workspace) mod collection;
pub(in crate::workspace) mod context;
pub(in crate::workspace) mod drawing_sets;
pub(in crate::workspace) mod extended;
pub(in crate::workspace) mod listing;
pub(in crate::workspace) mod live;
pub(in crate::workspace) mod market_state;
pub(in crate::workspace) mod price;
pub(in crate::workspace) mod session;
pub(in crate::workspace) mod settings;
pub(in crate::workspace) mod snapshot;
mod studies;
pub(in crate::workspace) mod symbol_picker;
mod symbol_sync;

use super::PersistedChart;
use crate::host::portfolio::card::CardRuntime;
use crate::model::IndicatorConfig;
use crate::model::chart::countdown::{Countdown, CountdownInput};
use crate::model::chart::go_to::Moment;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::overlay::OverlayList;
use crate::model::portfolio::card::PortfolioCard;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::watchlist::quote::{Freshness, evaluate_freshness};
use crate::service::metatrader::Opening;
use crate::service::notify::Notify;
use crate::service::{self};
use crate::ui::ReplayGap;
use crate::ui::{ChartCard, SeriesLine};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market;
use degenview_market_core::market::feed::SETTLED_POLL;
use degenview_market_core::market::history::OlderHistory;
use degenview_market_core::market::live::{LiveFold, LiveMark};
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, PmSeries, Timeframe};
use drawing_sets::ChartDrawings;
use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(super) use crate::service::chart_series::INITIAL_CANDLES as CANDLE_LIMIT;
pub(super) const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// How often a market read from a terminal on this computer is asked again: the terminal answers
/// the newest bars in about a millisecond, and has no feed to push them.
const TERMINAL_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// How often a rate-limited provider (one request every few seconds) is asked again, and how long
/// it is left alone after an error rather than spending the limiter on retries.
const SLOW_REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const SLOW_RETRY_INTERVAL: Duration = Duration::from_secs(45);
/// How long a chart on a tab nobody sees waits before it asks again after a failure that passes.
const HIDDEN_RETRY_INTERVAL: Duration = Duration::from_secs(30);

/// Whether a market costs requests its provider gives few of, so that a failure is not asked
/// again at once.
pub(super) fn is_rationed(source: DataSource, symbol: &str) -> bool {
    rationed_poll(source, symbol, None, SLOW_REFRESH_INTERVAL).is_some()
}

/// How long the rationed requests of one refresh take to earn, `paced` being what a request to a
/// provider that spaces them is given; `None` where none is rationed. A formula spends one on each
/// of its markets.
pub(super) fn rationed_poll(
    source: DataSource,
    symbol: &str,
    since_push: Option<Duration>,
    paced: Duration,
) -> Option<Duration> {
    source
        .request_sources(symbol)
        .into_iter()
        .filter_map(|source| {
            source
                .metered_poll(since_push)
                .or_else(|| service::is_paced(source).then_some(paced))
        })
        .reduce(|total, next| total + next)
}

/// A replay that leaves a chart fewer bars than this has it fetch older ones.
const REPLAY_CONTEXT: usize = 200;

/// How far a chart is from holding the history a moment needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Reach {
    /// It can move there: it holds the moment, or all the history there is.
    Ready,
    /// Older candles are on their way.
    Waiting,
    /// The provider did not answer.
    Failed,
}

/// One chart's runtime state: market data, fetch result, and view.
pub(super) struct Chart {
    pub(super) id: u64,
    pub(super) symbol: String,
    pub(super) source: DataSource,
    /// A timeframe of its own while the layout's are unlinked (see `workspace::timeframe`).
    pub(super) own_timeframe: Option<Timeframe>,
    pub(super) candles: Vec<Kline>,
    /// The candles are another choice's, standing in while the chart's own market has no history
    /// ([`Fetched::from_choices`]): drawn, but no price of this market (see `market_close`).
    borrowed_candles: bool,
    pub(super) loading: bool,
    pub(super) error: Option<ProviderError>,
    pub(super) last_fetch: Instant,
    /// The request out repeats a failed one by itself: the chart goes on showing the failure, and
    /// nobody is told to wait.
    unasked_retry: bool,
    /// The version of the user's series the last read was of (`service::custom::changes`).
    data_version: crate::service::custom::changes::Version,
    /// The `restated` of the version `candles` were read at.
    candles_restated: u64,
    /// The [`feed revision`](DataSource::feed_revision) of the candles held, and the one noted
    /// when the latest fetch was asked. Candles of another are no part of these.
    candles_feed: Option<u64>,
    fetch_feed: u64,
    pub(super) inbox: Option<Receiver<Result<Fetched, ProviderError>>>,
    /// What is known of the history behind the oldest candle, and the request for it, if any.
    pub(super) older: OlderHistory,
    pub(super) older_inbox: Option<OlderRequest>,
    /// History is wanted back to here, for a "Go to".
    pub(super) seek: Option<Moment>,
    pub(super) fetch_generation: Arc<AtomicU64>,
    pub(super) chart: ChartCard,
    pub(super) scale_mode: PriceScaleMode,
    /// Whether the price scale grows downward ("Invert scale"), set apart from the mode: the
    /// two combine.
    pub(super) scale_inverted: bool,
    /// The hours chosen for this chart, kept through markets and timeframes that have none.
    pub(super) session: SessionMode,
    /// The hours of the candles asked for: [`Self::session`] where the market and timeframe have
    /// it, else the regular session ([`session`]).
    pub(super) shown_session: SessionMode,
    pub(super) indicators: IndicatorConfig,
    /// The indicators and scripts put aside while the market shown takes none ([`studies`]).
    waiting_studies: Option<studies::Studies>,
    /// What is drawn on the chart ([`drawing_sets`]).
    pub(super) drawings: ChartDrawings,
    pub(super) last_paper_quote: Option<(f64, Instant)>,
    /// Wall-clock time (epoch ms) the candles last arrived from the provider or its live feed.
    /// Paper trading stamps its quotes with this, never with the time they are read.
    pub(super) last_data_ms: Option<i64>,
    /// When the provider gave the newest candles: [`Self::last_data_ms`], or earlier for an
    /// answer served from what is held.
    provided_ms: Option<i64>,
    /// Wall-clock time (epoch ms) the candles are known to be current as of: when the last fetch
    /// that reached them was begun, or the last live candle arrived. Alerts close a bar by the
    /// clock only once the data covers its close.
    data_as_of_ms: Option<i64>,
    /// Wall-clock time (epoch ms) the fetch out was begun.
    fetch_began_ms: i64,
    /// The timeframe the candles held were fetched for. A timeframe chosen since is not theirs
    /// until its answer arrives, and nothing counts down a bar of a length the candles are not.
    data_timeframe: Option<Timeframe>,
    /// The candles held are a first look at the history (see [`Opening`]).
    partial: bool,
    series_publisher: Option<service::chart_series::ChartPublisher>,
    /// When (epoch ms) the live stream last broke. Only an answer whose request began after that
    /// accounts for what the break missed: the gap stands until one arrives.
    series_gap_since_ms: Option<i64>,
    /// Whether the provider's latest quote says the market is trading, asked for the sources
    /// that publish no hours ([`market_state`]).
    said_open: bool,
    /// The newest bar the live feed delivered: a refresh begun before it keeps it.
    pub(super) live: Option<LiveMark>,
    /// The live klines of the bucket forming, when the timeframe is folded from finer ones.
    pub(super) live_fold: LiveFold,
    /// The time of the newest trade drawn into the candles (`apply_trades`): an older one is not
    /// drawn, nor one older than the fetch now out (`fetch_began_ms`), which is left to its
    /// answer.
    pub(super) last_trade_ms: Option<i64>,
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
#[derive(Clone, PartialEq)]
pub(super) struct MarketState {
    pub(in crate::workspace) symbol: String,
    pub(in crate::workspace) source: DataSource,
    pub(in crate::workspace) title: Option<String>,
    pub(in crate::workspace) image_url: Option<String>,
    pub(in crate::workspace) pm_series: Vec<PmSeries>,
}

/// What one fetch brought back: the candles the chart reads, and for a multi-choice prediction
/// market each choice's own history.
pub(super) struct Fetched {
    candles: Vec<Kline>,
    /// The base candles of the newest candle's bucket (see [`service::LiveCandles`]).
    bars: Vec<Kline>,
    series: Vec<(String, Vec<Kline>)>,
    /// The candles are not yet the chart's whole history: the rest is asked for next.
    opening: Option<Opening>,
    /// The candles are not the history of the chart's own market.
    borrowed: bool,
    /// When the provider gave the candles, read as the answer reaches the worker (see
    /// [`service::LiveCandles::age`]): a tab that is not drawn may collect it much later.
    provided_ms: i64,
}

impl Fetched {
    /// The candles are the history of the chart's own choice, `symbol`, or while it has none
    /// that of the first choice that has any; the rest only draw their lines.
    fn from_choices(
        source: DataSource,
        symbol: &str,
        histories: Vec<(String, Vec<Kline>)>,
    ) -> Result<Self, ProviderError> {
        let mut traded = histories.iter().filter(|(_, history)| !history.is_empty());
        let own = traded.clone().find(|(token, _)| token == symbol);
        let borrowed = own.is_none();
        let candles = own
            .or_else(|| traded.next())
            .map(|(_, history)| history.clone())
            .ok_or_else(|| ProviderError::new(source, ErrorKind::NoData))?;
        Ok(Self {
            borrowed,
            provided_ms: crate::clock::now_ms(),
            candles,
            bars: Vec::new(),
            series: histories,
            opening: None,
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
            borrowed_candles: false,
            loading: false,
            error: None,
            last_fetch: Instant::now(),
            unasked_retry: false,
            data_version: Default::default(),
            candles_restated: 0,
            candles_feed: None,
            fetch_feed: 0,
            inbox: None,
            older: OlderHistory::default(),
            seek: None,
            older_inbox: None,
            fetch_generation: Arc::new(AtomicU64::new(0)),
            chart: {
                let mut card = ChartCard::default();
                card.offer_go_to();
                card
            },
            scale_mode: PriceScaleMode::default(),
            scale_inverted: false,
            session: SessionMode::Regular,
            shown_session: SessionMode::Regular,
            indicators: IndicatorConfig::default(),
            waiting_studies: None,
            drawings: ChartDrawings::default(),
            last_paper_quote: None,
            last_data_ms: None,
            provided_ms: None,
            data_as_of_ms: None,
            fetch_began_ms: 0,
            data_timeframe: None,
            partial: false,
            series_publisher: None,
            series_gap_since_ms: None,
            said_open: false,
            live: None,
            live_fold: LiveFold::default(),
            last_trade_ms: None,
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

    /// Whether a tab may hold a second one: a market chart. A portfolio card and a CoinMarketCap
    /// gauge show one thing there is only one of.
    pub(super) fn can_copy(&self) -> bool {
        self.is_market() && self.source != DataSource::CoinMarketCap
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

    /// What the chart's market is called beside a figure or an order: its symbol as the venue
    /// writes it, or the chart's title where the id says nothing.
    pub(super) fn market_name(&self) -> String {
        if self.source.is_opaque(&self.symbol) {
            self.display_title()
        } else {
            self.source.display_symbol(&self.symbol)
        }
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
            | DataSource::KuCoin
            | DataSource::BingX
            | DataSource::Gate
            | DataSource::Mexc
            | DataSource::Bitvavo
            | DataSource::Bitstamp
            | DataSource::Bitpanda
            | DataSource::Robinhood
            | DataSource::CoinGecko
            | DataSource::Alpaca
            | DataSource::Yahoo
            | DataSource::Ibkr
            | DataSource::Oanda
            | DataSource::Tiingo
            | DataSource::TwelveData
            | DataSource::DxFeed
            | DataSource::Biquote
            | DataSource::MetaTrader
            | DataSource::Deriv
            | DataSource::Vci
            | DataSource::Moex
            | DataSource::CryptoCap
            | DataSource::Custom => self.source.display_symbol(&self.symbol),
            DataSource::Hyperliquid if !self.source.is_opaque(&self.symbol) => {
                self.source.display_symbol(&self.symbol)
            }
            DataSource::DexScreener | DataSource::Hyperliquid => {
                self.source.base_asset(&self.display_title())
            }
            // With its venues, so that it reads as the same formula again.
            DataSource::Formula => self.symbol.clone(),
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

    /// Replaces the market-specific state while preserving this card's presentation settings and
    /// its indicators, which wait while the market takes none ([`Self::fit_studies`]).
    pub(super) fn replace_market(&mut self, item: &WatchlistInstrument) {
        let from = self.drawing_market();
        self.symbol = item.instrument.symbol.clone();
        self.source = item.instrument.source;
        self.apply_watchlist_metadata(item);
        self.clear_market_data();
        self.file_drawings(&from);
        self.fit_studies();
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

    /// Puts `state` on the chart as [`Self::replace_market`] does, dropping the candles of the
    /// market it had, and returns what the chart showed. The caller reloads the candles.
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
        self.fit_studies();
        current
    }

    /// Drops the candles held and all that came of asking for them: they answer a market or
    /// timeframe the chart is leaving, and so do the error shown and the request still out. The
    /// caller fetches.
    pub(super) fn forget_candles(&mut self) {
        self.candles.clear();
        self.candles_feed = None;
        self.series_publisher = None;
        self.series_gap_since_ms = None;
        self.data_as_of_ms = None;
        self.provided_ms = None;
        self.borrowed_candles = false;
        self.error = None;
        self.inbox = None;
        self.loading = false;
        self.last_data_ms = None;
        self.data_timeframe = None;
        self.partial = false;
        self.seek = None;
        self.forget_live();
        self.reset_history();
    }

    /// How long the chart has waited for the first answer to what it shows now, `None` when it is
    /// not waiting. A refresh is no wait: a market that answered with no candles has answered,
    /// however often it is asked again, and neither is a failed request the chart repeats by
    /// itself. Each request begins a wait of its own, so a change of market or timeframe starts
    /// afresh.
    pub(super) fn awaited_for(&self) -> Option<Duration> {
        (self.loading && self.last_data_ms.is_none() && !self.unasked_retry)
            .then(|| self.last_fetch.elapsed())
    }

    fn clear_market_data(&mut self) {
        self.chart.set_series(Vec::new());
        self.pm_series.clear();
        self.last_paper_quote = None;
        self.forget_candles();
    }

    /// Everything a session or a layout keeps of the chart, and a copy of it is made from.
    pub(super) fn persisted(&self) -> PersistedChart {
        let (indicators, scripts) = self.studies();
        PersistedChart {
            id: self.id,
            symbol: self.symbol.clone(),
            source: self.source,
            timeframe: self.own_timeframe,
            log_scale: self.scale_mode.is_logarithmic(),
            scale_mode: Some(self.scale_mode),
            scale_inverted: self.scale_inverted,
            session: self.session,
            y_zoom: self.chart.y_zoom(),
            indicators,
            appearance: self.chart.appearance(),
            drawings: self.stored_drawings(),
            pine_instances: scripts.to_vec(),
            candle_count: self.chart.visible_candles() as i64,
            viewport: self.chart.saved_viewport(),
            title: self.chart.title().map(str::to_owned),
            pm_series: self.pm_series.clone(),
            image_url: self.image_url.clone(),
            card: self.card,
            overlays: self.overlays.clone(),
            legend_collapsed: self.chart.legend_collapsed(),
        }
    }

    pub(super) fn restored(
        saved: PersistedChart,
        timeframe: Timeframe,
        ctx: &egui::Context,
    ) -> Self {
        let (indicators, instances) = saved.opened_studies();
        let scale_mode = saved.price_scale_mode();
        let mut chart = Self::blank(saved.id, saved.symbol, saved.source);
        chart.card = saved.card;
        chart.chart.set_title(saved.title);
        chart.pm_series = saved.pm_series;
        chart.overlays = saved.overlays;
        chart.image_url = saved.image_url;
        chart.own_timeframe = saved.timeframe;
        // Before the fetch, which asks for its hours.
        chart.session = saved.session;
        chart.fetch(saved.timeframe.unwrap_or(timeframe), ctx);
        chart.scale_mode = scale_mode;
        chart.scale_inverted = saved.scale_inverted;
        chart.chart.set_y_zoom(saved.y_zoom);
        chart.chart.set_appearance(saved.appearance);
        chart.chart.set_pine_instances(instances);
        chart.chart.set_legend_collapsed(saved.legend_collapsed);
        chart.chart.set_visible_candles(saved.candle_count as usize);
        chart.chart.restore_viewport(saved.viewport);
        chart.indicators = indicators;
        chart.fit_studies();
        chart.set_stored_drawings(saved.drawings);
        chart
    }

    /// Asks again because it is time to, not because anybody did.
    pub(super) fn refresh(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        self.fetch(timeframe, ctx);
        self.unasked_retry = self.error.is_some();
    }

    /// Someone asked for another attempt after a failure. One already on its way is theirs now.
    pub(super) fn try_again(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        if self.inbox.is_some() {
            self.unasked_retry = false;
        } else {
            self.fetch(timeframe, ctx);
        }
    }

    pub(super) fn fetch(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        if !self.is_market() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let symbol = self.symbol.clone();
        let source = self.source;
        self.show_session_of(timeframe);
        let market = self.venue_symbol();
        self.publish_series(timeframe, Instant::now());
        let count = market::history::refresh_count(
            source,
            &symbol,
            self.candles.len(),
            source.opening_candles(CANDLE_LIMIT),
        );
        self.fetch_feed = source.feed_revision(&symbol);
        // Noted before the read, so that what arrives during it is read again.
        self.data_version = crate::service::custom::changes::version_of(source, &symbol);
        self.chart.set_market(source, &symbol, timeframe);
        let choices = self.pm_series.clone();
        let repaint = Notify::from(ctx);
        let holds_none = self.candles.is_empty();

        let generation = self.fetch_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let current = Arc::downgrade(&self.fetch_generation);
        service::work_queue::submit_for_market(source, &self.symbol, move || {
            if !current
                .upgrade()
                .is_some_and(|state| state.load(Ordering::Acquire) == generation)
            {
                return;
            }
            let result = if choices.is_empty() {
                let fetch = |count| service::fetch_klines_live(&market, timeframe, count);
                let answered = if source == DataSource::MetaTrader {
                    service::metatrader::bridge()
                        .chart_candles(&market, timeframe, count, holds_none, fetch)
                } else {
                    fetch(count).map(|live| (live, None))
                };
                answered.map(|(live, opening)| Fetched {
                    candles: live.candles,
                    bars: live.bars,
                    series: Vec::new(),
                    opening,
                    borrowed: false,
                    provided_ms: crate::clock::now_ms() - live.age.as_millis() as i64,
                })
            } else {
                Fetched::from_choices(
                    source,
                    &symbol,
                    service::fetch_choices(source, &choices, timeframe, CANDLE_LIMIT),
                )
            };
            let _ = sender.send(result);
            repaint.notify();
        });

        self.inbox = Some(receiver);
        self.loading = true;
        self.unasked_retry = false;
        self.last_fetch = Instant::now();
        self.fetch_began_ms = crate::clock::now_ms();
    }

    /// Makes the chart's unconstructed bars available to alerts of the same live dataset.
    pub(super) fn publish_series(&mut self, timeframe: Timeframe, now: Instant) {
        // A multi-choice chart can substitute another outcome's bars for its base symbol.
        if !self.is_market() || !self.pm_series.is_empty() {
            self.series_publisher = None;
            return;
        }
        let market = self.venue_symbol();
        if self
            .series_publisher
            .as_ref()
            .is_none_or(|publisher| !publisher.matches(&market, timeframe))
        {
            self.series_publisher = Some(service::chart_series::ChartPublisher::new(
                market, timeframe, now,
            ));
        }
        let bars = if self.data_timeframe == Some(timeframe) {
            self.candles.as_slice()
        } else {
            &[]
        };
        if let Some(publisher) = &self.series_publisher {
            let warmed = bars.len() >= market::history::SCRIPT_DEPTH
                || self.older.is_exhausted()
                || !service::pages_back(self.source, timeframe);
            let start = bars
                .len()
                .saturating_sub(market::history::SCRIPT_DEPTH + market::history::PAGE);
            let stream_gap = self
                .series_gap_since_ms
                .map(|_| ProviderError::interrupted(self.source));
            publisher.publish(
                now,
                &bars[start..],
                self.candles_restated,
                self.candles_feed.unwrap_or_default(),
                self.error.as_ref().or(stream_gap.as_ref()),
                service::chart_series::Freshness {
                    as_of_ms: self.data_as_of_ms,
                    gap: self.series_gap_since_ms.is_some(),
                },
                warmed,
            );
        }
    }

    /// How long after a fetch began the next one is due at `now_ms`.
    pub(super) fn refresh_after(&self, now_ms: i64) -> Duration {
        let cadence = self.refresh_cadence();
        if self.error.is_some() {
            // A failed fetch is asked again as soon as any other, open market or not; where
            // requests are rationed it is left alone rather than spending them on retries.
            return if is_rationed(self.source, &self.symbol) {
                cadence.max(SLOW_RETRY_INTERVAL)
            } else {
                cadence
            };
        }
        if self
            .source
            .bars_are_settled(&self.symbol, self.shown_session, now_ms)
        {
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
        self.provided_ms = Some(now_ms);
        self.data_timeframe = Some(timeframe);
    }

    /// A live candle arrived at `now_ms`: the candles are current as of then.
    pub(super) fn note_live_arrival(&mut self, timeframe: Timeframe, now_ms: i64) {
        self.data_as_of_ms = self.data_as_of_ms.max(Some(now_ms));
        self.note_arrival(timeframe, now_ms);
    }

    /// How often the source is asked for candles while it answers.
    fn refresh_cadence(&self) -> Duration {
        let since_push = self.live.map(|mark| mark.age());
        rationed_poll(self.source, &self.symbol, since_push, SLOW_REFRESH_INTERVAL).unwrap_or(
            if self.source.reads_terminal(&self.symbol) {
                TERMINAL_REFRESH_INTERVAL
            } else {
                REFRESH_INTERVAL
            },
        )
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
            symbol: &self.symbol,
            timeframe,
            session: self.shown_session,
            newest: self.candles.last(),
            now_ms,
            data_age_ms: self.last_data_ms.map(|at| now_ms - at),
            refresh_ms: self.refresh_cadence().as_millis() as i64,
            replay,
            said_open: self.said_open,
        })
    }

    /// Forgets what the live feed delivered: the candles are another market's or timeframe's.
    pub(super) fn forget_live(&mut self) {
        self.live = None;
        self.live_fold.reset();
        self.last_trade_ms = None;
    }

    /// Whether the refresh loop should fetch again: a request is not out, the time is up, and the
    /// last answer was not that the source has no such timeframe, which asking again cannot
    /// change. The market and the timeframe are fetched when they change, whatever this says.
    pub(super) fn refresh_due(&self) -> bool {
        self.is_market()
            && self.inbox.is_none()
            && (self.has_news()
                || self.awaits_the_rest()
                || self.last_fetch.elapsed() >= self.refresh_after(crate::clock::now_ms()))
            && !self
                .error
                .as_ref()
                .is_some_and(ProviderError::is_unsupported_interval)
    }

    /// Whether the last answer was only the beginning (kept candles, or the newest few), and the
    /// rest is still to be asked for.
    pub(super) fn awaits_the_rest(&self) -> bool {
        self.is_market() && self.inbox.is_none() && self.partial && self.error.is_none()
    }

    /// Whether the request failed in a way that may pass (a timeout, too many requests, a terminal
    /// not started or still downloading, a worker that ended) before its candles were here, and it is
    /// time to ask again: seldom, since nobody looks and every hidden tab may be asking.
    pub(super) fn must_ask_again(&self) -> bool {
        if !self.is_market() || self.inbox.is_some() || !(self.candles.is_empty() || self.partial) {
            return false;
        }
        let Some(error) = &self.error else {
            return false;
        };
        let wait = match error.kind {
            // The terminal is on this computer and has the history in a moment.
            ErrorKind::Downloading => REFRESH_INTERVAL,
            ErrorKind::TerminalClosed | ErrorKind::Interrupted => HIDDEN_RETRY_INTERVAL,
            _ if error.is_transient() => HIDDEN_RETRY_INTERVAL,
            _ => return false,
        };
        self.last_fetch.elapsed() >= self.refresh_after(crate::clock::now_ms()).max(wait)
    }

    /// Tells the card whether the user's series on it has gone quiet. A provider's market says
    /// that through its fetches.
    pub(super) fn mark_stale(&mut self, now_ms: i64) {
        // A formula's is as old as the oldest of the data it is made with.
        let stale = self.source.own_series(&self.symbol).iter().any(|series| {
            crate::service::custom::changes::known_ms(series, now_ms).is_some_and(|known| {
                evaluate_freshness((series, DataSource::Custom), known, now_ms) == Freshness::Stale
            })
        });
        self.chart.set_stale(stale);
    }

    /// Whether the user's series on the chart changed since it was last read.
    fn has_news(&self) -> bool {
        (self.source.restates_history(&self.symbol) || self.source == DataSource::MetaTrader)
            && crate::service::custom::changes::version_of(self.source, &self.symbol).any
                != self.data_version.any
    }

    /// The candles held are of a feed no longer served: only a refresh may touch them.
    pub(in crate::workspace) fn of_another_feed(&self) -> bool {
        self.candles_feed
            .is_some_and(|held| held != self.source.feed_revision(&self.symbol))
    }

    /// Has history loaded back to `moment`, for a "Go to". A request that failed a moment ago is
    /// asked again at once: someone is waiting.
    pub(super) fn seek_back_to(&mut self, moment: Moment) {
        self.older.retry_now();
        if self.first_look_failed() {
            self.error = None;
        }
        self.seek = Some(moment);
    }

    /// Whether the history behind a first look was asked for and did not come. A terminal that
    /// is still downloading it has not failed.
    fn first_look_failed(&self) -> bool {
        self.partial
            && self
                .error
                .as_ref()
                .is_some_and(|error| error.kind != ErrorKind::Downloading)
    }

    /// Whether the history held reaches `moment`, or the chart will not get there.
    pub(super) fn reach(&self, timeframe: Timeframe, moment: Moment) -> Reach {
        if self.candles.is_empty() {
            // A chart whose first candles are on their way; one that failed has nothing to move.
            return if self.loading {
                Reach::Waiting
            } else {
                Reach::Ready
            };
        }
        // A first look is on its way to being the whole history.
        if self.partial {
            return if !self.first_look_failed() {
                Reach::Waiting
            } else if moment.is_held(&self.candles, self.grid()) {
                Reach::Ready
            } else {
                Reach::Failed
            };
        }
        if moment.is_held(&self.candles, self.grid())
            || !self.is_market()
            || !self.pm_series.is_empty()
            || !service::pages_back(self.source, timeframe)
            || self.older.is_exhausted()
            || self.candles.len() >= market::history::FULL_CANDLES
        {
            // As far back as there is to go.
            Reach::Ready
        } else if self.older.has_failed() {
            Reach::Failed
        } else {
            Reach::Waiting
        }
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
        let week = self.source.open_week(&self.symbol, self.grid());
        let (trading, clock) = if timeframe.is_intraday() {
            (week.ms / 60_000, 7 * 24 * 60)
        } else {
            (week.days, 7)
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
        // The history behind a first look is on its way: a page asked now would hold it up.
        if !self.is_market() || !self.pm_series.is_empty() || self.partial {
            return;
        }
        let Some(end) = market::history::page_end(&self.candles) else {
            return;
        };
        // Candles of a feed that is no longer the one served wait for the refresh that replaces
        // them.
        if self.of_another_feed() {
            return;
        }
        let feed = self.source.feed_revision(&self.symbol);
        // Near the oldest candle, ahead of the user once, while the scripts on the chart have
        // fewer candles than they are meant to run over, or for a replay that starts further back.
        let short_for_replay = self.replay_wants_older(timeframe, replay_cut);
        let sought = self
            .seek
            .is_some_and(|moment| !moment.is_held(&self.candles, self.grid()));
        let wanted = self.older.should_request(
            crate::service::pages_back(self.source, timeframe),
            self.chart.near_oldest_bar()
                || (self.older.untouched() && !self.source.reads_terminal(&self.symbol))
                || market::history::short_for_scripts(
                    self.chart.runs_scripts()
                        || self
                            .series_publisher
                            .as_ref()
                            .is_some_and(service::chart_series::ChartPublisher::has_readers),
                    self.candles.len(),
                )
                || short_for_replay
                || sought,
            self.candles.len(),
            Instant::now(),
        );
        if !wanted {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let (source, symbol) = (self.source, self.symbol.clone());
        let session = self.shown_session;
        let repaint = Notify::from(ctx);
        let asked = self.venue_symbol();
        let room = market::history::FULL_CANDLES.saturating_sub(self.candles.len());
        service::work_queue::submit_for_older(source, &self.symbol, move || {
            let page = service::chart_series::page(&asked, timeframe, end, room);
            let _ = sender.send(page);
            repaint.notify();
        });
        self.older.started();
        self.older_inbox = Some(OlderRequest {
            receiver,
            source,
            symbol,
            session,
            timeframe,
            feed,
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
            && request.session == self.shown_session
            && request.timeframe == timeframe
            && request.feed == self.source.feed_revision(&self.symbol);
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
            Err(error) if matches!(error.kind, ErrorKind::NoData | ErrorKind::NoOlderData) => {
                self.older.arrived(0);
            }
            Err(_) => self.older.failed(Instant::now()),
        }
    }

    pub(super) fn receive_fetch(&mut self, timeframe: Timeframe) {
        let Some(receiver) = &self.inbox else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(ProviderError::interrupted(self.source)),
        };

        self.loading = false;
        self.inbox = None;
        match result {
            Ok(fetched) => {
                let fetched_len = fetched.candles.len();
                // Candles of another feed, or of a fetch a change of feed overtook, take nothing
                // from what is held.
                let feed = self.fetch_feed;
                let another_feed = self.candles_feed.replace(feed).is_some_and(|held| {
                    held != feed || feed != self.source.feed_revision(&self.symbol)
                });
                let held: &[Kline] = if another_feed { &[] } else { &self.candles };
                let live_open = self
                    .live
                    .and_then(|mark| mark.guard_for(self.last_fetch))
                    .filter(|_| !another_feed);
                let grid = self.grid();
                let fresh = self.live_fold.merge_fetched(
                    grid,
                    timeframe,
                    fetched.candles,
                    fetched.bars,
                    held,
                    live_open,
                    market::history::refresh_count(
                        self.source,
                        &self.symbol,
                        fetched_len,
                        self.source.opening_candles(CANDLE_LIMIT),
                    ) as usize,
                );
                let rewritten = self.data_version.restated != self.candles_restated;
                let refreshed = market::history::refreshed(
                    self.source,
                    &self.candles,
                    fresh,
                    rewritten || another_feed,
                );
                if refreshed.restarted || rewritten || another_feed {
                    self.reset_history();
                }
                self.candles = refreshed.candles;
                self.borrowed_candles = fetched.borrowed;
                self.candles_restated = self.data_version.restated;
                if !self.pm_series.is_empty() {
                    self.chart
                        .set_series(SeriesLine::build(&self.pm_series, fetched.series));
                }
                self.error = None;
                self.partial = fetched.opening.is_some();
                // Candles from an earlier run are shown and nothing more: they are not current,
                // so no alert reads them and no countdown runs on them.
                if fetched.opening == Some(Opening::Kept) {
                    return;
                }
                // A REST snapshot accounts for the candles a reconnect missed only if it was
                // asked for after the stream broke: an older request can still be answered with
                // candles that stop short of the break.
                if self
                    .series_gap_since_ms
                    .is_some_and(|broke| self.fetch_began_ms > broke)
                {
                    self.series_gap_since_ms = None;
                }
                self.data_as_of_ms = self.data_as_of_ms.max(Some(self.fetch_began_ms));
                let now_ms = crate::clock::now_ms();
                self.note_arrival(timeframe, now_ms);
                self.provided_ms = Some(fetched.provided_ms);
            }
            Err(error) => {
                // The user's data was cleared or replaced by nothing: what was drawn is gone.
                if self.source.restates_history(&self.symbol) && error.kind == ErrorKind::NoData {
                    self.candles.clear();
                    self.reset_history();
                }
                self.error = Some(error);
            }
        }
    }
}

/// A request for the candles before the oldest one, with what it was asked for: an answer for a
/// market or timeframe the chart has left is dropped.
pub(super) struct OlderRequest {
    receiver: Receiver<Result<Vec<Kline>, ProviderError>>,
    source: DataSource,
    symbol: String,
    session: SessionMode,
    timeframe: Timeframe,
    feed: u64,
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
    use crate::workspace::test_support::candle;
    use degenview_pine::compiler::NoLibraries;
    use degenview_pine::runtime::execution::ExecutionController;

    /// A chart holding `times`, with a request for older candles outstanding that answers `page`.
    fn chart_awaiting_older(times: &[i64], page: Result<Vec<Kline>, ProviderError>) -> Chart {
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = times.iter().map(|time| candle(*time, 1.0)).collect();
        let (sender, receiver) = mpsc::channel();
        sender.send(page).unwrap();
        chart.older.started();
        chart.older_inbox = Some(OlderRequest {
            session: Default::default(),
            receiver,
            source: DataSource::Binance,
            symbol: "BTCUSDT".into(),
            timeframe: Timeframe::HOUR_1,
            feed: 0,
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
    fn a_terminal_on_this_computer_is_asked_every_second() {
        let mut chart = Chart::blank(1, "EURUSD", DataSource::MetaTrader);
        assert_eq!(chart.refresh_after(MIDSESSION), TERMINAL_REFRESH_INTERVAL);
        // A formula reading it is asked as often; one that does not is not.
        let formula = Chart::blank(2, "MT5:EURUSD/MT5:GBPUSD", DataSource::Formula);
        assert_eq!(formula.refresh_after(MIDSESSION), TERMINAL_REFRESH_INTERVAL);
        let web = Chart::blank(3, "BTCUSDT/ETHUSDT", DataSource::Formula);
        assert_eq!(web.refresh_after(MIDSESSION), REFRESH_INTERVAL);
        chart.error = Some(ProviderError::refused(DataSource::MetaTrader, "down"));
        assert_eq!(chart.refresh_after(MIDSESSION), TERMINAL_REFRESH_INTERVAL);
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
        chart.inbox = Some(receiver);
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
    fn a_first_look_at_a_terminals_history_is_followed_by_the_rest() {
        for opening in [Opening::Kept, Opening::Newest] {
            let mut chart = Chart::blank(1, "EURUSD", DataSource::MetaTrader);
            let (sender, receiver) = mpsc::channel();
            sender
                .send(Ok(Fetched {
                    candles: vec![candle(1, 1.0), candle(2, 1.0)],
                    bars: Vec::new(),
                    series: Vec::new(),
                    opening: Some(opening),
                    borrowed: false,
                    provided_ms: crate::clock::now_ms(),
                }))
                .unwrap();
            chart.inbox = Some(receiver);
            chart.receive_fetch(Timeframe::HOUR_1);
            assert_eq!(open_times(&chart), [1, 2]);
            assert!(
                chart.refresh_due(),
                "{opening:?}: the rest is asked at once"
            );
            // Candles kept from an earlier run are not current: nothing may act on them.
            let current = chart.data_as_of_ms.is_some() && chart.data_timeframe.is_some();
            assert_eq!(current, opening == Opening::Newest, "{opening:?}");
            // No page is asked that would hold the rest up.
            chart.request_older(Timeframe::HOUR_1, None, &egui::Context::default());
            assert!(chart.older_inbox.is_none(), "{opening:?}");
        }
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
                opening: None,
                borrowed: false,
                provided_ms: crate::clock::now_ms(),
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.receive_fetch(Timeframe::HOUR_1);
    }

    #[test]
    fn candles_of_another_feed_keep_nothing_of_the_one_held() {
        let mut chart = Chart::blank(1, "AAPL", DataSource::Alpaca);
        refresh(&mut chart, vec![candle(10, 1.0), candle(20, 2.0)]);
        refresh(&mut chart, vec![candle(20, 2.0)]);
        assert_eq!(chart.candles.len(), 2, "one feed's refresh keeps the older");
        chart.candles_feed = Some(u64::MAX);
        refresh(&mut chart, vec![candle(20, 2.0)]);
        assert_eq!(chart.candles.len(), 1);
    }

    #[test]
    fn a_page_out_when_the_series_is_rewritten_is_not_put_before_it() {
        let mut chart = chart_awaiting_older(&[20], Ok(vec![candle(10, 1.0)]));
        chart.data_version.restated += 1;
        refresh(&mut chart, vec![candle(20, 2.0)]);
        chart.receive_older(Timeframe::HOUR_1);
        assert_eq!(chart.candles.len(), 1);
    }

    #[test]
    fn an_older_page_asked_on_another_feed_is_dropped() {
        let mut chart = chart_awaiting_older(&[20], Ok(vec![candle(10, 1.0)]));
        chart.older_inbox.as_mut().expect("asked").feed = u64::MAX;
        chart.receive_older(Timeframe::HOUR_1);
        assert_eq!(chart.candles.len(), 1);
    }

    /// A refresh asked for before the live stream broke can be answered after it, with candles
    /// that stop short of the break: the gap stands until an answer to a later request.
    #[test]
    fn a_refresh_asked_before_the_stream_broke_leaves_the_gap_open() {
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.fetch_began_ms = 1_000;
        chart.series_gap_since_ms = Some(1_500);
        refresh(&mut chart, vec![candle(10, 1.0)]);
        assert_eq!(chart.series_gap_since_ms, Some(1_500));
        chart.fetch_began_ms = 1_501;
        refresh(&mut chart, vec![candle(10, 1.0), candle(11, 1.0)]);
        assert_eq!(chart.series_gap_since_ms, None);
    }

    #[test]
    fn a_formula_is_read_again_when_the_users_data_in_it_changes() {
        let symbol = "CUSTOM:CHART_LEG/BINANCE:BTCUSDT";
        let mut chart = Chart::blank(1, symbol, DataSource::Formula);
        chart.last_fetch = Instant::now();
        assert!(!chart.refresh_due());
        let code = degenview_data_core::SymbolCode::parse("CHART_LEG").unwrap();
        crate::service::custom::changes::note_for_test(&code, true);
        assert!(chart.refresh_due());
    }

    #[test]
    fn the_users_series_is_read_again_when_it_changes_and_replaces_what_is_drawn() {
        let mut chart = Chart::blank(1, "CHART_NEWS", DataSource::Custom);
        chart.last_fetch = Instant::now();
        assert!(!chart.refresh_due());
        let code = degenview_data_core::SymbolCode::parse("CHART_NEWS").unwrap();
        let store = {
            use degenview_market::ports::series::SeriesLibrary;
            crate::service::custom::library().observations().unwrap()
        };
        let tick = degenview_data_core::Values::Tick { price: 1.0 };
        store
            .write(&code, &[degenview_data_core::Observation::at(1, tick)])
            .unwrap();
        assert!(chart.refresh_due(), "what arrived is read at once");

        // What `fetch` notes before it reads.
        let noted = |chart: &mut Chart| {
            chart.data_version = crate::service::custom::changes::version("CHART_NEWS");
        };
        noted(&mut chart);
        refresh(&mut chart, vec![candle(1, 1.0), candle(2, 1.0)]);
        // A history rewritten without its oldest bar does not keep it.
        crate::service::custom::changes::note_for_test(&code, true);
        noted(&mut chart);
        refresh(&mut chart, vec![candle(2, 2.0), candle(3, 2.0)]);
        assert_eq!(open_times(&chart), vec![2, 3]);
        // One that only grew keeps it, so a script on it goes on instead of starting over.
        crate::service::custom::changes::note_for_test(&code, false);
        noted(&mut chart);
        refresh(&mut chart, vec![candle(3, 2.0), candle(4, 2.0)]);
        assert_eq!(open_times(&chart), vec![2, 3, 4]);

        // Cleared: nothing is left to draw.
        let (sender, receiver) = mpsc::channel();
        let nothing = ProviderError::new(DataSource::Custom, ErrorKind::NoData);
        sender.send(Err(nothing)).unwrap();
        chart.inbox = Some(receiver);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert!(chart.candles.is_empty());
    }

    #[test]
    fn history_filled_in_backwards_is_paged_to_after_the_start_was_reached() {
        let mut chart = Chart::blank(1, "CHART_FILLED", DataSource::Custom);
        refresh(&mut chart, vec![candle(10, 1.0)]);
        // Asked while the history was still being read: there was nothing older yet.
        chart.older.started();
        chart.older.arrived(0);
        assert!(chart.older.is_exhausted());
        chart.data_version.restated += 1;
        refresh(&mut chart, vec![candle(10, 1.0)]);
        assert!(!chart.older.is_exhausted());
    }

    #[test]
    fn a_series_gone_quiet_is_marked_and_no_longer_once_it_speaks() {
        use degenview_data_core::{DataKind, Observation, SymbolCode, SymbolDefinition, Values};
        use degenview_market::ports::series::SeriesLibrary;
        let code = SymbolCode::parse("CHART_QUIET").unwrap();
        let mut definition = SymbolDefinition::new(code.clone(), "test", DataKind::Ticks);
        definition.stale_after_secs = Some(60);
        crate::service::custom::add_for_test(definition);
        let mut chart = Chart::blank(1, "CHART_QUIET", DataSource::Custom);
        let tick = |at| Observation::at(at, Values::Tick { price: 1.0 });
        let store = crate::service::custom::library().observations().unwrap();
        store.write(&code, &[tick(1_000)]).unwrap();
        chart.mark_stale(61_000);
        assert!(!chart.chart.shown_stale());
        chart.mark_stale(61_001);
        assert!(chart.chart.shown_stale());
        store.write(&code, &[tick(62_000)]).unwrap();
        chart.mark_stale(62_000);
        assert!(!chart.chart.shown_stale());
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
                opening: None,
                borrowed: false,
                provided_ms: crate::clock::now_ms(),
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.receive_fetch(Timeframe::HOUR_1);
        chart
    }

    #[test]
    fn an_answer_is_as_old_as_the_provider_gave_it_not_as_it_was_collected() {
        let mut chart = Chart::blank(1, "pair", DataSource::DexScreener);
        let given_ms = crate::clock::now_ms() - 90_000;
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(Fetched {
                candles: vec![candle(1, 1.0)],
                bars: Vec::new(),
                series: Vec::new(),
                opening: None,
                borrowed: false,
                provided_ms: given_ms,
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.receive_fetch(Timeframe::HOUR_1);
        assert_eq!(chart.provided_ms, Some(given_ms));
        assert!(chart.last_data_ms.is_some_and(|at| at > given_ms));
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
    fn a_history_that_restarts_is_still_wanted_back_to_the_date_asked() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(Vec::new()));
        chart.seek_back_to(Moment::At(0));
        // A newer page that does not join the candles held replaces them.
        chart.reset_history();
        assert_eq!(chart.seek, Some(Moment::At(0)));
        chart.forget_candles();
        assert_eq!(chart.seek, None, "another market's candles");
    }

    #[test]
    fn a_first_look_whose_history_failed_is_not_waited_for() {
        let mut chart = chart_awaiting_older(&[10, 11], Ok(Vec::new()));
        chart.partial = true;
        let before = Moment::At(0);
        let reach = |chart: &Chart| chart.reach(Timeframe::HOUR_1, before);
        assert!(matches!(reach(&chart), Reach::Waiting));
        chart.error = Some(ProviderError::new(
            DataSource::MetaTrader,
            ErrorKind::Downloading,
        ));
        assert!(matches!(reach(&chart), Reach::Waiting), "still coming");
        chart.error = Some(ProviderError::interrupted(DataSource::MetaTrader));
        assert!(matches!(reach(&chart), Reach::Failed));
        // Asking again asks the provider again.
        chart.seek_back_to(before);
        assert!(matches!(reach(&chart), Reach::Waiting));
    }

    #[test]
    fn a_new_market_is_not_told_what_the_old_one_answered() {
        let mut chart = Chart::blank(1, "GONE", DataSource::Binance);
        chart.error = Some(ProviderError::new(
            DataSource::Binance,
            ErrorKind::UnknownSymbol,
        ));
        let (_sender, receiver) = mpsc::channel();
        chart.inbox = Some(receiver);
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

    /// A request is out, and `answer` is what came back for it.
    fn answer_fetch(chart: &mut Chart, answer: Result<Vec<Kline>, ProviderError>) {
        let (sender, receiver) = mpsc::channel();
        let fetched = answer.map(|candles| Fetched {
            candles,
            bars: Default::default(),
            series: Vec::new(),
            opening: None,
            borrowed: false,
            provided_ms: crate::clock::now_ms(),
        });
        sender.send(fetched).expect("the chart holds the receiver");
        chart.inbox = Some(receiver);
        chart.loading = true;
        chart.receive_fetch(Timeframe::MINUTE_1);
    }

    #[test]
    fn a_chart_awaits_its_first_answer_once_for_each_series_it_is_put_on() {
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Kraken);
        assert!(chart.awaited_for().is_none(), "nothing is asked yet");
        chart.loading = true;
        chart.last_fetch = Instant::now() - Duration::from_secs(5);
        assert!(chart.awaited_for().is_some_and(|wait| wait.as_secs() >= 5));

        // The market has no candles: that is an answer, and asking again is only a refresh.
        answer_fetch(&mut chart, Ok(Vec::new()));
        assert!(chart.awaited_for().is_none());
        chart.loading = true;
        assert!(chart.candles.is_empty() && chart.awaited_for().is_none());

        // Another timeframe or session drops the candles, and what arrived with them. The request
        // for the new one begins a wait of its own, not a continuation of the last.
        answer_fetch(&mut chart, Ok(vec![candle(1, 1.0)]));
        chart.forget_candles();
        chart.loading = true;
        chart.last_fetch = Instant::now();
        assert!(chart.awaited_for().is_some_and(|wait| wait.as_secs() < 5));
    }

    /// The busy mark of a wait keeps the window repainting, so a provider that stays away must not
    /// have the chart waiting for as long as it does.
    #[test]
    fn a_failed_chart_waits_only_for_an_attempt_someone_asked_for() {
        let ctx = egui::Context::default();
        let timeframe = Timeframe::MINUTE_1;
        let down = || Err(ProviderError::interrupted(DataSource::DexScreener));
        // The requests are only queued: each is answered here.
        let mut chart = Chart::blank(1, "pair", DataSource::DexScreener);
        chart.fetch(timeframe, &ctx);
        assert!(chart.awaited_for().is_some(), "the first look");

        answer_fetch(&mut chart, down());
        chart.refresh(timeframe, &ctx);
        assert!(chart.inbox.is_some() && chart.awaited_for().is_none());

        // "Try again" pressed meanwhile: that attempt is waited for, and no second one is made.
        let asked = chart.last_fetch;
        chart.try_again(timeframe, &ctx);
        assert!(chart.awaited_for().is_some());
        assert_eq!(chart.last_fetch, asked);

        // Pressed between two attempts, it makes one.
        answer_fetch(&mut chart, down());
        assert!(chart.inbox.is_none());
        chart.try_again(timeframe, &ctx);
        assert!(chart.inbox.is_some() && chart.awaited_for().is_some());

        // Another timeframe, whose own first look has not failed.
        answer_fetch(&mut chart, down());
        chart.refresh(timeframe, &ctx);
        chart.forget_candles();
        chart.fetch(timeframe, &ctx);
        assert!(chart.awaited_for().is_some());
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
        let choices = || {
            vec![
                ("a".into(), Vec::new()),
                ("b".into(), vec![bar(1), bar(2)]),
                ("c".into(), vec![bar(3)]),
            ]
        };
        // The lead choice has no history: the next one's stands in, and says so.
        let fetched =
            Fetched::from_choices(DataSource::Polymarket, "a", choices()).expect("some history");
        assert_eq!(fetched.candles.len(), 2);
        assert_eq!(fetched.series.len(), 3);
        assert!(fetched.borrowed);
        let own =
            Fetched::from_choices(DataSource::Polymarket, "c", choices()).expect("some history");
        assert_eq!((own.candles.len(), own.borrowed), (1, false));
        let none =
            Fetched::from_choices(DataSource::Polymarket, "a", vec![("a".into(), Vec::new())]);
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
            session: Default::default(),
            timeframe: None,
            id: 1,
            symbol: "111".into(),
            source: DataSource::Polymarket,
            log_scale: false,
            scale_mode: None,
            scale_inverted: false,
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

    /// An exchange open a few hours a day is reached from much further back than a market open
    /// around the clock: the same stretch of time holds that many fewer bars.
    #[test]
    fn a_replay_reaches_further_back_on_an_exchange_with_short_hours() {
        let quarter = Timeframe::parse("15m").unwrap();
        let step = quarter.nominal_ms();
        let start = 2_000_000 * step;
        let back = Some(start - 2 * market::history::FULL_CANDLES as i64 * step);
        for (symbol, source, reaches) in [
            ("BTCUSDT", DataSource::Binance, false),
            ("2222.SR", DataSource::Yahoo, true),
            ("FPT", DataSource::Vci, true),
        ] {
            let mut chart = Chart::blank(1, symbol, source);
            chart.candles = (0..1_000).map(|n| candle(start + n * step, 1.0)).collect();
            assert_eq!(chart.replay_wants_older(quarter, back), reaches, "{symbol}");
        }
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
