//! What is known about each market source, one record per source: [`DataSource::profile`]. A plain
//! fact (a name, the kind of its markets, how late it is) is written here and nowhere else; what
//! changes with the symbol stays a function of [`DataSource`], and what only one part of the app
//! knows (words, artwork, how often a row is asked for) stays in one table there.
//!
//! A record has no defaults: a source added to [`DataSource`] does not compile until every fact is
//! said of it. What can be told from the kind of a source is asked of [`SourceKind`], whose
//! matches name every kind, so a new exchange needs no arm in them.
//! docs/agent-guides/market-data.md says what else a source needs.

use super::bucket::{Grid, MOSCOW_ZONE, VIETNAM_ZONE};
use super::source::DataSource;

/// What sort of markets a source has.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SourceKind {
    /// A crypto exchange: pairs, and on some perpetuals, at the prices traded there.
    CoinExchange,
    /// Coins by id, each at one price over all exchanges (CoinGecko).
    CoinList,
    /// Anyone's tokens, by the pool they trade in (DEXScreener).
    Pools,
    /// Shares and funds, and what a stock exchange's feed has beside them.
    Stocks,
    /// Currency pairs, and the metals and index CFDs quoted beside them.
    Forex,
    /// Shares, currency pairs and more from one key (Twelve Data, dxFeed): the symbol says which.
    SharesAndPairs,
    /// Indicative prices of currencies, metals, indices, shares and coins (biquote): the symbol
    /// says which.
    Indications,
    /// Whatever the broker of a terminal on this computer lists (MetaTrader 5).
    Terminal,
    /// Prices the provider generates itself (Deriv).
    Synthetics,
    /// Caps and shares of the whole crypto market (`CRYPTOCAP`).
    MarketCaps,
    /// Probabilities in 0…1, drawn as lines.
    Predictions,
    /// Figures of the whole market, drawn as lines (CoinMarketCap).
    Gauges,
    /// Arithmetic over other sources' markets.
    Formula,
    /// The user's own series.
    Custom,
}

/// What a source's socket brings of a quote, and so whether a watchlist still polls beside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stream {
    /// All a row shows, or the source has no socket: it is polled only while nothing is pushed.
    Whole,
    /// The last trade's price and nothing else: the day's figures are the last poll's.
    BareTrades,
    /// More than a price, but something only a poll has is missing.
    PolledToo,
}

/// What is known about one source.
#[derive(Debug)]
pub(super) struct Profile {
    /// [`DataSource::display_name`]. Keys of portfolios and paper accounts hold it.
    pub name: &'static str,
    /// [`DataSource::watchlist_slug`]. Saved keys and exported lists hold it.
    pub slug: &'static str,
    /// [`DataSource::tool_name`]. Clients of the MCP server send it.
    pub tool_name: &'static str,
    pub kind: SourceKind,
    /// [`DataSource::grid`].
    pub grid: Grid,
    /// How late its markets are published unless one says otherwise ([`DataSource::data_delay`]).
    pub delay_mins: Option<u8>,
    /// [`DataSource::settle_delay_ms`].
    pub settles_after_secs: Option<u16>,
    /// [`DataSource::reports_volume`].
    pub reports_volume: bool,
    pub stream: Stream,
    /// [`DataSource::prices_age_from_their_tick`].
    pub price_ages_from_its_time: bool,
    /// [`DataSource::home_quote`].
    pub home_quote: Option<&'static str>,
    /// Whether it lists perpetuals of stocks and commodities beside those of coins
    /// ([`DataSource::may_be_traditional`]).
    pub lists_traditional_perpetuals: bool,
}

impl DataSource {
    /// What sort of markets this source has: ask this where the answer is the same for every
    /// source of a kind, and name every kind.
    pub fn kind(self) -> SourceKind {
        self.profile().kind
    }

