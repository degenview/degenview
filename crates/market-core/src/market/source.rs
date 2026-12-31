use crate::market::bucket::Grid;
use crate::market::contract::{self, Contract, ContractKind};
use crate::market::crypto_cap::{self, CryptoCap, Unit};
use crate::market::custom;
use crate::market::deriv::{self, SyntheticIndex};
use crate::market::dxfeed_futures;
use crate::market::grammar;
use crate::market::grammar::biquote;
use crate::market::grammar::dxfeed;
use crate::market::grammar::perpetual;
use crate::market::grammar::twelvedata;
use crate::market::index::{self, StockIndex};
use crate::market::metatrader;
use crate::market::option::{self, OptionContract};
use crate::market::price_rules::{self, PriceStep};
use crate::market::price_step;
use crate::market::timeframe::Timeframe;
use crate::market::yahoo_listing::{self, Listing};
use serde::{Deserialize, Serialize};

/// OANDA's index CFDs named without a number: the Spain 35 and the China H Shares (TradingView
/// types both as indices and quotes them to one decimal, read 2026-12-04).
const LETTERED_INDEX_CFDS: [&str; 2] = ["ESPIX", "CHINAH"];

/// A market data provider. The symbol alone never identifies a market: `BTCUSDT`
/// on Binance, Bybit and Bitget (the same name on all three: they are still three markets), `BTC-USD` on Coinbase, `BTC-USDT` on OKX and `BTC/USD` on Kraken `BTC_USDT` on Gate.io, `BTCUSDT` on MEXC, `BTC-EUR` on Bitvavo and `BTC` on Hyperliquid are different
/// instruments.
/// The currencies whose pairs [`DataSource::quoted_decimals`] knows.
pub(crate) const CURRENCIES: [&str; 22] = [
    "USD", "EUR", "JPY", "GBP", "CHF", "CAD", "AUD", "NZD", "SEK", "NOK", "DKK", "PLN", "HUF",
    "CZK", "TRY", "ZAR", "MXN", "HKD", "SGD", "CNH", "CNY", "ILS",
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataSource {
    Binance,
    Coinbase,
    Okx,
    Kraken,
    Bybit,
    Bitget,
    KuCoin,
    /// BingX: spot and USDT-margined perpetual swaps. Saved as `bingx`, not serde's `bing_x`.
    #[serde(rename = "bingx")]
    BingX,
    Gate,
    Mexc,
    Bitvavo,
    Bitstamp,
    Bitpanda,
    Robinhood,
    Hyperliquid,
    CoinGecko,
    DexScreener,
    Alpaca,
    Yahoo,
    /// Interactive Brokers, read from the TWS or IB Gateway program running on this computer
    /// (`crates/market/src/ibkr`): US shares and funds on the SMART router, in dollars.
    Ibkr,
    Oanda,
    Tiingo,
    /// Twelve Data (Settings ▸ Market Data ▸ Twelve Data): US shares and funds, currency pairs, metals and
    /// coins, and listings of other exchanges on a plan that has them, from one key.
    TwelveData,
    /// dxFeed (Settings ▸ Market Data ▸ dxFeed): the public demo or the user's own account, over
    /// dxLink ([`crate::market::grammar::dxfeed`]).
    #[serde(rename = "dxfeed")]
    DxFeed,
    Biquote,
    /// The user's own MetaTrader 5 terminal ([`crate::market::metatrader`]): its broker's symbols,
    /// by the broker's names.
    #[serde(rename = "metatrader")]
    MetaTrader,
    /// Deriv's synthetic indices ([`crate::market::deriv`]): prices Deriv generates itself, trading
    /// around the clock.
    Deriv,
    /// Vietcap (VCI): HOSE, HNX and UPCOM listings and the Vietnamese indices, in dong.
    Vci,
    /// The Moscow Exchange (MOEX): shares and funds of its main board, in roubles.
    Moex,
    /// TradingView's `CRYPTOCAP`: the whole crypto market's cap and its dominances.
    CryptoCap,
    Polymarket,
    Kalshi,
    CoinMarketCap,
    /// Arithmetic over other sources' markets, TradingView's spread charts
    /// ([`crate::market::formula`]): the symbol is the formula.
    Formula,
    /// The user's own series ([`crate::market::custom`]), `CODE` or `CODE.FIELD`.
    Custom,
}

impl DataSource {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Binance => "Binance",
            Self::Coinbase => "Coinbase",
            Self::Okx => "OKX",
            Self::Kraken => "Kraken",
            Self::Bybit => "Bybit",
            Self::Bitget => "Bitget",
            Self::KuCoin => "KuCoin",
            Self::BingX => "BingX",
            Self::Gate => "Gate.io",
            Self::Mexc => "MEXC",
            Self::Bitvavo => "Bitvavo",
            Self::Bitstamp => "Bitstamp",
            Self::Bitpanda => "Bitpanda",
            Self::Robinhood => "Robinhood",
            Self::Hyperliquid => "Hyperliquid",
            Self::CoinGecko => "CoinGecko",
            Self::DexScreener => "DEXScreener",
            Self::Alpaca => "Alpaca (IEX)",
            Self::Yahoo => "Yahoo Finance",
            Self::Ibkr => "Interactive Brokers",
            Self::Oanda => "Oanda",
            Self::Tiingo => "Tiingo",
            Self::TwelveData => "Twelve Data",
            Self::DxFeed => "dxFeed",
            Self::Biquote => "biquote",
            Self::MetaTrader => "MetaTrader 5",
            Self::Deriv => "Deriv",
            Self::Vci => "Vietcap",
            Self::Moex => "Moscow Exchange",
            Self::CryptoCap => "CRYPTOCAP",
            Self::Polymarket => "Polymarket",
            Self::Kalshi => "Kalshi",
            Self::CoinMarketCap => "CoinMarketCap",
            Self::Formula => "Formula",
            Self::Custom => "Custom",
        }
    }

    /// Upper-case provider prefix in the import/export text format.
    pub fn watchlist_slug(self) -> &'static str {
        match self {
            Self::Binance => "BINANCE",
            Self::Coinbase => "COINBASE",
            Self::Okx => "OKX",
            Self::Kraken => "KRAKEN",
            Self::Bybit => "BYBIT",
            Self::Bitget => "BITGET",
            Self::KuCoin => "KUCOIN",
            Self::BingX => "BINGX",
            Self::Gate => "GATEIO",
            Self::Mexc => "MEXC",
            Self::Bitvavo => "BITVAVO",
            Self::Bitstamp => "BITSTAMP",
            Self::Bitpanda => "BITPANDA",
            Self::Robinhood => "ROBINHOOD",
            Self::Hyperliquid => "HYPERLIQUID",
            Self::CoinGecko => "COINGECKO",
            Self::DexScreener => "DEXSCREENER",
            Self::Alpaca => "ALPACA",
            Self::Yahoo => "YAHOO",
            Self::Ibkr => "IBKR",
            Self::Oanda => "OANDA",
            Self::Tiingo => "TIINGO",
            Self::TwelveData => "TWELVEDATA",
            Self::DxFeed => "DXFEED",
            Self::Biquote => "BIQUOTE",
            Self::MetaTrader => "MT5",
            Self::Deriv => "DERIV",
            Self::Vci => "VCI",
            Self::Moex => "MOEX",
            Self::CryptoCap => "CRYPTOCAP",
            Self::Polymarket => "POLYMARKET",
            Self::Kalshi => "KALSHI",
            Self::CoinMarketCap => "CMC",
            Self::Formula => "FORMULA",
            Self::Custom => "CUSTOM",
        }
    }

    /// Every source, in the order the pickers list them.
    pub const ALL: [DataSource; 35] = [
        DataSource::Binance,
        DataSource::Coinbase,
        DataSource::Okx,
        DataSource::Kraken,
        DataSource::Bybit,
        DataSource::Bitget,
        DataSource::KuCoin,
        DataSource::BingX,
        DataSource::Gate,
        DataSource::Mexc,
        DataSource::Bitvavo,
        DataSource::Bitstamp,
        DataSource::Bitpanda,
        DataSource::Robinhood,
        DataSource::Hyperliquid,
        DataSource::CoinGecko,
        DataSource::DexScreener,
        DataSource::Alpaca,
        DataSource::Yahoo,
        DataSource::Ibkr,
        DataSource::Oanda,
        DataSource::Tiingo,
        DataSource::TwelveData,
        DataSource::DxFeed,
        DataSource::Biquote,
        DataSource::MetaTrader,
        DataSource::Deriv,
        DataSource::Vci,
        DataSource::Moex,
        DataSource::CryptoCap,
        DataSource::Polymarket,
        DataSource::Kalshi,
        DataSource::CoinMarketCap,
        DataSource::Formula,
        DataSource::Custom,
    ];

    /// The source a `watchlist_slug` names, in any case.
    pub fn from_watchlist_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.watchlist_slug().eq_ignore_ascii_case(slug))
    }

    /// How long after a bar's close this source may still change it; `None` when only a newer bar
    /// says one is finished. A script alert keeps the newest bar live until this has passed, so a
    /// late value is a tick of it, and takes a correction to an older bar still within it as no new
    /// history: committed at the close, either would be a rewrite and a silent replay.
    ///
    /// Measured 2026-11-27: the streamed exchanges were done within 15 s, Coinbase corrected
    /// minute bars up to 185 s after their close (its servers differ by cents, also on bars with a
    /// successor), GeckoTerminal filled one 105 s after its close, and CoinGecko delivers and
    /// finishes bars minutes late, at no fixed delay.
    pub fn settle_delay_ms(self) -> Option<i64> {
        const SECOND: i64 = 1_000;
        match self {
            Self::CoinGecko | Self::CryptoCap => None,
            Self::Coinbase => Some(240 * SECOND),
            Self::DexScreener => Some(180 * SECOND),
            Self::Binance
            | Self::Okx
            | Self::Kraken
            | Self::Bybit
            | Self::Bitget
            | Self::KuCoin
            | Self::BingX
            | Self::Gate
            | Self::Mexc
            | Self::Bitvavo
            | Self::Bitstamp
            | Self::Bitpanda
            | Self::Robinhood
            | Self::Hyperliquid
            | Self::Ibkr
            | Self::Deriv => Some(30 * SECOND),
            Self::Alpaca
            | Self::Yahoo
            | Self::Vci
            | Self::Moex
            | Self::Oanda
            | Self::Tiingo
            | Self::TwelveData
            | Self::DxFeed
            | Self::Biquote
            | Self::MetaTrader
            | Self::Polymarket
            | Self::Kalshi
            | Self::CoinMarketCap
            | Self::Formula
            | Self::Custom => Some(60 * SECOND),
        }
    }

    /// Whether an alert's level on this source can be zero or less: the user's own data. A
    /// formula's value can be too ([`Self::takes_values_below_zero`]), but its alerts take levels
    /// above zero only.
    pub fn takes_alert_levels_below_zero(self) -> bool {
        self == Self::Custom
    }

    /// How many of the newest candles a chart opens with, where `usual` is the app's number. A
    /// terminal's history is read from the computer itself, so its charts open deeper.
    pub fn opening_candles(self, usual: u32) -> u32 {
        match self {
            Self::MetaTrader => usual.max(5_000),
            _ => usual,
        }
    }

    /// Whether what is shown of the market `symbol` names comes from a terminal's history, where
    /// asking for candles it does not hold keeps everything else waiting.
    pub fn reads_terminal(self, symbol: &str) -> bool {
        self == Self::MetaTrader
            || self
                .legs(symbol)
                .iter()
                .any(|leg| leg.source == Self::MetaTrader)
    }

    /// Whether any part of the series `symbol` names may be rewritten at any time, so that an
    /// answer replaces what is held instead of adding to it: the user's own data, and formulas
    /// made with it.
    pub fn restates_history(self, symbol: &str) -> bool {
        self.reads_own_data(symbol)
    }

    /// Whether a value of `symbol` stands until the next one, so that a line of it is carried
    /// across the bars that have none.
    pub fn holds_last_value(self, symbol: &str) -> bool {
        self.series_of_values(symbol) == Some(true)
    }

    /// Whether `symbol` is a series of values (observations, ticks, quotes) rather than of price
    /// candles, or `None` for a custom series this computer does not know.
    pub fn series_of_values(self, symbol: &str) -> Option<bool> {
        if self == Self::Custom {
            return custom::find(symbol).map(|market| market.holds_value);
        }
        // A formula is one where every leg is.
        let legs = self.legs(symbol);
        if legs.is_empty() {
            return Some(false);
        }
        let kinds: Vec<_> = legs
            .iter()
            .map(|leg| leg.source.series_of_values(&leg.symbol))
            .collect();
        if kinds.contains(&Some(false)) {
            Some(false)
        } else {
            kinds.iter().all(Option::is_some).then_some(true)
        }
    }

    /// Whether this source's markets are currency pairs and the metals and index CFDs quoted beside
    /// them, which trade from Sunday evening to Friday evening.
    pub fn is_forex(self) -> bool {
        matches!(self, Self::Oanda | Self::Tiingo)
    }

    /// Whether the market `symbol` names is a sum so large it is written in units (`1.74T`,
    /// `773.0B`) and not in every digit: a crypto market cap counted in dollars, as TradingView
    /// writes it. A dominance is a percent, and no other market is one.
    pub fn quoted_in_units(self, symbol: &str) -> bool {
        self.open_interest_of(symbol).is_some()
            || self
                .crypto_cap(symbol)
                .is_some_and(|cap| cap.unit == Unit::Dollars)
    }

    /// The decimal places the market `symbol` names is quoted in, where this build knows them: an
    /// index's two, and the forex sources', as OANDA and TradingView quote them (their price
    /// scales, read 2026-12-02).
    /// Five for currency pairs (more where a yen or a peso is priced in dollars, whose price is a
    /// small part of one), three for yen and forint pairs, gold, platinum, palladium and oil, five
    /// for silver and copper, one for index CFDs. `None` for every other market, whose price
    /// is written by its size.
    pub fn quoted_decimals(self, symbol: &str) -> Option<u8> {
        if self == Self::Custom {
            return custom::find(symbol).and_then(|market| market.quoted_decimals());
        }
        if self == Self::MetaTrader {
            return metatrader::find(symbol).map(|market| market.digits);
        }
        if self.is_vci_index(symbol) {
            return Some(2);
        }
        if let Some(market) = self.synthetic(symbol) {
            return Some(market.decimals);
        }
        if self.index(symbol).is_some() {
            return Some(index::DECIMALS);
        }
        if self
            .crypto_cap(symbol)
            .is_some_and(|cap| cap.unit == Unit::Percent)
        {
            return Some(crypto_cap::PERCENT_DECIMALS);
        }
        if let Some(contract) = self.contract(symbol) {
            return Some(contract.decimals);
        }
        if self == Self::DxFeed {
            if let Some(future) = dxfeed_futures::find(symbol) {
                return Some(future.decimals);
            }
            // An index's level, as every source's: its statistics (`$TICK`) are counts.
            if dxfeed::class(symbol) == dxfeed::Class::Index && !symbol.starts_with('$') {
                return Some(index::DECIMALS);
            }
        }
        if self.option(symbol).is_some() {
            return Some(option::DECIMALS);
        }
        if !self.is_forex() && self.market_class(symbol) != Some(biquote::Class::Forex) {
            return None;
        }
        let base = self.base_asset(symbol);
        let quote = self.quote_asset(symbol)?;
        if self.is_index_cfd(symbol) {
            return Some(1);
        }
        Some(match base.as_str() {
            "XAU" | "GAU" | "XPT" | "XPD" | "USOIL" | "UKOIL" | "WTICO" | "BCO" | "WTI" | "XBR" => {
                3
            }
            "XAG" | "XAGG" | "XCU" | "COPPER" => 5,
            currency if CURRENCIES.contains(&currency) => match (currency, quote.as_str()) {
                (_, "JPY" | "HUF") => 3,
                // `0.0064523`, `0.055123`: five places would leave three or four figures.
                ("JPY", _) => 7,
                ("MXN", "USD") => 6,
                _ => 5,
            },
            _ => return None,
        })
    }

    /// Whether this source quotes probabilities in 0…1, charted as lines.
    pub fn is_prediction_market(self) -> bool {
        matches!(self, Self::Polymarket | Self::Kalshi)
    }

    /// The stock market index `symbol` names on this source: Yahoo's `^GSPC`.
    pub fn index(self, symbol: &str) -> Option<&'static StockIndex> {
        (self == Self::Yahoo).then(|| index::find(symbol)).flatten()
    }

    /// What the exchange outside the US is like that the market `symbol` names on this source is
    /// of: a listing's, by its suffix, or an index's, by its entry.
    pub fn abroad(self, symbol: &str) -> Option<Listing> {
        if self != Self::Yahoo {
            return None;
        }
        yahoo_listing::find(symbol).or_else(|| self.index(symbol)?.exchange_abroad().copied())
    }

    /// The synthetic index `symbol` names on this source, where this build knows it: Deriv's
    /// `R_75`.
    pub fn synthetic(self, symbol: &str) -> Option<&'static SyntheticIndex> {
        (self == Self::Deriv).then(|| deriv::find(symbol)).flatten()
    }

    /// The crypto market-cap index `symbol` names on this source: TradingView's `TOTAL2`.
    pub fn crypto_cap(self, symbol: &str) -> Option<&'static CryptoCap> {
        (self == Self::CryptoCap)
            .then(|| crypto_cap::find(symbol))
            .flatten()
    }

    /// The future or currency pair `symbol` names on this source: Yahoo's `GC=F` and `EURUSD=X`,
    /// Vietcap's `VN30F1M`.
    pub fn contract(self, symbol: &str) -> Option<&'static Contract> {
        contract::find(self, symbol)
    }

    /// What kind of contract `symbol` is: one of [`Self::contract`]'s, or a dxFeed future,
    /// which its id says whether or not its terms are known.
    pub fn contract_kind(self, symbol: &str) -> Option<ContractKind> {
        if self == Self::DxFeed && dxfeed::is_future(symbol) {
            return Some(ContractKind::Future);
        }
        self.contract(symbol).map(|contract| contract.kind)
    }

    /// The currency a future or pair whose terms are known is priced in, `USX` for US cents.
    fn contract_currency(self, symbol: &str) -> Option<&'static str> {
        match self {
            Self::DxFeed => dxfeed_futures::find(symbol).map(|future| future.currency),
            _ => self.contract(symbol).map(|contract| contract.currency),
        }
    }

    /// [`Self::contract`] where the market's day is the forex trading day, whose hours the
    /// contract knows ([`Contract::keeps_trading_day`]).
    pub fn trading_day_contract(self, symbol: &str) -> Option<&'static Contract> {
        self.contract(symbol)
            .filter(|contract| contract.keeps_trading_day())
    }

    /// The venue's name beside its option chains and contracts. Alpaca's
    /// [`Self::display_name`] names the feed of its shares, which is not an option's.
    pub fn option_venue_name(self) -> &'static str {
        match self {
            Self::Alpaca => "Alpaca",
            other => other.display_name(),
        }
    }

    /// The venue's name beside the market `symbol`, wherever one is listed.
    pub fn name_beside(self, symbol: &str) -> &'static str {
        match self.option(symbol) {
            Some(_) => self.option_venue_name(),
            None => self.display_name(),
        }
    }

    /// Whether this source lists option chains and charts their contracts.
    pub fn lists_options(self) -> bool {
        matches!(self, Self::Alpaca | Self::Yahoo | Self::Ibkr)
    }

    /// The option contract `symbol` names on this source: `AAPL261218C00200000`.
    pub fn option(self, symbol: &str) -> Option<OptionContract> {
        self.lists_options()
            .then(|| option::parse(symbol))
            .flatten()
    }

    /// What kind of market `symbol` is on a MetaTrader 5 terminal, whose markets are not all of one
    /// kind; `None` for every other source and while the terminal's symbols are not known.
    pub fn terminal_kind(self, symbol: &str) -> Option<metatrader::Kind> {
        if self != Self::MetaTrader {
            return None;
        }
        metatrader::find(symbol.trim()).map(|market| market.kind)
    }

    /// What kind of market `symbol` is on biquote or Twelve Data, whose markets are not all of one
    /// kind; `None` for every other source.
    pub fn market_class(self, symbol: &str) -> Option<biquote::Class> {
        match self {
            Self::Biquote => Some(biquote::class(symbol.trim())),
            Self::TwelveData => Some(twelvedata::class(symbol.trim())),
            Self::DxFeed => Some(dxfeed::class(symbol.trim())),
            _ => None,
        }
    }

    /// Whether `symbol` is a Twelve Data market that rests at the weekend: a currency pair, a
    /// metal or an energy. Its coins and shares have days of their own.
    pub fn is_shutting_twelvedata_market(self, symbol: &str) -> bool {
        self == Self::TwelveData && self.market_class(symbol) == Some(biquote::Class::Forex)
    }

    /// Whether `symbol` is a biquote market that has hours: its currencies, indices and shares
    /// shut, only its coins never do.
    pub fn is_shutting_biquote_market(self, symbol: &str) -> bool {
        self == Self::Biquote
            && self
                .market_class(symbol)
                .is_some_and(|class| class != biquote::Class::Crypto)
    }

    /// Whether a forex provider's `symbol` prices a currency (`EUR_USD`, `USD_THB`), rather than
    /// the coins, indices and metals it lists beside them.
    pub fn trades_currency(self, symbol: &str) -> bool {
        self.is_forex() && CURRENCIES.contains(&self.base_asset(symbol).as_str())
    }

    /// Whether `symbol` is one currency priced in another, quoted by a provider of currencies or by
    /// the broker of a terminal.
    /// Metals, oil and the CFDs beside them keep shorter hours.
    pub(crate) fn is_currency_pair(self, symbol: &str) -> bool {
        self.quotes_in_currency(symbol, |base| CURRENCIES.contains(&base))
    }

    /// Whether `symbol` is a precious metal priced in a currency, quoted by a provider of currencies.
    /// A terminal's is not: each broker sets the hours of its own.
    pub(crate) fn is_spot_metal(self, symbol: &str) -> bool {
        self != Self::MetaTrader
            && self.quotes_in_currency(symbol, |base| matches!(base, "XAU" | "XAG" | "XPT" | "XPD"))
    }

    /// Whether `symbol` is what `asks` names by its base asset, priced in a currency by a provider
    /// of currencies. A quote of the bazaar's dealers is not: they keep a shop's hours.
    fn quotes_in_currency(self, symbol: &str, asks: impl Fn(&str) -> bool) -> bool {
        let quotes = self.is_forex()
            || self.market_class(symbol) == Some(biquote::Class::Forex)
            || self.terminal_kind(symbol) == Some(metatrader::Kind::Forex);
        quotes
            && !(self == Self::Biquote && biquote::is_bazaar(symbol))
            && asks(&self.base_asset(symbol))
            && self
                .quote_asset(symbol)
                .is_some_and(|quote| CURRENCIES.contains(&quote.as_str()))
    }

    /// Whether `symbol` is a synthetic index that has hours: Deriv's baskets of currencies and
    /// gold shut at weekends, the rest never do.
    pub fn is_shutting_synthetic(self, symbol: &str) -> bool {
        self.synthetic(symbol)
            .is_some_and(|market| market.shuts_weekends)
    }

    /// Whether `symbol` is one of Vietcap's index boards.
    pub fn is_vci_index(self, symbol: &str) -> bool {
        self == Self::Vci && grammar::vci::is_index(symbol)
    }

    /// Whether `symbol` is an index: one of Yahoo's stock indices, a Vietcap index, one biquote
    /// quotes, the CFD Oanda or Tiingo quotes on one, a synthetic index, or a crypto market-cap
    /// index.
    pub fn is_index(self, symbol: &str) -> bool {
        self.index(symbol).is_some()
            || self == Self::Deriv
            || self.is_vci_index(symbol)
            || self.crypto_cap(symbol).is_some()
            || self.market_class(symbol) == Some(biquote::Class::Index)
            || self.is_index_cfd(symbol)
            || (matches!(self, Self::Custom | Self::MetaTrader)
                && self.syminfo_kind(symbol) == "index")
    }

    /// Index CFDs are named for their index and its number (`US500`, `JPN225`), but for the few
    /// of [`LETTERED_INDEX_CFDS`]; OANDA's bonds, named for their years (`USB10Y`, `DE10YB`,
    /// `UK10YB`), are not among them.
    fn is_index_cfd(self, symbol: &str) -> bool {
        if !self.is_forex() || self.quote_asset(symbol).is_none() {
            return false;
        }
        let base = self.base_asset(symbol);
        LETTERED_INDEX_CFDS.contains(&base.as_str())
            || (base.bytes().any(|byte| byte.is_ascii_digit())
                && !base.ends_with('Y')
                && !base.ends_with("YB"))
    }

    /// The perpetual whose open interest `symbol` names (`BTCUSDT.P` of `BTCUSDT.P_OI`), where
    /// this source serves it. Such a series is read like a market's candles, has no volume, and
    /// takes no orders.
    pub fn open_interest_of(self, symbol: &str) -> Option<&str> {
        matches!(self, Self::Binance | Self::Bybit)
            .then(|| perpetual::split_open_interest(symbol.trim()))
            .flatten()
    }

    /// Whether `symbol` has a forming candle or a price a socket can carry. Open interest is
    /// polled: the sockets carry the perpetual's price under its name.
    pub fn streams_symbol(self, symbol: &str) -> bool {
        self.open_interest_of(symbol).is_none()
    }

    /// Whether the volume bars have anything to draw for `symbol` at `timeframe`: its source
    /// reports a volume, and it is not an index with none of its own in bars of that length, nor a
    /// currency pair, nor a grain in bars of days or longer.
    pub fn provides_volume(self, symbol: &str, timeframe: Timeframe) -> bool {
        // A formula's volume is the sum of its legs': there is none to add where no leg has one.
        let legs = self.legs(symbol);
        if !legs.is_empty() {
            return legs
                .iter()
                .any(|leg| leg.source.provides_volume(&leg.symbol, timeframe));
        }
        self.reports_volume()
            && self.open_interest_of(symbol).is_none()
            // Its currency pairs, metals and coins carry no traded amount.
            && !(self == Self::TwelveData
                && self.market_class(symbol) != Some(biquote::Class::Stock))
            && (self != Self::Custom
                || custom::find(symbol).is_some_and(|market| market.has_volume))
            && self
                .index(symbol)
                .is_none_or(|index| index.has_volume(timeframe.is_intraday()))
            && self
                .contract(symbol)
                .is_none_or(|contract| contract.has_volume(timeframe.is_intraday()))
    }

    /// Whether this source reports a volume per candle at all: turnover, or for Oanda and most of
    /// biquote the count of price changes. CoinGecko's OHLC endpoint has no volume column, Tiingo's forex bars are
    /// quotes with no traded amount, Robinhood states none, and the line charts report none at all.
    pub fn reports_volume(self) -> bool {
        matches!(
            self,
            Self::Binance
                | Self::Coinbase
                | Self::Okx
                | Self::Kraken
                | Self::Bybit
                | Self::Bitget
                | Self::KuCoin
                | Self::BingX
                | Self::Gate
                | Self::Mexc
                | Self::Bitvavo
                | Self::Bitstamp
                | Self::Bitpanda
                | Self::Hyperliquid
                | Self::DexScreener
                | Self::Alpaca
                | Self::Yahoo
                | Self::Ibkr
                | Self::Vci
                | Self::Moex
                | Self::Oanda
                | Self::TwelveData
                | Self::DxFeed
                | Self::Biquote
                | Self::MetaTrader
                | Self::Formula
                // Where a series has traded amounts: [`Self::provides_volume`] asks the series.
                | Self::Custom
        )
    }

    /// Whether this source serves US stock listings (Alpaca and Yahoo). A provider may also serve
    /// markets with another schedule, such as Yahoo's European listings.
    pub fn trades_us_session(self) -> bool {
        matches!(self, Self::Alpaca | Self::Yahoo | Self::Ibkr)
    }

    /// Whether this source lists shares (Alpaca, Yahoo, Interactive Brokers, Vietcap and the Moscow Exchange): what has a company behind
    /// it, wherever it trades. Unlike [`Self::trades_us_session`], which also carries the US
    /// session's meaning (options, extended hours, the US listings book), this carries only
    /// the kind of market.
    pub fn lists_stocks(self) -> bool {
        matches!(
            self,
            Self::Alpaca
                | Self::Yahoo
                | Self::Ibkr
                | Self::TwelveData
                | Self::DxFeed
                | Self::Vci
                | Self::Moex
        )
    }

    /// Whether the market `symbol` names is of a kind this source lists stocks for: a market of
    /// [`Self::lists_stocks`] that is no pair or coin of a source that lists those beside its
    /// shares (Twelve Data), which have no company behind them.
    pub fn lists_stock(self, symbol: &str) -> bool {
        self.lists_stocks()
            && self
                .market_class(symbol)
                .is_none_or(|class| class == biquote::Class::Stock)
    }

    /// Whether this source's list of instruments is what names `symbol`: a stock's company, and
    /// dxFeed's indices, which no table of this build names.
    pub fn is_named_by_listing(self, symbol: &str) -> bool {
        self.lists_stock(symbol) || (self == Self::DxFeed && self.is_index(symbol))
    }

    /// Whether `symbol` is a share or fund listing: what has a company behind it, a logo,
    /// corporate events and a pre and post market, and what a portfolio can hold. An index, a
    /// future, a currency pair or an option of the same source is none.
    pub fn is_stock(self, symbol: &str) -> bool {
        self.lists_stock(symbol)
            && !self.is_index(symbol)
            && self.contract(symbol).is_none()
            && self.option(symbol).is_none()
    }

    /// Whether `symbol` is a share or fund listed in the US, on the New York session: what US
    /// company data (fundamentals, corporate events, options) exists for. A Toronto or
    /// European listing Yahoo charts is a [`Self::is_stock`] and none of these.
    pub fn is_us_stock(self, symbol: &str) -> bool {
        self.is_stock(symbol) && self.market_grid(symbol) == Grid::UsEquities
    }

    /// Whether an order for `symbol` is of whole units: the markets of a stock source, and the
    /// shares biquote lists among its other markets.
    pub fn trades_whole_units(self, symbol: &str) -> bool {
        self.contract_kind(symbol) == Some(ContractKind::Future)
            || self
                .market_class(symbol)
                .map_or(self.lists_stocks(), |class| class == biquote::Class::Stock)
    }

    /// What a script's `syminfo.type` reads for `symbol`.
    pub fn syminfo_kind(self, symbol: &str) -> &'static str {
        if self == Self::Custom {
            return custom::find(symbol).map_or("custom", |market| market.syminfo_kind);
        }
        if self == Self::MetaTrader {
            return metatrader::find(symbol).map_or("cfd", |market| market.kind.syminfo());
        }
        if self == Self::DxFeed && dxfeed::is_future(symbol) {
            return "futures";
        }
        let class = self.market_class(symbol);
        if self.index(symbol).is_some()
            || self == Self::Deriv
            || self.is_vci_index(symbol)
            || self.crypto_cap(symbol).is_some()
            || class == Some(biquote::Class::Index)
        {
            "index"
        } else if let Some(contract) = self.contract(symbol) {
            match contract.kind {
                ContractKind::Future => "futures",
                ContractKind::Currency => "forex",
            }
        } else if self.option(symbol).is_some() {
            "option"
        } else if class == Some(biquote::Class::Forex) {
            "forex"
        } else if class == Some(biquote::Class::Crypto) {
            "crypto"
        } else if class == Some(biquote::Class::Stock) || self.lists_stocks() {
            "stock"
        } else if self == Self::Formula {
            "spread"
        } else {
            "crypto"
        }
    }

    /// Whether a strategy may simulate orders on `symbol`. A user's series of figures that are no
    /// price (a sentiment score, a funding rate) can be read by a script and never traded on.
    pub fn simulates_orders(self, symbol: &str) -> bool {
        self.open_interest_of(symbol).is_none()
            && self
                .own_series(symbol)
                .iter()
                .all(|own| custom::find(own).is_some_and(|market| market.simulates_orders))
    }

    /// Whether a value of `symbol` can have been published after the time it describes, so reading
    /// it any earlier than that would be reading the future.
    pub fn is_point_in_time(self, symbol: &str) -> bool {
        self.own_series(symbol)
            .iter()
            .any(|own| custom::find(own).is_some_and(|market| market.point_in_time))
    }

    /// The smallest step between two prices of `symbol`, where it is known: a future's or pair's
    /// tick, the one a series of the user's own declares, or the one an exchange publishes
    /// ([`price_step`]) once its market has been loaded. Scripts otherwise work it out from the
    /// bars.
    pub fn min_tick(self, symbol: &str) -> Option<f64> {
        match self {
            Self::Custom => custom::find(symbol).and_then(|market| market.min_tick),
            Self::MetaTrader => metatrader::find(symbol).and_then(|market| market.tick_size),
            Self::DxFeed => dxfeed_futures::find(symbol).map(|future| future.tick),
            _ => self
                .contract(symbol)
                .map(|contract| contract.tick)
                .or_else(|| price_step::find(self, symbol)),
        }
    }

    /// The step between two prices of `symbol` at `at_ms`, where it is known without reading the
    /// chart: its tick ([`Self::min_tick`]), else the places it is quoted in, else its exchange's
    /// rule ([`price_rules::PriceRules`]), else a share's cent (a hundredth of one below 1).
    ///
    /// For the arrow keys. A script's `syminfo.mintick`, which rounds the fills of a backtest, and
    /// paper orders do not read it.
    pub fn price_step(self, symbol: &str, at_ms: i64) -> Option<PriceStep> {
        self.min_tick(symbol)
            .or_else(|| {
                self.quoted_decimals(symbol)
                    .map(|places| 1.0 / 10f64.powi(i32::from(places)))
            })
            .and_then(PriceStep::even)
            .or_else(|| {
                (self == Self::Yahoo)
                    .then(|| yahoo_listing::price_bands(symbol, at_ms))
                    .flatten()
                    .or_else(|| {
                        (self.contract_kind(symbol).is_none() && self.trades_whole_units(symbol))
                            .then_some(price_rules::SHARES)
                    })
                    .map(PriceStep::Banded)
            })
    }

    /// Whether this source's data is drawn as a line rather than candles.
    pub fn is_line_chart(self) -> bool {
        self.is_prediction_market() || matches!(self, Self::CoinMarketCap)
    }

    /// Whether a chart of this source can carry indicators and scripts. A prediction market or a
    /// CoinMarketCap gauge is a probability or an index line with no price to study.
    pub fn takes_indicators(self) -> bool {
        !self.is_line_chart()
    }

    /// Whether this source's markets have a price an order can be filled at, on paper or at a
    /// broker. Not CoinMarketCap's gauges, not the crypto market caps, which are figures of the
    /// whole market and trade as nothing, and not a formula over other markets.
    ///
    /// Written as a match over every source, so a new one has to answer before anything fills.
    pub fn has_tradable_price(self) -> bool {
        match self {
            Self::Binance
            | Self::Coinbase
            | Self::Okx
            | Self::Kraken
            | Self::Bybit
            | Self::Bitget
            | Self::KuCoin
            | Self::BingX
            | Self::Gate
            | Self::Mexc
            | Self::Bitvavo
            | Self::Bitstamp
            | Self::Bitpanda
            | Self::Robinhood
            | Self::Hyperliquid
            | Self::CoinGecko
            | Self::DexScreener
            | Self::Alpaca
            | Self::Yahoo
            | Self::Ibkr
            | Self::Vci
            | Self::Moex
            | Self::Oanda
            | Self::Tiingo
            | Self::TwelveData
            | Self::DxFeed
            | Self::Biquote
            | Self::MetaTrader
            | Self::Deriv
            | Self::Polymarket
            | Self::Kalshi => true,
            Self::CryptoCap | Self::CoinMarketCap | Self::Formula | Self::Custom => false,
        }
    }

    /// [`Self::has_tradable_price`] for one market: an open interest series is a count of
    /// contracts, not a price.
    pub fn has_tradable_price_of(self, symbol: &str) -> bool {
        self.has_tradable_price() && self.open_interest_of(symbol).is_none()
    }

    /// The market's name as its exchange writes it: `BTCUSDT` on Binance, `BTC-USD` on Coinbase,
    /// `AAPL` on Alpaca. Nothing is reformatted, only upper-cased where the exchange's own ids are
    /// (CoinGecko ids and Alpaca tickers). A chart, a search hit and a watchlist row all use it.
    pub fn display_symbol(self, symbol: &str) -> String {
        grammar::of(self).display(symbol.trim())
    }

    /// The asset a market trades, for artwork and tickers: `BTC` for `BTCUSDT`, `BTC-USD`,
    /// `BTC/USDT` and `BTC — Grayscale Bitcoin Mini Trust`. A symbol that names no pair is returned
    /// as it is. Never shown as a market's name: use [`Self::display_symbol`] for that.
    pub fn base_asset(self, symbol: &str) -> String {
        grammar::of(self).base_asset(symbol.trim())
    }

    /// The quote asset of a pair the exchange itself spells out: `EUR` of Coinbase's `ADA-EUR`, of
    /// Binance's `ADAEUR`. None for anything that does not name one (a stock, a prediction market,
    /// an aggregator's coin id): a pair's parts are never guessed.
    pub fn quote_asset(self, symbol: &str) -> Option<String> {
        grammar::of(self).quote_asset(symbol.trim())
    }

    /// Whether the ids `a` and `b` name one market: in any case, but where the venue tells its
    /// names apart by it.
    pub fn same_id(self, a: &str, b: &str) -> bool {
        self.id_key(a) == self.id_key(b)
    }

    /// `id` written so that the ids of one market are equal: what to file by.
    pub fn id_key(self, id: &str) -> String {
        if grammar::of(self).folds_case() {
            id.to_lowercase()
        } else {
            id.to_owned()
        }
    }

    /// What a person is shown for `symbol` where nothing else names the market: the symbol as the
    /// exchange writes it, or the exchange alone where the id says nothing to a reader.
    pub fn readable_symbol(self, symbol: &str) -> String {
        if self.is_opaque(symbol) {
            self.display_name().to_owned()
        } else {
            self.display_symbol(symbol)
        }
    }

    /// Whether the market's id says nothing to a reader, so its search label is its title.
    pub fn is_opaque(self, symbol: &str) -> bool {
        grammar::of(self).is_opaque(symbol.trim())
    }

    /// The asset whose name and artwork are looked up in place of the market's own: the coin
    /// `symbol` trades in multiples of, the share an option is on, or the ticker the coin lists
    /// know a coin by that the venue lists under another.
    pub fn multiple_of(self, symbol: &str) -> Option<String> {
        grammar::of(self).multiple_of(symbol.trim())
    }

    /// Whether the market is one of a dex a third party deployed on Hyperliquid (HIP-3,
    /// `xyz:SP500`). Its ticker may be a share's or a commodity's, so no coin's name or artwork is
    /// looked up by it.
    pub fn is_builder_market(self, symbol: &str) -> bool {
        self == Self::Hyperliquid && symbol.contains(':')
    }

    /// What a market's prices are in: the quote its pair spells out, else US dollars, which is
    /// what stocks, aggregators' coins, DEX pools and prediction markets are priced in.
    pub fn price_currency(self, symbol: &str) -> String {
        // Open interest is counted in the asset (in dollars for Bybit's inverse contracts, which
        // are each a dollar of it).
        if self.open_interest_of(symbol).is_some() {
            return match self.quote_asset(symbol) {
                Some(quote) if self == Self::Bybit && quote == "USD" => quote,
                _ => self.base_asset(symbol),
            };
        }
        if self == Self::Custom {
            return self.written_currency(symbol).unwrap_or_default();
        }
        if self == Self::MetaTrader
            && let Some(market) = metatrader::find(symbol)
            && !market.currency.is_empty()
        {
            return market.currency.clone();
        }
        if let Some(currency) = self.contract_currency(symbol) {
            return currency.to_owned();
        }
        if let Some(listing) = self.abroad(symbol) {
            return listing.currency.to_owned();
        }
        if self == Self::Vci {
            return "VND".to_owned();
        }
        if self == Self::Moex {
            return "RUB".to_owned();
        }
        self.quote_asset(symbol).unwrap_or_else(|| "USD".to_owned())
    }

    /// What one point of the price is worth on one unit of `symbol`, in
    /// [`Self::price_currency`], as TradingView's `syminfo.pointvalue`: an option's hundred
    /// shares, a future's contract size, else one.
    pub fn point_value(self, symbol: &str) -> f64 {
        if self.option(symbol).is_some() {
            return option::MULTIPLIER;
        }
        let size = match self {
            Self::DxFeed => dxfeed_futures::find(symbol).map(|future| future.multiplier),
            _ => self.contract(symbol).map(|contract| contract.multiplier),
        };
        size.unwrap_or(1.0)
    }

    /// The smallest quantity of `symbol` an order can be for, as TradingView's
    /// `syminfo.mincontract`: one share, contract or unit of a currency, a hundredth of a CFD.
    /// None where quantities are not cut: a coin's lot is its venue's own and not known here.
    pub fn min_contract(self, symbol: &str) -> Option<f64> {
        const WHOLE: f64 = 1.0;
        const CFD: f64 = 0.01;
        if !self.has_tradable_price() {
            return None;
        }
        if self.option(symbol).is_some() || self.contract_kind(symbol).is_some() {
            return Some(WHOLE);
        }
        let currency_pair = || {
            CURRENCIES.contains(&self.base_asset(symbol).as_str())
                && self
                    .quote_asset(symbol)
                    .is_some_and(|quote| CURRENCIES.contains(&quote.as_str()))
        };
        // Oanda and Tiingo quote currency pairs and CFDs on everything else.
        if self.is_forex() {
            return Some(if currency_pair() { WHOLE } else { CFD });
        }
        match self.market_class(symbol) {
            Some(biquote::Class::Forex) => Some(if currency_pair() { WHOLE } else { CFD }),
            Some(biquote::Class::Index) => Some(CFD),
            Some(biquote::Class::Stock) => Some(WHOLE),
            Some(biquote::Class::Crypto) => None,
            None if self == Self::Deriv => Some(CFD),
            None if self.index(symbol).is_some() || self.is_vci_index(symbol) => Some(WHOLE),
            // A stock venue also lists coins, as pairs (`BTC/USD`, and Yahoo's `BTC-USD`, which
            // a class share's one letter, `BRK-B`, is not).
            None if self.lists_stocks() => {
                let coin = self.quote_asset(symbol).is_some()
                    || symbol.rsplit_once(['-', '/']).is_some_and(|(_, quote)| {
                        let quote = quote.to_ascii_uppercase();
                        CURRENCIES.contains(&quote.as_str())
                            || ["USDT", "USDC", "BTC", "ETH"].contains(&quote.as_str())
                    });
                (!coin).then_some(WHOLE)
            }
            None => None,
        }
    }

    /// [`Self::point_value`] in [`Self::money_currency`].
    pub fn money_point_value(self, symbol: &str) -> f64 {
        self.point_value(symbol)
            / self
                .contract_currency(symbol)
                .map_or(1.0, contract::units_per_money)
    }

    /// The money a position in `symbol` is worth, and so what an account needs to hold it:
    /// [`Self::price_currency`], but dollars for a future quoted in US cents.
    pub fn money_currency(self, symbol: &str) -> String {
        self.contract_currency(symbol).map_or_else(
            || self.price_currency(symbol),
            |currency| contract::money_of(currency).to_owned(),
        )
    }

    /// The currency a price of `symbol` is written with, `None` for a formula, whose value is no
    /// sum of money, and for an index or a future on one quoted in its points: its level is
    /// written as a bare number, though `syminfo.currency` still reads dollars (yen for the Nikkei
    /// 225, dong for Vietnam's futures). A crypto market cap is a sum of dollars and says so; a dominance is a percent, a bare number.
    pub fn written_currency(self, symbol: &str) -> Option<String> {
        if self == Self::Custom {
            return custom::find(symbol).and_then(|market| market.currency.clone());
        }
        let percent = self
            .crypto_cap(symbol)
            .is_some_and(|cap| cap.unit == Unit::Percent);
        (self.index(symbol).is_none()
            && self != Self::Deriv
            && !self.is_vci_index(symbol)
            && !self.contract(symbol).is_some_and(|c| c.in_points)
            && self != Self::Formula
            && self.market_class(symbol) != Some(biquote::Class::Index)
            && !(self == Self::MetaTrader && self.is_index(symbol))
            && !percent)
            .then(|| self.price_currency(symbol))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn twelve_data_reads_each_market_by_its_class() {
        use crate::market::timeframe::Timeframe;
        let td = DataSource::TwelveData;
        // A share, a fund, a pair, a metal and a coin: one source, three kinds of market.
        for (symbol, kind, whole_units, volume, counts_down) in [
            ("AAPL", "stock", true, true, true),
            ("EUR/USD", "forex", false, false, true),
            ("XAU/USD", "forex", false, false, true),
            ("BTC/USD", "crypto", false, false, true),
        ] {
            assert_eq!(td.syminfo_kind(symbol), kind, "{symbol}");
            assert_eq!(td.trades_whole_units(symbol), whole_units, "{symbol}");
            assert_eq!(
                td.provides_volume(symbol, Timeframe::HOUR_1),
                volume,
                "{symbol}"
            );
            assert_eq!(td.counts_down_bars_of(symbol), counts_down, "{symbol}");
            assert!(!td.is_index(symbol), "{symbol}");
        }
        // Shares are cut on the New York session; the rest on the UTC clock.
        assert!(td.market_grid("AAPL").is_us_session());
        assert!(!td.market_grid("BTC/USD").is_us_session());
        assert!(td.is_stock("AAPL") && !td.is_stock("EUR/USD") && !td.is_stock("BTC/USD"));
        // Only the forex-class markets shut over the weekend.
        assert!(td.is_shutting_twelvedata_market("EUR/USD"));
        assert!(!td.is_shutting_twelvedata_market("BTC/USD"));
        assert!(!td.counts_down_only_while_said_open());
    }

    #[test]
    fn forex_markets_say_the_places_they_are_quoted_in() {
        use DataSource::{Binance, Oanda, Tiingo};
        for (source, symbol, places) in [
            (Tiingo, "usdcad", Some(5)),
            (Tiingo, "usdjpy", Some(3)),
            (Tiingo, "jpyusd", Some(7)),
            (Tiingo, "mxnusd", Some(6)),
            (Tiingo, "eurhuf", Some(3)),
            (Tiingo, "xauusd", Some(3)),
            (Tiingo, "xagusd", Some(5)),
            (Tiingo, "usoilusd", Some(3)),
            (Tiingo, "jpn225jpy", Some(1)),
            (Oanda, "EUR_USD", Some(5)),
            (Oanda, "GBP_JPY", Some(3)),
            (Oanda, "SPX500_USD", Some(1)),
            (Oanda, "USB10Y_USD", None),
            (Oanda, "DE10YB_EUR", None),
            (Oanda, "UK10YB_GBP", None),
            (Oanda, "NATGAS_USD", None),
            (Binance, "BTCUSDT", None),
        ] {
            assert_eq!(source.quoted_decimals(symbol), places, "{symbol}");
        }
    }

    #[test]
    fn only_the_dollar_market_caps_are_written_in_units() {
        let cap = DataSource::CryptoCap;
        for symbol in ["TOTAL", "total2", "TOTAL3"] {
            assert!(cap.quoted_in_units(symbol), "{symbol}");
            assert_eq!(cap.quoted_decimals(symbol), None, "{symbol}");
        }
        // A dominance is a percent, to two places; nothing else is written in units.
        for symbol in ["BTC.D", "ETH.D", "USDT.D"] {
            assert!(!cap.quoted_in_units(symbol), "{symbol}");
            assert_eq!(cap.quoted_decimals(symbol), Some(2), "{symbol}");
        }
        assert!(!cap.quoted_in_units("NOPE"));
        assert!(!DataSource::Binance.quoted_in_units("TOTAL"));
        assert!(!DataSource::Yahoo.quoted_in_units("^GSPC"));
    }

    #[test]
    fn a_pair_the_exchange_spells_out_has_a_quote_and_nothing_else_does() {
        use super::DataSource::*;
        assert_eq!(Coinbase.quote_asset("ADA-EUR").as_deref(), Some("EUR"));
        assert_eq!(Okx.quote_asset("sol-usdt").as_deref(), Some("USDT"));
        assert_eq!(Kraken.quote_asset("eth/eur").as_deref(), Some("EUR"));
        assert_eq!(Gate.quote_asset("sol_usdt").as_deref(), Some("USDT"));
        assert_eq!(Oanda.quote_asset("eur_usd").as_deref(), Some("USD"));
        assert_eq!(Oanda.quote_asset("xau_usd").as_deref(), Some("USD"));
        assert_eq!(Oanda.quote_asset("EURUSD"), None);
        assert_eq!(Tiingo.quote_asset("eurnzd").as_deref(), Some("NZD"));
        assert_eq!(Tiingo.quote_asset("xauusd").as_deref(), Some("USD"));
        assert_eq!(Tiingo.quote_asset("us30usd").as_deref(), Some("USD"));
        assert_eq!(Gate.quote_asset("SOLUSDT"), None);
        assert_eq!(Kraken.quote_asset("ETHEUR"), None);
        // A perpetual swap's id has three parts: not a spot pair.
        assert_eq!(Okx.quote_asset("BTC-USDT-SWAP"), None);
        assert_eq!(Binance.quote_asset("adaeur").as_deref(), Some("EUR"));
        assert_eq!(Bybit.quote_asset("adaeur").as_deref(), Some("EUR"));
        assert_eq!(Mexc.quote_asset("adausdc").as_deref(), Some("USDC"));
        assert_eq!(Mexc.quote_asset("BTCUSD1").as_deref(), Some("USD1"));
        assert_eq!(Mexc.quote_asset("SUSDT").as_deref(), Some("USDT"));
        assert_eq!(Mexc.quote_asset("WBTC"), None);
        assert_eq!(Bybit.quote_asset("SOL"), None);
        assert_eq!(Binance.quote_asset("SOL"), None);
        assert_eq!(Coinbase.quote_asset("BTC"), None);
        assert_eq!(Alpaca.quote_asset("BRK-B"), None);
        assert_eq!(Kalshi.quote_asset("KXFED-23DEC"), None);
    }

    use super::*;
    use crate::market::session::SessionMode;

    #[test]
    fn prices_are_in_the_pairs_quote_or_dollars() {
        for (source, symbol, currency) in [
            (DataSource::Coinbase, "BTC-EUR", "EUR"),
            (DataSource::Binance, "BTCEUR", "EUR"),
            (DataSource::Bitvavo, "BTC-EUR", "EUR"),
            (DataSource::Oanda, "USD_JPY", "JPY"),
            (DataSource::Binance, "BTCUSDT", "USDT"),
            (DataSource::Alpaca, "AAPL", "USD"),
            (DataSource::CoinGecko, "bitcoin", "USD"),
            (DataSource::DexScreener, "0xAbC", "USD"),
            (DataSource::Polymarket, "123", "USD"),
        ] {
            assert_eq!(source.price_currency(symbol), currency, "{symbol}");
        }
    }

    #[test]
    fn markets_are_named_as_their_exchange_names_them() {
        assert_eq!(DataSource::Binance.display_symbol("btcusdt"), "BTCUSDT");
        assert_eq!(DataSource::Bybit.display_symbol("btcusdt"), "BTCUSDT");
        assert_eq!(DataSource::Binance.display_symbol("BTC"), "BTC");
        assert_eq!(DataSource::Coinbase.display_symbol("btc-usd"), "BTC-USD");
        assert_eq!(DataSource::Okx.display_symbol("btc-usdt"), "BTC-USDT");
        assert_eq!(DataSource::Kraken.display_symbol("btc/usd"), "BTC/USD");
        assert_eq!(DataSource::Gate.display_symbol("btc_usdt"), "BTC_USDT");
        assert_eq!(DataSource::Mexc.display_symbol("btcusdt"), "BTCUSDT");
        assert_eq!(DataSource::Alpaca.display_symbol(" aapl "), "AAPL");
        assert_eq!(DataSource::Oanda.display_symbol(" eur_usd "), "EUR_USD");
        assert_eq!(DataSource::Tiingo.display_symbol(" eurusd "), "EURUSD");
        // A DEX pair address is an id, not a name: it is left alone.
        assert_eq!(DataSource::DexScreener.display_symbol("0xAbC"), "0xAbC");
        // Where nothing else names the market, an id that says nothing is not shown for one.
        assert_eq!(
            DataSource::Polymarket.readable_symbol("5511507842106288"),
            "Polymarket"
        );
        assert_eq!(
            DataSource::Kalshi.readable_symbol("KXFED/KXFED-26-T3.00"),
            "KXFED/KXFED-26-T3.00"
        );
    }

    #[test]
    fn the_base_asset_comes_out_of_any_spelling_of_a_market() {
        let base = |source: DataSource, symbol| source.base_asset(symbol);
        assert_eq!(base(DataSource::Binance, "BTCUSDT"), "BTC");
        assert_eq!(base(DataSource::Binance, "BTCFDUSD"), "BTC");
        assert_eq!(base(DataSource::Bybit, "ethusdc"), "ETH");
        assert_eq!(base(DataSource::Bybit, "WBTC"), "WBTC");
        assert_eq!(base(DataSource::Binance, "ETHBTC"), "ETH");
        assert_eq!(base(DataSource::Binance, "BTC"), "BTC");
        assert_eq!(base(DataSource::Binance, "WBTC"), "WBTC");
        assert_eq!(base(DataSource::Binance, "BTC/USDT"), "BTC");
        assert_eq!(base(DataSource::Coinbase, "btc-usd"), "BTC");
        assert_eq!(base(DataSource::Okx, "eth-usdt"), "ETH");
        assert_eq!(base(DataSource::Kraken, "sol/usd"), "SOL");
        assert_eq!(base(DataSource::Gate, "eth_usdt"), "ETH");
        assert_eq!(base(DataSource::Mexc, "solusdt"), "SOL");
        assert_eq!(base(DataSource::Mexc, "BTCUSD1"), "BTC");
        assert_eq!(base(DataSource::Mexc, "susdt"), "S");
        assert_eq!(base(DataSource::Mexc, "WBTC"), "WBTC");
        assert_eq!(base(DataSource::Gate, "BTC3L_USDT"), "BTC3L");
        assert_eq!(base(DataSource::Alpaca, "AAPL — Apple Inc."), "AAPL");
        // A stock's hyphen is its share class or unit, never a pair's: another company is `AP`.
        assert_eq!(base(DataSource::Alpaca, "brk.b"), "BRK.B");
        assert_eq!(base(DataSource::Yahoo, "BRK-B"), "BRK-B");
        assert_eq!(base(DataSource::Yahoo, "ap-un.to"), "AP-UN.TO");
        assert_eq!(
            base(DataSource::Yahoo, "BBD-B.TO — Bombardier Inc."),
            "BBD-B.TO"
        );
        assert_eq!(base(DataSource::DexScreener, "PEPE/WETH"), "PEPE");
        assert_eq!(base(DataSource::Tiingo, "gbpjpy"), "GBP");
        assert_eq!(base(DataSource::Tiingo, "XAU/USD"), "XAU");
        assert_eq!(base(DataSource::Tiingo, "jpn225jpy"), "JPN225");
    }

    #[test]
    fn only_sources_with_per_candle_turnover_provide_volume() {
        assert!(DataSource::Binance.reports_volume());
        assert!(DataSource::Alpaca.reports_volume());
        assert!(DataSource::Okx.reports_volume());
        assert!(DataSource::Kraken.reports_volume());
        assert!(DataSource::Bybit.reports_volume());
        assert!(DataSource::Gate.reports_volume());
        assert!(DataSource::Mexc.reports_volume());
        assert!(!DataSource::CoinGecko.reports_volume());
        assert!(!DataSource::Tiingo.reports_volume());
        assert!(!DataSource::Polymarket.reports_volume());
        assert!(!DataSource::CoinMarketCap.reports_volume());
    }

    #[test]
    fn an_index_is_no_stock_though_it_keeps_a_stocks_hours() {
        let yahoo = DataSource::Yahoo;
        assert!(yahoo.is_stock("AAPL") && yahoo.has_extended_hours("AAPL"));
        assert_eq!(yahoo.syminfo_kind("AAPL"), "stock");
        assert!(!yahoo.is_stock("^GSPC") && !yahoo.has_extended_hours("^GSPC"));
        assert_eq!(yahoo.syminfo_kind("^gspc"), "index");
        let (minutes, day, week) = (Timeframe::MINUTE_30, Timeframe::DAY_1, Timeframe::WEEK_1);
        for (symbol, intraday, daily) in [
            ("^GSPC", true, true),
            ("^NDX", true, false),
            ("^SP600", true, false),
            ("^RUT", false, false),
            ("AAPL", true, true),
        ] {
            assert_eq!(yahoo.provides_volume(symbol, minutes), intraday, "{symbol}");
            assert_eq!(yahoo.provides_volume(symbol, day), daily, "{symbol}");
            // Weeks are folded from days.
            assert_eq!(yahoo.provides_volume(symbol, week), daily, "{symbol}");
        }
        // Points, not dollars, where a price is written; dollars to a script and a conversion.
        assert_eq!(yahoo.written_currency("^GSPC"), None);
        assert_eq!(yahoo.quoted_decimals("^GSPC"), Some(2));
        assert_eq!(yahoo.quoted_decimals("AAPL"), None);
        assert_eq!(yahoo.price_currency("^GSPC"), "USD");
        assert_eq!(yahoo.written_currency("AAPL").as_deref(), Some("USD"));
        // The list is Yahoo's: another source's market of that name is not one.
        assert!(DataSource::Alpaca.index("^GSPC").is_none());
        assert_eq!(DataSource::Binance.syminfo_kind("BTCUSDT"), "crypto");
        // A currency pair an exchange trades is its market, not a forex one: TradingView's
        // `BITSTAMP:EURUSD` reads `crypto` and is listed under Crypto (checked 2026-12-07).
        assert_eq!(DataSource::Bitstamp.syminfo_kind("EURUSD"), "crypto");
    }

    #[test]
    fn a_future_or_a_currency_pair_of_yahoo_is_no_stock_and_keeps_the_forex_day() {
        let yahoo = DataSource::Yahoo;
        for (symbol, kind, currency, volume, places) in [
            ("GC=F", "futures", "USD", true, 2),
            ("cl=f", "futures", "USD", true, 2),
            ("EURUSD=X", "forex", "USD", false, 5),
            ("USDJPY=X", "forex", "JPY", false, 3),
        ] {
            assert!(!yahoo.is_stock(symbol), "{symbol}");
            assert!(!yahoo.has_extended_hours(symbol), "{symbol}");
            assert!(!yahoo.is_index(symbol), "{symbol}");
            assert!(yahoo.market_grid(symbol).is_forex_day(), "{symbol}");
            assert_eq!(yahoo.syminfo_kind(symbol), kind, "{symbol}");
            assert_eq!(yahoo.price_currency(symbol), currency, "{symbol}");
            assert_eq!(yahoo.written_currency(symbol).as_deref(), Some(currency));
            assert_eq!(yahoo.quoted_decimals(symbol), Some(places), "{symbol}");
            for timeframe in [Timeframe::MINUTE_30, Timeframe::DAY_1, Timeframe::WEEK_1] {
                assert_eq!(yahoo.provides_volume(symbol, timeframe), volume, "{symbol}");
            }
            let late = (kind == "futures").then(|| std::time::Duration::from_secs(600));
            assert_eq!(yahoo.data_delay(symbol), late, "{symbol}");
        }
        // Stocks keep theirs, and the list is Yahoo's.
        assert_eq!(yahoo.market_grid("AAPL"), Grid::UsEquities);
        assert_eq!(yahoo.market_grid("DCAM.PA"), Grid::WeekdayUtc);
        // A share or fund on a European exchange is a stock, but not a US one: no fundamentals or
        // options.
        for symbol in ["DCAM.PA", "ASML.AS", "NESN.SW"] {
            assert!(
                yahoo.is_stock(symbol) && !yahoo.is_us_stock(symbol),
                "{symbol}"
            );
        }
        assert!(yahoo.is_us_stock("AAPL") && DataSource::Alpaca.is_us_stock("AAPL"));
        assert!(!yahoo.is_us_stock("^GSPC"));
        // A Toronto share is a stock in Canadian dollars on its own session, with no US company
        // data and no pre or post market.
        assert!(yahoo.is_stock("RY.TO") && !yahoo.is_us_stock("RY.TO"));
        assert_eq!(yahoo.market_grid("RY.TO"), Grid::Toronto);
        assert_eq!(yahoo.price_currency("RY.TO"), "CAD");
        assert!(yahoo.sessions("RY.TO").is_empty());
        // An Indian share and index are in rupees, cut from the 09:15 open, with the hour native.
        for symbol in ["RELIANCE.NS", "M&M.NS", "^NSEI", "^NSEBANK"] {
            assert_eq!(yahoo.price_currency(symbol), "INR", "{symbol}");
            assert_eq!(
                yahoo.market_grid(symbol),
                Grid::Zoned(&crate::market::bucket::KOLKATA_ZONE),
                "{symbol}"
            );
            assert_eq!(yahoo.schedule(symbol), Some(&schedule::NSE), "{symbol}");
            assert!(!yahoo.has_extended_hours(symbol), "{symbol}");
        }
        // The hour is Yahoo's own for an Indian index, and made of half hours for a share, whose
        // own carries no volume at the open.
        let native_hour = |symbol: &str| {
            let grid = yahoo.market_grid(symbol);
            yahoo
                .own_natives(symbol, grid)
                .is_some_and(|natives| natives.contains(&Timeframe::HOUR_1))
        };
        assert!(native_hour("^NSEI") && !native_hour("RELIANCE.NS"));
        // A Saudi share is a stock in riyals on the Riyadh clock, with no US company data and no
        // pre or post market.
        assert!(yahoo.is_stock("2222.SR") && !yahoo.is_us_stock("2222.SR"));
        assert_eq!(
            yahoo.market_grid("2222.SR"),
            Grid::Zoned(&crate::market::bucket::RIYADH_ZONE)
        );
        assert_eq!(yahoo.price_currency("2222.SR"), "SAR");
        assert!(!yahoo.has_extended_hours("2222.SR") && yahoo.sessions("2222.SR").is_empty());
        // A Colombian share is a stock in pesos on the Bogotá clock, with no US company data and
        // no pre or post market.
        assert!(yahoo.is_stock("ECOPETROL.CL") && !yahoo.is_us_stock("ECOPETROL.CL"));
        assert_eq!(
            yahoo.market_grid("ECOPETROL.CL"),
            Grid::Zoned(&crate::market::bucket::BOGOTA_ZONE)
        );
        assert_eq!(yahoo.price_currency("ECOPETROL.CL"), "COP");
        assert_eq!(
            yahoo.written_currency("ECOPETROL.CL").as_deref(),
            Some("COP")
        );
        assert!(
            !yahoo.has_extended_hours("ECOPETROL.CL") && yahoo.sessions("ECOPETROL.CL").is_empty()
        );
        // A Taiwanese share is a stock in Taiwan dollars on the Taipei clock, likewise.
        for symbol in ["2330.TW", "6488.TWO"] {
            assert!(
                yahoo.is_stock(symbol) && !yahoo.is_us_stock(symbol),
                "{symbol}"
            );
            assert_eq!(
                yahoo.market_grid(symbol),
                Grid::Zoned(&crate::market::bucket::TAIPEI_ZONE)
            );
            assert_eq!(yahoo.price_currency(symbol), "TWD");
            assert_eq!(yahoo.written_currency(symbol).as_deref(), Some("TWD"));
            assert!(yahoo.sessions(symbol).is_empty(), "{symbol}");
        }
        // Which exchange's hours a market keeps: its own where no session grid says them.
        use crate::market::schedule;
        for (source, symbol, hours) in [
            (
                DataSource::Yahoo,
                "DCAM.PA",
                Some(&schedule::CENTRAL_EUROPE),
            ),
            (DataSource::Yahoo, "2222.SR", Some(&schedule::TADAWUL)),
            (DataSource::Yahoo, "2330.TW", Some(&schedule::TAIWAN)),
            (DataSource::Yahoo, "^TWII", Some(&schedule::TAIWAN)),
            (DataSource::Yahoo, "^n225", Some(&schedule::TOKYO)),
            (DataSource::Yahoo, "^HSI", Some(&schedule::HONG_KONG)),
            (DataSource::Yahoo, "^GSPC", None),
            (DataSource::Yahoo, "RY.TO", None),
            (DataSource::Yahoo, "AAPL", None),
            (DataSource::Alpaca, "2222.SR", None),
            (DataSource::Vci, "FPT", Some(&schedule::VIETNAM)),
            (DataSource::Moex, "SBER", Some(&schedule::MOEX)),
            (DataSource::Binance, "BTCUSDT", None),
        ] {
            assert_eq!(source.schedule(symbol), hours, "{symbol}");
        }
        // Its open week is its own exchange's, else its grid's; a currency market quoted on the
        // UTC grid rests at the weekend all the same.
        for (source, symbol, grid, hours, days) in [
            (DataSource::Yahoo, "AAPL", Grid::UsEquities, 5.0 * 6.5, 5),
            (DataSource::Alpaca, "AAPL", Grid::UsExtended, 5.0 * 16.0, 5),
            (DataSource::Alpaca, "AAPL", Grid::Us24h, 5.0 * 24.0, 5),
            (DataSource::Alpaca, "AAPL", Grid::Us23h, 5.0 * 23.0, 5),
            (DataSource::Yahoo, "^VIX", Grid::CboeFull, 5.0 * 13.0, 5),
            (DataSource::Yahoo, "RY.TO", Grid::Toronto, 5.0 * 6.5, 5),
            (
                DataSource::Yahoo,
                "2222.SR",
                DataSource::Yahoo.market_grid("2222.SR"),
                25.0,
                5,
            ),
            (DataSource::Oanda, "EUR_USD", Grid::Utc, 120.0, 5),
            (DataSource::Binance, "BTCUSDT", Grid::Utc, 168.0, 7),
        ] {
            let week = source.open_week(symbol, grid);
            assert_eq!(
                (week.ms, week.days),
                ((hours * 3_600_000.0) as i64, days),
                "{symbol} {grid:?}"
            );
        }
        // The suffix is Yahoo's way of writing it, nothing to another provider.
        assert_eq!(DataSource::Alpaca.market_grid("RY.TO"), Grid::UsEquities);
        assert!(!yahoo.has_extended_hours("DCAM.PA"));
        assert_eq!(yahoo.price_currency("DCAM.PA"), "EUR");
        assert_eq!(yahoo.written_currency("DCAM.PA").as_deref(), Some("EUR"));
        assert_eq!(DataSource::Alpaca.market_grid("GC=F"), Grid::UsEquities);
        assert!(DataSource::Alpaca.contract("GC=F").is_none());
        assert!(DataSource::Oanda.contract("EURUSD=X").is_none());
    }

    #[test]
    fn an_index_is_yahoos_or_the_cfd_a_forex_source_quotes_on_one() {
        use DataSource::{Alpaca, Binance, Oanda, Tiingo, Yahoo};
        for (source, symbol, index) in [
            (Yahoo, "^GSPC", true),
            (Yahoo, "AAPL", false),
            (Oanda, "SPX500_USD", true),
            (Oanda, "DE30_EUR", true),
            (Tiingo, "jpn225jpy", true),
            (Oanda, "ESPIX_EUR", true),
            (Oanda, "CHINAH_HKD", true),
            (Oanda, "USB10Y_USD", false),
            (Oanda, "DE10YB_EUR", false),
            (Tiingo, "xauusd", false),
            (Tiingo, "eurusd", false),
            (Binance, "1000SATSUSDT", false),
            (Alpaca, "SPY", false),
        ] {
            assert_eq!(source.is_index(symbol), index, "{source:?} {symbol}");
        }
    }

    /// An index abroad is on its exchange's clock and in its currency, where a US one is on New
    /// York's and in dollars, and is a bare number on both.
    #[test]
    fn an_index_abroad_keeps_the_clock_and_the_currency_of_its_exchange() {
        use crate::market::bucket::{HONG_KONG_ZONE, TAIPEI_ZONE, TOKYO_ZONE};
        let yahoo = DataSource::Yahoo;
        for (symbol, zone, currency) in [
            ("^N225", &TOKYO_ZONE, "JPY"),
            ("^HSI", &HONG_KONG_ZONE, "HKD"),
            ("^TWII", &TAIPEI_ZONE, "TWD"),
        ] {
            assert_eq!(yahoo.market_grid(symbol), Grid::Zoned(zone), "{symbol}");
            assert_eq!(yahoo.price_currency(symbol), currency, "{symbol}");
            assert_eq!(yahoo.written_currency(symbol), None, "{symbol}");
            assert_eq!(yahoo.quoted_decimals(symbol), Some(2), "{symbol}");
            assert_eq!(yahoo.syminfo_kind(symbol), "index", "{symbol}");
            assert!(yahoo.is_index(symbol) && !yahoo.is_stock(symbol));
            assert!(!yahoo.has_extended_hours(symbol), "{symbol}");
            for length in [Timeframe::MINUTE_5, Timeframe::DAY_1] {
                assert!(!yahoo.provides_volume(symbol, length), "{symbol}");
            }
            // The entry is Yahoo's.
            assert_eq!(DataSource::Alpaca.abroad(symbol), None, "{symbol}");
        }
        assert_eq!(yahoo.abroad("^GSPC"), None);
    }

    #[test]
    fn a_delay_belongs_to_a_market_not_to_its_provider() {
        let quarter = Some(std::time::Duration::from_secs(900));
        assert_eq!(DataSource::Yahoo.data_delay("^vix"), quarter);
        assert_eq!(DataSource::Yahoo.data_delay("^RUT"), quarter);
        for symbol in ["^GSPC", "AAPL", "^TNX"] {
            assert_eq!(DataSource::Yahoo.data_delay(symbol), None, "{symbol}");
        }
        // The list is Yahoo's: another source's market of that name is not late.
        assert_eq!(DataSource::Binance.data_delay("^VIX"), None);
    }

    /// The longer of what Yahoo's quotes and its list of exchanges state, for a share and an ETF
    /// (Vienna's two are shares).
    #[test]
    fn a_market_abroad_is_as_late_as_yahoo_says_its_exchange_is() {
        const MINUTE: i64 = 60_000;
        for (symbols, minutes) in [
            (["ASML.AS", "IWDA.AS"], 15),
            (["MC.PA", "WLD.PA"], 15),
            (["ABI.BR", "BEL.BR"], 15),
            (["SAP.DE", "SXR8.DE"], 15),
            (["SAN.MC", "LYXIB.MC"], 15),
            (["VOE.VI", "EBS.VI"], 15),
            (["ENI.MI", "SWDA.MI"], 20),
            (["NESN.SW", "CHDVD.SW"], 30),
        ] {
            for symbol in symbols {
                let delay = DataSource::Yahoo.data_delay(symbol);
                assert_eq!(
                    delay.map(|delay| delay.as_secs()),
                    Some(minutes as u64 * 60),
                    "{symbol}"
                );
                // A bar has not closed before what traded in it has arrived.
                let closes = 100 * MINUTE;
                let reached =
                    |now| DataSource::Yahoo.market_time_ms(symbol, SessionMode::Regular, now);
                assert!(reached(closes + minutes * MINUTE - 1) < closes, "{symbol}");
                assert_eq!(reached(closes + minutes * MINUTE), closes, "{symbol}");
            }
        }
        for (symbol, minutes) in [
            ("2330.TW", 20),
            ("0050.TW", 20),
            ("6488.TWO", 20),
            ("^TWII", 20),
            ("^N225", 30),
            ("^HSI", 15),
        ] {
            let delay = DataSource::Yahoo.data_delay(symbol);
            assert_eq!(
                delay.map(|delay| delay.as_secs()),
                Some(minutes * 60),
                "{symbol}"
            );
        }
        // The other listings abroad declare none, and the suffix says nothing to another provider.
        for symbol in ["RY.TO", "DEF.V", "2222.SR", "ECOPETROL.CL"] {
            assert_eq!(DataSource::Yahoo.data_delay(symbol), None, "{symbol}");
        }
        assert_eq!(DataSource::Alpaca.data_delay("SAP.DE"), None);
    }

    #[test]
    fn a_late_markets_time_runs_behind_the_clock() {
        assert_eq!(
            DataSource::Yahoo.market_time_ms("^VIX", SessionMode::Regular, 1_000_000),
            100_000
        );
        assert_eq!(
            DataSource::Yahoo.market_time_ms("^GSPC", SessionMode::Regular, 1_000_000),
            1_000_000
        );
    }

    #[test]
    fn only_market_wide_figures_formulas_and_the_users_own_series_cannot_be_traded() {
        let untradable: Vec<_> = DataSource::ALL
            .into_iter()
            .filter(|source| !source.has_tradable_price())
            .collect();
        assert_eq!(
            untradable,
            [
                DataSource::CryptoCap,
                DataSource::CoinMarketCap,
                DataSource::Formula,
                DataSource::Custom
            ]
        );
    }

    #[test]
    fn alpacas_candles_beyond_the_regular_session_are_a_quarter_hour_late() {
        let now = 1_000_000;
        for session in [
            SessionMode::Extended,
            SessionMode::Hours24,
            SessionMode::Hours23,
        ] {
            assert_eq!(
                DataSource::Alpaca.market_time_ms("AAPL", session, now),
                now - 15 * 60 * 1_000,
                "{session:?}"
            );
        }
        for source in [DataSource::Alpaca, DataSource::Yahoo] {
            let regular = source.market_time_ms("AAPL", SessionMode::Regular, now);
            assert_eq!(regular, now, "{source:?}");
        }
    }

    #[test]
    fn an_order_is_cut_to_the_markets_smallest_quantity() {
        use DataSource as S;
        for (source, symbol, step) in [
            (S::Yahoo, "AAPL", Some(1.0)),
            (S::Yahoo, "BRK-B", Some(1.0)),
            (S::Yahoo, "ES=F", Some(1.0)),
            (S::Yahoo, "^GSPC", Some(1.0)),
            (S::Yahoo, "EURUSD=X", Some(1.0)),
            (S::Alpaca, "AAPL", Some(1.0)),
            (S::Oanda, "EUR_USD", Some(1.0)),
            (S::Oanda, "XAU_USD", Some(0.01)),
            (S::Oanda, "US500_USD", Some(0.01)),
            // A coin's lot is its venue's own.
            (S::Yahoo, "BTC-USD", None),
            (S::Alpaca, "BTC/USD", None),
            (S::Binance, "BTCUSDT", None),
        ] {
            assert_eq!(source.min_contract(symbol), step, "{symbol}");
        }
    }

    #[test]
    fn a_vietcap_index_future_is_a_future_counted_in_points() {
        let vci = DataSource::Vci;
        for future in ["VN30F1M", "vn30f2q", "VN100F1Q"] {
            assert!(!vci.is_stock(future), "{future}");
            assert!(!vci.is_index(future), "{future}");
            assert_eq!(vci.syminfo_kind(future), "futures", "{future}");
            assert_eq!(vci.written_currency(future), None, "{future}");
            assert_eq!(vci.price_currency(future), "VND", "{future}");
            assert_eq!(vci.quoted_decimals(future), Some(1), "{future}");
            // Its hours are Vietcap's, not the forex trading day's.
            assert!(vci.contract(future).is_some(), "{future}");
            assert!(vci.trading_day_contract(future).is_none(), "{future}");
            assert_eq!(
                vci.schedule(future),
                Some(&crate::market::schedule::VIETNAM),
                "{future}"
            );
            assert_eq!(vci.market_grid(future), vci.market_grid("FPT"), "{future}");
            assert!(!vci.counts_down_bars_of(future), "{future}");
        }
        assert!(DataSource::Yahoo.trading_day_contract("GC=F").is_some());
        assert!(DataSource::Yahoo.contract("VN30F1M").is_none());
        assert!(vci.contract("GC=F").is_none());
    }

    #[test]
    fn a_vietcap_index_is_points_not_dong_and_no_stock() {
        let vci = DataSource::Vci;
        assert_eq!(vci.written_currency("VNINDEX"), None);
        assert_eq!(vci.written_currency("FPT").as_deref(), Some("VND"));
        assert_eq!(vci.quoted_decimals("HNXIndex"), Some(2));
        assert_eq!(vci.syminfo_kind("vnindex"), "index");
        assert_eq!(vci.syminfo_kind("FPT"), "stock");
        assert!(vci.is_index("VN30"));
        assert!(!vci.is_index("FPT"));
        assert!(vci.is_stock("FPT"));
        assert!(!vci.is_stock("VNINDEX"));
        assert!(vci.lists_stocks());
        assert!(!vci.trades_us_session());
    }

    #[test]
    fn interactive_brokers_lists_us_shares_in_dollars_on_the_new_york_session() {
        let ibkr = DataSource::Ibkr;
        assert_eq!(ibkr.price_currency("AAPL"), "USD");
        assert_eq!(ibkr.written_currency("AAPL").as_deref(), Some("USD"));
        assert_eq!(ibkr.syminfo_kind("AAPL"), "stock");
        assert!(ibkr.is_stock("AAPL") && ibkr.is_us_stock("AAPL"));
        assert_eq!(ibkr.market_grid("AAPL"), Grid::UsEquities);
        assert!(ibkr.reports_volume() && ibkr.has_tradable_price());
        assert_eq!(ibkr.watchlist_slug(), "IBKR");
        assert_eq!(DataSource::from_watchlist_slug("ibkr"), Some(ibkr));
        // TWS writes a share class with a space; an id has a dot, as TradingView writes it.
        assert_eq!(ibkr.display_symbol("brk b"), "BRK.B");
        assert_eq!(ibkr.display_symbol(" BRK.B "), "BRK.B");
        assert_eq!(ibkr.base_asset("BRK.B"), "BRK.B");
        // Minutes to the half hour and days are its own; the rest fold on the session's grid.
        for timeframe in [
            Timeframe::MINUTE_1,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
            Timeframe::DAY_1,
            Timeframe::WEEK_1,
            Timeframe::MONTH_1,
        ] {
            assert!(ibkr.serves(timeframe), "{timeframe:?}");
        }
        // Its options are as late as its shares, unlike the other sources'.
        assert_eq!(ibkr.data_delay("AAPL261218C00200000"), None);
    }

    #[test]
    fn the_moscow_exchange_lists_shares_in_roubles() {
        let moex = DataSource::Moex;
        assert_eq!(moex.price_currency("SBER"), "RUB");
        assert_eq!(moex.written_currency("SBER").as_deref(), Some("RUB"));
        assert_eq!(moex.syminfo_kind("sber"), "stock");
        assert!(moex.is_stock("SBER"));
        assert!(moex.lists_stocks());
        assert!(!moex.trades_us_session());
    }

    #[test]
    fn the_us_session_sources_are_alpaca_yahoo_and_interactive_brokers() {
        let stocks: Vec<_> = DataSource::ALL
            .into_iter()
            .filter(|source| source.trades_us_session())
            .collect();
        assert_eq!(
            stocks,
            [DataSource::Alpaca, DataSource::Yahoo, DataSource::Ibkr]
        );
        // Vietcap lists shares on its own session, which is not the US one.
        let listed: Vec<_> = DataSource::ALL
            .into_iter()
            .filter(|source| source.lists_stocks())
            .collect();
        assert_eq!(
            listed,
            [
                DataSource::Alpaca,
                DataSource::Yahoo,
                DataSource::Ibkr,
                DataSource::TwelveData,
                DataSource::DxFeed,
                DataSource::Vci,
                DataSource::Moex
            ]
        );
        // Their markets share the US session, which is what makes a source a stock's. Interactive
        // Brokers' bars are the regular session's alone, so it has no pre or post market; nor has
        // Twelve Data, which is no US-session source.
        assert!(
            stocks
                .iter()
                .filter(|source| !matches!(source, DataSource::Ibkr | DataSource::DxFeed))
                .all(|source| source.has_extended_hours("AAPL"))
        );
        assert!(!DataSource::Ibkr.has_extended_hours("AAPL"));
        // Its bars close on the New York session's clock, which a countdown follows.
        assert!(DataSource::Ibkr.counts_down_bars_of("AAPL"));
        assert!(DataSource::Ibkr.trades_at(
            "AAPL",
            SessionMode::Regular,
            1_797_953_400_000 // Tuesday 2026-12-22 15:30 UTC, 10:30 in New York
        ));
        assert!(!DataSource::Ibkr.trades_at(
            "AAPL",
            SessionMode::Regular,
            1_797_940_800_000 // 12:00 UTC the same day: 07:00 in New York
        ));
        assert!(!DataSource::TwelveData.has_extended_hours("AAPL"));
        assert_eq!(DataSource::TwelveData.market_grid("AAPL"), Grid::UsEquities);
    }

    #[test]
    fn a_future_has_its_exchanges_tick_not_the_last_place_it_is_quoted_in() {
        for (symbol, tick) in [("ES=F", 0.25), ("GC=F", 0.1), ("ZN=F", 1.0 / 64.0)] {
            assert_eq!(
                DataSource::Yahoo.price_step(symbol, 0),
                Some(PriceStep::Even(tick)),
                "{symbol}"
            );
            assert_eq!(DataSource::Yahoo.min_tick(symbol), Some(tick), "{symbol}");
        }
        assert_eq!(DataSource::Yahoo.min_tick("USDJPY=X"), Some(0.001));
        assert_eq!(DataSource::Yahoo.min_tick("AAPL"), None);
    }

    #[test]
    fn a_dxfeed_future_says_its_tick_and_an_index_its_places() {
        let feed = DataSource::DxFeed;
        assert_eq!(feed.min_tick("/MNQH27:XCME"), Some(0.25));
        assert_eq!(feed.quoted_decimals("/MNQH27:XCME"), Some(2));
        assert_eq!(
            feed.price_step("/MGCG27:XCEC", 0),
            Some(PriceStep::Even(0.1))
        );
        assert_eq!(feed.quoted_decimals("SPX"), Some(2));
        assert_eq!(feed.quoted_decimals("$TICK"), None);
        assert_eq!(feed.quoted_decimals("AAPL"), None);
    }

    #[test]
    fn a_dxfeed_future_is_whole_contracts_of_its_size() {
        let feed = DataSource::DxFeed;
        assert_eq!(feed.money_point_value("/MNQH27:XCME"), 2.0);
        assert_eq!(feed.money_point_value("/ZCH27:XCBT"), 50.0);
        assert_eq!(feed.price_currency("/ZCH27:XCBT"), "USX");
        assert_eq!(feed.money_currency("/ZCH27:XCBT"), "USD");
        // A product not listed is still a future: whole contracts, no share's cent.
        assert_eq!(feed.min_contract("/ABCH27:XCME"), Some(1.0));
        assert!(feed.trades_whole_units("/ABCH27:XCME"));
        assert_eq!(feed.price_step("/ABCH27:XCME", 0), None);
    }

    #[test]
    fn a_step_is_the_places_of_a_quote_where_no_tick_is_known() {
        let step = |source: DataSource, symbol| source.price_step(symbol, 0);
        let even = |step| Some(PriceStep::Even(step));
        assert_eq!(step(DataSource::Oanda, "EUR_USD"), even(0.00001));
        for index in ["^GSPC", "^TWII", "^N225"] {
            assert_eq!(step(DataSource::Yahoo, index), even(0.01), "{index}");
        }
        assert_eq!(step(DataSource::Binance, "BTCUSDT"), None);
    }
}
