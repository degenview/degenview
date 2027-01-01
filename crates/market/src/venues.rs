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
            DataSource::TwelveData => &self.twelvedata,
            DataSource::Vci => &self.vci,
            DataSource::Okx => &self.okx,
            DataSource::Polymarket => &self.polymarket,
            DataSource::Yahoo => &self.yahoo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::CandleRequest;
    use crate::venue::quotes::QuoteRequest;
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
    use degenview_market_core::{InstrumentId, Timeframe, VenueSymbol};

    /// A formula's quotes and a script take any text for a symbol, so it may hold what an address
    /// is built with.
    #[test]
    fn a_symbol_is_no_more_than_a_name_in_any_venues_address() {
        let mut asked = Vec::new();
        for source in DataSource::ALL {
            if source.is_line_chart() || source == DataSource::Formula {
                continue;
            }
            let rig = Rig::new();
            rig.credentials.save_alpaca("id", "secret");
            rig.credentials.save_bitpanda("key");
            rig.credentials.save_twelvedata("key");
            rig.credentials.save_oanda(OandaCredentials {
                account_id: "101-001".into(),
                access_token: "tok".into(),
                environment: OandaEnvironment::Practice,
            });
            let venues = Venues::new(&rig.context());
            let venue = venues.venue(source);
            let typed = "BTC-USD?zz=1&yy=2#xx";
            let symbol =
                VenueSymbol::new(source, &InstrumentId::new(source, typed).canonical_symbol());
            let daily = Timeframe::DAY_1;
            let _ = venue
                .candles()
                .fetch(&CandleRequest::latest(&symbol, daily, 10));
            let _ = venue.candles().fetch(&CandleRequest::between(
                &symbol,
                daily,
                Rig::NOON - 20 * 86_400_000,
                Rig::NOON - 10 * 86_400_000,
                10,
            ));
            if let Some(quotes) = venue.quotes() {
                let chain = (source == DataSource::DexScreener).then(|| "solana".to_owned());
                let _ = quotes.fetch_quotes(Market::Spot, &[QuoteRequest { symbol, chain }]);
            }
            for url in rig.http.urls() {
                let lower = url.to_lowercase();
                for part in ["?zz", "&yy", "#xx"] {
                    assert!(!lower.contains(part), "{source:?} {url}");
                }
                if lower.contains("%3fzz") {
                    asked.push(source);
                }
            }
        }
        asked.dedup();
        for source in [
            DataSource::Alpaca,
            DataSource::Bitvavo,
            DataSource::CoinGecko,
            DataSource::Coinbase,
            DataSource::DexScreener,
            DataSource::Gate,
            DataSource::Kraken,
            DataSource::KuCoin,
            DataSource::Mexc,
            DataSource::Moex,
            DataSource::Oanda,
            DataSource::Okx,
        ] {
            assert!(
                asked.contains(&source),
                "{source:?} was not asked: {asked:?}"
            );
        }
    }
}