    /// What is known about this source.
    pub(super) fn profile(self) -> &'static Profile {
        match self {
            Self::Binance => &BINANCE,
            Self::Coinbase => &COINBASE,
            Self::Okx => &OKX,
            Self::Kraken => &KRAKEN,
            Self::Bybit => &BYBIT,
            Self::Bitget => &BITGET,
            Self::KuCoin => &KU_COIN,
            Self::BingX => &BING_X,
            Self::Gate => &GATE,
            Self::Mexc => &MEXC,
            Self::Bitvavo => &BITVAVO,
            Self::Bitstamp => &BITSTAMP,
            Self::Bitpanda => &BITPANDA,
            Self::Robinhood => &ROBINHOOD,
            Self::Hyperliquid => &HYPERLIQUID,
            Self::CoinGecko => &COIN_GECKO,
            Self::DexScreener => &DEX_SCREENER,
            Self::Alpaca => &ALPACA,
            Self::Yahoo => &YAHOO,
            Self::Ibkr => &IBKR,
            Self::Oanda => &OANDA,
            Self::Tiingo => &TIINGO,
            Self::TwelveData => &TWELVE_DATA,
            Self::DxFeed => &DX_FEED,
            Self::Biquote => &BIQUOTE,
            Self::MetaTrader => &META_TRADER,
            Self::Deriv => &DERIV,
            Self::Vci => &VCI,
            Self::Moex => &MOEX,
            Self::CryptoCap => &CRYPTO_CAP,
            Self::Polymarket => &POLYMARKET,
            Self::Kalshi => &KALSHI,
            Self::CoinMarketCap => &COIN_MARKET_CAP,
            Self::Formula => &FORMULA,
            Self::Custom => &CUSTOM,
        }
    }
}

static BINANCE: Profile = Profile {
    name: "Binance",
    slug: "BINANCE",
    tool_name: "binance",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: true,
};

