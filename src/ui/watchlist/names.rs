//! What a market is called in a watchlist: the name its row leads with, the line under it, how a
//! screen reader says it, and the asset whose artwork and short name stand for it.

use crate::model::watchlist::{WatchlistInstrument, WatchlistSymbolDisplay};
use degenview_market_core::DataSource;
use degenview_market_core::market::option::OptionContract;
use std::borrow::Cow;
use std::time::Duration;

/// The asset whose artwork to look up, matching what a chart card uses.
pub fn icon_base_symbol(item: &WatchlistInstrument) -> String {
    let symbol = &item.instrument.symbol;
    match item.instrument.source {
        source @ (DataSource::Binance
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::Mexc
        | DataSource::Bitstamp) => source.base_asset(symbol),
        DataSource::Coinbase
        | DataSource::Okx
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Bitvavo
        | DataSource::Bitpanda
        | DataSource::Robinhood => symbol.split('-').next().unwrap_or(symbol).to_uppercase(),
        DataSource::Kraken => symbol.split('/').next().unwrap_or(symbol).to_uppercase(),
        DataSource::Gate | DataSource::Oanda => {
            symbol.split('_').next().unwrap_or(symbol).to_uppercase()
        }
        source @ (DataSource::Tiingo
        | DataSource::TwelveData
        | DataSource::DxFeed
        | DataSource::Biquote
        | DataSource::MetaTrader
        | DataSource::Deriv) => source.base_asset(symbol),
        source @ DataSource::Hyperliquid if !source.is_opaque(symbol) => source.base_asset(symbol),
        DataSource::CoinGecko | DataSource::DexScreener | DataSource::Hyperliquid => item
            .label
            .split('/')
            .next()
            .unwrap_or(&item.label)
            .to_uppercase(),
        DataSource::Polymarket | DataSource::Kalshi => item
            .display_name
            .clone()
            .unwrap_or_else(|| item.name.clone()),
        DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::CryptoCap
        | DataSource::Custom => symbol.to_uppercase(),
        source @ (DataSource::Vci | DataSource::Moex) => source.display_symbol(symbol),
        DataSource::CoinMarketCap => "CMC".to_owned(),
        source @ DataSource::Formula => source.display_symbol(symbol),
    }
}

/// The contract an option's row is of.
pub(super) fn contract(item: &WatchlistInstrument) -> Option<OptionContract> {
    item.card
        .is_none()
        .then(|| item.instrument.source.option(&item.instrument.symbol))
        .flatten()
}

/// The ticker symbol for a row in `WatchlistSymbolDisplay::Ticker` mode, resolved from provider
/// metadata rather than trusting `item.label` blindly (which may hold a `"ticker — name"` search
/// label or a CoinGecko coin id from text import or the chart star).
fn ticker_title_with<'a>(
    item: &'a WatchlistInstrument,
    coin_symbol: impl FnOnce(&str) -> Option<String>,
) -> Cow<'a, str> {
    let source = item.instrument.source;
    let symbol = &item.instrument.symbol;
    match source {
        DataSource::CoinGecko => {
            if !item.label.is_empty() && !item.label.eq_ignore_ascii_case(symbol) {
                Cow::Borrowed(&item.label)
            } else if let Some(ticker) = coin_symbol(symbol) {
                Cow::Owned(ticker)
            } else if !item.label.is_empty() {
                Cow::Borrowed(&item.label)
            } else {
                Cow::Owned(source.display_symbol(symbol))
            }
        }
        DataSource::DexScreener => opaque_label(item),
        DataSource::Hyperliquid if source.is_opaque(symbol) => opaque_label(item),
        _ => Cow::Owned(source.display_symbol(symbol)),
    }
}

fn opaque_label(item: &WatchlistInstrument) -> Cow<'_, str> {
    let label = item
        .label
        .split_once(" — ")
        .map_or(item.label.as_str(), |(ticker, _)| ticker)
        .trim();
    if !label.is_empty() {
        Cow::Borrowed(label)
    } else {
        Cow::Owned(
            item.instrument
                .source
                .display_symbol(&item.instrument.symbol),
        )
    }
}

