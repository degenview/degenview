//! What a venue says about the markets it lists, apart from their candles and prices.

use crate::error::ProviderError;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::asset_name::AssetNames;
use degenview_market_core::market::traditional::TraditionalAsset;
use degenview_market_core::{DataSource, InstrumentId, PmSeries};
use std::collections::HashMap;

/// A search hit on one provider: a display label, the provider's own id, and the
/// source it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    /// The market as its exchange names it (`BTCUSDT`, `BTC-USD`, `PEPE/WETH`), or an equity's
    /// ticker and company (`AAPL — Apple Inc.`), or a prediction market's question.
    pub symbol: String,
    pub full_symbol: String,
    pub source: DataSource,
    pub price: Option<f64>,
    /// Prediction markets only: the event this choice belongs to and its artwork.
    pub event: Option<EventInfo>,
    /// The asset a pair trades, as the provider lists it, when the provider says. Binance's
    /// `BTCUSDT` and Coinbase's `BTC-USD` carry no separator, so a pair is never split by guessing.
    pub base: Option<String>,
    /// What the pair is priced in (`USDT`, `USD`).
    pub quote: Option<String>,
    /// What the provider calls the two sides (`Bitcoin`, `Tether`), when it says. Boxed, like an
    /// event's figures, to keep a hit small enough to be an enum's variant.
    pub names: Box<AssetNames>,
    /// An exchange-traded fund, where the provider says (Yahoo's `quoteType`) or can be told
    /// (Alpaca's list has no such field, so its hits are matched against the US listing
    /// directories). Every other market is not one.
    pub etf: bool,
}

/// Which perpetuals an exchange lists are not coins (`DataSource::may_be_traditional`).
pub trait TraditionalListings: Send + Sync {
    /// Those perpetuals, by the app's symbol (`CATUSDT.P`). Blocks; may download the list.
    fn traditional_listings(&self) -> Result<HashMap<String, TraditionalAsset>, ProviderError>;

    /// What `symbol` is where its perpetual is not a coin's; `None` for a coin's and for one the
    /// exchange does not list. Blocks; may download the list.
    fn traditional_listing(&self, symbol: &str) -> Result<Option<TraditionalAsset>, ProviderError>;
}

/// What a provider lists a US stock as: the company, and the exchange it trades on when the
/// provider says. Market data, so never translated.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StockListing {
    /// The company without the security its listing appends ("Apple Inc.").
    pub company: String,
    /// The exchange as TradingView names it ("NASDAQ", "AMEX").
    pub exchange: Option<String>,
}

/// What separates an equity's ticker from its company name in [`SearchResult::symbol`].
pub const NAME_SEPARATOR: &str = " — ";

impl SearchResult {
    /// A hit with only its names; chain [`Self::pair`] for a market with a base and a quote.
    pub fn new(
        source: DataSource,
        symbol: impl Into<String>,
        full_symbol: impl Into<String>,
    ) -> Self {
        Self {
            symbol: symbol.into(),
            full_symbol: full_symbol.into(),
            source,
            price: None,
            event: None,
            base: None,
            quote: None,
            names: Box::default(),
            etf: false,
        }
    }

    /// Marks the hit as an exchange-traded fund.
    pub fn fund(mut self, etf: bool) -> Self {
        self.etf = etf;
        self
    }

    /// The provider's own names for the market's two sides.
    pub fn named(mut self, base: Option<&str>, quote: Option<&str>) -> Self {
        self.names = Box::new(AssetNames::new(base, quote));
        self
    }

    pub fn pair(mut self, base: impl Into<String>, quote: impl Into<String>) -> Self {
        self.base = Some(base.into());
        self.quote = Some(quote.into());
        self
    }

    /// Which of the source's markets the hit is.
    pub fn market(&self) -> Market {
        InstrumentId::new(self.source, self.full_symbol.as_str()).market()
    }

    /// The market's own name, without a company: `AAPL` for `AAPL — Apple Inc.`.
    pub fn ticker(&self) -> &str {
        self.symbol
            .split(NAME_SEPARATOR)
            .next()
            .unwrap_or(&self.symbol)
            .trim()
    }

    /// The company an equity belongs to, when the label carries one.
    pub fn company(&self) -> Option<&str> {
        let name = self.symbol.split_once(NAME_SEPARATOR)?.1.trim();
        (!name.is_empty()).then_some(name)
    }

    /// The asset the market trades: the provider's own base, else read out of the symbol.
    pub fn base_asset(&self) -> String {
        self.base.as_ref().map_or_else(
            || self.source.base_asset(&self.symbol),
            |base| base.to_uppercase(),
        )
    }

    /// What the market is priced in: the provider's own quote, else read out of the symbol.
    pub fn quote_asset(&self) -> Option<String> {
        self.quote
            .clone()
            .or_else(|| self.source.quote_asset(&self.symbol))
    }

