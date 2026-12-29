//! What the search box asks for: the text, or a `VENUE:SYMBOL` read as a venue and a symbol.
//!
//! `BINANCE:BTCUSDT` and `NASDAQ:AAPL` (the watchlist import's own format,
//! [`degenview_market_core::market::venue`]) search the symbol on that venue alone, whatever the pull-down
//! says. A prefix no provider serves (`POLONIEX:BTCUSDT`) is never dropped silently: the symbol is
//! searched on every venue of the tab, and the list says the prefix was not understood.
//!
//! A formula (`BTCUSDT/ETHUSDT`, [`degenview_market_core::market::formula`]) is not searched for:
//! the market it names is listed as it is, or the list says why it cannot be read.
//!
//! Except that a Hyperliquid builder's market is written `dex:TICKER` (`io:AAPL`), and its dexes
//! are not a fixed list: Hyperliquid is asked for the whole of such a text, and when it lists that
//! market the list holds it alone.

use super::search::{PREDICTION_PROVIDERS, PROVIDERS, Scope};
use crate::model::labels;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::formula::{self, Formula, FormulaError};
use degenview_market_core::market::venue::{self, VenueQuery};
use degenview_market_core::market::yahoo_listing;
use std::borrow::Cow;

/// A prefix this long or longer is a phrase with a colon in it, not a venue.
const MAX_PREFIX_CHARS: usize = 12;

/// The venue and the text one search asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    /// What is searched for (or filtered by): the box's text, or the symbol after a prefix.
    pub query: String,
    /// The one venue searched: the prefix's, else the pull-down's; `None` is every venue of the tab.
    pub venue: Option<DataSource>,
    /// The prefix the text starts with when no provider here serves it.
    pub unsupported: Option<String>,
    /// The formula the text is meant as, or why it cannot be read.
    pub formula: Option<Result<Formula, FormulaError>>,
}

impl Lookup {
    /// Reads `text` as typed in `scope` with `chosen` in the pull-down. Only the tabs that match
    /// markets read a prefix; Dashboards filters titles as typed.
    pub fn of(text: &str, scope: Scope, chosen: Option<DataSource>) -> Self {
        let plain = Self {
            query: text.to_owned(),
            venue: chosen,
            unsupported: None,
            formula: None,
        };
        if scope == Scope::Dashboards {
            return plain;
        }
        let us_stocks = crate::service::keychain::api_keys::stock_source();
        if scope.takes_formulas()
            && let Some(read) = formula::detect(text, us_stocks)
        {
            return Self {
                venue: None,
                formula: Some(read),
                ..plain
            };
        }
        let Some(VenueQuery {
            prefix,
            source,
            symbol,
        }) = venue::parse(text, us_stocks)
        else {
            return plain;
        };
        match source {
            Some(source) if is_listed(source) => Self {
                query: symbol,
                venue: Some(source),
                unsupported: None,
                formula: None,
            },
            // Prediction titles have colons ("Fed: cut"), and a watchlist is filtered, not searched.
            _ if !scope.searches() || scope == Scope::Predictions => plain,
            // The exchange is charted and its list lacks what follows (half typed, a company's
            // name of one or more words, a new listing): the venue's own search takes the words.
            _ if yahoo_listing::is_shared_exchange(&prefix) => Self {
                query: symbol,
                venue: Some(DataSource::Yahoo),
                unsupported: None,
                formula: None,
            },
            _ if !is_symbol(&symbol) || !looks_like_venue(&prefix) => plain,
            // The prefix overrides the pull-down here as it does for a served one: a venue filter
            // left over from before would hide the symbol's match on the venue that does list it.
            _ => Self {
                query: symbol,
                venue: None,
                unsupported: Some(prefix),
                formula: None,
            },
        }
    }

    /// The market a formula in the box names, as a hit.
    pub fn formula_hit(&self) -> Option<SearchResult> {
        let formula = self.formula.as_ref()?.as_ref().ok()?;
        Some(SearchResult::new(
            DataSource::Formula,
            formula.title(),
            formula.canonical(),
        ))
    }

    /// Why the formula in the box cannot be read.
    pub fn formula_error(&self) -> Option<String> {
        let error = self.formula.as_ref()?.as_ref().err()?;
        Some(labels::formula_problem(self.query.trim(), error))
    }

