//! What a watchlist row shows for one market. Transient: never stored with a
//! watchlist, and a missing value stays `None` so the row shows a dash, not zero.

use crate::format::in_currency;
use crate::i18n::number::{abbreviate, trimmed};
use crate::i18n::{tr, tr_c};
use crate::model::PriceFormat;
use degenview_market_core::DataSource;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::crypto_cap;
use degenview_market_core::market::custom;
use degenview_market_core::market::quote::{
    ExtendedQuote, ExtendedTrade, OwnReading, SourceQuote, VolumeKind,
};
use degenview_market_core::market::session::{self, SessionMode, forex};

/// Text for a value the provider did not supply.
pub const MISSING: &str = "–";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeBasis {
    Rolling24h,
    PreviousClose,
    Window,
}

impl ChangeBasis {
    pub fn for_source(source: DataSource) -> Self {
        match source {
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
            | DataSource::Hyperliquid
            | DataSource::CoinGecko
            | DataSource::DexScreener
            | DataSource::Oanda
            | DataSource::MetaTrader
            | DataSource::Tiingo
            | DataSource::Deriv
            | DataSource::CryptoCap => Self::Rolling24h,
            // Its price is the newest day's close against the one before it.
            DataSource::Alpaca
            | DataSource::Yahoo
            | DataSource::Ibkr
            | DataSource::TwelveData
            | DataSource::DxFeed
            | DataSource::Vci
            | DataSource::Moex
            | DataSource::Biquote
            | DataSource::Formula
            | DataSource::Custom => Self::PreviousClose,
            DataSource::Polymarket | DataSource::Kalshi | DataSource::CoinMarketCap => Self::Window,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rolling24h => tr!("Change over the last 24 hours"),
            Self::PreviousClose => tr!("Change since the previous close"),
            Self::Window => tr!("Change over the market's comparison window"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Freshness {
    Live,
    Stale,
    MarketClosed,
    Unavailable,
    Unsupported,
}

impl Freshness {
    pub fn label(self) -> &'static str {
        match self {
            Self::Live => tr!("Live"),
            Self::Stale => tr!("Stale"),
            Self::MarketClosed => tr!("Market closed"),
            Self::Unavailable => tr!("No quote"),
            Self::Unsupported => tr!("No quotes for this market"),
        }
    }

    /// [`Self::label`] for a market published `delay` late: its price is never called live.
    pub fn label_for(self, delay: Option<std::time::Duration>) -> &'static str {
        match (self, delay) {
            (Self::Live, Some(_)) => tr_c!("watchlist status", "Delayed"),
            _ => self.label(),
        }
    }

    /// Whether the price can be shown as current.
    pub fn is_current(self) -> bool {
        matches!(self, Self::Live | Self::MarketClosed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchlistQuote {
    pub last: Option<f64>,
    pub change: Option<f64>,
    pub change_percent: Option<f64>,
    pub change_basis: Option<ChangeBasis>,
    pub volume: Option<f64>,
    pub volume_kind: Option<VolumeKind>,
    pub timestamp_ms: Option<i64>,
    pub feed_delay: Option<std::time::Duration>,
    pub freshness: Freshness,
    /// Why a quote is missing, when the provider said ("Add your Alpaca API key in Settings").
    pub note: Option<String>,
    /// The extended-hours price, while a stock's regular session is shut. `last` stays the
    /// latest trade the source gave; what a watchlist shows beside this is [`Self::shown`].
    pub extended: Option<ExtendedQuote>,
    /// For a formula made with the user's own series: the newest of each it was made from.
    pub own: Vec<OwnReading>,
}

/// The price and move a watchlist shows as the market's own: the regular session's while an
/// extended-hours price stands beside it, as TradingView lists a stock, else the latest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShownFigures {
    pub last: Option<f64>,
    pub change: Option<f64>,
    pub change_percent: Option<f64>,
}

impl Default for WatchlistQuote {
    fn default() -> Self {
        Self {
            last: None,
            change: None,
            change_percent: None,
            change_basis: None,
            volume: None,
            volume_kind: None,
            timestamp_ms: None,
            feed_delay: None,
            freshness: Freshness::Unavailable,
            note: None,
            extended: None,
            own: Vec::new(),
        }
    }
}

/// A per-subscription delay takes precedence over the venue's fixed schedule.
pub fn quote_delay(
    quote: Option<&WatchlistQuote>,
    instrument: &degenview_market_core::InstrumentId,
) -> Option<std::time::Duration> {
    quote
        .and_then(|q| q.feed_delay)
        .or_else(|| instrument.source.data_delay(&instrument.symbol))
}

impl WatchlistQuote {
    pub fn alert_age_limit_secs(&self, instrument: &degenview_market_core::InstrumentId) -> i64 {
        self.feed_delay.map_or_else(
            || maximum_price_age_secs((&instrument.symbol, instrument.source)),
            |delay| delay.as_secs() as i64 + 60,
        )
    }

    /// The price tag needs only the trade. IBKR delivers its dated closes
    /// separately, so waiting for a percentage would cost another quote round.
    pub fn extended_trade(&self, source: DataSource, now_ms: i64) -> Option<ExtendedTrade> {
        if !self.freshness.is_current() {
            return None;
        }
        if let Some(quote) = self.extended {
            return quote.holds_at(now_ms).then(|| quote.into());
        }
        if source == DataSource::Ibkr && self.freshness == Freshness::MarketClosed {
            return ExtendedTrade::outside_regular(self.last?, self.timestamp_ms?, now_ms);
        }
        None
    }

    pub fn shown(&self) -> ShownFigures {
        let Some(extended) = &self.extended else {
            return ShownFigures {
                last: self.last,
                change: self.change,
                change_percent: self.change_percent,
            };
        };
        let (last, previous) = (
            extended.regular_close,
            extended.previous_close.filter(|close| *close > 0.0),
        );
        ShownFigures {
            last: Some(last),
            change: previous.map(|previous| last - previous),
            change_percent: previous.map(|previous| (last / previous - 1.0) * 100.0),
        }
    }

    /// This quote at the price a live chart of the market shows, so that the two read the same.
    /// A chart has such a price only while its market trades, so a quote still labelled shut is
    /// of before the open. The change is counted from the quote's own reference while that still
    /// is the price's: the previous close of a quote from the session the chart is in, or a window
    /// a current quote measured. Else it is left out. A quote with no price stays without.
    pub fn at_chart_price(
        &self,
        (symbol, source): (&str, DataSource),
        price: f64,
        provided_ms: i64,
    ) -> Self {
        let Some(last) = self.last else {
            return self.clone();
        };
        // A market published late is that far behind the provider's answer.
        let reached_ms = source.market_time_ms(symbol, SessionMode::Regular, provided_ms);
        let reference_holds = match self.change_basis {
            Some(ChangeBasis::PreviousClose) => self.timestamp_ms.is_some_and(|quoted_ms| {
                let grid = source.market_grid(symbol);
                // A trade of before the open is measured from the session before's reference.
                (!grid.is_us_session() || grid.is_open(quoted_ms))
                    && trading_day((symbol, source), quoted_ms)
                        == trading_day((symbol, source), reached_ms)
            }),
            _ => self.freshness == Freshness::Live,
        };
        let previous = self
            .change
            .filter(|_| reference_holds)
            .map(|change| last - change);
        let (change, change_percent) = price_move(source, price, previous);
        Self {
            last: Some(price),
            change,
            change_percent,
            timestamp_ms: Some(reached_ms),
            freshness: Freshness::Live,
            // The market trades: a pre or post market price is of a break that is over.
            extended: None,
            ..self.clone()
        }
    }

    /// The same quote with its change measured from `previous`, the previous daily close,
    /// instead of the rolling 24 hours the exchange or broker gives.
    pub fn since_previous_close(&self, previous: f64) -> Self {
        if !(previous.is_finite() && previous > 0.0) {
            return self.clone();
        }
        let Some(last) = self.last.filter(|last| last.is_finite()) else {
            return self.clone();
        };
        Self {
            change: Some(last - previous),
            change_percent: Some((last / previous - 1.0) * 100.0),
            change_basis: Some(ChangeBasis::PreviousClose),
            ..self.clone()
        }
    }

    pub fn unsupported(note: Option<String>) -> Self {
        Self {
            freshness: Freshness::Unsupported,
            note,
            ..Self::default()
        }
    }

    /// The same quote re-labelled, for the last known value of a source that stopped answering.
    pub fn with_freshness(&self, freshness: Freshness) -> Self {
        Self {
            freshness,
            ..self.clone()
        }
    }

    /// A provider's answer as a row value. Change is the provider's own reference (rolling
    /// 24h, or the previous close for stocks); with no usable reference it stays `None`
    /// rather than being guessed from other data.
    pub fn from_source(
        (symbol, source): (&str, DataSource),
        quote: &SourceQuote,
        received_at_ms: i64,
    ) -> Self {
        let (change, percent) = price_move(source, quote.price, quote.previous_day_price);
        // A formula is current only while the user's data in it is.
        let outdated = quote
            .own
            .iter()
            .filter(|reading| {
                own_age_limit_secs(DataSource::Custom, &reading.series).is_some_and(|window| {
                    received_at_ms - reading.known_ms > window.saturating_mul(1_000)
                })
            })
            .map(|reading| reading.known_ms)
            .min();
        Self {
            last: Some(quote.price),
            change,
            change_percent: percent,
            change_basis: Some(ChangeBasis::for_source(source)),
            volume: quote.volume_24h,
            volume_kind: quote.volume_kind,
            feed_delay: quote.feed_delay,
            // When the price was last the market's; unknown stays unknown.
            timestamp_ms: (!quote.trade_time_unknown)
                .then(|| outdated.or(quote.timestamp_ms).unwrap_or(received_at_ms)),
            freshness: match evaluate_freshness(
                (symbol, source),
                confirmed_ms(source, quote.timestamp_ms, received_at_ms),
                received_at_ms,
            ) {
                _ if outdated.is_some() => Freshness::Stale,
                Freshness::Live if quote.market_closed => Freshness::MarketClosed,
                freshness => freshness,
            },
            note: None,
            extended: quote.extended,
            own: quote.own.clone(),
        }
    }
}

/// The change from `previous` to `price`, and the same in percent; neither without a usable
/// reference.
fn price_move(source: DataSource, price: f64, previous: Option<f64>) -> (Option<f64>, Option<f64>) {
    let Some(previous) = previous.filter(|previous| previous.is_finite() && price.is_finite())
    else {
        return (None, None);
    };
    let delta = price - previous;
    if source.is_prediction_market() {
        // Percentage points of probability.
        (Some(delta), Some(delta * 100.0))
    } else {
        // Elsewhere a reference at or below zero is a bad price, and gives no move.
        (
            (previous > 0.0 || source.takes_values_below_zero()).then_some(delta),
            source
                .move_has_share(previous, price)
                .then(|| (price / previous - 1.0) * 100.0),
        )
    }
}

/// The day a market's previous close is counted by: the day of its own grid (the currency
/// market's trading day, the exchange's calendar day in its zone, the UTC day for crypto and
/// European funds), and New York's for the sessions dated there.
fn trading_day((symbol, source): (&str, DataSource), t_ms: i64) -> i64 {
    match source.market_grid(symbol) {
        Grid::UsEquities | Grid::Toronto | Grid::CboeFull => session::local_day(t_ms),
        grid => grid.trading_day(t_ms),
    }
}

// MARK: Freshness

/// Seconds between refreshes of a source while a sidebar is visible.
pub fn refresh_interval_secs(source: DataSource) -> u64 {
    match source {
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Oanda
        | DataSource::Tiingo
        | DataSource::Biquote
        | DataSource::MetaTrader
        | DataSource::Vci
        // Read from this computer.
        | DataSource::Custom => 5,
        // Every ticker is one request, which weighs 25 of Bitvavo's 1,000 a minute.
        // Hyperliquid's quotes are one query per dex, each weighing 20 of 1,200 a minute.
        // KuCoin's and BingX's socket bring their prices; the poll beside it is every ticker, half a
        // megabyte of them.
        // The Moscow Exchange's are a quarter hour late whatever the pace, and its service states no
        // limit.
        DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Moex
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::DexScreener
        | DataSource::Hyperliquid
        // A request for every leg.
        | DataSource::Formula => 10,
        // Every share is a short stream of its own from the program on this computer, which
        // holds a hundred at a time.
        DataSource::Ibkr => 15,
        // A connection of its own each round.
        DataSource::DxFeed => 15,
        DataSource::CoinGecko | DataSource::Polymarket | DataSource::Kalshi => 30,
        // Every market is a request of its own, out of 220 a minute; its socket brings the price.
        DataSource::Deriv => 30,
        // Every market is a credit, out of the plan's 8 a minute and 800 a day: a minute apart.
        DataSource::TwelveData => 60,
        // Its readings come every five minutes and are kept for one.
        DataSource::CryptoCap => 60,
        DataSource::CoinMarketCap => 0,
    }
}

/// How old a price's own time may be when a price alert judges it. A current market's price is
/// as old as its row may be; a market published late ([`DataSource::data_delay`]) sends prices
/// that are the delay old when they are new, with a minute for its own pace (VIX quotes reached
/// 912 seconds on a 900 second delay).
pub fn maximum_price_age_secs((symbol, source): (&str, DataSource)) -> i64 {
    if let Some(secs) = own_age_limit_secs(source, symbol) {
        return secs;
    }
    if source.open_interest_of(symbol).is_some() {
        return OPEN_INTEREST_PRICE_AGE_SECS;
    }
    match source.data_delay(symbol) {
        Some(delay) => delay.as_secs() as i64 + 60,
        None => maximum_age_secs(source),
    }
}

/// How old the newest reading of a crypto market cap is allowed to be, which is also how old its
/// own time is when a price alert judges it. The readings are one `FINEST_SPACING_MS` (five
/// minutes) apart, so the newest is up to a spacing old on the day it is new, and then the website
/// publishes it some minutes after its time, the kept window serves it for a minute and the row
/// is polled once a minute: two spacings hold all of that, where a bound under the spacing would
/// call every reading stale and never let an alert judge a price.
const CRYPTO_CAP_PRICE_AGE_SECS: i64 = 2 * crypto_cap::FINEST_SPACING_MS / 1_000;

/// Open interest is counted every five minutes and published some minutes after, so the newest
/// count is up to two spacings old; a minute more for the poll.
const OPEN_INTEREST_PRICE_AGE_SECS: i64 = 11 * 60;

/// How long after its last refresh a price is still shown as current: a few poll
/// intervals, so one missed round does not dim a row but a real outage does.
pub fn maximum_age_secs(source: DataSource) -> i64 {
    match source {
        DataSource::Binance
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
        | DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Oanda
        | DataSource::Tiingo
        | DataSource::Biquote
        | DataSource::MetaTrader
        | DataSource::Vci
        | DataSource::Moex => 45,
        DataSource::DexScreener
        | DataSource::Hyperliquid
        | DataSource::Formula
        | DataSource::Ibkr
        | DataSource::DxFeed => 60,
        // Three rounds, which a plan's budget may spread over more than one minute.
        DataSource::TwelveData => 180,
        // Coinbase is refreshed from REST every 30 seconds when the socket has been quiet, and
        // Deriv is polled that often.
        DataSource::Coinbase | DataSource::Deriv => 90,
        DataSource::CoinGecko | DataSource::Polymarket | DataSource::Kalshi => 120,
        DataSource::CryptoCap => CRYPTO_CAP_PRICE_AGE_SECS,
        DataSource::CoinMarketCap => 0,
        // What a series says of itself comes first ([`maximum_price_age_secs`]); this is for one
        // that says nothing, so that values imported from long ago set off no alert.
        DataSource::Custom => 300,
    }
}

/// How old the user's own series says its newest value may be.
fn own_age_limit_secs(source: DataSource, symbol: &str) -> Option<i64> {
    (source == DataSource::Custom)
        .then(|| custom::find(symbol)?.stale_after_secs)
        .flatten()
        .map(|secs| i64::try_from(secs).unwrap_or(i64::MAX / 1_000))
}

/// How old a price read from what is kept may be and still read as current: a quiet pair's
/// quotes can be this far apart.
const KEPT_PRICE_AGE_SECS: i64 = 300;

/// When a price was last known to be the market's: when it was received, except for a source
/// that may answer from a reading it kept ([`DataSource::answers_with_kept_readings`]: Tiingo's
/// archive, the crypto market caps' windows), where only the price's own time (`price_ms`) says:
/// a round that succeeds with a reading from before the outage confirms nothing newer than it.
pub fn confirmed_ms(source: DataSource, price_ms: Option<i64>, received_at_ms: i64) -> i64 {
    match price_ms {
        Some(at) if source.answers_with_kept_readings() || source == DataSource::Custom => {
            at.min(received_at_ms)
        }
        _ => received_at_ms,
    }
}

/// `Stale` once what was last confirmed ([`confirmed_ms`]) is older than the source's window; a
/// market that is shut reads `MarketClosed` (its last price is the close, still current); else
/// `Live`. While a currency market is shut, a kept price ages only by what the market traded after
/// it, so Friday's close stays current over the weekend and a price from before it does not. Once
/// it trades again the price ages by the clock, and Friday's close is stale at once.
pub fn evaluate_freshness(
    (symbol, source): (&str, DataSource),
    confirmed_at_ms: i64,
    now_ms: i64,
) -> Freshness {
    // A series of the user's ages only if it says how fast; it has no hours to be shut in.
    if source == DataSource::Custom {
        let stale = own_age_limit_secs(source, symbol)
            .is_some_and(|window| now_ms - confirmed_at_ms > window.saturating_mul(1_000));
        return if stale {
            Freshness::Stale
        } else {
            Freshness::Live
        };
    }
    let kept = source.answers_from_kept_prices();
    let window = if kept {
        KEPT_PRICE_AGE_SECS
    } else {
        maximum_age_secs(source)
    };
    let age_ms = if kept && !forex::is_open(now_ms) {
        forex::open_between(confirmed_at_ms, now_ms)
    } else {
        now_ms - confirmed_at_ms
    };
    if age_ms > window * 1_000 {
        return Freshness::Stale;
    }
    if is_shut((symbol, source), now_ms) {
        return Freshness::MarketClosed;
    }
    Freshness::Live
}

/// Whether the market's hours say it is not trading, at the time the prices arriving at `now_ms`
/// are from: a late market still shows the last close for the delay after the open, and moves for
/// as long after the close.
pub fn is_shut((symbol, source): (&str, DataSource), now_ms: i64) -> bool {
    let (source, symbol) = source.hours_market(symbol);
    let symbol = &*symbol;
    let grid = source.market_grid(symbol);
    let market_ms = source.market_time_ms(symbol, SessionMode::Regular, now_ms);
    // A currency market rests over the weekend, and a future also in the hours its exchange keeps
    // between sessions.
    let resting = match source.trading_day_contract(symbol) {
        Some(_) => !source.trades_at(symbol, SessionMode::Regular, market_ms),
        None => source.answers_from_kept_prices() && !forex::is_open(now_ms),
    };
    // An exchange with hours of its own, not New York's.
    let exchange_shut = source
        .schedule(symbol)
        .is_some_and(|schedule| !schedule.is_open(market_ms));
    (grid.is_us_session() && !grid.is_open(market_ms)) || resting || exchange_shut
}

// MARK: Formatting

/// Which way a quote moved. Its figures carry a sign too, so it never rests on colour alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Up,
    Down,
    Flat,
}

pub fn direction(quote: Option<&WatchlistQuote>) -> Direction {
    let value = quote
        .map(WatchlistQuote::shown)
        .and_then(|shown| shown.change_percent.or(shown.change));
    direction_of(value)
}

fn direction_of(value: Option<f64>) -> Direction {
    match value {
        Some(value) if value > 0.0 => Direction::Up,
        Some(value) if value < 0.0 => Direction::Down,
        _ => Direction::Flat,
    }
}

fn is_probability(source: Option<DataSource>) -> bool {
    source.is_some_and(DataSource::is_prediction_market)
}

/// 0…1 → "66.5%". Clamped, since a stale quote can overshoot slightly.
fn probability_text(value: f64) -> String {
    format!("{:.1}%", (value * 100.0).clamp(0.0, 100.0))
}

/// `format` is how the market writes its prices where it has a way of its own
/// ([`PriceFormat::quoted`]): its places, or units.
pub fn last_text(
    quote: Option<&WatchlistQuote>,
    source: Option<DataSource>,
    format: PriceFormat,
) -> String {
    quote.and_then(|quote| quote.shown().last).map_or_else(
        || MISSING.to_owned(),
        |last| {
            if is_probability(source) {
                probability_text(last)
            } else {
                format.format(last)
            }
        },
    )
}

/// `value` as the market `symbol` of `source` writes a price: a probability for a prediction
/// market, else [`PriceFormat::quoted`]. The one rule of a row, a detail, a tab and a picker list.
pub fn market_price_text(source: DataSource, symbol: &str, value: f64) -> String {
    if is_probability(Some(source)) {
        probability_text(value)
    } else {
        PriceFormat::quoted(source, symbol).format(value)
    }
}

/// `change` as the market writes a move: its sign, then the digits of its price format.
pub fn market_change_text(source: DataSource, symbol: &str, change: f64) -> String {
    signed_change(change, Some(source), PriceFormat::quoted(source, symbol))
}

/// "+12.50" / "-0.0031": signed, at the precision the last price is shown with; "+7.0 pp" for
/// probabilities.
pub fn change_text(
    quote: Option<&WatchlistQuote>,
    source: Option<DataSource>,
    format: PriceFormat,
) -> String {
    quote.and_then(|quote| quote.shown().change).map_or_else(
        || MISSING.to_owned(),
        |change| signed_change(change, source, format),
    )
}

fn signed_change(value: f64, source: Option<DataSource>, format: PriceFormat) -> String {
    let sign = if value < 0.0 { "-" } else { "+" };
    if is_probability(source) {
        format!("{sign}{:.1} pp", value.abs() * 100.0)
    } else {
        format!("{sign}{}", format.format(value.abs()))
    }
}

/// A move as a line with room for both its figures writes it: the amount, then the percentage.
/// A prediction market has one figure, its move in points, and a quote with no move one dash.
pub fn move_figures(
    quote: Option<&WatchlistQuote>,
    source: Option<DataSource>,
    format: PriceFormat,
) -> Vec<String> {
    let percent = percent_text(quote, source);
    let unmoved = quote
        .map(WatchlistQuote::shown)
        .is_none_or(|shown| shown.change.is_none() && shown.change_percent.is_none());
    if is_probability(source) || unmoved {
        return vec![percent];
    }
    vec![change_text(quote, source, format), percent]
}

/// Prediction markets move in percentage points of probability, not percent of a price.
pub fn percent_text(quote: Option<&WatchlistQuote>, source: Option<DataSource>) -> String {
    let Some(shown) = quote.map(WatchlistQuote::shown) else {
        return MISSING.to_owned();
    };
    let Some(percent) = shown.change_percent else {
        return MISSING.to_owned();
    };
    if let (true, Some(change)) = (is_probability(source), shown.change) {
        return signed_change(change, source, PriceFormat::AUTO);
    }
    format!("{percent:+.2}%")
}

/// The extended-hours column: the move from the regular close and which way it went. `None`,
/// an empty cell, for a market with no extended-hours price.
pub fn extended_percent(quote: Option<&WatchlistQuote>) -> Option<(String, Direction)> {
    let (_, percent) = quote?.extended?.change();
    Some((format!("{percent:+.2}%"), direction_of(Some(percent))))
}

/// An extended-hours price as a row writes it: the price and its move from the regular close.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtendedText {
    pub price: String,
    pub change: String,
    pub percent: String,
    pub direction: Direction,
}

/// `format` as for [`last_text`].
pub fn extended_text(
    extended: &ExtendedQuote,
    source: Option<DataSource>,
    format: PriceFormat,
) -> ExtendedText {
    let (change, percent) = extended.change();
    ExtendedText {
        price: format.format(extended.price),
        change: signed_change(change, source, format),
        percent: format!("{percent:+.2}%"),
        direction: direction_of(Some(percent)),
    }
}

/// The day's volume, shortened. A volume counted in the quote asset is money in the market's
/// `currency` ([`DataSource::price_currency`]); a count of units carries no currency.
pub fn volume_text(quote: Option<&WatchlistQuote>, currency: &str) -> String {
    let Some(quote) = quote else {
        return MISSING.to_owned();
    };
    let Some(volume) = quote.volume else {
        return MISSING.to_owned();
    };
    let text = column_number(volume);
    if quote.volume_kind == Some(VolumeKind::QuoteCurrency) {
        in_currency(&text, Some(currency))
    } else {
        text
    }
}

/// 1,234 → "1.23K", 5,600,000 → "5.6M".
pub fn compact_number(value: f64) -> String {
    let (figure, unit) = abbreviate(value, |_, _| 2);
    format!("{}{unit}", trimmed(&figure))
}

/// [`compact_number`] for a label of a scale whose labels stand `step` apart: as many more
/// decimals as two neighbours need to read differently.
pub fn compact_tick(value: f64, step: f64) -> String {
    let (figure, unit) = abbreviate(value, |divisor, _| {
        let needed = -(step.abs() / divisor).log10();
        if needed.is_finite() {
            needed.ceil().clamp(2.0, 8.0) as usize
        } else {
            2
        }
    });
    format!("{}{unit}", trimmed(&figure))
}

/// [`compact_number`] for a column with no room to spare: four significant digits at most, so
/// 123,456,789 is "123.5M" and 22,681,234 in Chinese "2268万".
fn column_number(value: f64) -> String {
    let (figure, unit) = abbreviate(value, |divisor, scaled| {
        if scaled >= 1_000.0 {
            0
        } else if scaled >= 100.0 && divisor > 1.0 {
            1
        } else {
            2
        }
    });
    format!("{}{unit}", trimmed(&figure))
}

/// A count as a detail panel writes it: always two decimals, a Latin unit apart ("22.68 M") and a
/// Chinese one against the figure ("2268.12万").
pub fn spaced_number(value: f64) -> String {
    let (figure, unit) = abbreviate(value, |_, _| 2);
    if unit.is_empty() {
        return trimmed(&figure).to_owned();
    }
    let gap = if unit.is_ascii() { " " } else { "" };
    format!("{figure}{gap}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::quote::ExtendedSession;

    const DAY_MS: i64 = 86_400_000;

    // 2024-01-15 (Monday) 15:00 UTC = 10:00 EST.
    const MONDAY_10AM_EST: i64 = 1_705_330_800_000;

    fn source_quote(price: f64, previous: Option<f64>) -> SourceQuote {
        SourceQuote {
            price,
            previous_day_price: previous,
            ..SourceQuote::default()
        }
    }

    #[test]
    fn a_charted_price_moves_the_change_with_it() {
        let tsla = ("TSLA", DataSource::Yahoo);
        let quote = WatchlistQuote {
            last: Some(361.42),
            change: Some(-49.23),
            change_percent: Some(-11.99),
            change_basis: Some(ChangeBasis::PreviousClose),
            timestamp_ms: Some(MONDAY_10AM_EST),
            freshness: Freshness::Stale,
            ..WatchlistQuote::default()
        };
        let arrived = MONDAY_10AM_EST + 60_000;
        let charted = quote.at_chart_price(tsla, 359.6, arrived);
        assert_eq!(charted.last, Some(359.6));
        assert!((charted.change.unwrap() + 51.05).abs() < 1e-9);
        assert!((charted.change_percent.unwrap() + 12.43).abs() < 0.01);
        assert_eq!(
            (charted.timestamp_ms, charted.freshness),
            (Some(arrived), Freshness::Live)
        );

        let unpriced = WatchlistQuote::default();
        assert_eq!(unpriced.at_chart_price(tsla, 359.6, arrived), unpriced);
    }

    #[test]
    fn a_late_markets_charted_price_is_as_late_as_its_quote() {
        // Yahoo's gold is published 10 minutes late, so its answer's price is that old.
        let quote = WatchlistQuote {
            last: Some(2_650.0),
            timestamp_ms: Some(MONDAY_10AM_EST - 11 * 60_000),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        };
        let charted = quote.at_chart_price(("GC=F", DataSource::Yahoo), 2_651.0, MONDAY_10AM_EST);
        assert_eq!(charted.timestamp_ms, Some(MONDAY_10AM_EST - 10 * 60_000));
    }

    #[test]
    fn a_quote_of_before_the_open_follows_the_chart_without_its_reference() {
        // Yesterday's close, or a trade an hour before this open.
        for quoted_ms in [
            MONDAY_10AM_EST - 18 * 3_600_000,
            MONDAY_10AM_EST - 3_600_000,
        ] {
            let early = WatchlistQuote {
                last: Some(100.0),
                change: Some(10.0),
                change_basis: Some(ChangeBasis::PreviousClose),
                timestamp_ms: Some(quoted_ms),
                freshness: Freshness::MarketClosed,
                ..WatchlistQuote::default()
            };
            let charted = early.at_chart_price(("AAPL", DataSource::Alpaca), 95.0, MONDAY_10AM_EST);
            assert_eq!(
                (charted.last, charted.change, charted.freshness),
                (Some(95.0), None, Freshness::Live)
            );
        }
    }

    #[test]
    fn a_change_is_not_counted_from_another_days_reference() {
        // Friday's quote: 100 after Thursday's 90. Monday's chart reads 95.
        let friday = WatchlistQuote {
            last: Some(100.0),
            change: Some(10.0),
            change_percent: Some(11.1),
            change_basis: Some(ChangeBasis::PreviousClose),
            timestamp_ms: Some(MONDAY_10AM_EST - 3 * 86_400_000),
            freshness: Freshness::Stale,
            extended: Some(ExtendedQuote {
                session: ExtendedSession::Pre,
                price: 101.0,
                timestamp_ms: MONDAY_10AM_EST - 3_600_000,
                regular_close: 100.0,
                previous_close: Some(90.0),
                regular_close_ms: MONDAY_10AM_EST - 3 * 86_400_000,
            }),
            ..WatchlistQuote::default()
        };
        let shown = friday
            .at_chart_price(("AAPL", DataSource::Yahoo), 95.0, MONDAY_10AM_EST)
            .shown();
        assert_eq!(
            (shown.last, shown.change, shown.change_percent),
            (Some(95.0), None, None)
        );

        // A window ending when an old quote did is no longer the price's either.
        let rolling = WatchlistQuote {
            change_basis: Some(ChangeBasis::Rolling24h),
            extended: None,
            ..friday
        };
        let charted = rolling.at_chart_price(("BTCUSDT", DataSource::Binance), 95.0, 7);
        assert_eq!((charted.last, charted.change), (Some(95.0), None));
    }

    #[test]
    fn a_crypto_previous_close_is_counted_by_the_utc_day() {
        // 2026-12-09 23:00 UTC is 18:00 in New York; 01:00 UTC the next day is 20:00 on the same
        // New York date, but the exchange's day has turned and with it the previous close.
        let before_midnight: i64 = 1_796_857_200_000;
        assert_eq!(
            before_midnight.div_euclid(DAY_MS) * DAY_MS + 23 * 3_600_000,
            before_midnight
        );
        let quote = WatchlistQuote {
            last: Some(100.0),
            change: Some(10.0),
            change_percent: Some(11.1),
            change_basis: Some(ChangeBasis::PreviousClose),
            timestamp_ms: Some(before_midnight),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        };
        let market = ("BTCUSDT", DataSource::Binance);
        let same_day = quote.at_chart_price(market, 95.0, before_midnight + 60_000);
        assert_eq!(same_day.change, Some(5.0));
        let next_day = quote.at_chart_price(market, 95.0, before_midnight + 2 * 3_600_000);
        assert_eq!((next_day.last, next_day.change), (Some(95.0), None));
    }

    #[test]
    fn a_market_cap_row_is_written_in_units_and_a_dominance_in_percent() {
        let cap = DataSource::CryptoCap;
        let total = WatchlistQuote {
            last: Some(1_736_116_730_239.0),
            change: Some(-23_040_000_000.0),
            ..WatchlistQuote::default()
        };
        let format = PriceFormat::quoted(cap, "TOTAL");
        assert_eq!(last_text(Some(&total), Some(cap), format), "1.736T");
        assert_eq!(change_text(Some(&total), Some(cap), format), "-23.04B");
        let dominance = WatchlistQuote {
            last: Some(55.481_2),
            change: Some(0.123_4),
            ..WatchlistQuote::default()
        };
        let format = PriceFormat::quoted(cap, "BTC.D");
        assert_eq!(last_text(Some(&dominance), Some(cap), format), "55.48");
        assert_eq!(change_text(Some(&dominance), Some(cap), format), "+0.12");
        // A coin's price is never put in units, however large.
        let coin = PriceFormat::quoted(DataSource::Binance, "BTCUSDT");
        assert_eq!(last_text(Some(&total), None, coin), "1,736,116,730,239");
    }

    #[test]
    fn a_tiny_forex_move_is_written_at_the_pairs_places() {
        let quote = WatchlistQuote {
            last: Some(1.301_3),
            change: Some(0.000_085),
            ..WatchlistQuote::default()
        };
        assert_eq!(
            change_text(
                Some(&quote),
                None,
                PriceFormat::quoted(DataSource::Oanda, "EUR_USD")
            ),
            "+0.00009"
        );
        assert_eq!(
            change_text(Some(&quote), None, PriceFormat::AUTO),
            "+0.0₄850"
        );
    }

    #[test]
    fn data_asked_for_at_the_settled_pace_still_counts_as_current() {
        let settled = degenview_market_core::market::feed::SETTLED_POLL.as_secs() as i64;
        // Paper trading refuses an order on a price older than the first, and drops a stock's
        // price altogether past the second. Five seconds are left for the request itself.
        assert!(settled + 5 <= crate::model::paper::engine::QUOTE_MAX_AGE_MS / 1_000);
        assert!(settled + 5 <= maximum_age_secs(DataSource::Alpaca));
    }

    #[test]
    fn a_crypto_market_caps_newest_reading_is_current_for_longer_than_the_readings_are_apart() {
        let spacing = crypto_cap::FINEST_SPACING_MS / 1_000;
        let source = DataSource::CryptoCap;
        // A reading one spacing old, and a couple of minutes of the website's own lag: a price
        // alert still judges it, and the row still reads live.
        let age = spacing + 120;
        assert!(maximum_price_age_secs(("TOTAL", source)) >= age);
        assert!(maximum_age_secs(source) >= age);
        let now = 2_000_000_000_000;
        let freshness =
            |age_secs: i64| evaluate_freshness(("TOTAL", source), now - age_secs * 1_000, now);
        assert_eq!(freshness(age), Freshness::Live);
        // Two spacings and more is a feed that stopped.
        assert_eq!(freshness(2 * spacing + 1), Freshness::Stale);
    }

    #[test]
    fn a_cap_answered_from_a_kept_reading_is_as_current_as_the_reading_and_not_as_the_answer() {
        let spacing = crypto_cap::FINEST_SPACING_MS;
        let now = 2_000_000_000_000;
        let source = DataSource::CryptoCap;
        let from_reading = |age_ms: i64| {
            let quote = SourceQuote {
                price: 1.68e12,
                timestamp_ms: Some(now - age_ms),
                ..SourceQuote::default()
            };
            WatchlistQuote::from_source(("TOTAL", source), &quote, now)
        };
        // Offline, every round succeeds with the kept reading, received just now: eleven minutes
        // old it is stale, and nine it is not.
        assert_eq!(from_reading(11 * 60_000).freshness, Freshness::Stale);
        assert_eq!(from_reading(9 * 60_000).freshness, Freshness::Live);
        assert_eq!(from_reading(spacing).freshness, Freshness::Live);
        // The age of a price is its own time, whatever moment it arrived.
        assert_eq!(
            confirmed_ms(source, Some(now - 660_000), now),
            now - 660_000
        );
        // A reading from the future is not newer than the moment it arrived.
        assert_eq!(confirmed_ms(source, Some(now + 1_000), now), now);
        // Another source's price is as old as the round that brought it, and Tiingo's is still its
        // own time.
        for other in [
            DataSource::Binance,
            DataSource::CoinGecko,
            DataSource::Yahoo,
        ] {
            assert_eq!(confirmed_ms(other, Some(now - 660_000), now), now);
        }
        assert_eq!(
            confirmed_ms(DataSource::Tiingo, Some(now - 660_000), now),
            now - 660_000
        );
        // The forex rules stay Tiingo's: no weekend and no five-minute window for a cap.
        assert!(!DataSource::CryptoCap.answers_from_kept_prices());
        let saturday = 1_795_000_000_000;
        assert_eq!(
            evaluate_freshness(("TOTAL", source), saturday - 1_000, saturday),
            Freshness::Live
        );
        assert_eq!(
            evaluate_freshness(("TOTAL", source), saturday - 11 * 60_000, saturday),
            Freshness::Stale,
            "a weekend does not stop a cap's reading from ageing"
        );
    }

    /// Open interest is counted every five minutes and published a few minutes later.
    #[test]
    fn an_alert_judges_open_interest_between_two_counts() {
        for source in [DataSource::Binance, DataSource::Bybit] {
            assert!(maximum_price_age_secs(("BTCUSDT.P_OI", source)) >= 2 * 300);
            assert_eq!(maximum_price_age_secs(("BTCUSDT.P", source)), 45);
        }
    }

    #[test]
    fn a_stale_cap_is_not_judged_by_an_alert() {
        // The alert is judged against the price's own time and `maximum_price_age_secs`.
        let source = DataSource::CryptoCap;
        let limit = maximum_price_age_secs(("TOTAL", source));
        assert_eq!(limit, 600);
        let judged_at = 2_000_000_000_000;
        let market = |age_secs: i64| crate::model::alert::MarketQuote {
            asset: crate::model::alert::AlertAsset::new(
                degenview_market_core::InstrumentId::new(source, "TOTAL"),
                "TOTAL",
                "TOTAL",
            ),
            price: 1.68e12,
            unit: crate::model::alert::PriceUnit::Quote,
            source_timestamp_ms: judged_at - age_secs * 1_000,
            received_at_ms: judged_at,
            maximum_age_secs: limit as f64,
            fingerprint: String::new(),
            own: Vec::new(),
        };
        assert!(market(9 * 60).is_fresh());
        assert!(!market(11 * 60).is_fresh());
    }

    #[test]
    fn change_is_measured_against_the_provider_reference() {
        let quote = WatchlistQuote::from_source(
            ("X", DataSource::Binance),
            &source_quote(110.0, Some(100.0)),
            MONDAY_10AM_EST,
        );
        assert_eq!(quote.change, Some(10.0));
        assert!((quote.change_percent.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(quote.change_basis, Some(ChangeBasis::Rolling24h));
        assert_eq!(quote.freshness, Freshness::Live);
    }

    #[test]
    fn missing_reference_stays_missing_never_zero() {
        let quote = WatchlistQuote::from_source(
            ("X", DataSource::Coinbase),
            &source_quote(5.0, None),
            MONDAY_10AM_EST,
        );
        assert_eq!((quote.change, quote.change_percent), (None, None));
        assert_eq!(change_text(Some(&quote), None, PriceFormat::AUTO), MISSING);
        assert_eq!(percent_text(Some(&quote), None), MISSING);
        // A zero previous price is not a usable reference either.
        let zero = WatchlistQuote::from_source(
            ("X", DataSource::Binance),
            &source_quote(5.0, Some(0.0)),
            MONDAY_10AM_EST,
        );
        assert_eq!(zero.change_percent, None);
    }

    #[test]
    fn prediction_markets_move_in_percentage_points() {
        let quote = WatchlistQuote::from_source(
            ("X", DataSource::Polymarket),
            &source_quote(0.62, Some(0.55)),
            MONDAY_10AM_EST,
        );
        assert!((quote.change.unwrap() - 0.07).abs() < 1e-9);
        assert!((quote.change_percent.unwrap() - 7.0).abs() < 1e-9);
        assert_eq!(
            percent_text(Some(&quote), Some(DataSource::Polymarket)),
            "+7.0 pp"
        );
        // Beside the price the move is written once, where other markets write two figures.
        let figures = |source| move_figures(Some(&quote), Some(source), PriceFormat::AUTO);
        assert_eq!(figures(DataSource::Polymarket), ["+7.0 pp"]);
        assert_eq!(figures(DataSource::Binance).len(), 2);
        // With no quote there is no move to write twice either.
        assert_eq!(
            move_figures(None, Some(DataSource::Binance), PriceFormat::AUTO),
            [MISSING]
        );
        assert_eq!(
            last_text(
                Some(&quote),
                Some(DataSource::Polymarket),
                PriceFormat::AUTO
            ),
            "62.0%"
        );
        // A drop keeps its sign through the price formatter's magnitude-only rules.
        let down = WatchlistQuote::from_source(
            ("X", DataSource::Kalshi),
            &source_quote(0.40, Some(0.50)),
            MONDAY_10AM_EST,
        );
        assert_eq!(
            percent_text(Some(&down), Some(DataSource::Kalshi)),
            "-10.0 pp"
        );
    }

    /// A spread below zero moved by so much; no share of a negative number says by how much.
    #[test]
    fn a_formula_below_zero_has_a_move_and_no_percentage() {
        let row = |source| {
            let quote = source_quote(-7.0, Some(-10.0));
            WatchlistQuote::from_source(("X", source), &quote, 0)
        };
        let formula = row(DataSource::Formula);
        assert_eq!(formula.change, Some(3.0));
        assert_eq!(formula.change_percent, None);
        // Elsewhere a reference below zero is a bad price.
        assert_eq!(row(DataSource::Binance).change, None);
    }

    /// From above zero to below it, or down to zero, the move is no share of where it began.
    #[test]
    fn a_formula_that_crossed_zero_has_a_move_and_no_percentage() {
        for (now, before) in [(-34.0, 6.0), (0.0, 6.0), (6.0, -34.0)] {
            let quote = source_quote(now, Some(before));
            let row = WatchlistQuote::from_source(("X", DataSource::Formula), &quote, 0);
            assert_eq!(row.change, Some(now - before), "{before} to {now}");
            assert_eq!(row.change_percent, None, "{before} to {now}");
        }
    }

    #[test]
    fn a_kept_price_is_as_old_as_its_own_time_not_as_its_arrival() {
        use degenview_market_core::calendar::parse_iso8601;
        let at = |text: &str| parse_iso8601(text).unwrap();
        let wednesday = at("2026-12-02T12:00:00Z");
        let read = |source, priced_at| {
            let quote = SourceQuote {
                price: 1.1,
                previous_day_price: None,
                volume_24h: None,
                volume_kind: None,
                timestamp_ms: Some(priced_at),
                extended: None,
                market_closed: false,
                trade_time_unknown: false,
                feed_delay: None,
                own: Vec::new(),
            };
            WatchlistQuote::from_source(("X", source), &quote, wednesday).freshness
        };
        let yesterday = at("2026-12-01T20:05:00Z");
        assert_eq!(read(DataSource::Tiingo, yesterday), Freshness::Stale);
        assert_eq!(
            read(DataSource::Tiingo, wednesday - 60_000),
            Freshness::Live
        );
        // A live source's answer is what it is now, however long ago the last trade was.
        assert_eq!(read(DataSource::Binance, yesterday), Freshness::Live);
        // Saturday: Friday's close is the price, the market is shut. An older price is not the
        // close.
        let saturday = at("2026-11-28T12:00:00Z");
        let weekend =
            |priced_at| evaluate_freshness(("X", DataSource::Tiingo), at(priced_at), saturday);
        assert_eq!(weekend("2026-11-27T21:59:30Z"), Freshness::MarketClosed);
        assert_eq!(weekend("2026-11-27T20:30:00Z"), Freshness::Stale);
        assert_eq!(weekend("2026-11-23T12:00:00Z"), Freshness::Stale);
        // A minute after the Sunday open, Friday's close is no price of this market.
        assert_eq!(
            evaluate_freshness(
                ("X", DataSource::Tiingo),
                at("2026-11-27T21:59:30Z"),
                at("2026-11-29T22:01:00Z")
            ),
            Freshness::Stale
        );
    }

    #[test]
    fn freshness_windows_and_market_hours() {
        let received = MONDAY_10AM_EST;
        assert_eq!(
            evaluate_freshness(("X", DataSource::Binance), received, received + 45_000),
            Freshness::Live
        );
        assert_eq!(
            evaluate_freshness(("X", DataSource::Binance), received, received + 46_000),
            Freshness::Stale
        );
        assert_eq!(
            evaluate_freshness(("X", DataSource::Coinbase), received, received + 90_000),
            Freshness::Live
        );
        assert_eq!(
            evaluate_freshness(("X", DataSource::Alpaca), received, received),
            Freshness::Live
        );
        // Sunday 2024-01-14 15:00 UTC: closed, and a closed price is current.
        let sunday = received - 86_400_000;
        let closed = evaluate_freshness(("X", DataSource::Alpaca), sunday, sunday);
        assert_eq!(closed, Freshness::MarketClosed);
        assert!(closed.is_current());
    }

    #[test]
    fn a_vietnamese_share_is_shut_outside_its_exchange_hours() {
        // Monday 2026-12-14 at 10:00 and 12:00 (lunch) and 21:00 on the Ho Chi Minh clock.
        let at = |hour: i64| 1_797_206_400_000 - 7 * 3_600_000 + hour * 3_600_000;
        let vci = ("FPT", DataSource::Vci);
        assert_eq!(evaluate_freshness(vci, at(10), at(10)), Freshness::Live);
        assert_eq!(
            evaluate_freshness(vci, at(12), at(12)),
            Freshness::MarketClosed
        );
        let night = evaluate_freshness(vci, at(21), at(21));
        assert_eq!(night, Freshness::MarketClosed);
        assert!(night.is_current(), "a closed price is current");
    }

    /// Moscow's free prices are a quarter hour old, so what they show trails the clock: the
    /// session's first prices arrive at 07:05 on the Moscow clock, its last at 00:05.
    #[test]
    fn a_moscow_share_is_open_or_shut_by_the_time_its_late_prices_are_from() {
        // Monday 2026-12-14 at `hour:minute` on the Moscow clock.
        let at = |hour: i64, minute: i64| {
            1_797_206_400_000 - 3 * 3_600_000 + hour * 3_600_000 + minute * 60_000
        };
        let sber = ("SBER", DataSource::Moex);
        for (now, freshness) in [
            (at(7, 4), Freshness::MarketClosed),
            (at(7, 5), Freshness::Live),
            (at(24, 4), Freshness::Live),
            (at(24, 5), Freshness::MarketClosed),
        ] {
            assert_eq!(evaluate_freshness(sber, now, now), freshness, "{now}");
        }
    }

    #[test]
    fn us_market_hours_follow_daylight_time() {
        // Monday 2024-01-15 14:29 UTC = 09:29 EST (closed); 14:30 UTC = 09:30 (open).
        assert!(!session::is_open(1_705_328_940_000));
        assert!(session::is_open(1_705_329_000_000));
        // 21:00 UTC = 16:00 EST: closed again.
        assert!(!session::is_open(1_705_352_400_000));
        // Monday 2024-07-15 13:30 UTC = 09:30 EDT (open); 13:29 UTC is closed.
        assert!(session::is_open(1_721_050_200_000));
        assert!(!session::is_open(1_721_050_140_000));
        // Saturday 2024-07-13 15:00 UTC.
        assert!(!session::is_open(1_720_882_800_000));
    }

    #[test]
    fn column_text() {
        let quote = WatchlistQuote {
            last: Some(67_432.19),
            change: Some(-12.5),
            change_percent: Some(-1.234),
            volume: Some(5_600_000.0),
            volume_kind: Some(VolumeKind::QuoteCurrency),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        };
        assert_eq!(last_text(Some(&quote), None, PriceFormat::AUTO), "67,432");
        assert_eq!(change_text(Some(&quote), None, PriceFormat::AUTO), "-12.50");
        // Large moves lose the cents' fourth place, small ones keep four significant digits.
        let big = WatchlistQuote {
            change: Some(792.01),
            ..quote.clone()
        };
        assert_eq!(change_text(Some(&big), None, PriceFormat::AUTO), "+792.01");
        let small = WatchlistQuote {
            change: Some(-0.003_14),
            ..quote.clone()
        };
        assert_eq!(
            change_text(Some(&small), None, PriceFormat::AUTO),
            "-0.003140"
        );
        assert_eq!(
            percent_text(Some(&quote), Some(DataSource::Binance)),
            "-1.23%"
        );
        assert_eq!(volume_text(Some(&quote), "USDT"), "$5.6M");
        assert_eq!(volume_text(Some(&quote), "EUR"), "€5.6M");
        assert_eq!(volume_text(Some(&quote), "JPY"), "5.6M JPY");
        assert_eq!(direction(Some(&quote)), Direction::Down);
        assert_eq!(last_text(None, None, PriceFormat::AUTO), MISSING);
        assert_eq!(volume_text(None, "USD"), MISSING);
        assert_eq!(direction(None), Direction::Flat);
    }

    #[test]
    fn compact_numbers() {
        assert_eq!(compact_number(1_234.0), "1.23K");
        assert_eq!(compact_number(5_600_000.0), "5.6M");
        assert_eq!(compact_number(2_000_000_000_000.0), "2T");
        assert_eq!(compact_number(999.0), "999");
        assert_eq!(compact_number(0.5), "0.5");
        assert_eq!(spaced_number(22_680_000.0), "22.68 M");
        assert_eq!(spaced_number(250_200_000_000.0), "250.20 B");
        assert_eq!(spaced_number(12.5), "12.5");
        assert_eq!(compact_number(123_456_789.0), "123.46M");
        assert_eq!(column_number(123_456_789.0), "123.5M");
        assert_eq!(compact_number(999_999.0), "1M");
        assert_eq!(spaced_number(999_999.0), "1.00 M");
        let zh = crate::i18n::Locale::from_tag("zh").unwrap();
        crate::i18n::with_locale(zh, || {
            assert_eq!(compact_number(1_234.0), "1234");
            assert_eq!(compact_number(5_600_000.0), "560万");
            assert_eq!(compact_number(-350_000_000.0), "-3.5亿");
            assert_eq!(compact_number(2_000_000_000_000.0), "2万亿");
            assert_eq!(spaced_number(22_680_000.0), "2268.00万");
            assert_eq!(compact_number(22_681_234.0), "2268.12万");
            assert_eq!(column_number(22_681_234.0), "2268万");
            assert_eq!(compact_number(99_999_999.0), "1亿");
            assert_eq!(compact_number(9_999.999), "1万");
        });
    }

    #[test]
    fn a_chart_can_show_an_ibkr_trade_before_the_dated_close_arrives() {
        let close = session::close_ms(20_770); // Friday 2026-11-13
        let at = close + 60_000;
        let mut source = source_quote(135.87, Some(140.11));
        source.market_closed = true;
        source.timestamp_ms = Some(at);
        let row = |q: &SourceQuote| WatchlistQuote::from_source(("NVDA", DataSource::Ibkr), q, at);
        let quote = row(&source);
        let trade = quote.extended_trade(DataSource::Ibkr, at).unwrap();
        assert_eq!(trade.session, ExtendedSession::Post);
        assert_eq!(trade.price, 135.87);
        assert_eq!(trade.regular_close_ms, close);
        assert!(extended_percent(Some(&quote)).is_none());
        assert!(
            quote
                .extended_trade(DataSource::Ibkr, session::next_open_ms(close))
                .is_none()
        );
        assert!(quote.extended_trade(DataSource::Yahoo, at).is_none());
        source.trade_time_unknown = true;
        assert!(row(&source).extended_trade(DataSource::Ibkr, at).is_none());
        source.trade_time_unknown = false;
        source.timestamp_ms = Some(close - 1);
        assert!(row(&source).extended_trade(DataSource::Ibkr, at).is_none());
        // Wednesday at 20:01 and Thursday at 03:59 both use Wednesday's close.
        let wednesday = session::close_ms(20_768);
        for minutes in [241, 719] {
            let night = wednesday + minutes * 60_000;
            source.timestamp_ms = Some(night);
            let quote = WatchlistQuote::from_source(("NVDA", DataSource::Ibkr), &source, night);
            let tag = quote.extended_trade(DataSource::Ibkr, night).unwrap();
            assert_eq!(tag.session, ExtendedSession::Overnight);
            assert_eq!(tag.regular_close_ms, wednesday);
        }
    }

    #[test]
    fn beside_an_extended_price_the_row_shows_the_regular_session() {
        let source = SourceQuote {
            price: 352.57,
            previous_day_price: Some(354.0),
            extended: Some(ExtendedQuote {
                session: ExtendedSession::Pre,
                price: 352.455,
                timestamp_ms: 0,
                regular_close: 354.0,
                previous_close: Some(358.54),
                regular_close_ms: 0,
            }),
            market_closed: false,
            ..SourceQuote::default()
        };
        let quote = WatchlistQuote::from_source(("X", DataSource::Alpaca), &source, 0);
        // The latest trade is kept for whoever prices with it.
        assert_eq!(quote.last, Some(352.57));
        let shown = quote.shown();
        assert_eq!(shown.last, Some(354.0));
        assert_eq!(
            percent_text(Some(&quote), Some(DataSource::Alpaca)),
            "-1.27%"
        );
        assert_eq!(direction(Some(&quote)), Direction::Down);
        // The extended-hours column moves from that close, on its own sign.
        assert_eq!(
            extended_percent(Some(&quote)),
            Some(("-0.44%".to_owned(), Direction::Down))
        );
        assert_eq!(extended_percent(Some(&WatchlistQuote::default())), None);
        assert_eq!(extended_percent(None), None);
    }

    /// At 16:05 New York a stock has shut and `^VIX` has not; at 04:00 only `^VIX` trades.
    /// For the first quarter hour of a session a late index still has yesterday's close, which no
    /// order may fill at, and for a quarter hour after the close it is still moving.
    #[test]
    fn a_late_markets_session_starts_and_ends_when_its_prices_do() {
        // Wednesday 2 December 2026, UTC: New York is five hours behind.
        let after_open = 1_796_222_100_000; // 14:35 UTC
        let after_close = 1_796_245_500_000; // 21:05 UTC
        for (at, symbol, freshness) in [
            (after_open, "^RUT", Freshness::MarketClosed),
            (after_open, "^GSPC", Freshness::Live),
            (after_close, "^RUT", Freshness::Live),
            (after_close, "^GSPC", Freshness::MarketClosed),
        ] {
            assert_eq!(
                evaluate_freshness((symbol, DataSource::Yahoo), at, at),
                freshness,
                "{symbol} at {at}"
            );
        }
    }

    #[test]
    fn a_european_etf_follows_its_exchange_hours_not_the_us_clock() {
        // Wednesday 2 December 2026: 12:00 UTC is 07:00 in New York (shut) and 13:00 in Paris
        // (open); 21:05 UTC is after both closes. Saturday 28 November 2026 trades nowhere.
        let noon = 1_796_212_800_000;
        let after_close = 1_796_245_500_000;
        let saturday = 1_795_867_200_000;
        for (at, freshness) in [
            (noon, Freshness::Live),
            (after_close, Freshness::MarketClosed),
            (saturday, Freshness::MarketClosed),
        ] {
            assert_eq!(
                evaluate_freshness(("DCAM.PA", DataSource::Yahoo), at, at),
                freshness,
                "{at}"
            );
        }
    }

    /// A future is shut in the hours its exchange keeps between sessions, a currency pair is not,
    /// and the grains keep long ones.
    #[test]
    fn a_future_is_shut_between_its_sessions() {
        use degenview_market_core::calendar::parse_iso8601;
        // Wednesday 2 December 2026: New York is five hours behind UTC.
        let at = |text: &str| parse_iso8601(&format!("2026-12-02T{text}:00Z")).unwrap();
        for (time, symbol, freshness) in [
            // A future is 10 minutes late, so at 17:05 its prices are from before the close.
            ("22:05", "GC=F", Freshness::Live),
            // 17:30: the break of CME Globex.
            ("22:30", "GC=F", Freshness::MarketClosed),
            ("22:30", "ES=F", Freshness::MarketClosed),
            ("22:30", "EURUSD=X", Freshness::Live),
            ("23:30", "ES=F", Freshness::Live),
            // 15:05: corn has shut for the day; 10:00 it trades; 08:50 it is between sessions.
            ("20:05", "ZC=F", Freshness::MarketClosed),
            ("20:05", "ES=F", Freshness::Live),
            ("15:00", "ZC=F", Freshness::Live),
            ("14:05", "ZC=F", Freshness::MarketClosed),
        ] {
            let now = at(time);
            assert_eq!(
                evaluate_freshness((symbol, DataSource::Yahoo), now, now),
                freshness,
                "{symbol} at {time} UTC"
            );
        }
    }

    /// A future trades through the New York afternoon, where a stock has shut, and rests with the
    /// currency markets from Friday evening to Sunday evening.
    #[test]
    fn a_future_or_a_currency_pair_rests_at_the_weekend_not_after_the_stock_close() {
        // 2026-12-02 21:05 UTC, a Wednesday after the stock close; Saturday 2026-12-05 12:00 UTC;
        // Sunday 2026-12-06 23:30 UTC, after the week opens.
        let (after_close, saturday, sunday_evening) =
            (1_796_245_500_000, 1_796_472_000_000, 1_796_599_800_000);
        for (at, symbol, freshness) in [
            (after_close, "GC=F", Freshness::Live),
            (after_close, "EURUSD=X", Freshness::Live),
            (saturday, "GC=F", Freshness::MarketClosed),
            (saturday, "EURUSD=X", Freshness::MarketClosed),
            (sunday_evening, "GC=F", Freshness::Live),
            (sunday_evening, "EURUSD=X", Freshness::Live),
        ] {
            assert_eq!(
                evaluate_freshness((symbol, DataSource::Yahoo), at, at),
                freshness,
                "{symbol} at {at}"
            );
        }
    }

    #[test]
    fn vix_is_open_on_its_own_hours() {
        // Wednesday 2 December 2026, UTC: New York is five hours behind.
        let after_close = 1_796_245_500_000; // 21:05 UTC
        let early = 1_796_202_000_000; // 09:00 UTC
        for (at, symbol, freshness) in [
            (after_close, "^VIX", Freshness::Live),
            (after_close, "^GSPC", Freshness::MarketClosed),
            (early, "^VIX", Freshness::Live),
            (early, "AAPL", Freshness::MarketClosed),
        ] {
            assert_eq!(
                evaluate_freshness((symbol, DataSource::Yahoo), at, at),
                freshness,
                "{symbol} at {at}"
            );
        }
    }

    #[test]
    fn a_formula_is_stale_when_the_users_data_in_it_is() {
        custom::set(
            "ROW_LEG",
            custom::CustomMarket {
                stale_after_secs: Some(3_600),
                ..custom::CustomMarket::default()
            },
        );
        let now = 1_800_000_000_000;
        let row = |known_ms| {
            let quote = SourceQuote {
                price: 2.0,
                own: vec![OwnReading {
                    series: "ROW_LEG".to_owned(),
                    known_ms,
                    value: 1.0,
                }],
                ..SourceQuote::default()
            };
            let symbol = "CUSTOM:ROW_LEG*BINANCE:BTCUSDT";
            WatchlistQuote::from_source((symbol, DataSource::Formula), &quote, now)
        };
        let current = row(now - 60_000);
        assert_eq!(current.freshness, Freshness::Live);
        assert_eq!(current.timestamp_ms, Some(now));
        let old = row(now - 7_200_000);
        assert_eq!(old.freshness, Freshness::Stale);
        // No alert judges it either: its time is the data's.
        assert_eq!(old.timestamp_ms, Some(now - 7_200_000));
    }
}
