//! Finding a market by what the picker calls it. A source that files its markets by ticker alone
//! cannot answer to `bitcoin` or `euro`: the names are the app's (`names::Directory`), so the app
//! asks for the tickers they stand for and keeps the markets whose description the query finds.

use super::names::{Directory, Filed};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::search_text::{finds_entry, normalize};

/// A shorter query is a ticker being typed: it would name half the directory.
const SHORTEST_NAME: usize = 3;
/// How many tickers one name is looked up as, which bounds what `dollar` or `coin` brings in.
const TICKERS: usize = 5;

/// Adds to `hits`, which `source` found for `query` by itself, the markets whose description the
/// query finds. `ask` searches `source` for a ticker.
pub fn add_named(
    hits: &mut Vec<SearchResult>,
    source: DataSource,
    query: &str,
    directory: &Directory,
    ask: impl Fn(&str) -> Vec<SearchResult>,
) {
    let needle = normalize(query);
    let Some(filed) = Filed::of(source).filter(|_| needle.chars().count() >= SHORTEST_NAME) else {
        return;
    };
    let found = |name: Option<&str>| name.is_some_and(|name| finds_entry([], name, &needle));
    for ticker in directory
        .tickers_named(filed, &needle)
        .into_iter()
        .take(TICKERS)
    {
        for mut hit in ask(&ticker) {
            let names = directory.names(&hit);
            let is = |side: &str| side.eq_ignore_ascii_case(&ticker);
            let by_base = is(&hit.base_asset()) && found(names.base.as_deref());
            // A currency pair is as much one side as the other; a coin's quote is only its price.
            let by_quote = filed == Filed::Currencies
                && hit.quote_asset().is_some_and(|quote| is(&quote))
                && found(names.quote.as_deref());
            let held = hits
                .iter()
                .any(|other| other.full_symbol == hit.full_symbol);
            if (by_base || by_quote) && !held {
                *hit.names = names;
                hits.push(hit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::discovery::coin_index::CoinIndex;
    use std::sync::Arc;

    fn directory() -> Directory {
        Directory {
            coins: Arc::new(CoinIndex::of(&[
                ("bitcoin", "btc", "Bitcoin"),
                ("bitcoin-cash", "bch", "Bitcoin Cash"),
                ("ethereum", "eth", "Ethereum"),
            ])),
            ..Directory::default()
        }
    }

    fn pair(source: DataSource, base: &str, quote: &str) -> SearchResult {
        let symbol = format!("{base}{quote}");
        SearchResult::new(source, symbol.clone(), symbol).pair(base, quote)
    }

    fn named(source: DataSource, query: &str, listed: &[(&str, &str)]) -> Vec<String> {
        let mut hits = Vec::new();
        add_named(&mut hits, source, query, &directory(), |ticker| {
            listed
                .iter()
                .filter(|(base, quote)| *base == ticker || *quote == ticker)
                .map(|(base, quote)| pair(source, base, quote))
                .collect()
        });
        hits.into_iter().map(|hit| hit.symbol).collect()
    }

    #[test]
    fn an_exchange_pair_is_found_by_the_name_of_its_coin() {
        let listed = [
            ("BTC", "USDT"),
            ("BCH", "USDT"),
            ("ETH", "BTC"),
            ("ETH", "USDT"),
        ];
        assert_eq!(
            named(DataSource::Binance, "bitcoin", &listed),
            ["BTCUSDT", "BCHUSDT"]
        );
        assert_eq!(
            named(DataSource::Binance, "ether", &listed),
            ["ETHBTC", "ETHUSDT"]
        );
        // Every pair is priced in something: a coin's quote does not find it.
        assert!(named(DataSource::Binance, "tether", &listed).is_empty());
        // A currency traded on an exchange is described by name too.
        assert_eq!(
            named(DataSource::Binance, "euro", &[("EUR", "USDT")]),
            ["EURUSDT"]
        );
    }

    #[test]
    fn a_venue_that_names_a_coin_by_its_ticker_does_not_hide_the_name() {
        let mut hits = Vec::new();
        add_named(&mut hits, DataSource::Mexc, "bitcoin", &directory(), |_| {
            let mut hit = pair(DataSource::Mexc, "BTC", "USDT");
            hit.names.base = Some("BTC".into());
            vec![hit]
        });
        assert_eq!(hits[0].names.base.as_deref(), Some("Bitcoin"));
    }

    #[test]
    fn a_currency_pair_is_found_by_either_currency() {
        let listed = [("EUR", "USD"), ("USD", "JPY"), ("GBP", "CHF")];
        assert_eq!(named(DataSource::Oanda, "euro", &listed), ["EURUSD"]);
        assert_eq!(named(DataSource::Oanda, "yen", &listed), ["USDJPY"]);
        assert_eq!(named(DataSource::Oanda, "swiss", &listed), ["GBPCHF"]);
    }

    #[test]
    fn a_short_query_and_a_source_that_searches_names_itself_ask_for_nothing() {
        let listed = [("BTC", "USDT")];
        assert!(named(DataSource::Binance, "bi", &listed).is_empty());
        assert!(named(DataSource::CoinGecko, "bitcoin", &listed).is_empty());
    }
}