    /// What `source` is asked: the symbol, but for Hyperliquid the whole text when its prefix
    /// may be a builder's dex.
    pub fn query_for(&self, source: DataSource) -> Cow<'_, str> {
        match &self.unsupported {
            Some(prefix) if source == DataSource::Hyperliquid => {
                format!("{prefix}:{}", self.query).into()
            }
            _ => self.query.as_str().into(),
        }
    }

    /// Whether `result` is a market of the builder's dex the prefix names, in any case.
    pub fn names_dex_of(&self, result: &SearchResult) -> bool {
        self.unsupported.as_deref().is_some_and(|prefix| {
            result.source == DataSource::Hyperliquid
                && result
                    .full_symbol
                    .split_once(':')
                    .is_some_and(|(dex, _)| dex.eq_ignore_ascii_case(prefix))
        })
    }

    /// The prefix to report as not understood, given what was found.
    pub fn unread_prefix(&self, results: &[SearchResult]) -> Option<&str> {
        let read = results.iter().any(|result| self.names_dex_of(result));
        self.unsupported.as_deref().filter(|_| !read)
    }

    /// Whether the text has nothing to search for yet.
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty()
    }

    /// The venue the prefix named when `scope` has no markets of it (Binance on the Stocks tab).
    pub fn outside(&self, scope: Scope) -> Option<DataSource> {
        self.venue.filter(|venue| !scope.includes(*venue))
    }

    /// The venues one search of `scope` asks, as the no-results card lists them.
    pub fn searched(&self, scope: Scope) -> Vec<DataSource> {
        scope
            .venues()
            .into_iter()
            .filter(|venue| self.venue.is_none_or(|only| only == *venue))
            .collect()
    }
}

/// Whether the picker lists markets of `source` (CoinMarketCap's indices are a dashboard).
fn is_listed(source: DataSource) -> bool {
    PROVIDERS.contains(&source)
        || PREDICTION_PROVIDERS.contains(&source)
        || source == DataSource::Custom
}

/// A symbol is one word; a phrase after a colon ("Fed: rate cut") is a search for text.
fn is_symbol(symbol: &str) -> bool {
    !symbol.is_empty() && !symbol.contains(char::is_whitespace)
}