    /// `BASE/QUOTE` for a pair, else the symbol: the label portfolios keep for a market.
    pub fn pair_label(&self) -> String {
        match (&self.base, &self.quote) {
            (Some(base), Some(quote)) => format!("{base}/{quote}"),
            _ => self.symbol.clone(),
        }
    }
}

/// The parent event of a prediction-market choice.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EventInfo {
    pub title: String,
    pub image_url: Option<String>,
    /// The choices ticked to chart together, set on the pick the symbol picker builds from
    /// them; empty on a search hit.
    pub series: Vec<PmSeries>,
    /// Boxed: most hits are not events, and a hit is passed around by value.
    pub stats: Box<EventStats>,
}

/// What a provider says about an event beyond its choices, as far as it says it. Money is in whole
/// dollars (Kalshi's contracts settle at $1, so its counts stand for dollars).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EventStats {
    /// Traded since the event opened.
    pub volume: Option<u64>,
    pub volume_24h: Option<u64>,
    pub liquidity: Option<u64>,
    pub open_interest: Option<u64>,
    /// When the event closes, in epoch milliseconds.
    pub ends_at_ms: Option<i64>,
    pub category: Option<String>,
    /// The provider's own description, usually how the event resolves.
    pub about: Option<String>,
}

impl EventStats {
    /// Whether the provider said anything at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A provider's number (a JSON number or a numeric string) as whole dollars; `None` for anything
/// that is not a finite, non-negative figure.
pub(crate) fn whole_dollars(raw: &serde_json::Value) -> Option<u64> {
    let value = raw
        .as_f64()
        .or_else(|| raw.as_str().and_then(|text| text.parse().ok()))?;
    (value.is_finite() && value >= 0.0).then(|| value.round() as u64)
}

pub trait SymbolSearch: Send + Sync {
    /// The venue's markets matching `query`.
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError>;

    /// The markets matching `query` that the venue knows without asking anyone: what is still to
    /// be listed when [`Self::search_tickers`] fails, beside the failure. Most know none.
    fn known_tickers(&self, _query: &str) -> Found {
        Found::none()
    }
}

/// What a venue found for a query, and how the app is to put it in order and cut it. Which hit is
/// best is the app's to say (the quote people trade in, the exchanges they ask first): a venue that
/// searches a list of its markets leaves the hits unordered, and says what it looked for and how
/// many to keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub hits: Vec<SearchResult>,
    pub order: Order,
    pub cut: Cut,
}

impl Found {
    /// Hits in the order the venue's own search answered, which stands, all of them.
    pub fn answered(hits: Vec<SearchResult>) -> Self {
        Self {
            hits,
            order: Order::Answered,
            cut: Cut::All,
        }
    }

    /// Hits for the app to rank by `looked_for`, then cut.
    pub fn ranked(hits: Vec<SearchResult>, looked_for: impl Into<String>, cut: Cut) -> Self {
        Self {
            hits,
            order: Order::ranked(looked_for),
            cut,
        }
    }

    /// No hit.
    pub fn none() -> Self {
        Self::answered(Vec::new())
    }
}

/// Which hit comes first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Order {
    /// The order the venue answered.
    Answered,
    /// Best first by how well they match `looked_for`: what the venue matched the hits against,
    /// which is not always what was typed (Kraken's `XBTUSD` looks for `BTCUSD`).
    Ranked { looked_for: String },
}

impl Order {
    /// Best first by how well the hits match `looked_for`.
    pub fn ranked(looked_for: impl Into<String>) -> Self {
        Self::Ranked {
            looked_for: looked_for.into(),
        }
    }
}

/// Which of the ordered hits are shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cut {
    /// All of them.
    All,
    /// The first `n` of each kind of market (a venue whose markets are all of one kind keeps
    /// `n`).
    First(usize),
    /// The first `n` of the spot markets and the first `n` of the perpetuals, together.
    OfEachMarket(usize),
}

/// A venue that publishes names for the assets it lists.
pub trait NamedAssets: Send + Sync {
    /// The names this venue publishes for the assets it lists, as `(upper-case ticker, name)`.
    /// They describe the same assets on venues that publish none. Blocks: not for the frame loop.
    fn fetch_asset_names(&self) -> Vec<(String, String)>;
}

/// A venue that can say which markets are busiest right now (Kalshi cannot).
pub trait Trending: Send + Sync {
    /// The venue's busiest markets, flattened like search results.
    fn fetch_trending(&self, limit: usize) -> Result<Vec<SearchResult>, ProviderError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_is_whole_dollars_whether_a_number_or_a_string() {
        use serde_json::json;
        assert_eq!(whole_dollars(&json!(1234.4)), Some(1234));
        assert_eq!(whole_dollars(&json!("1234.50")), Some(1235));
        assert_eq!(whole_dollars(&json!(0)), Some(0));
        for rejected in [
            json!(-1),
            json!("-3"),
            json!("many"),
            json!(null),
            json!(true),
        ] {
            assert_eq!(whole_dollars(&rejected), None, "{rejected}");
        }
    }
}
