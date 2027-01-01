//! Every venue, built with the ports it is given: the one place that names them all.

use super::alpaca::Alpaca;
use super::binance::Binance;
use super::bingx::BingX;
use super::biquote::Biquote;
use super::bitget::Bitget;
use super::bitpanda::Bitpanda;
use super::bitstamp::Bitstamp;
use super::bitvavo::Bitvavo;
use super::bybit::Bybit;
use super::cmc::CoinMarketCap;
use super::coinbase::Coinbase;
use super::coingecko::CoinGecko;
use super::crypto_cap::CryptoCap;
use super::custom::Custom;
use super::deriv::Deriv;
use super::dexscreener::DexScreener;
use super::dxfeed::DxFeed;
use super::formula::Formula;
use super::gateio::Gate;
use super::hyperliquid::Hyperliquid;
use super::ibkr::Ibkr;
use super::kalshi::Kalshi;
use super::kraken::Kraken;
use super::kucoin::KuCoin;
use super::metatrader::MetaTrader;
use super::mexc::Mexc;
use super::moex::Moex;
use super::oanda::Oanda;
use super::okx::Okx;
use super::polymarket::Polymarket;
use super::ports::context::MarketContext;
use super::robinhood::Robinhood;
use super::tiingo::Tiingo;
use super::tonghuashun::Tonghuashun;
use super::twelvedata::TwelveData;
use super::vci::Vci;
use super::venue::Venue;
use super::venue::exchange::ExchangeVenue;
use super::yahoo::Yahoo;
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Exchange;

pub struct Venues {
    pub alpaca: Alpaca,
    pub binance: Binance,
    pub bingx: BingX,
    pub biquote: Biquote,
    pub bitget: Bitget,
    pub bitstamp: Bitstamp,
    pub bitpanda: Bitpanda,
    pub robinhood: Robinhood,
    pub bitvavo: Bitvavo,
    pub bybit: Bybit,
    pub cmc: CoinMarketCap,
    pub coinbase: Coinbase,
    pub coingecko: CoinGecko,
    pub crypto_cap: CryptoCap,
    pub custom: Custom,
    pub deriv: Deriv,
    pub dexscreener: DexScreener,
    pub dxfeed: DxFeed,
    pub formula: Formula,
    pub gate: Gate,
    pub hyperliquid: Hyperliquid,
    pub ibkr: Ibkr,
    pub kalshi: Kalshi,
    pub kraken: Kraken,
    pub kucoin: KuCoin,
    pub mexc: Mexc,
    pub metatrader: MetaTrader,
    pub moex: Moex,
    pub oanda: Oanda,
    pub tiingo: Tiingo,
    pub tonghuashun: Tonghuashun,
    pub twelvedata: TwelveData,
    pub vci: Vci,
    pub okx: Okx,
    pub polymarket: Polymarket,
    pub yahoo: Yahoo,
}

impl Venues {
    /// Every venue, built with `context`. The app has one set (`service::wiring::venues`), which
    /// is what the cache clears, so only the wiring and tests build one.
    pub fn new(context: &MarketContext) -> Self {
        Self {
            alpaca: Alpaca::new(context),
            binance: Binance::new(context),
            bingx: BingX::new(context),
            biquote: Biquote::new(context),
            bitget: Bitget::new(context),
            bitstamp: Bitstamp::new(context),
            bitpanda: Bitpanda::new(context),
            robinhood: Robinhood::new(context),
            bitvavo: Bitvavo::new(context),
            bybit: Bybit::new(context),
            cmc: CoinMarketCap::new(context),
            coinbase: Coinbase::new(context),
            coingecko: CoinGecko::new(context),
            crypto_cap: CryptoCap::new(context),
            custom: Custom::new(context),
            deriv: Deriv::new(context),
            dexscreener: DexScreener::new(context),
            dxfeed: DxFeed::new(context),
            formula: Formula::new(context),
            gate: Gate::new(context),
            hyperliquid: Hyperliquid::new(context),
            ibkr: Ibkr::new(context),
            kalshi: Kalshi::new(context),
            kraken: Kraken::new(context),
            kucoin: KuCoin::new(context),
            mexc: Mexc::new(context),
            metatrader: MetaTrader::new(context),
            moex: Moex::new(context),
            oanda: Oanda::new(context),
            tiingo: Tiingo::new(context),
            tonghuashun: Tonghuashun::new(context),
            twelvedata: TwelveData::new(context),
            vci: Vci::new(context),
            okx: Okx::new(context),
            polymarket: Polymarket::new(context),
            yahoo: Yahoo::new(context),
        }
    }

    /// Every venue, in the order the pickers list them.
    pub fn all(&self) -> impl Iterator<Item = &dyn Venue> {
        DataSource::ALL.into_iter().map(|id| self.venue(id))
    }

    /// The venue of an exchange the app follows, which has what that takes.
    pub fn exchange(&self, exchange: Exchange) -> &dyn ExchangeVenue {
        match exchange {
            Exchange::Binance => &self.binance,
            Exchange::Bybit => &self.bybit,
            Exchange::Bitvavo => &self.bitvavo,
        }
    }

    /// The venue behind `id`: the one place that maps an id to its venue.
    pub fn venue(&self, id: DataSource) -> &dyn Venue {
        match id {
            DataSource::Alpaca => &self.alpaca,
            DataSource::Binance => &self.binance,
            DataSource::BingX => &self.bingx,
            DataSource::Biquote => &self.biquote,
            DataSource::MetaTrader => &self.metatrader,
            DataSource::Bitget => &self.bitget,
            DataSource::Bitstamp => &self.bitstamp,
            DataSource::Bitpanda => &self.bitpanda,
            DataSource::Robinhood => &self.robinhood,
            DataSource::Bitvavo => &self.bitvavo,
            DataSource::Bybit => &self.bybit,
            DataSource::CoinGecko => &self.coingecko,
            DataSource::CoinMarketCap => &self.cmc,
            DataSource::CryptoCap => &self.crypto_cap,
            DataSource::Coinbase => &self.coinbase,
            DataSource::Custom => &self.custom,
            DataSource::Deriv => &self.deriv,
            DataSource::DexScreener => &self.dexscreener,
            DataSource::DxFeed => &self.dxfeed,
            DataSource::Formula => &self.formula,
            DataSource::Gate => &self.gate,
            DataSource::Hyperliquid => &self.hyperliquid,
            DataSource::Ibkr => &self.ibkr,
            DataSource::Kalshi => &self.kalshi,
            DataSource::Kraken => &self.kraken,
            DataSource::KuCoin => &self.kucoin,
            DataSource::Mexc => &self.mexc,
            DataSource::Moex => &self.moex,
            DataSource::Oanda => &self.oanda,
            DataSource::Tiingo => &self.tiingo,
            DataSource::Tonghuashun => &self.tonghuashun,
            DataSource::TwelveData => &self.twelvedata,
            DataSource::Vci => &self.vci,
            DataSource::Okx => &self.okx,
            DataSource::Polymarket => &self.polymarket,
            DataSource::Yahoo => &self.yahoo,
        }
    }
}