/// A venue's name is one short word: letters and digits, like `POLONIEX` or `HKEX`.
fn looks_like_venue(prefix: &str) -> bool {
    (2..=MAX_PREFIX_CHARS).contains(&prefix.chars().count())
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// How a venue is named inside a sentence: "Alpaca (IEX)" is Alpaca there.
pub fn short_name(source: DataSource) -> &'static str {
    source.display_name().split(" (").next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::AlpacaCredentials;
    use crate::service::keychain::shared_stores::SharedStores;

    fn of(text: &str, scope: Scope) -> Lookup {
        Lookup::of(text, scope, None)
    }

    #[test]
    fn plain_text_is_searched_as_typed() {
        let lookup = Lookup::of("btc", Scope::All, Some(DataSource::Coinbase));
        assert_eq!(lookup.query, "btc");
        assert_eq!(lookup.venue, Some(DataSource::Coinbase));
        assert_eq!(lookup.unsupported, None);
    }

    #[test]
    fn a_served_prefix_searches_the_symbol_on_that_venue_over_the_pull_down() {
        let lookup = Lookup::of(" binance : BTCUSDT", Scope::All, Some(DataSource::Coinbase));
        assert_eq!(lookup.query, "BTCUSDT");
        assert_eq!(lookup.venue, Some(DataSource::Binance));
        assert_eq!(lookup.unsupported, None);
    }

    #[test]
    fn a_euronext_name_off_the_list_is_searched_on_yahoo_and_no_venue_called_unsupported() {
        let listed = of("euronext:asml", Scope::All);
        assert_eq!(
            (listed.query.as_str(), listed.venue),
            ("asml.AS", Some(DataSource::Yahoo))
        );
        // Half typed, or a company's name.
        for name in ["airbus", "air liquide"] {
            let lookup = Lookup::of(
                &format!("euronext:{name}"),
                Scope::All,
                Some(DataSource::Coinbase),
            );
            assert_eq!(
                (lookup.query.as_str(), lookup.venue),
                (name, Some(DataSource::Yahoo))
            );
            assert_eq!(lookup.unsupported, None);
        }
    }

    #[test]
    fn a_us_exchange_searches_alpaca_with_a_key_and_yahoo_without() {
        let stores = SharedStores::take();
        let stock = of("NYSE:BRK.B", Scope::Stocks);
        assert_eq!(
            (stock.query.as_str(), stock.venue),
            ("BRK-B", Some(DataSource::Yahoo))
        );
        stores
            .alpaca()
            .save(&AlpacaCredentials {
                key_id: "id".into(),
                secret_key: "secret".into(),
            })
            .unwrap();
        let stock = of("NYSE:BRK.B", Scope::Stocks);
        assert_eq!(
            (stock.query.as_str(), stock.venue),
            ("BRK.B", Some(DataSource::Alpaca))
        );
    }

    #[test]
    fn tradingviews_exchange_for_the_market_caps_searches_them_where_they_are_listed() {
        for (text, scope) in [
            ("CRYPTOCAP:TOTAL", Scope::All),
            ("cryptocap: btc.d", Scope::Indices),
        ] {
            let lookup = of(text, scope);
            assert_eq!(lookup.venue, Some(DataSource::CryptoCap), "{text}");
            assert_eq!(lookup.unsupported, None, "{text}");
            assert!(lookup.outside(scope).is_none(), "{text}");
        }
        assert_eq!(of("CRYPTOCAP:TOTAL", Scope::All).query, "TOTAL");
        // The crypto tab lists them, the stock tab does not.
        assert_eq!(
            of("CRYPTOCAP:TOTAL", Scope::Crypto).outside(Scope::Crypto),
            None
        );
        assert_eq!(
            of("CRYPTOCAP:TOTAL", Scope::Stocks).outside(Scope::Stocks),
            Some(DataSource::CryptoCap)
        );
    }

    #[test]
    fn a_builders_market_keeps_its_own_colon_after_the_venue() {
        let lookup = of("HYPERLIQUID:xyz:SP500", Scope::All);
        assert_eq!(
            (lookup.query.as_str(), lookup.venue),
            ("xyz:SP500", Some(DataSource::Hyperliquid))
        );
    }

    #[test]
    fn a_prefix_nothing_serves_is_asked_whole_of_hyperliquid_alone() {
        let lookup = Lookup::of("io:AAPL", Scope::All, Some(DataSource::Hyperliquid));
        assert_eq!(lookup.query_for(DataSource::Hyperliquid), "IO:AAPL");
        assert_eq!(lookup.query_for(DataSource::Alpaca), "AAPL");
        let hit = |source, id: &str| SearchResult::new(source, id.to_owned(), id.to_owned());
        let builder = hit(DataSource::Hyperliquid, "io:AAPL");
        assert!(lookup.names_dex_of(&builder));
        assert_eq!(lookup.unread_prefix(&[builder]), None);
        for other in [
            hit(DataSource::Hyperliquid, "xyz:AAPL"),
            hit(DataSource::Alpaca, "AAPL"),
        ] {
            assert!(!lookup.names_dex_of(&other));
            assert_eq!(lookup.unread_prefix(&[other]), Some("IO"));
        }
        assert_eq!(
            of("btc", Scope::All).query_for(DataSource::Hyperliquid),
            "btc"
        );
    }

    #[test]
    fn a_prefix_alone_narrows_the_venue_and_waits_for_a_symbol() {
        let lookup = of("COINBASE:", Scope::All);
        assert!(lookup.is_empty());
        assert_eq!(lookup.venue, Some(DataSource::Coinbase));
    }

    #[test]
    fn a_venue_nothing_serves_is_named_and_searched_everywhere() {
        for prefix in ["poloniex", "BITFINEX", "HKEX", "SSE", "CME"] {
            let lookup = of(&format!("{prefix}:BTCUSDT"), Scope::All);
            assert_eq!(lookup.unsupported, Some(prefix.to_uppercase()));
            assert_eq!(lookup.query, "BTCUSDT");
            assert_eq!(lookup.venue, None);
        }
        // A venue picked in the pull-down does not narrow it: Binance's BTCUSDT must still show.
        let chosen = Lookup::of("POLONIEX:BTCUSDT", Scope::All, Some(DataSource::Coinbase));
        assert_eq!(chosen.unsupported, Some("POLONIEX".to_owned()));
        assert_eq!(chosen.venue, None);
        assert_eq!(chosen.searched(Scope::All).len(), Scope::All.venues().len());
        // CoinMarketCap has indices, not markets to search.
        assert_eq!(
            of("CMC:BTC.D", Scope::All).unsupported,
            Some("CMC".to_owned())
        );
    }

    #[test]
    fn a_colon_in_a_phrase_is_not_a_venue() {
        for text in [
            "POLONIEX:",
            "Fed: rate cut",
            "a:b",
            "really long name:x",
            "bad-venue:x",
        ] {
            let lookup = of(text, Scope::All);
            assert_eq!(lookup.unsupported, None, "{text}");
            assert_eq!(lookup.query, text, "{text}");
        }
    }

    #[test]
    fn predictions_and_watchlists_read_only_a_prefix_they_know() {
        let fed = of("Fed: cut", Scope::Predictions);
        assert_eq!((fed.query.as_str(), fed.unsupported), ("Fed: cut", None));
        let okx = of("POLONIEX:BTC", Scope::Watchlists);
        assert_eq!(
            (okx.query.as_str(), okx.unsupported),
            ("POLONIEX:BTC", None)
        );
        let known = of("kalshi:fed", Scope::Predictions);
        assert_eq!(
            (known.query.as_str(), known.venue),
            ("fed", Some(DataSource::Kalshi))
        );
        let listed = of("binance:btc", Scope::Watchlists);
        assert_eq!(
            (listed.query.as_str(), listed.venue),
            ("btc", Some(DataSource::Binance))
        );
    }

    #[test]
    fn dashboards_filter_titles_as_typed() {
        let lookup = of("binance:btc", Scope::Dashboards);
        assert_eq!(lookup.query, "binance:btc");
        assert_eq!(lookup.venue, None);
    }

    #[test]
    fn a_venue_the_tab_does_not_list_is_reported() {
        assert_eq!(
            of("BINANCE:BTC", Scope::Stocks).outside(Scope::Stocks),
            Some(DataSource::Binance)
        );
        assert_eq!(
            of("BINANCE:BTC", Scope::Crypto).outside(Scope::Crypto),
            None
        );
        assert_eq!(
            of("POLYMARKET:x", Scope::All).outside(Scope::All),
            Some(DataSource::Polymarket)
        );
    }

    #[test]
    fn the_searched_venues_are_the_tabs_or_the_one_chosen() {
        let names = |lookup: &Lookup, scope| -> Vec<&'static str> {
            lookup.searched(scope).into_iter().map(short_name).collect()
        };
        assert_eq!(
            names(&of("btc", Scope::All), Scope::All),
            [
                "Binance",
                "Coinbase",
                "OKX",
                "Kraken",
                "Bybit",
                "Bitget",
                "KuCoin",
                "BingX",
                "Gate.io",
                "MEXC",
                "Bitvavo",
                "Bitstamp",
                "Bitpanda",
                "Robinhood",
                "Hyperliquid",
                "CRYPTOCAP",
                "DEXScreener",
                "CoinGecko",
                "Alpaca",
                "Yahoo Finance",
                "Interactive Brokers",
                "Vietcap",
                "Moscow Exchange",
                "Tiingo",
                "Oanda",
                "Twelve Data",
                "biquote",
                "Deriv"
            ]
        );
        assert_eq!(
            names(&of("coinbase:btc", Scope::All), Scope::All),
            ["Coinbase"]
        );
        assert_eq!(
            names(&of("btc", Scope::Stocks), Scope::Stocks),
            [
                "Alpaca",
                "Yahoo Finance",
                "Interactive Brokers",
                "Vietcap",
                "Moscow Exchange",
                "Twelve Data",
                "biquote"
            ]
        );
        assert_eq!(
            names(&of("eur", Scope::Forex), Scope::Forex),
            ["Yahoo Finance", "Tiingo", "Oanda", "Twelve Data", "biquote"]
        );
    }
}