/// The name a row leads with. A narrow row cuts a contract's full name before its strike, so an
/// option's row leads with strike and right, and its stock and date open the line below. When the
/// list is set to show ticker symbols only, markets with a ticker lead with it instead of the
/// company or asset name.
fn title_with<'a>(
    item: &'a WatchlistInstrument,
    display: WatchlistSymbolDisplay,
    coin_symbol: impl FnOnce(&str) -> Option<String>,
) -> Cow<'a, str> {
    if let Some(contract) = contract(item) {
        return Cow::Owned(contract.strike_name());
    }
    if display == WatchlistSymbolDisplay::Ticker
        && item.card.is_none()
        && !item.instrument.source.is_prediction_market()
        && item.instrument.source != DataSource::CoinMarketCap
    {
        return ticker_title_with(item, coin_symbol);
    }
    Cow::Borrowed(item.shown_name())
}

/// The shortest name a market goes by here: its ticker where it has one.
pub(super) fn ticker_name(item: &WatchlistInstrument) -> Cow<'_, str> {
    title(item, WatchlistSymbolDisplay::Ticker)
}

pub(super) fn title(item: &WatchlistInstrument, display: WatchlistSymbolDisplay) -> Cow<'_, str> {
    title_with(
        item,
        display,
        crate::service::discovery::coin_index::cached_symbol_for_id,
    )
}

/// The line under the name: the provider ("Binance"). Where the short label says
/// something the name does not (a stock's ticker beside its company name) it
/// comes first: "AAPL · Alpaca (IEX)". When the row already leads with the ticker,
/// only the provider is shown.
pub fn subtitle(item: &WatchlistInstrument, display: WatchlistSymbolDisplay) -> String {
    // A portfolio card's label is the portfolio it covers; there is no provider to name.
    if item.card.is_some() {
        return item.label.clone();
    }
    let source = item.instrument.source.name_beside(&item.instrument.symbol);
    if let Some(contract) = contract(item) {
        let expiry = contract.expiry_text();
        return format!("{} {expiry} · {source}", contract.root);
    }
    // A prediction market's label is the provider's opaque token (rows saved before it was
    // dropped still carry it), so only the provider names the row.
    if display == WatchlistSymbolDisplay::Ticker
        || item.instrument.source.is_prediction_market()
        || item.label.is_empty()
        || item.label.eq_ignore_ascii_case(item.shown_name())
    {
        source.to_owned()
    } else {
        format!("{} · {source}", item.label)
    }
}

/// How late the market's prices are, where they are. A portfolio card has none.
pub(super) fn data_delay(item: &WatchlistInstrument) -> Option<Duration> {
    let instrument = &item.instrument;
    instrument
        .source
        .data_delay(&instrument.symbol)
        .filter(|_| item.card.is_none())
}

/// What a screen reader calls a market.
pub(super) fn spoken_name(item: &WatchlistInstrument) -> String {
    if item.card.is_some() {
        format!("{} {}", item.shown_name(), item.label)
    } else {
        format!("{} {}", item.shown_name(), written_id(item))
    }
}

