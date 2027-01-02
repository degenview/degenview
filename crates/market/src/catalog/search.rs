//! A venue's search over its [`Catalog`](super::Catalog): the one way a list of markets is turned
//! into hits. A venue says what a listed market is ([`ListedMarket`]: its source, how many hits it
//! keeps, its id, sides and names) and where its list comes from; the query and the matching are
//! written once here. Which hits are best is the app's to say (`service::discovery::rank`).

use crate::catalog::Catalog;
use crate::error::ProviderError;
use crate::venue::search::{Cut, Found, SearchResult};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::search_text::normalize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;

/// How many hits one venue keeps once they are ranked, so the dollar markets are never cut off by
/// the odd quotes.
pub(crate) const HITS: usize = 20;

/// How many hits Alpaca and Oanda keep. Kept from before the venues shared a search; no reason for
/// the difference from `HITS` was recorded.
pub(crate) const WIDE_HITS: usize = 30;

/// A market in a venue's list, as far as search needs it.
pub(crate) trait ListedMarket {
    /// The venue the list is of, which every hit names.
    const SOURCE: DataSource;

    /// How many hits a search keeps once they are ranked.
    const HITS: usize = HITS;

    /// The market as the venue names it (`BTC-USDT`, `BTCUSDT`, `EUR_USD`): what a hit carries and
    /// what a query is matched against, whatever it separates its parts with.
    fn id(&self) -> &str;

    /// The asset it trades and what it is priced in, as the venue lists them; `None` when the
    /// list does not say.
    fn sides(&self) -> Option<(&str, &str)>;

    /// How the id or one of its sides is written for a person, where that is not how it is filed.
    fn written(&self, text: &str) -> String {
        text.to_owned()
    }

    /// The smallest step between two of its prices, as the list writes it, when it says.
    fn price_step(&self) -> Option<&str> {
        None
    }

    /// What the venue calls the two sides, when it says.
    fn names(&self) -> (Option<&str>, Option<&str>) {
        (None, None)
    }
}

/// The step of the market `symbol` names in the list `catalog` holds, which `download` brings.
/// A list without a step for it is looked at anew, as for a market listed since.
pub(crate) fn price_step<M>(
    catalog: &Catalog<M>,
    symbol: &str,
    download: impl Fn() -> Result<Vec<M>, ProviderError>,
) -> Result<Option<f64>, ProviderError>
where
    M: ListedMarket + Serialize + DeserializeOwned + Send + Sync + 'static,
{
    let named = |market: &M| M::SOURCE.same_id(market.id(), symbol);
    let markets = catalog.get_listing_paced(
        |market| named(market) && market.price_step().is_some(),
        download,
    )?;
    Ok(markets
        .iter()
        .find(|market| named(market))
        .and_then(|market| parse_step(market.price_step()?)))
}

/// A written step, where it is one: a number above zero.
pub(crate) fn parse_step(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|step| step.is_finite() && *step > 0.0)
}

