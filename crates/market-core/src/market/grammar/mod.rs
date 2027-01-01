//! How each venue names its markets, in one place per venue. Binance and Bybit write `BTCUSDT`,
//! Bitstamp `BTCUSD`,
//! Coinbase and OKX `BTC-USD`, KuCoin `BTC-USDT`, Bitvavo `BTC-EUR`, Kraken `BTC/USD`, Gate.io `BTC_USDT`, Hyperliquid `BTC`, `xyz:SP500` and `@107`; Alpaca's and Oanda's ids are
//! in capitals and CoinGecko's in lower case; a prediction market is an opaque id. What a person types
//! (`btc`, `BTC/USDT`, `xbt-usd`), what the app files a market under (keys, drawings,
//! watchlists, synced layouts) and what the venue's API takes follow from the venue's grammar,
//! so nothing else matches on a venue to name a market.
//!
//! Pure, because the identity of a saved market is decided by it: [`crate::InstrumentId`]
//! asks it, and so does the service layer, which never re-derives a name of its own.

mod alpaca;
pub mod biquote;
mod bitpanda;
mod bitstamp;
mod bitvavo;
mod cmc;
mod coinbase;
mod coingecko;
mod crypto_cap;
mod custom;
mod dashed;
mod deriv;
mod dexscreener;
pub mod dxfeed;
mod formula;
mod gate;
mod hyperliquid;
mod ibkr;
mod joined;
pub mod kalshi;
mod kraken;
mod kucoin;
mod metatrader;
mod mexc;
mod moex;
mod oanda;
mod okx;
pub mod perpetual;
#[cfg(test)]
pub(crate) mod pinned;
mod polymarket;
mod robinhood;
pub mod symbol;
#[cfg(test)]
mod tests;
mod tiingo;
pub mod tonghuashun;
pub mod twelvedata;
pub mod vci;
mod yahoo;

use crate::DataSource;
use crate::exchange::Market;

/// How one venue names its markets. Every method takes text already trimmed: a person's or a
/// file's text is trimmed where it becomes an [`crate::InstrumentId`], a
/// [`crate::VenueSymbol`] or the argument of a [`crate::DataSource`] method.
pub trait SymbolGrammar: Sync {
    /// The one spelling of the market that the app files it under (the part of a key after the
    /// venue's slug), compares it by and asks its venue for: `BTC`, `btcusdt` and `BTC/USDT` are
    /// Binance's `BTCUSDT`. Where a venue needs no rule it is the text as typed, folded to the
    /// case the venue's ids are written in where they are case-insensitive.
    fn id(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    /// Whether ids that differ only in case name one market. False where the venue tells its
    /// names apart by case, and takes no other spelling than the listed one.
    fn folds_case(&self) -> bool {
        true
    }

    /// The market's name as its exchange writes it. Nothing is reformatted, only upper-cased where
    /// the exchange's own ids are.
    fn display(&self, symbol: &str) -> String {
        symbol.to_uppercase()
    }

    /// The asset a market trades, for artwork and tickers: `BTC` for `BTCUSDT`, `BTC-USD` and
    /// `BTC — Grayscale Bitcoin Mini Trust`. A symbol that names no pair is returned as it is.
    fn base_asset(&self, symbol: &str) -> String {
        head_of(&symbol.to_uppercase()).to_owned()
    }

    /// The quote asset of a pair the venue itself spells out. `None` for anything that does not
    /// name one: a pair's parts are never guessed.
    fn quote_asset(&self, _symbol: &str) -> Option<String> {
        None
    }

    /// Which of the venue's markets the market named by `id` is, an id as [`Self::id`] writes it:
    /// the one reading of a market, whatever it was typed as. Binance, Bybit, Bitget, BingX and Hyperliquid list perpetuals.
    fn market(&self, _id: &str) -> Market {
        Market::Spot
    }

    /// Whether the id says nothing about the market to a reader (a pool's address, a spot pair
    /// Hyperliquid numbers `@107`), so the market is shown by the label the venue's search gave it.
    fn is_opaque(&self, _id: &str) -> bool {
        false
    }

    /// The asset whose name and artwork stand for a market that is not that asset itself, when
    /// the market's name says so: the coin Hyperliquid's `kPEPE` is 1,000 of, the share an option
    /// is on. Also the ticker the coin lists know an asset by, where the venue lists it under
    /// another (Kraken's `LUNA` is `LUNC`). The market keeps its own name.
    fn multiple_of(&self, _id: &str) -> Option<String> {
        None
    }

    /// The short name of the market that trades `asset`: `BTC`, or `BTC.P` for a perpetual, which
    /// is not to be read as the asset's spot market.
    fn short_name(&self, asset: &str, _market: Market) -> String {
        asset.to_owned()
    }

    /// What the venue prices pairs in besides [`KNOWN_QUOTES`]. Only [`Self::split_pair`] asks:
    /// a venue that writes asset and quote apart needs them to read a ticker written joined, as
    /// TradingView writes it (`BTCTRY`).
    fn extra_quotes(&self) -> &'static [&'static str] {
        &[]
    }

