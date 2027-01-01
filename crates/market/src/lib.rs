//! The venues behind DegenView's markets: what each one lists, how it cuts candles, quotes, depth,
//! liquidations and live sockets, and the ports through which it reaches the world.
//!
//! A venue is built with the ports it uses (`ports`: the network, the clock, the credentials, the
//! lookup cache and the archive) and calls nothing global, so it runs offline on recorded answers; the app supplies
//! the real ports and runs the sockets a venue describes (`venue::socket`). The pure types a venue is
//! built from, with no I/O, are in `degenview-market-core`. Neither crate draws or writes words for a
//! person. docs/agent-guides/market-data.md.

pub mod alpaca;
mod binance;
mod bingx;
mod biquote;
mod bitget;
mod bitpanda;
mod bitstamp;
mod bitvavo;
mod bybit;
pub mod candles;
pub mod catalog;
pub mod cmc;
mod coinbase;
mod coingecko;
mod crypto_cap;
mod custom;
mod deriv;
mod dexscreener;
mod dxfeed;
pub mod error;
mod formula;
mod gateio;
mod geckoterminal;
mod hyperliquid;
mod ibkr;
mod kalshi;
mod kline_endpoint;
mod kraken;
mod kucoin;
mod metatrader;
mod mexc;
mod moex;
mod oanda;
mod okx;
mod open_interest;
mod paging;
mod polymarket;
pub mod ports;
pub mod retry;
mod robinhood;
pub mod tiingo;
mod tonghuashun;
mod twelvedata;
pub mod url;
mod vci;
pub mod venue;
pub mod venues;
mod yahoo;
