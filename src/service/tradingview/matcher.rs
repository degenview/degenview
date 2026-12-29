//! Finds the DegenView market for a TradingView symbol: the same market on its own exchange, the
//! same stock from another provider, or the same pair on another exchange. Only an exact name
//! counts; nothing that merely looks alike is taken.

use crate::model::tradingview::TvSymbol;
use crate::model::tradingview::plan::{Market, Match, Unmatched};
use crate::model::tradingview::symbol;
use degenview_market::error::ProviderError;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use std::collections::VecDeque;

pub fn market_of(result: &SearchResult) -> Market {
    Market {
        source: result.source,
        symbol: result.full_symbol.clone(),
        name: result.symbol.clone(),
        image_url: result
            .event
            .as_ref()
            .and_then(|event| event.image_url.clone()),
    }
}

/// A provider's ticker search.
pub type Search =
    dyn Fn(DataSource, &str) -> Result<Vec<SearchResult>, ProviderError> + Send + Sync;

/// A provider to ask for a name.
struct Request {
    source: DataSource,
    name: String,
    role: Role,
}

/// What a provider's answer stands for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    /// The symbol's own exchange, which nothing stands in for while it does not answer.
    Own,
    /// The same stock from a provider that needs no key (Yahoo Finance for Alpaca's): asked when
    /// the own one has no key or does not list it, and not replaced while it does not answer.
    SameStock,
    /// The same pair on another exchange.
    OtherExchange,
}

impl Role {
    /// Whether nothing after it may stand in for a provider in this role that did not answer.
    fn is_irreplaceable(self) -> bool {
        matches!(self, Self::Own | Self::SameStock)
    }
}