/// Which market a row is, as it is said to a person: `KRAKEN:BTC/USD`, or the venue alone where
/// the id is a token or an address that says nothing.
pub(super) fn written_id(item: &WatchlistInstrument) -> String {
    let source = item.instrument.source;
    let symbol = &item.instrument.symbol;
    if source.is_opaque(symbol) {
        source.display_name().to_owned()
    } else {
        format!("{}:{symbol}", source.watchlist_slug())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::watchlist::rows::hover_text;
    use degenview_market_core::InstrumentId;

    fn item(source: DataSource, symbol: &str, name: &str, label: &str) -> WatchlistInstrument {
        WatchlistInstrument::new(InstrumentId::new(source, symbol), name, label)
    }

    #[test]
    fn icon_base_per_source() {
        let cases = [
            (
                item(DataSource::Binance, "BTCUSDT", "BTCUSDT", "BTC"),
                "BTC",
            ),
            (item(DataSource::Binance, "ethusdc", "ETH", "ETH"), "ETH"),
            (item(DataSource::Binance, "BTCUSDT.P", "BTC", "BTC"), "BTC"),
            (item(DataSource::Binance, "ETHBTC", "ETH", "ETH"), "ETH"),
            (item(DataSource::Binance, "USDT", "USDT", "USDT"), "USDT"),
            (
                item(DataSource::Coinbase, "eth-usd", "ETH/USD", "ETH-USD"),
                "ETH",
            ),
            (
                item(DataSource::CoinGecko, "bitcoin", "Bitcoin", "btc/usd"),
                "BTC",
            ),
            (item(DataSource::Alpaca, "aapl", "Apple", "AAPL"), "AAPL"),
        ];
        for (item, expected) in cases {
            assert_eq!(icon_base_symbol(&item), expected, "{:?}", item.instrument);
        }
        let mut market = item(DataSource::Polymarket, "123", "Q", "123");
        market.display_name = Some("Will it rain?".to_owned());
        assert_eq!(icon_base_symbol(&market), "Will it rain?");
    }

    #[test]
    fn a_market_is_said_with_its_id_only_where_the_id_names_it() {
        let token = "55115078421062885512";
        let polymarket = item(DataSource::Polymarket, token, "Will it rain?", "");
        assert_eq!(hover_text(&polymarket, None), "Will it rain?\nPolymarket");
        assert_eq!(spoken_name(&polymarket), "Will it rain? Polymarket");
        let kalshi = item(DataSource::Kalshi, "KXFED/KXFED-26-T3.00", "Above 3%?", "");
        assert_eq!(
            hover_text(&kalshi, None),
            "Above 3%?\nKALSHI:KXFED/KXFED-26-T3.00"
        );
    }

    #[test]
    fn subtitle_leads_with_the_label_only_when_it_adds_something() {
        let company = WatchlistSymbolDisplay::CompanyName;
        let same = item(DataSource::Binance, "BTCUSDT", "BTCUSDT", "btcusdt");
        assert_eq!(subtitle(&same, company), "Binance");
        let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
        assert_eq!(
            subtitle(&stock, company),
            format!("AAPL · {}", DataSource::Alpaca.display_name())
        );
        let blank = item(DataSource::Binance, "X", "X coin", "");
        assert_eq!(subtitle(&blank, company), "Binance");
        let prediction = item(DataSource::Polymarket, "opaque-token", "Will it rain?", "");
        assert_eq!(subtitle(&prediction, company), "Polymarket");
        let saved = item(
            DataSource::Polymarket,
            "opaque-token",
            "Will it rain?",
            "0xdeadbeef",
        );
        assert_eq!(subtitle(&saved, company), "Polymarket");
    }

    #[test]
    fn ticker_display_shows_only_the_ticker_and_omits_company_name() {
        let ticker = WatchlistSymbolDisplay::Ticker;
        let coin_symbol = |id: &str| match id {
            "bitcoin-cash" => Some("BCH".to_owned()),
            _ => None,
        };
        let title_of =
            |row: &WatchlistInstrument| title_with(row, ticker, coin_symbol).into_owned();

        // Stock from search, text import, and chart star (with resolved company name).
        let stock =
            WatchlistInstrument::from_market(DataSource::Alpaca, "AAPL — Apple Inc.", "aapl");
        assert_eq!(title_of(&stock), "AAPL");
        assert_eq!(subtitle(&stock, ticker), DataSource::Alpaca.display_name());

        let mut starred = WatchlistInstrument::from_market(DataSource::Alpaca, "AAPL", "AAPL");
        starred.resolved_name = Some("Apple Inc.".to_owned());
        assert_eq!(title_of(&starred), "AAPL");
        assert_eq!(
            subtitle(&starred, ticker),
            DataSource::Alpaca.display_name()
        );

        // Hyperliquid xyz:SP500 from search (both split and legacy unsplit saved labels),
        // case-sensitive kPEPE, and opaque numbered spot pair @107.
        let hl_search = WatchlistInstrument::from_market(
            DataSource::Hyperliquid,
            "xyz:SP500 — S&P 500 (SPX)",
            "xyz:SP500",
        );
        assert_eq!(title_of(&hl_search), "xyz:SP500");
        let hl_legacy = item(
            DataSource::Hyperliquid,
            "xyz:SP500",
            "xyz:SP500 — S&P 500 (SPX)",
            "XYZ:SP500 — S&P 500 (SPX)",
        );
        assert_eq!(title_of(&hl_legacy), "xyz:SP500");
        let hl_pepe = WatchlistInstrument::from_market(DataSource::Hyperliquid, "kPEPE", "kPEPE");
        assert_eq!(title_of(&hl_pepe), "kPEPE");
        let hl_spot =
            WatchlistInstrument::from_market(DataSource::Hyperliquid, "HYPE/USDC", "@107");
        assert_eq!(title_of(&hl_spot), "HYPE/USDC");

        // CoinGecko from search carries the ticker; from text import or chart star carries the
        // coin id and resolves the ticker from the cached directory.
        let coin_search =
            WatchlistInstrument::from_market(DataSource::CoinGecko, "bch", "bitcoin-cash");
        assert_eq!(title_of(&coin_search), "BCH");
        assert_eq!(
            subtitle(&coin_search, ticker),
            DataSource::CoinGecko.display_name()
        );
        let imported =
            crate::model::watchlist::text::parse("COINGECKO:bitcoin-cash", DataSource::Alpaca);
        let coin_imported = match &imported.rows[0] {
            crate::model::watchlist::text::Row::Instrument(item) => item.clone(),
            _ => panic!("expected instrument"),
        };
        assert_eq!(title_of(&coin_imported), "BCH");
        let coin_starred =
            WatchlistInstrument::from_market(DataSource::CoinGecko, "BITCOIN-CASH", "bitcoin-cash");
        assert_eq!(title_of(&coin_starred), "BCH");

        // Fallback when label is empty: use the market's display symbol.
        let unlabeled = item(DataSource::Yahoo, "nvda", "NVIDIA Corporation", "");
        assert_eq!(title_of(&unlabeled), "NVDA");
        assert_eq!(
            subtitle(&unlabeled, ticker),
            DataSource::Yahoo.display_name()
        );

        // Prediction markets and portfolio cards keep their names.
        let prediction = item(
            DataSource::Polymarket,
            "opaque-token",
            "Will it rain?",
            "0xdeadbeef",
        );
        assert_eq!(title_of(&prediction), "Will it rain?");
        assert_eq!(subtitle(&prediction, ticker), "Polymarket");

        let card = WatchlistInstrument::for_card(
            crate::model::portfolio::card::PortfolioCard::new(
                crate::model::portfolio::card::CardKind::TopPerformers,
                None,
            ),
            "All",
        );
        assert_eq!(title_of(&card), card.shown_name());
        assert_eq!(subtitle(&card, ticker), "All");
    }

    #[test]
    fn an_options_row_leads_with_what_tells_its_contracts_apart() {
        let company = WatchlistSymbolDisplay::CompanyName;
        let put = item(
            DataSource::Yahoo,
            "AAPL270115P00350000",
            "AAPL Jan 15 2027 350 Put",
            "AAPL270115P00350000",
        );
        assert_eq!(title(&put, company), "350 Put");
        assert_eq!(
            subtitle(&put, company),
            format!("AAPL Jan 15 2027 · {}", DataSource::Yahoo.display_name())
        );
        assert_eq!(title(&put, WatchlistSymbolDisplay::Ticker), "350 Put");
        let share = item(DataSource::Yahoo, "AAPL", "Apple Inc.", "AAPL");
        assert_eq!(title(&share, company), "Apple Inc.");
    }
}