    /// `symbol` (upper-case, as a ticker) split into its asset and its quote, when it ends in one
    /// the venue lists. A pair priced in something the venue does not trade is still read where
    /// the quote is a known one, so that it can be looked for on another exchange.
    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_at_longest_quote(symbol, self.extra_quotes())
    }

    /// What a search for `needle` (letters and digits, upper case) looks for in the venue's own
    /// listings: the names the venue still uses for an asset, read as the ticker it is known by.
    /// The needle has lost where its asset ends, so a catalog asks only when it lists nothing
    /// that begins with the text as typed.
    fn listed_as(&self, needle: &str) -> String {
        needle.to_owned()
    }

    /// A ticker written after the venue's prefix as TradingView writes it, a pair's parts joined
    /// (`COINBASE:BTCUSD`), as the venue writes that pair. `None` where it is kept as written:
    /// the venue joins them too, or the ticker names no pair.
    fn joined_pair(&self, _ticker: &str) -> Option<String> {
        None
    }

    /// How the venue writes the pair `base`/`quote`; `None` for a venue that names no pairs.
    fn pair_symbol(&self, _base: &str, _quote: &str) -> Option<String> {
        None
    }

    /// The pair a stored `symbol` was spelled from by releases that quoted every id in USDT
    /// again, `None` where the venue never was.
    fn requoted_pair<'a>(&self, _symbol: &'a str) -> Option<&'a str> {
        None
    }
}

/// The grammar of `source`: the one place that maps a venue to how it names its markets.
pub fn of(source: DataSource) -> &'static dyn SymbolGrammar {
    match source {
        DataSource::Alpaca => &alpaca::Grammar,
        DataSource::Biquote => &biquote::Grammar,
        DataSource::Binance | DataSource::Bybit => &perpetual::Grammar {
            requoted: true,
            open_interest: true,
        },
        DataSource::Bitget | DataSource::BingX => &perpetual::Grammar {
            requoted: false,
            open_interest: false,
        },
        DataSource::Bitvavo => &bitvavo::Grammar,
        DataSource::Bitstamp => &bitstamp::Grammar,
        DataSource::CoinGecko => &coingecko::Grammar,
        DataSource::CoinMarketCap => &cmc::Grammar,
        DataSource::CryptoCap => &crypto_cap::Grammar,
        DataSource::Coinbase => &coinbase::Grammar,
        DataSource::Custom => &custom::Grammar,
        DataSource::Deriv => &deriv::Grammar,
        DataSource::DxFeed => &dxfeed::Grammar,
        DataSource::DexScreener => &dexscreener::Grammar,
        DataSource::Formula => &formula::Grammar,
        DataSource::Gate => &gate::Grammar,
        DataSource::Hyperliquid => &hyperliquid::Grammar,
        DataSource::Ibkr => &ibkr::Grammar,
        DataSource::Kalshi => &kalshi::Grammar,
        DataSource::Kraken => &kraken::Grammar,
        DataSource::KuCoin => &kucoin::Grammar,
        DataSource::Bitpanda => &bitpanda::Grammar,
        DataSource::Robinhood => &robinhood::Grammar,
        DataSource::MetaTrader => &metatrader::Grammar,
        DataSource::Mexc => &mexc::Grammar,
        DataSource::Moex => &moex::Grammar,
        DataSource::Oanda => &oanda::Grammar,
        DataSource::Yahoo => &yahoo::Grammar,
        DataSource::Okx => &okx::Grammar,
        DataSource::Polymarket => &polymarket::Grammar,
        DataSource::Tiingo => &tiingo::Grammar,
        DataSource::Tonghuashun => &tonghuashun::Grammar,
        DataSource::TwelveData => &twelvedata::Grammar,
        DataSource::Vci => &vci::Grammar,
    }
}

/// What pairs are priced in away from Binance, Bybit, Bitget and MEXC, longest first.
pub const KNOWN_QUOTES: [&str; 14] = [
    "PYUSD", "USDT", "USDC", "USDE", "USD", "EUR", "GBP", "JPY", "BRL", "AUD", "CAD", "CHF", "BTC",
    "ETH",
];

/// Splits where a ticker ends in one of [`KNOWN_QUOTES`], for a market no grammar can tell.
pub fn split_at_known_quote(ticker: &str) -> Option<(&str, &'static str)> {
    split_at_longest_quote(ticker, &[])
}

/// Splits where `ticker` ends in one of `extra` or [`KNOWN_QUOTES`], the longest of them deciding
/// (`XRPRLUSD` is XRP in RLUSD where that is a quote, not XRPRL in dollars).
fn split_at_longest_quote<'a>(
    ticker: &'a str,
    extra: &[&'static str],
) -> Option<(&'a str, &'static str)> {
    extra
        .iter()
        .chain(&KNOWN_QUOTES)
        .filter_map(|quote| Some((ticker.strip_suffix(quote)?, *quote)))
        .filter(|(base, _)| !base.is_empty())
        .max_by_key(|(_, quote)| quote.len())
}

/// The first part of an upper-case market name: `BTC` of `BTC-USD`, `BTC/USDT` and `BTC_USDT`.
fn head_of(upper: &str) -> &str {
    upper.split(['/', '-', ' ', '_']).next().unwrap_or(upper)
}

/// The ticker of a stock market's name. A stock names no pair, so the hyphen of `BRK-B` or
/// `AP-UN.TO` is part of it, and only a name written after it (`AAPL — Apple Inc.`) is left off.
fn stock_ticker_of(symbol: &str) -> String {
    let upper = symbol.to_uppercase();
    upper.split(' ').next().unwrap_or_default().to_owned()
}