/// What a [`Resolution`] needs next.
#[derive(Debug, PartialEq)]
pub enum Step<'a> {
    /// A ticker search of `source` for `name`, answered with [`Resolution::answer`].
    Ask(DataSource, &'a str),
    Done(&'a Match),
}

/// The search for one TradingView symbol's market, a request at a time, so that each can be made
/// on its provider's own workers.
pub struct Resolution {
    requests: VecDeque<Request>,
    asked: usize,
    failed: usize,
    /// TradingView's exchange is one DegenView has no provider for.
    venue_unserved: bool,
    /// The own exchange said it needs an Alpaca key it does not have.
    needs_key: bool,
    found: Option<Match>,
}

impl Resolution {
    pub fn new(tv: &TvSymbol) -> Self {
        let mut resolution = Self {
            requests: VecDeque::new(),
            asked: 0,
            failed: 0,
            venue_unserved: tv.source().is_none(),
            needs_key: false,
            found: None,
        };
        if tv.is_expression() {
            resolution.found = Some(Match::Unmatched(Unmatched::Expression));
            return resolution;
        }
        let own = symbol::native_name(tv);
        if tv.is_derivative() && own.is_none() {
            resolution.found = Some(Match::Unmatched(Unmatched::Derivative));
            return resolution;
        }
        let own_source = own.as_ref().map(|(source, _)| *source);
        resolution
            .requests
            .extend(own.map(|(source, name)| Request {
                source,
                name,
                role: Role::Own,
            }));
        // TradingView's own exchanges (TVC, OANDA, FOREXCOM and the rest) are not DegenView's to
        // search: a market drawn on one is looked for on the user's own MetaTrader 5 terminal,
        // which lists the broker's symbols under its own names.
        if tv.source().is_none() && !tv.is_expression() && !tv.ticker().is_empty() {
            resolution.requests.push_back(Request {
                source: DataSource::MetaTrader,
                name: tv.ticker().to_owned(),
                role: Role::OtherExchange,
            });
        }
        resolution.requests.extend(
            symbol::keyless_stock_name(tv).map(|(source, name)| Request {
                source,
                name,
                role: Role::SameStock,
            }),
        );
        // A stock's ticker is not a pair, whatever it ends in, and no other exchange's spot pair
        // stands in for a derivative.
        let stock = tv.source().is_some_and(DataSource::trades_us_session);
        let pair = tv.pair().filter(|_| !stock && !tv.is_derivative());
        if let Some((base, quote)) = pair {
            for source in symbol::substitutes(quote) {
                if own_source == Some(source) {
                    continue;
                }
                if let Some(name) = symbol::pair_on(source, base, quote) {
                    resolution.requests.push_back(Request {
                        source,
                        name,
                        role: Role::OtherExchange,
                    });
                }
            }
        }
        resolution.settle_if_exhausted();
        resolution
    }

    pub fn step(&self) -> Step<'_> {
        match (&self.found, self.requests.front()) {
            (Some(found), _) => Step::Done(found),
            (None, Some(request)) => Step::Ask(request.source, &request.name),
            // `settle_if_exhausted` leaves no resolution without either.
            (None, None) => Step::Done(&Match::Unmatched(Unmatched::NotFound)),
        }
    }

    /// Takes in that the search [`Self::step`] asked for ended without an answer.
    pub fn abandoned(&mut self) {
        if let Some(request) = self.requests.front() {
            let error = ProviderError::interrupted(request.source);
            self.answer(Err(error));
        }
    }

    /// Takes in what the request [`Self::step`] asked for came back with.
    pub fn answer(&mut self, results: Result<Vec<SearchResult>, ProviderError>) {
        if self.found.is_some() {
            return;
        }
        let Some(request) = self.requests.pop_front() else {
            return;
        };
        self.asked += 1;
        match results {
            Ok(results) => {
                let market = results
                    .iter()
                    .find(|result| result.full_symbol.eq_ignore_ascii_case(&request.name))
                    .map(market_of);
                self.found = market.map(|market| match request.role {
                    // A figure TradingView computes another way is the nearest market, not the same.
                    Role::Own if symbol::is_the_same_market(request.source) => Match::Exact(market),
                    Role::Own => Match::Substitute(market),
                    Role::SameStock => Match::OtherProvider {
                        market,
                        needs_key: self.needs_key,
                    },
                    Role::OtherExchange => Match::Substitute(market),
                });
            }
            // Without a key Alpaca cannot say; Yahoo Finance, asked next, needs none.
            Err(error)
                if error.missing_key() == Some(DataSource::Alpaca) && request.role == Role::Own =>
            {
                self.needs_key = true;
            }
            // Not knowing is not a reason to take another market: search again.
            Err(_) if request.role.is_irreplaceable() => {
                self.found = Some(Match::Unmatched(Unmatched::Unreachable));
            }
            Err(_) => self.failed += 1,
        }
        self.settle_if_exhausted();
    }

    /// With nothing left to ask and nothing found, says why.
    fn settle_if_exhausted(&mut self) {
        if self.found.is_none() && self.requests.is_empty() {
            self.found = Some(Match::Unmatched(
                if self.asked > 0 && self.failed == self.asked {
                    Unmatched::Unreachable
                } else if self.needs_key {
                    Unmatched::NeedsKey
                } else if self.venue_unserved {
                    Unmatched::Venue
                } else {
                    Unmatched::NotFound
                },
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::error::ErrorKind;

    /// A whole resolution, its requests answered one after another.
    fn resolve(tv: &TvSymbol, search: &Search) -> Match {
        let mut resolution = Resolution::new(tv);
        loop {
            let results = match resolution.step() {
                Step::Done(found) => return found.clone(),
                Step::Ask(source, name) => search(source, name),
            };
            resolution.answer(results);
        }
    }

    fn hit(source: DataSource, name: &str) -> SearchResult {
        SearchResult::new(source, name, name)
    }

    /// A catalog of what each provider lists.
    fn catalog(source: DataSource, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
        let listed: &[&str] = match source {
            DataSource::Binance => &["BTCUSDT", "BTCUSDTX", "ETHUSDT.P"],
            DataSource::Coinbase => &["ETH-USD"],
            DataSource::CryptoCap => &["TOTAL", "TOTAL3", "BTC.D"],
            _ => &[],
        };
        Ok(listed
            .iter()
            .filter(|name| name.starts_with(query))
            .map(|name| hit(source, name))
            .collect())
    }

    fn resolve_text(text: &str) -> Match {
        resolve(&TvSymbol::read(text).unwrap(), &catalog)
    }

    #[test]
    fn a_tradingview_exchange_market_is_looked_for_on_the_users_metatrader() {
        let metatrader = |source: DataSource, query: &str| {
            Ok(match source {
                DataSource::MetaTrader => vec![hit(source, query)],
                _ => Vec::new(),
            })
        };
        // TradingView's own exchange (TVC) is not DegenView's to search; the market is looked for
        // on the user's terminal under its own name.
        let Match::Substitute(market) = resolve(&TvSymbol::read("TVC:GOLD").unwrap(), &metatrader)
        else {
            panic!("not matched on MetaTrader");
        };
        assert_eq!(market.source, DataSource::MetaTrader);
        assert_eq!(market.symbol, "GOLD");
        // A name on an exchange DegenView serves is not sent to the terminal.
        assert_eq!(
            resolve_text("BINANCE:BTCUSDT"),
            Match::Exact(market_of(&hit(DataSource::Binance, "BTCUSDT")))
        );
    }

    #[test]
    fn a_binance_perpetual_matches_itself_and_nothing_stands_in_for_one() {
        let Match::Exact(market) = resolve_text("BINANCE:ETHUSDT.P") else {
            panic!("not matched");
        };
        assert_eq!(market.symbol, "ETHUSDT.P");
        // One Binance does not list is not found, not replaced by a spot pair.
        assert_eq!(
            resolve_text("BINANCE:BTCUSDT.P"),
            Match::Unmatched(Unmatched::NotFound)
        );
    }

    #[test]
    fn a_crypto_market_cap_matches_its_own_listing_as_a_substitute_not_as_the_same() {
        for (text, name) in [("CRYPTOCAP:BTC.D", "BTC.D"), ("CRYPTOCAP:TOTAL", "TOTAL")] {
            // Both count the top 125 coins, but from different data and with a different past.
            let Match::Substitute(market) = resolve_text(text) else {
                panic!("{text} not matched as a substitute");
            };
            assert_eq!(
                (market.source, market.symbol.as_str()),
                (DataSource::CryptoCap, name),
                "{text}"
            );
        }
        // A name TradingView has and the list lacks is not found, and its exchange is served.
        assert_eq!(
            resolve_text("CRYPTOCAP:USDC.D"),
            Match::Unmatched(Unmatched::NotFound)
        );
    }

    #[test]
    fn a_toronto_ticker_is_yahoos_and_no_crypto_pair_stands_in_for_it() {
        let toronto = |source, _: &str| {
            Ok(match source {
                DataSource::Yahoo => vec![hit(source, "RY.TO")],
                _ => vec![hit(source, "HBTC")],
            })
        };
        let Match::Exact(market) = resolve(&TvSymbol::read("TSX:RY").unwrap(), &toronto) else {
            panic!("not matched");
        };
        assert_eq!(
            (market.source, market.symbol.as_str()),
            (DataSource::Yahoo, "RY.TO")
        );
        // A ticker that reads like a pair is still a stock's.
        assert_eq!(
            resolve(&TvSymbol::read("TSX:HBTC").unwrap(), &toronto),
            Match::Unmatched(Unmatched::NotFound)
        );
    }

    #[test]
    fn a_tadawul_ticker_is_yahoos_with_the_saudi_suffix() {
        let saudi = |source, _: &str| {
            Ok(match source {
                DataSource::Yahoo => vec![hit(source, "2222.SR")],
                _ => vec![],
            })
        };
        let Match::Exact(market) = resolve(&TvSymbol::read("TADAWUL:2222").unwrap(), &saudi) else {
            panic!("not matched");
        };
        assert_eq!(
            (market.source, market.symbol.as_str()),
            (DataSource::Yahoo, "2222.SR")
        );
    }

    #[test]
    fn the_symbols_own_exchange_wins() {
        let Match::Exact(market) = resolve_text("BINANCE:BTCUSDT") else {
            panic!();
        };
        assert_eq!(market.symbol, "BTCUSDT");
    }

    #[test]
    fn an_unserved_exchange_gets_the_same_pair_elsewhere() {
        let Match::Substitute(market) = resolve_text("BITFINEX:ETHUSD") else {
            panic!();
        };
        assert_eq!(
            (market.source, market.symbol.as_str()),
            (DataSource::Coinbase, "ETH-USD")
        );
    }

    #[test]
    fn a_different_quote_is_never_substituted() {
        assert_eq!(
            resolve_text("BITFINEX:ETHEUR"),
            Match::Unmatched(Unmatched::Venue)
        );
        assert_eq!(
            resolve_text("BINANCE:BTCUSDC"),
            Match::Unmatched(Unmatched::NotFound)
        );
        assert_eq!(
            resolve_text("OKX:BTCUSDT.P"),
            Match::Unmatched(Unmatched::Derivative)
        );
    }

    #[test]
    fn an_exchange_that_does_not_answer_is_not_replaced() {
        let binance_down = |source: DataSource, query: &str| match source {
            DataSource::Binance => Err(ProviderError::refused(
                degenview_market_core::DataSource::Binance,
                "timeout",
            )),
            _ => Ok(vec![hit(source, query)]),
        };
        assert_eq!(
            resolve(&TvSymbol::read("BINANCE:BTCUSDT").unwrap(), &binance_down),
            Match::Unmatched(Unmatched::Unreachable)
        );
    }

    /// Yahoo Finance lists `AAPL` and `BRK-B`; Alpaca, keyed, `AAPL` and `BRK.B`.
    fn stocks(
        alpaca_keyed: bool,
        alpaca_lists: &'static [&'static str],
    ) -> impl Fn(DataSource, &str) -> Result<Vec<SearchResult>, ProviderError> {
        move |source, query| {
            let listed: &[&str] = match source {
                DataSource::Alpaca if !alpaca_keyed => {
                    return Err(ProviderError::new(source, ErrorKind::MissingKey));
                }
                DataSource::Alpaca => alpaca_lists,
                DataSource::Yahoo => &["AAPL", "BRK-B"],
                _ => &[],
            };
            Ok(listed
                .iter()
                .filter(|name| name.starts_with(query))
                .map(|name| hit(source, name))
                .collect())
        }
    }

    fn resolve_stock(text: &str, search: &Search) -> Match {
        resolve(&TvSymbol::read(text).unwrap(), search)
    }

    #[test]
    fn a_stock_without_an_alpaca_key_is_found_on_yahoo() {
        let no_key = stocks(false, &[]);
        for (text, name) in [("NASDAQ:AAPL", "AAPL"), ("NYSE:BRK.B", "BRK-B")] {
            let Match::OtherProvider { market, needs_key } = resolve_stock(text, &no_key) else {
                panic!("{text} not found on Yahoo");
            };
            assert_eq!(
                (market.source, market.symbol.as_str()),
                (DataSource::Yahoo, name)
            );
            assert!(needs_key, "{text}");
        }
        // Neither can say: the key might find it.
        assert_eq!(
            resolve_stock("NASDAQ:NOPE", &no_key),
            Match::Unmatched(Unmatched::NeedsKey)
        );
    }

    #[test]
    fn a_stock_alpaca_lists_is_alpacas() {
        let Match::Exact(market) = resolve_stock("NYSE:BRK.B", &stocks(true, &["AAPL", "BRK.B"]))
        else {
            panic!("not Alpaca's");
        };
        assert_eq!(
            (market.source, market.symbol.as_str()),
            (DataSource::Alpaca, "BRK.B")
        );
    }

    #[test]
    fn a_stock_alpaca_does_not_list_is_found_on_yahoo() {
        let keyed = stocks(true, &[]);
        let Match::OtherProvider { market, needs_key } = resolve_stock("NASDAQ:AAPL", &keyed)
        else {
            panic!("not found on Yahoo");
        };
        assert_eq!(market.source, DataSource::Yahoo);
        assert!(!needs_key);
        assert_eq!(
            resolve_stock("NASDAQ:NOPE", &keyed),
            Match::Unmatched(Unmatched::NotFound)
        );
    }

    #[test]
    fn a_stock_whose_providers_do_not_answer_is_not_matched() {
        let down = |down: DataSource| {
            move |source: DataSource, query: &str| {
                if source == down {
                    Err(ProviderError::refused(source, "timeout"))
                } else {
                    stocks(false, &[])(source, query)
                }
            }
        };
        assert_eq!(
            resolve_stock("NASDAQ:AAPL", &down(DataSource::Yahoo)),
            Match::Unmatched(Unmatched::Unreachable)
        );
        // Alpaca, keyed, not answering is not replaced by Yahoo.
        let alpaca_down = |source: DataSource, query: &str| match source {
            DataSource::Alpaca => Err(ProviderError::refused(source, "timeout")),
            _ => stocks(true, &[])(source, query),
        };
        assert_eq!(
            resolve_stock("NASDAQ:AAPL", &alpaca_down),
            Match::Unmatched(Unmatched::Unreachable)
        );
    }

    #[test]
    fn a_dead_network_is_said() {
        let down = |source: DataSource, _: &str| Err(ProviderError::refused(source, "timeout"));
        assert_eq!(
            resolve(&TvSymbol::read("BINANCE:BTCUSDT").unwrap(), &down),
            Match::Unmatched(Unmatched::Unreachable)
        );
    }
}