static COINBASE: Profile = Profile {
    name: "Coinbase",
    slug: "COINBASE",
    tool_name: "coinbase",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    // Corrected minute bars up to 185 s after their close: its servers differ by cents, also on
    // bars with a successor.
    settles_after_secs: Some(240),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static OKX: Profile = Profile {
    name: "OKX",
    slug: "OKX",
    tool_name: "okx",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: false,
};

static KRAKEN: Profile = Profile {
    name: "Kraken",
    slug: "KRAKEN",
    tool_name: "kraken",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static BYBIT: Profile = Profile {
    name: "Bybit",
    slug: "BYBIT",
    tool_name: "bybit",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: true,
};

static BITGET: Profile = Profile {
    name: "Bitget",
    slug: "BITGET",
    tool_name: "bitget",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: true,
};

static KU_COIN: Profile = Profile {
    name: "KuCoin",
    slug: "KUCOIN",
    tool_name: "kucoin",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::BareTrades,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: false,
};

static BING_X: Profile = Profile {
    name: "BingX",
    slug: "BINGX",
    tool_name: "bingx",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::BareTrades,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: true,
};

static GATE: Profile = Profile {
    name: "Gate.io",
    slug: "GATEIO",
    tool_name: "gateio",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: false,
};

static MEXC: Profile = Profile {
    name: "MEXC",
    slug: "MEXC",
    tool_name: "mexc",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDT"),
    lists_traditional_perpetuals: false,
};

static BITVAVO: Profile = Profile {
    name: "Bitvavo",
    slug: "BITVAVO",
    tool_name: "bitvavo",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("EUR"),
    lists_traditional_perpetuals: false,
};

static BITSTAMP: Profile = Profile {
    name: "Bitstamp",
    slug: "BITSTAMP",
    tool_name: "bitstamp",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::BareTrades,
    price_ages_from_its_time: false,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static BITPANDA: Profile = Profile {
    name: "Bitpanda",
    slug: "BITPANDA",
    tool_name: "bitpanda",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("EUR"),
    lists_traditional_perpetuals: false,
};

static ROBINHOOD: Profile = Profile {
    name: "Robinhood",
    slug: "ROBINHOOD",
    tool_name: "robinhood",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    // States none.
    reports_volume: false,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static HYPERLIQUID: Profile = Profile {
    name: "Hyperliquid",
    slug: "HYPERLIQUID",
    tool_name: "hyperliquid",
    kind: SourceKind::CoinExchange,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USDC"),
    lists_traditional_perpetuals: false,
};

static COIN_GECKO: Profile = Profile {
    name: "CoinGecko",
    slug: "COINGECKO",
    tool_name: "coingecko",
    kind: SourceKind::CoinList,
    grid: Grid::Utc,
    delay_mins: None,
    // Delivers and finishes bars minutes late, at no fixed delay.
    settles_after_secs: None,
    // Its OHLC endpoint has no volume column.
    reports_volume: false,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static DEX_SCREENER: Profile = Profile {
    name: "DEXScreener",
    slug: "DEXSCREENER",
    tool_name: "dexscreener",
    kind: SourceKind::Pools,
    grid: Grid::Utc,
    delay_mins: None,
    // GeckoTerminal filled a bar 105 s after its close.
    settles_after_secs: Some(180),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static ALPACA: Profile = Profile {
    name: "Alpaca (IEX)",
    slug: "ALPACA",
    tool_name: "alpaca",
    kind: SourceKind::Stocks,
    grid: Grid::UsEquities,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    // They say nothing of the previous close, the volume or the extended hours' price.
    stream: Stream::BareTrades,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static YAHOO: Profile = Profile {
    name: "Yahoo Finance",
    slug: "YAHOO",
    tool_name: "yahoo",
    kind: SourceKind::Stocks,
    grid: Grid::UsEquities,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static IBKR: Profile = Profile {
    name: "Interactive Brokers",
    slug: "IBKR",
    tool_name: "ibkr",
    kind: SourceKind::Stocks,
    grid: Grid::UsEquities,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static OANDA: Profile = Profile {
    name: "Oanda",
    slug: "OANDA",
    tool_name: "oanda",
    kind: SourceKind::Forex,
    grid: Grid::Forex,
    delay_mins: None,
    settles_after_secs: Some(60),
    // The count of price changes, as most of biquote's.
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static TIINGO: Profile = Profile {
    name: "Tiingo",
    slug: "TIINGO",
    tool_name: "tiingo",
    kind: SourceKind::Forex,
    grid: Grid::Forex,
    delay_mins: None,
    settles_after_secs: Some(60),
    // Its bars are quotes, with no traded amount.
    reports_volume: false,
    // The poll is what downloads the history it keeps.
    stream: Stream::PolledToo,
    // Answers from its archive when a request fails or is refused.
    price_ages_from_its_time: true,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static TWELVE_DATA: Profile = Profile {
    name: "Twelve Data",
    slug: "TWELVEDATA",
    tool_name: "twelvedata",
    kind: SourceKind::SharesAndPairs,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static DX_FEED: Profile = Profile {
    name: "dxFeed",
    slug: "DXFEED",
    tool_name: "dxfeed",
    kind: SourceKind::SharesAndPairs,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::BareTrades,
    // The demo runs a quarter hour late.
    price_ages_from_its_time: true,
    home_quote: Some("USD"),
    lists_traditional_perpetuals: false,
};

static BIQUOTE: Profile = Profile {
    name: "biquote",
    slug: "BIQUOTE",
    tool_name: "biquote",
    kind: SourceKind::Indications,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    // The socket says neither whether a market is open nor what its day's change is measured from.
    stream: Stream::PolledToo,
    // Answers a request with a tick that may be minutes old.
    price_ages_from_its_time: true,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static META_TRADER: Profile = Profile {
    name: "MetaTrader 5",
    slug: "MT5",
    tool_name: "metatrader",
    kind: SourceKind::Terminal,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    // The last tick stands while its market is shut.
    price_ages_from_its_time: true,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static DERIV: Profile = Profile {
    name: "Deriv",
    slug: "DERIV",
    tool_name: "deriv",
    kind: SourceKind::Synthetics,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(30),
    reports_volume: false,
    stream: Stream::BareTrades,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static VCI: Profile = Profile {
    name: "Vietcap",
    slug: "VCI",
    tool_name: "vci",
    kind: SourceKind::Stocks,
    grid: Grid::Zoned(&VIETNAM_ZONE),
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static MOEX: Profile = Profile {
    name: "Moscow Exchange",
    slug: "MOEX",
    tool_name: "moex",
    kind: SourceKind::Stocks,
    grid: Grid::Zoned(&MOSCOW_ZONE),
    // The service's data is free with a quarter hour's delay (checked 2026-12-15: a price's
    // `TIME` was 15 minutes behind its `SYSTIME`, as the newest candle was).
    delay_mins: Some(15),
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static CRYPTO_CAP: Profile = Profile {
    name: "CRYPTOCAP",
    slug: "CRYPTOCAP",
    tool_name: "cryptocap",
    kind: SourceKind::MarketCaps,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: None,
    reports_volume: false,
    stream: Stream::Whole,
    // Answers from its kept windows and listing.
    price_ages_from_its_time: true,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static POLYMARKET: Profile = Profile {
    name: "Polymarket",
    slug: "POLYMARKET",
    tool_name: "polymarket",
    kind: SourceKind::Predictions,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: false,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static KALSHI: Profile = Profile {
    name: "Kalshi",
    slug: "KALSHI",
    tool_name: "kalshi",
    kind: SourceKind::Predictions,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: false,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static COIN_MARKET_CAP: Profile = Profile {
    name: "CoinMarketCap",
    slug: "CMC",
    tool_name: "coinmarketcap",
    kind: SourceKind::Gauges,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: false,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static FORMULA: Profile = Profile {
    name: "Formula",
    slug: "FORMULA",
    tool_name: "formula",
    kind: SourceKind::Formula,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: false,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

static CUSTOM: Profile = Profile {
    name: "Custom",
    slug: "CUSTOM",
    tool_name: "custom",
    kind: SourceKind::Custom,
    grid: Grid::Utc,
    delay_mins: None,
    settles_after_secs: Some(60),
    // Where a series has traded amounts: `DataSource::provides_volume` asks the series.
    reports_volume: true,
    stream: Stream::Whole,
    price_ages_from_its_time: true,
    home_quote: None,
    lists_traditional_perpetuals: false,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Saved charts, watchlists, alerts and synced layouts hold the first name, keys and exported
    /// lists the second, and MCP clients send the third. None of them may change.
    #[test]
    fn the_names_saved_and_sent_for_a_source_stay() {
        let names = [
            (DataSource::Binance, "binance", "BINANCE", "binance"),
            (DataSource::Coinbase, "coinbase", "COINBASE", "coinbase"),
            (DataSource::Okx, "okx", "OKX", "okx"),
            (DataSource::Kraken, "kraken", "KRAKEN", "kraken"),
            (DataSource::Bybit, "bybit", "BYBIT", "bybit"),
            (DataSource::Bitget, "bitget", "BITGET", "bitget"),
            (DataSource::KuCoin, "ku_coin", "KUCOIN", "kucoin"),
            (DataSource::BingX, "bingx", "BINGX", "bingx"),
            (DataSource::Gate, "gate", "GATEIO", "gateio"),
            (DataSource::Mexc, "mexc", "MEXC", "mexc"),
            (DataSource::Bitvavo, "bitvavo", "BITVAVO", "bitvavo"),
            (DataSource::Bitstamp, "bitstamp", "BITSTAMP", "bitstamp"),
            (DataSource::Bitpanda, "bitpanda", "BITPANDA", "bitpanda"),
            (DataSource::Robinhood, "robinhood", "ROBINHOOD", "robinhood"),
            (
                DataSource::Hyperliquid,
                "hyperliquid",
                "HYPERLIQUID",
                "hyperliquid",
            ),
            (
                DataSource::CoinGecko,
                "coin_gecko",
                "COINGECKO",
                "coingecko",
            ),
            (
                DataSource::DexScreener,
                "dex_screener",
                "DEXSCREENER",
                "dexscreener",
            ),
            (DataSource::Alpaca, "alpaca", "ALPACA", "alpaca"),
            (DataSource::Yahoo, "yahoo", "YAHOO", "yahoo"),
            (DataSource::Ibkr, "ibkr", "IBKR", "ibkr"),
            (DataSource::Oanda, "oanda", "OANDA", "oanda"),
            (DataSource::Tiingo, "tiingo", "TIINGO", "tiingo"),
            (
                DataSource::TwelveData,
                "twelve_data",
                "TWELVEDATA",
                "twelvedata",
            ),
            (DataSource::DxFeed, "dxfeed", "DXFEED", "dxfeed"),
            (DataSource::Biquote, "biquote", "BIQUOTE", "biquote"),
            (DataSource::MetaTrader, "metatrader", "MT5", "metatrader"),
            (DataSource::Deriv, "deriv", "DERIV", "deriv"),
            (DataSource::Vci, "vci", "VCI", "vci"),
            (DataSource::Moex, "moex", "MOEX", "moex"),
            (
                DataSource::CryptoCap,
                "crypto_cap",
                "CRYPTOCAP",
                "cryptocap",
            ),
            (
                DataSource::Polymarket,
                "polymarket",
                "POLYMARKET",
                "polymarket",
            ),
            (DataSource::Kalshi, "kalshi", "KALSHI", "kalshi"),
            (
                DataSource::CoinMarketCap,
                "coin_market_cap",
                "CMC",
                "coinmarketcap",
            ),
            (DataSource::Formula, "formula", "FORMULA", "formula"),
            (DataSource::Custom, "custom", "CUSTOM", "custom"),
        ];
        assert_eq!(names.map(|(source, ..)| source), DataSource::ALL);
        for (source, saved, slug, tool_name) in names {
            let json = format!("\"{saved}\"");
            assert_eq!(serde_json::to_string(&source).unwrap(), json, "{source:?}");
            assert_eq!(serde_json::from_str::<DataSource>(&json).unwrap(), source);
            assert_eq!(source.watchlist_slug(), slug, "{source:?}");
            assert_eq!(source.tool_name(), tool_name, "{source:?}");
        }
    }
}