/// A list's field holding a step, which venues write as text or as a number.
pub(crate) fn step_field(row: &Value, key: &str) -> Option<String> {
    match row.get(key)? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The step of prices a list counts in decimal places: `1e-4` for four.
pub(crate) fn step_of_places(row: &Value, key: &str) -> Option<String> {
    let places: u32 = step_field(row, key)?.parse().ok()?;
    Some(format!("1e-{places}"))
}

/// The hits for `query`, from the list `list` brings, of which the best `M::HITS` are kept.
/// `BTC-USDT`, `btc/usdt` and `BTCUSDT` are one query, and an empty one finds nothing without
/// asking for the list. What the hits are ranked by is the query as the venue's list spells it
/// (Kraken's `XBTUSD` is looked for as `BTCUSD`). A query that begins a listed name means what it
/// says: only otherwise are the venue's legacy names read into it, as the same letters run across
/// asset and quote (`SNXBTC`) or sit inside an asset's name (`AIXBT`).
pub(crate) fn find<M: ListedMarket>(
    query: &str,
    list: impl FnOnce() -> Result<Arc<Vec<M>>, ProviderError>,
) -> Result<Found, ProviderError> {
    let needle = normalize(query);
    if needle.is_empty() {
        return Ok(Found::none());
    }
    let markets = list()?;
    let listed = markets
        .iter()
        .any(|market| normalize(market.id()).starts_with(&needle));
    let needle = if listed {
        needle
    } else {
        grammar::of(M::SOURCE).listed_as(&needle)
    };
    let hits = markets
        .iter()
        .filter(|market| normalize(market.id()).contains(&needle))
        .map(hit)
        .collect();
    Ok(Found::ranked(hits, needle, Cut::First(M::HITS)))
}

/// The hits of a venue with a list per market, of which `hits` brings one market's. The spot list
/// is what a pair's name means, so a search without it has failed whatever the perpetuals' list
/// says; without the perpetuals' list the spot hits stand. A query that ends in the perpetual's
/// suffix (`BTCUSDT.P`) names a perpetual and nothing else, so only that list is asked. Each market
/// keeps its best `HITS`.
pub(crate) fn both_markets(
    query: &str,
    hits: impl Fn(Market) -> Result<Vec<SearchResult>, ProviderError>,
) -> Result<Found, ProviderError> {
    let needle = normalize(query);
    if needle.is_empty() {
        return Ok(Found::none());
    }
    let found = if split_market(query.trim()).1 == Market::Perpetual {
        hits(Market::Perpetual)?
    } else {
        let mut found = hits(Market::Spot)?;
        match hits(Market::Perpetual) {
            Ok(perpetuals) => found.extend(perpetuals),
            Err(error) if found.is_empty() => return Err(error),
            Err(_) => {}
        }
        found
    };
    Ok(Found::ranked(found, needle, Cut::OfEachMarket(HITS)))
}

/// The names the venue gives the assets it lists, as `(upper-case ticker, name)`, from the list
/// `list` brings: none when it cannot be had.
pub(crate) fn asset_names<M: ListedMarket>(
    list: impl FnOnce() -> Result<Arc<Vec<M>>, ProviderError>,
) -> Vec<(String, String)> {
    let Ok(markets) = list() else {
        return Vec::new();
    };
    markets
        .iter()
        .filter_map(|market| {
            let (base, _) = market.sides()?;
            Some((base.to_uppercase(), market.names().0?.to_owned()))
        })
        .collect()
}

fn hit<M: ListedMarket>(market: &M) -> SearchResult {
    let result = SearchResult::new(M::SOURCE, market.written(market.id()), market.id());
    let result = match market.sides() {
        Some((base, quote)) => result.pair(market.written(base), market.written(quote)),
        None => result,
    };
    let (base_name, quote_name) = market.names();
    result.named(base_name, quote_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::venue::search::Order;
    use std::cell::Cell;

    /// A market of `Okx` that keeps `CAP` hits.
    struct Listed<const CAP: usize = HITS> {
        id: &'static str,
        base: &'static str,
        quote: &'static str,
        base_name: Option<&'static str>,
    }

    impl<const CAP: usize> ListedMarket for Listed<CAP> {
        const SOURCE: DataSource = DataSource::Okx;
        const HITS: usize = CAP;

        fn id(&self) -> &str {
            self.id
        }

        fn sides(&self) -> Option<(&str, &str)> {
            Some((self.base, self.quote))
        }

        fn names(&self) -> (Option<&str>, Option<&str>) {
            (self.base_name, None)
        }
    }

    fn listed<const CAP: usize>(
        id: &'static str,
        base: &'static str,
        quote: &'static str,
    ) -> Listed<CAP> {
        Listed {
            id,
            base,
            quote,
            base_name: None,
        }
    }

    fn market(id: &'static str, base: &'static str, quote: &'static str) -> Listed {
        listed(id, base, quote)
    }

    fn list<M>(markets: Vec<M>) -> impl FnOnce() -> Result<Arc<Vec<M>>, ProviderError> {
        move || Ok(Arc::new(markets))
    }

    fn symbols(hits: &[SearchResult]) -> Vec<&str> {
        hits.iter().map(|hit| hit.symbol.as_str()).collect()
    }

    #[test]
    fn a_market_is_found_however_the_query_separates_it() {
        let markets = || {
            vec![
                market("BTC-USDT", "BTC", "USDT"),
                market("ETH-BTC", "ETH", "BTC"),
            ]
        };
        for query in ["btcusdt", "BTC-USDT", "btc/usdt", "BTC USDT"] {
            let found = find(query, list(markets())).unwrap().hits;
            assert_eq!(symbols(&found), ["BTC-USDT"], "{query}");
        }
        let both = find("BTC", list(markets())).unwrap().hits;
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn the_separator_the_venue_writes_does_not_matter_either() {
        let found = find("BTCUSDT", list(vec![market("BTC_USDT", "BTC", "USDT")]))
            .unwrap()
            .hits;
        assert_eq!(symbols(&found), ["BTC_USDT"]);
    }

    #[test]
    fn an_empty_query_finds_nothing_and_does_not_ask_for_the_list() {
        for query in ["", "  ", "-/"] {
            let asked = Cell::new(false);
            let found = find(query, || {
                asked.set(true);
                Ok(Arc::new(vec![market("BTC-USDT", "BTC", "USDT")]))
            })
            .unwrap()
            .hits;
            assert!(found.is_empty(), "{query:?}");
            assert!(!asked.get(), "{query:?}");
        }
    }

    #[test]
    fn a_list_that_cannot_be_had_is_the_search_error() {
        let error = find("btc", || {
            Err::<Arc<Vec<Listed>>, _>(ProviderError::refused(DataSource::Okx, "offline"))
        })
        .unwrap_err();
        assert_eq!(error, ProviderError::refused(DataSource::Okx, "offline"));
    }

    #[test]
    fn every_match_is_left_for_the_app_to_rank_with_the_number_the_market_type_keeps() {
        // Lists in the venue's order: the app puts the best first, so the cut is not made here.
        let markets = || {
            vec![
                market("WBTC-ETH", "WBTC", "ETH"),
                market("BTC-EUR", "BTC", "EUR"),
                market("BTC-USDT", "BTC", "USDT"),
            ]
        };
        let found = find("btc", list(markets())).unwrap();
        assert_eq!(symbols(&found.hits), ["WBTC-ETH", "BTC-EUR", "BTC-USDT"]);
        assert_eq!(found.cut, Cut::First(HITS));
        let found = find("btc", list(vec![listed::<2>("BTC-EUR", "BTC", "EUR")])).unwrap();
        assert_eq!(found.cut, Cut::First(2));
    }

    #[test]
    fn the_hits_are_ranked_by_the_query_as_the_list_spells_it() {
        let ranked_by = |query| match find(query, list(vec![market("BTC-USDT", "BTC", "USDT")]))
            .unwrap()
            .order
        {
            Order::Ranked { looked_for } => looked_for,
            Order::Answered => panic!("{query}: the venue's order stands"),
        };
        for query in ["btc/usdt", "BTC-USDT", " btc usdt "] {
            assert_eq!(ranked_by(query), "BTCUSDT", "{query}");
        }
    }

    #[test]
    fn a_hit_carries_the_venue_its_sides_and_its_names() {
        let named: Listed = Listed {
            id: "BTC_USDT",
            base: "BTC",
            quote: "USDT",
            base_name: Some("Bitcoin"),
        };
        let found = find("btc", list(vec![named])).unwrap().hits;
        let hit = &found[0];
        assert_eq!(hit.source, DataSource::Okx);
        assert_eq!(
            (hit.symbol.as_str(), hit.full_symbol.as_str()),
            ("BTC_USDT", "BTC_USDT")
        );
        assert_eq!(hit.base.as_deref(), Some("BTC"));
        assert_eq!(hit.quote.as_deref(), Some("USDT"));
        assert_eq!(hit.names.base.as_deref(), Some("Bitcoin"));
        assert_eq!(hit.names.quote, None);
    }

    #[test]
    fn a_market_that_does_not_say_its_sides_is_a_hit_without_them() {
        struct Bare;
        impl ListedMarket for Bare {
            const SOURCE: DataSource = DataSource::Oanda;

            fn id(&self) -> &str {
                "GOLD"
            }

            fn sides(&self) -> Option<(&str, &str)> {
                None
            }
        }
        // Nor does it say how many hits it keeps: the usual number.
        assert_eq!(Bare::HITS, HITS);
        let found = find("gold", || Ok(Arc::new(vec![Bare]))).unwrap().hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, DataSource::Oanda);
        assert_eq!(
            (found[0].base.as_deref(), found[0].quote.as_deref()),
            (None, None)
        );
    }

    /// `both_markets` over a hit or a failure for each list.
    fn of_both(query: &str, spot_up: bool, perpetual_up: bool) -> Result<Found, ProviderError> {
        both_markets(query, |market| {
            let (up, symbol) = match market {
                Market::Spot => (spot_up, "BTCUSDT"),
                Market::Perpetual => (perpetual_up, "BTCUSDT.P"),
            };
            up.then(|| vec![SearchResult::new(DataSource::Binance, symbol, symbol)])
                .ok_or_else(|| ProviderError::refused(DataSource::Binance, "down"))
        })
    }

    #[test]
    fn a_failed_spot_list_fails_the_search_and_a_failed_perpetual_list_does_not() {
        let found = of_both("btc", true, true).expect("hits");
        assert_eq!(symbols(&found.hits), ["BTCUSDT", "BTCUSDT.P"]);
        let found = of_both("btc", true, false).expect("hits");
        assert_eq!(symbols(&found.hits), ["BTCUSDT"]);
        assert!(of_both("btc", false, true).is_err());
        assert!(of_both("btc", false, false).is_err());
        let nothing = both_markets("btc", |market| match market {
            Market::Spot => Ok(Vec::new()),
            Market::Perpetual => Err(ProviderError::refused(DataSource::Binance, "down")),
        });
        assert!(nothing.is_err());
    }

    #[test]
    fn a_perpetual_asked_for_by_its_suffix_needs_only_the_perpetuals_list() {
        for query in ["BTCUSDT.P", " btcusdt.p "] {
            let found = of_both(query, false, true).expect("hits");
            assert_eq!(symbols(&found.hits), ["BTCUSDT.P"], "{query:?}");
            assert!(of_both(query, true, false).is_err(), "{query:?}");
        }
    }

    #[test]
    fn asset_names_are_the_listed_ones_under_their_upper_case_ticker() {
        let markets: Vec<Listed> = vec![
            Listed {
                id: "btc_usdt",
                base: "btc",
                quote: "usdt",
                base_name: Some("Bitcoin"),
            },
            market("ETH_USDT", "ETH", "USDT"),
        ];
        assert_eq!(
            asset_names(list(markets)),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
    }

    #[test]
    fn asset_names_are_none_when_the_list_cannot_be_had() {
        let names = asset_names(|| {
            Err::<Arc<Vec<Listed>>, _>(ProviderError::refused(DataSource::Okx, "offline"))
        });
        assert!(names.is_empty());
    }
}
