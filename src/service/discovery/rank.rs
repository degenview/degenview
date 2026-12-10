//! Which search hit comes first. One rule serves a single provider's list and the merged list of
//! every provider the symbol picker asks, so a market sorts the same way in both.
//!
//! A query names an asset ("btc"), a market ("BTCUSD", "BTC/USD", "BTC-USD" are one query) or a
//! company ("apple"). Hits are placed in tiers, best first:
//!
//! 0. the market itself, or the asset in a dollar quote (every `BTC` market priced in USD, USDT,
//!    USDC...), on every exchange that lists it;
//! 1. a market whose name begins with the query where the query is its asset plus the start of a
//!    dollar quote (`BTCUSD` finds `BTCUSDT`);
//! 2. the asset in any other quote (`BTCTRY`, `BTCEUR`, `BTCETH`);
//! 3. an asset or company that begins with the query (`BTCB`, `Apple Inc.`);
//! 4. anything else that contains it;
//! 5. the rest.
//!
//! A stock whose ticker is the query ("AAPL") leads its tier, before the crypto markets that happen
//! to carry the name (a perpetual on a stock, a token): the person typing it means the company.
//! A ticker that is also a coin keeps the coin first: a well-known one ("BTC"), or any with a spot
//! pair on an exchange among the hits ("AR" is Arweave's `ARUSDT` before Antero Resources). A
//! perpetual or a token that carries a stock's name (`AAPLUSDT.P`) is no pair of a coin.
//!
//! Inside a tier the order is the order the providers were asked in, then the quote
//! (the exchange's main dollar quote, then USD, USDT, USDC), then a pair before its perpetual, then
//! the provider's own order.

use crate::service::discovery::names::Filed;
use degenview_market::venue::search::{Cut, Found, Order, SearchResult};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::currency::{DOLLAR_QUOTES, dollar_rank, is_dollar_quote};
use degenview_market_core::market::search_text::{finds_entry, normalize};
use degenview_market_core::market::well_known::COINS;

/// What a venue found, in the order and as many as it says: its own order stands, or the hits are
/// ranked by what it looked for, and the first `n` kept: of each kind of market, so the picker
/// tab that lists one kind is not emptied by the others, or of each market, for a venue whose list
/// holds spot markets and perpetuals.
pub fn settle(found: Found) -> Vec<SearchResult> {
    let Found { hits, order, cut } = found;
    let ordered = match order {
        Order::Answered => hits,
        Order::Ranked { looked_for } => rank_results(hits, &looked_for),
    };
    match cut {
        Cut::All => ordered,
        Cut::First(n) => first_of_each_kind(ordered, n),
        Cut::OfEachMarket(n) => {
            let (mut spot, mut perpetual) = (0, 0);
            ordered
                .into_iter()
                .filter(|hit| {
                    let seen = if hit.market() == Market::Perpetual {
                        &mut perpetual
                    } else {
                        &mut spot
                    };
                    *seen += 1;
                    *seen <= n
                })
                .collect()
        }
    }
}

/// The first `n` hits of each kind of market among `hits`: one kind for most venues, while biquote,
/// Yahoo and the forex sources list indices (and biquote shares and coins) next to the rest, and
/// Alpaca and Yahoo list funds among their shares (the picker's Stocks and ETFs tabs are each
/// cut from their own).
fn first_of_each_kind(hits: Vec<SearchResult>, n: usize) -> Vec<SearchResult> {
    let mut seen = Vec::new();
    hits.into_iter()
        .filter(|hit| {
            let symbol = &hit.full_symbol;
            let kind = (
                hit.source.biquote_class(symbol),
                hit.source.is_index(symbol),
                hit.etf,
            );
            seen.push(kind);
            seen.iter().filter(|other| **other == kind).count() <= n
        })
        .collect()
}

/// One provider's hits, best first. Hits that rank alike keep the provider's order.
pub(crate) fn rank_results(results: Vec<SearchResult>, query: &str) -> Vec<SearchResult> {
    merge_ranked(vec![results], query)
}

/// The hits of several providers as one list. `groups` are in the order the providers were asked,
/// which breaks ties between exchanges that list the same market.
pub fn merge_ranked(groups: Vec<Vec<SearchResult>>, query: &str) -> Vec<SearchResult> {
    let needle = normalize(query);
    // A coin is a market of an exchange: a DEX pool is a token's, whose ticker anyone may take (a
    // pool of a token called `TOTAL` or `AAPL` is no coin that ranks before the index or the share
    // of that name).
    let coin_has_a_pair = groups.iter().flatten().any(|hit| {
        !hit.source.trades_us_session()
            && hit.source != DataSource::DexScreener
            && hit.quote.is_some()
            && hit.market() == Market::Spot
            && normalize(&hit.base_asset()) == needle
    });
    // A catalog's index, or a venue's market called what was typed.
    let real_one_found = !needle.is_empty()
        && groups
            .iter()
            .flatten()
            .any(|hit| is_catalog_index_found(hit, &needle) || is_called(hit, &needle));
    let mut keyed: Vec<(Key, SearchResult)> = groups
        .into_iter()
        .enumerate()
        .flat_map(|(group, results)| {
            results
                .into_iter()
                .enumerate()
                .map(move |(offset, result)| (group, offset, result))
        })
        .map(|(group, offset, result)| {
            let key = Key::of(
                &result,
                &needle,
                coin_has_a_pair,
                real_one_found,
                group,
                offset,
            );
            (key, result)
        })
        .collect();
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, result)| result).collect()
}

/// The sort key of one hit.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Key {
    /// True for a market of anyone's, listed by a service that lists them all (a DEX's pools, an
    /// aggregator's coins) or deployed by whoever paid for it (a HIP-3 dex's markets on
    /// Hyperliquid), while the query found an entry of a catalog of indices or a venue's market
    /// called what was typed (`oil` for Brent Crude Oil, `apple` for Apple Inc.): such a market
    /// follows every other hit, whichever tier it is in and provider was asked first, so that it
    /// never stands between that market and the person who typed its name. The market is no
    /// better placed than its own match is (its tier): only the markets of anyone's give way.
    behind_the_real_one: bool,
    tier: u8,
    /// False for a stock named exactly by the query, which leads its tier.
    behind_a_stock: bool,
    group: usize,
    quote: usize,
    perpetual: bool,
    offset: usize,
}

impl Key {
    fn of(
        result: &SearchResult,
        needle: &str,
        coin_has_a_pair: bool,
        real_one_found: bool,
        group: usize,
        offset: usize,
    ) -> Self {
        // A currency named by what a pair is priced in (`yen`) is asked for against the dollar.
        let against_the_dollar = || {
            other_name(result).is_some_and(|name| has_words(name, needle))
                && is_dollar_quote(&result.base_asset())
        };
        let (tier, quote) = if needle.is_empty() {
            (0, 0)
        } else if against_the_dollar() {
            (tier(result, needle), 0)
        } else {
            (tier(result, needle), quote_order(result))
        };
        Self {
            tier,
            behind_a_stock: !(!needle.is_empty()
                && !coin_has_a_pair
                && (is_named_stock(result, needle) || is_company(result, needle))),
            behind_the_real_one: real_one_found && is_long_tail(result),
            group,
            quote,
            perpetual: result.market() == Market::Perpetual,
            offset,
        }
    }
}

/// Whether `result` is a stock or index whose ticker is `needle`, where the ticker is not also a
/// well-known coin's. A crypto market cap (`TOTAL`) is an index: it is no coin's market, whatever
/// markets carry its name. Only the stock sources' own markets are named by their ticker alone;
/// an index, future or currency pair is named by any of its tickers (`is_index_ticker`).
fn is_named_stock(result: &SearchResult, needle: &str) -> bool {
    (result.source.trades_us_session() && normalize(result.ticker()) == needle
        || is_index_ticker(result, needle))
        && !COINS.iter().any(|coin| normalize(coin.ticker) == needle)
}

/// Whether `result` is the share of a company whose name begins with the words typed (`apple`
/// for Apple Inc., not for Apple Hospitality's ticker nor a token named after the share).
fn is_company(result: &SearchResult, needle: &str) -> bool {
    result.source.trades_us_session()
        && result.company().is_some_and(|company| {
            normalize(company).starts_with(needle) && has_words(company, needle)
        })
}

/// Whether `needle` is the whole name of the company whose share `result` is, its legal form
/// aside ("Apple Inc." for `apple`).
fn is_whole_company(result: &SearchResult, needle: &str) -> bool {
    const LEGAL_FORMS: [&str; 10] = [
        "inc",
        "corp",
        "corporation",
        "co",
        "company",
        "ltd",
        "limited",
        "plc",
        "ag",
        "nv",
    ];
    is_company(result, needle)
        && result.company().is_some_and(|company| {
            let mut words: Vec<String> = company_name(company)
                .split_whitespace()
                .map(normalize)
                .collect();
            while words.last().is_some_and(|word| {
                LEGAL_FORMS
                    .iter()
                    .any(|form| word.eq_ignore_ascii_case(form))
            }) {
                words.pop();
            }
            words.concat() == needle
        })
}

/// What most of an exchange's markets are priced in.
fn is_home_quote(source: DataSource, quote: &str) -> bool {
    let home = match source {
        DataSource::Binance => "USDT",
        DataSource::Coinbase => "USD",
        DataSource::Okx => "USDT",
        DataSource::Kraken => "USD",
        DataSource::Bybit => "USDT",
        DataSource::Bitget => "USDT",
        DataSource::KuCoin => "USDT",
        DataSource::Gate => "USDT",
        DataSource::Mexc => "USDT",
        DataSource::Bitvavo => "EUR",
        DataSource::Bitstamp => "USD",
        DataSource::Hyperliquid => "USDC",
        _ => return false,
    };
    home.eq_ignore_ascii_case(quote)
}

/// An exchange's main quote first (EUR on Bitvavo, USDT on Binance, OKX, Bybit, Bitget, KuCoin, Gate.io and MEXC, USD on Coinbase, Kraken and Bitstamp), then the other dollar
/// quotes in their own order; a hit with no quote (a coin, a share) after the exchange pairs;
/// other quotes last. A perpetual that names no quote (Hyperliquid's `HYPE`) is its asset's
/// main market there, not a coin.
fn quote_order(result: &SearchResult) -> usize {
    match result.quote.as_deref() {
        None if result.market() == Market::Perpetual => 0,
        Some(quote) if is_home_quote(result.source, quote) => 0,
        Some(quote) => dollar_rank(quote).map_or(DOLLAR_QUOTES.len() + 2, |rank| rank + 1),
        None => DOLLAR_QUOTES.len() + 1,
    }
}

/// Whether `needle` is one of the tickers people know the index, future or currency pair `result`
/// is by.
fn is_index_ticker(result: &SearchResult, needle: &str) -> bool {
    result
        .source
        .index(&result.full_symbol)
        .is_some_and(|index| index.is_ticker(needle))
        || result
            .source
            .contract(&result.full_symbol)
            .is_some_and(|contract| contract.is_ticker(needle))
        || is_crypto_cap_ticker(result, needle)
}

/// Whether `needle` is one of the tickers the crypto market cap `result` is, if it is one.
fn is_crypto_cap_ticker(result: &SearchResult, needle: &str) -> bool {
    result
        .source
        .crypto_cap(&result.full_symbol)
        .is_some_and(|cap| cap.is_ticker(needle))
}

/// Whether `result` is a market of anyone's: a pool a DEX lists, a coin an aggregator lists, or a
/// market of a dex someone deployed on Hyperliquid (HIP-3, `para:TOTAL2`). Its ticker is whatever
/// its issuer or deployer wrote, so a name it shares with an index (or any other market) says
/// nothing about it. Hyperliquid's own perpetuals and spot pairs (`BTC`, `PURR/USDC`) are an
/// exchange's markets like any other.
fn is_long_tail(result: &SearchResult) -> bool {
    matches!(
        result.source,
        DataSource::DexScreener | DataSource::CoinGecko
    ) || result.source.is_builder_market(&result.full_symbol)
}

/// Whether `result` is an entry of a venue's fixed catalog of indices (Yahoo's stock indices, the
/// crypto market caps) that a query for `needle` finds: by the one rule of the catalogs
/// (`search_text::finds_entry`), the start of a ticker, of the name or of a later word of it. A
/// catalog is a short list of what someone looks for, so a query that finds an entry means it
/// more than a market of anyone's that merely carries the same word; the entry keeps the tier its
/// own match earns (only an exact ticker is the market itself, tier 0).
fn is_catalog_index_found(result: &SearchResult, needle: &str) -> bool {
    let symbol = &result.full_symbol;
    result
        .source
        .crypto_cap(symbol)
        .is_some_and(|cap| cap.is_found_by(needle))
        || result
            .source
            .index(symbol)
            .is_some_and(|index| index.is_found_by(needle))
}

/// Whether `needle` is a word of `text`, or several of its words in a row.
fn has_words(text: &str, needle: &str) -> bool {
    let words: Vec<String> = text.split_whitespace().map(normalize).collect();
    (0..words.len()).any(|start| {
        let mut run = String::new();
        words[start..].iter().any(|word| {
            run.push_str(word);
            run == needle
        })
    })
}

/// The name of the other side of a currency pair, which is as much the market as the first.
fn other_name(result: &SearchResult) -> Option<&str> {
    result
        .names
        .quote
        .as_deref()
        .filter(|_| Filed::of(result.source) == Some(Filed::Currencies))
}

/// Whether a venue's market is described by `needle`: whole words of its asset's name or of its
/// company's. A name that only repeats the ticker describes nothing.
fn is_called(result: &SearchResult, needle: &str) -> bool {
    let base = normalize(&result.base_asset());
    !is_long_tail(result)
        && [
            result.names.base.as_deref(),
            other_name(result),
            result.company(),
        ]
        .into_iter()
        .flatten()
        .any(|name| normalize(name) != base && has_words(name, needle))
}

fn tier(result: &SearchResult, needle: &str) -> u8 {
    let ticker = normalize(result.ticker());
    let base = normalize(&result.base_asset());
    let pair = match &result.quote {
        Some(quote) => format!("{base}{}", normalize(quote)),
        None => ticker.clone(),
    };
    let company = result.company().map(normalize).unwrap_or_default();
    // A coin or a share has no quote; it is priced in dollars. An exchange's own main quote is
    // as much what a ticker alone means there: euros on Bitvavo.
    let main = result
        .quote
        .as_deref()
        .is_none_or(|quote| is_dollar_quote(quote) || is_home_quote(result.source, quote));

    // What the market is called counts like what it is filed as. A token anyone may issue can be
    // called anything, so its name never makes it the market that was asked for.
    let name = result.names.base.as_deref();
    let other_name = other_name(result);
    // Three letters are a ticker being typed unless they are a word of the name: `eur` is not
    // asking for "Europe 50", `oil` is asking for "Brent Crude Oil".
    let named = |name: &str| {
        finds_entry([], name, needle) && (needle.chars().count() > 3 || has_words(name, needle))
    };

    if pair == needle
        || ticker == needle
        || (base == needle && main)
        || is_index_ticker(result, needle)
        || is_whole_company(result, needle)
        || (main && !is_long_tail(result) && name.is_some_and(|name| normalize(name) == needle))
    {
        0
    } else if main && needle.starts_with(&base) && pair.starts_with(needle) {
        1
    } else if base == needle {
        2
    } else if base.starts_with(needle)
        || pair.starts_with(needle)
        || company.starts_with(needle)
        || name.is_some_and(named)
        || other_name.is_some_and(named)
    {
        3
    } else if pair.contains(needle) || ticker.contains(needle) || company.contains(needle) {
        4
    } else {
        5
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource::{
        Alpaca, Binance, Biquote, CoinGecko, Coinbase, DexScreener,
    };
    use degenview_market_core::market::{crypto_cap, index};

    fn binance(base: &str, quote: &str) -> SearchResult {
        SearchResult::new(Binance, format!("{base}{quote}"), format!("{base}{quote}"))
            .pair(base, quote)
    }

    fn coinbase(base: &str, quote: &str) -> SearchResult {
        SearchResult::new(
            Coinbase,
            format!("{base}-{quote}"),
            format!("{base}-{quote}"),
        )
        .pair(base, quote)
    }

    fn symbols(results: &[SearchResult]) -> Vec<&str> {
        results
            .iter()
            .map(|result| result.symbol.as_str())
            .collect()
    }

    #[test]
    fn a_market_called_what_was_typed_leads_one_that_only_spells_like_it() {
        let called = |base: &str, quote: &str, name: &str| {
            let mut hit = binance(base, quote);
            hit.names.base = Some(name.into());
            hit
        };
        let ranked = |hits: Vec<SearchResult>, query: &str| {
            let merged = merge_ranked(vec![hits], query);
            merged.into_iter().map(|hit| hit.symbol).collect::<Vec<_>>()
        };
        let bitcoins = vec![
            called("BITCOINX", "USDT", "Other"),
            called("BCH", "USDT", "Bitcoin Cash"),
            called("BTC", "USDT", "Bitcoin"),
        ];
        let pool = |token: &str| {
            SearchResult::new(DexScreener, format!("{token}/USDC"), token.to_owned())
                .pair(token, "USDC")
        };
        // Anyone's token spelled like the query gives way to the market called it.
        assert_eq!(
            ranked(
                vec![pool("OIL"), called("BCO", "USD", "Brent Crude Oil")],
                "oil"
            ),
            ["BCOUSD", "OIL/USDC"]
        );
        // A name that only repeats the ticker calls nothing.
        assert_eq!(
            ranked(vec![called("DOGE", "TRY", "DOGE"), pool("DOGE")], "doge"),
            ["DOGE/USDC", "DOGETRY"]
        );
        // The company's own share leads the tokens named after it.
        let share = SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL");
        assert_eq!(
            ranked(
                vec![called("AAPLX", "USDT", "Apple xStock"), share],
                "apple"
            ),
            ["AAPL — Apple Inc.", "AAPLXUSDT"]
        );
        let tokenized = called("AAPLON", "USDT", "Apple");
        let share = SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL");
        assert_eq!(
            ranked(vec![tokenized, share], "apple"),
            ["AAPL — Apple Inc.", "AAPLONUSDT"]
        );
        let yen = |base: &str| {
            let mut pair = SearchResult::new(Biquote, format!("{base}JPY"), format!("{base}JPY"))
                .pair(base, "JPY");
            pair.names.quote = Some("Japanese Yen".into());
            pair
        };
        assert_eq!(
            ranked(vec![yen("HKD"), yen("USD")], "yen"),
            ["USDJPY", "HKDJPY"]
        );
        assert_eq!(
            ranked(bitcoins, "bitcoin"),
            ["BTCUSDT", "BITCOINXUSDT", "BCHUSDT"]
        );
        let oil = vec![
            called("TOILET", "USDT", "Other"),
            called("BCO", "USD", "Brent Crude Oil"),
        ];
        assert_eq!(ranked(oil, "oil"), ["BCOUSD", "TOILETUSDT"]);
    }

    #[test]
    fn a_crypto_market_cap_typed_by_its_ticker_leads_the_markets_that_carry_the_name() {
        let cap = |symbol: &str, name: &str| {
            SearchResult::new(
                DataSource::CryptoCap,
                format!("{symbol} — {name}"),
                symbol.to_owned(),
            )
        };
        // A perpetual that carries the name is no spot pair of a coin.
        let perpetual =
            SearchResult::new(Binance, "TOTALUSDT.P", "TOTALUSDT.P").pair("TOTAL", "USDT");
        let hits = || {
            vec![
                vec![perpetual.clone()],
                vec![
                    cap("TOTAL2", "Crypto Total Market Cap Excluding BTC"),
                    cap("TOTAL", "Crypto Total Market Cap"),
                ],
            ]
        };
        let results = merge_ranked(hits(), "total");
        assert_eq!(results[0].full_symbol, "TOTAL");
        assert_eq!(results[0].source, DataSource::CryptoCap);
        // Its other tickers lead too, and a longer ticker follows the exact one.
        assert_eq!(
            rank_results(vec![cap("TOTAL2", "x"), cap("TOTAL", "y")], "total")[0].full_symbol,
            "TOTAL"
        );
        let dominance = cap("BTC.D", "Bitcoin Dominance");
        for query in ["btc.d", "BTCD", "btc d"] {
            let results = merge_ranked(
                vec![vec![binance("BTC", "USDT")], vec![dominance.clone()]],
                query,
            );
            assert_eq!(results[0].full_symbol, "BTC.D", "{query}");
        }
        // Typing the coin finds its dollar markets first, then the dominance.
        let results = merge_ranked(vec![vec![binance("BTC", "USDT")], vec![dominance]], "btc");
        assert_eq!(results[0].full_symbol, "BTCUSDT");
    }

    /// A pool of a token on DEXScreener: `TOTAL/USDC`, its address the id.
    fn pool(base: &str, quote: &str) -> SearchResult {
        SearchResult::new(DexScreener, format!("{base}/{quote}"), "0xpool").pair(base, quote)
    }

    fn cap(symbol: &str, name: &str) -> SearchResult {
        SearchResult::new(
            DataSource::CryptoCap,
            format!("{symbol} — {name}"),
            symbol.to_owned(),
        )
    }

    /// The hits in the order the providers are asked: the exchanges, the market caps, then the
    /// pools and coins of anyone's token.
    fn asked(
        binance_hits: Vec<SearchResult>,
        caps: &[SearchResult],
        pools: Vec<SearchResult>,
    ) -> Vec<Vec<SearchResult>> {
        vec![binance_hits, caps.to_vec(), pools, Vec::new()]
    }

    #[test]
    fn a_crypto_market_cap_outranks_the_tokens_that_carry_its_name_on_a_dex() {
        let total = cap("TOTAL", "Crypto Total Market Cap");
        let total2 = cap("TOTAL2", "Crypto Total Market Cap Excluding BTC");
        let btcd = cap("BTC.D", "Bitcoin Dominance");
        let tether = cap("USDT.D", "Tether Dominance");
        let caps = [total.clone(), total2.clone(), btcd.clone(), tether.clone()];
        let top = |query: &str, pools: Vec<SearchResult>| {
            merge_ranked(asked(Vec::new(), &caps, pools), query)
                .into_iter()
                .map(|hit| (hit.source, hit.full_symbol))
                .collect::<Vec<_>>()
        };
        // A pool of a token called `TOTAL`, dollars on one side: a coin's market on any exchange
        // would lead, a DEX's does not.
        let first = top("total", vec![pool("TOTAL", "USDC"), pool("TOTAL", "WETH")]);
        assert_eq!(first[0], (DataSource::CryptoCap, "TOTAL".to_owned()));
        let at = |hits: &[(DataSource, String)], source| {
            hits.iter().position(|hit| hit.0 == source).unwrap()
        };
        assert!(at(&first, DataSource::CryptoCap) < at(&first, DexScreener));
        // `BTCD`, the other name of a dominance, and a token called that.
        let btc_d = top("btcd", vec![pool("BTCD", "USDC")]);
        assert_eq!(btc_d[0], (DataSource::CryptoCap, "BTC.D".to_owned()));
        let btc_d = top("btc.d", vec![pool("BTC.D", "WETH")]);
        assert_eq!(btc_d[0], (DataSource::CryptoCap, "BTC.D".to_owned()));
        // A word of a name, and a token with that exact name.
        let tether = top("tether", vec![pool("TETHER", "USDC")]);
        assert_eq!(tether[0], (DataSource::CryptoCap, "USDT.D".to_owned()));
        // The start of a ticker: `TOTAL2` before a token called `TOTAL2X`.
        let total2 = top("total2", vec![pool("TOTAL2X", "USDC")]);
        assert_eq!(total2[0], (DataSource::CryptoCap, "TOTAL2".to_owned()));
    }

    #[test]
    fn a_catalog_index_found_by_a_word_of_its_name_outranks_every_long_tail_token() {
        let gecko = |ticker: &str, id: &str| SearchResult::new(CoinGecko, ticker.to_owned(), id);
        for (query, tokens, found) in [
            (
                "dominance",
                vec![pool("DOMINANCE", "USDC"), pool("DOMINANCE", "WETH")],
                3,
            ),
            ("dominance", vec![gecko("DOMINANCE", "dominance-coin")], 3),
            (
                "market cap",
                vec![pool("MARKETCAP", "USDC"), gecko("MARKETCAP", "market-cap")],
                3,
            ),
            (
                "tether",
                vec![pool("TETHER", "USDC"), gecko("TETHER", "tether")],
                1,
            ),
            (
                "bitcoin dominance",
                vec![pool("BITCOINDOMINANCE", "USDC")],
                1,
            ),
            ("dominance coin", vec![pool("DOMINANCE COIN", "USDC")], 0),
        ] {
            // What the venue answers: the indices that the query finds, in the table's order.
            let caps: Vec<SearchResult> = crypto_cap::matching(query)
                .map(|index| cap(index.symbol, index.name))
                .collect();
            assert_eq!(caps.len(), found, "{query}");
            // The tokens are asked FIRST here, so only what the hits are can put the indices ahead.
            let ranked = merge_ranked(vec![tokens, caps], query);
            let sources: Vec<DataSource> = ranked.iter().map(|hit| hit.source).collect();
            let indices = sources
                .iter()
                .take_while(|s| **s == DataSource::CryptoCap)
                .count();
            assert_eq!(indices, found, "{query}: {sources:?}");
        }
    }

    #[test]
    fn a_stock_index_found_by_its_name_outranks_the_long_tail_too_and_a_coins_exchange_pair_still_leads()
     {
        let spx = SearchResult::new(DataSource::Yahoo, "^GSPC — S&P 500", "^GSPC");
        let ranked = merge_ranked(vec![vec![pool("SP500", "USDC")], vec![spx]], "s&p 500");
        assert_eq!(ranked[0].source, DataSource::Yahoo);
        // An exchange's pair of the coin leads every long-tail token and any index.
        let ranked = merge_ranked(
            vec![
                vec![binance("ETH", "USDT")],
                vec![cap("ETH.D", "Ethereum Dominance")],
                vec![pool("ETH", "USDC")],
            ],
            "eth",
        );
        let order: Vec<_> = ranked.iter().map(|hit| hit.source).collect();
        assert_eq!(order, [Binance, DataSource::CryptoCap, DexScreener]);
        // Whichever was asked first, the token is behind the index.
        let ranked = merge_ranked(
            vec![
                vec![pool("ETH", "USDC")],
                vec![cap("ETH.D", "Ethereum Dominance")],
            ],
            "eth",
        );
        assert_eq!(ranked[0].source, DataSource::CryptoCap);
    }

    /// A market of a dex someone deployed on Hyperliquid (HIP-3): `para:TOTAL2`, a perpetual.
    fn builder(dex: &str, ticker: &str) -> SearchResult {
        let id = format!("{dex}:{ticker}");
        SearchResult::new(DataSource::Hyperliquid, id.clone(), id)
    }

    /// A perpetual of Hyperliquid's own dex: `BTC`.
    fn hyperliquid(ticker: &str) -> SearchResult {
        SearchResult::new(DataSource::Hyperliquid, ticker, ticker)
    }

    #[test]
    fn a_builder_dexs_market_is_a_market_of_anyones_and_hyperliquids_own_is_not() {
        assert!(is_long_tail(&builder("para", "TOTAL2")));
        assert!(is_long_tail(&builder("xyz", "SP500")));
        assert!(!is_long_tail(&hyperliquid("BTC")));
        assert!(!is_long_tail(&SearchResult::new(
            DataSource::Hyperliquid,
            "PURR/USDC",
            "PURR/USDC"
        )));
        assert!(!is_long_tail(&binance("BTC", "USDT")));
        assert!(is_long_tail(&pool("TOTAL", "USDC")));
    }

    #[test]
    fn a_builder_dexs_market_does_not_stand_between_a_market_cap_and_the_person_typing_its_name() {
        let caps_asked = |query: &str| {
            symbols_of(
                vec![
                    vec![builder("para", "TOTAL2")],
                    caps_found(query),
                    vec![pool("TOTAL", "USDC")],
                ],
                query,
            )
        };
        // As the app asked them, the dex first: its market is behind every cap.
        let ranked = caps_asked("total");
        assert_eq!(ranked[..3], ["TOTAL", "TOTAL2", "TOTAL3"]);
        assert!(
            ranked[3..].contains(&"para:TOTAL2".to_owned()),
            "{ranked:?}"
        );
        // `TOTAL2` is the cap's, first.
        let ranked = caps_asked("total2");
        assert_eq!(ranked[0], "TOTAL2");
        let at = |id: &str| ranked.iter().position(|hit| hit == id).unwrap();
        assert!(at("TOTAL2") < at("para:TOTAL2"), "{ranked:?}");
    }

    #[test]
    fn hyperliquids_own_perpetual_keeps_its_place_before_an_index_that_names_its_coin() {
        let order = symbols_of(
            vec![
                vec![binance("BTC", "USDT")],
                vec![hyperliquid("BTC")],
                caps_found("btc"),
                vec![builder("xyz", "BTC")],
            ],
            "btc",
        );
        let at = |id: &str| order.iter().position(|hit| hit == id).unwrap();
        assert!(at("BTC") < at("BTC.D"), "{order:?}");
        assert!(at("BTCUSDT") < at("BTC.D"), "{order:?}");
        assert!(at("BTC.D") < at("xyz:BTC"), "{order:?}");
    }

    #[test]
    fn a_builder_market_keeps_its_tier_when_the_query_finds_no_catalog_index() {
        // `xyz:SP500` for `xyz` finds no index: it is placed by its tier like any hit.
        let order = symbols_of(
            vec![vec![builder("xyz", "NVDA")], vec![binance("NVDA", "USDT")]],
            "nvda",
        );
        // Both are tier 0: the order they were asked in, the builder market not demoted.
        assert_eq!(order, ["xyz:NVDA", "NVDAUSDT"]);
    }

    fn symbols_of(hits: Vec<Vec<SearchResult>>, query: &str) -> Vec<String> {
        merge_ranked(hits, query)
            .into_iter()
            .map(|hit| hit.full_symbol)
            .collect()
    }

    /// What the venue of the market caps answers to `query`, as the app asks it.
    fn caps_found(query: &str) -> Vec<SearchResult> {
        crypto_cap::matching(query)
            .map(|index| cap(index.symbol, index.name))
            .collect()
    }

    fn yahoo_found(query: &str) -> Vec<SearchResult> {
        index::matching(query)
            .map(|index| {
                SearchResult::new(
                    DataSource::Yahoo,
                    format!("{}{} — {}", index.symbol, "", index.name),
                    index.symbol,
                )
            })
            .collect()
    }

    #[test]
    fn typing_a_coin_lists_its_exchange_pairs_before_the_indices_that_say_its_name_and_those_before_the_tokens()
     {
        let gecko = SearchResult::new(CoinGecko, "BTC", "bitcoin");
        let order = symbols_of(
            vec![
                vec![
                    binance("BTC", "USDT"),
                    binance("BTC", "EUR"),
                    binance("BTC", "TRY"),
                ],
                caps_found("btc"),
                vec![pool("BTC", "USDC")],
                vec![gecko],
            ],
            "btc",
        );
        assert_eq!(
            order,
            [
                "BTCUSDT", "BTCEUR", "BTCTRY", "BTC.D", "TOTAL2", "TOTAL3", "0xpool", "bitcoin"
            ]
        );
        let order = symbols_of(
            vec![
                vec![binance("ETH", "USDT"), binance("ETH", "BTC")],
                caps_found("eth"),
            ],
            "eth",
        );
        // `TOTAL3` is "excluding BTC and ETH": it is found by a word, and ranks as such.
        assert_eq!(order, ["ETHUSDT", "ETHBTC", "ETH.D", "TOTAL3"]);
        // The start of a coin's name does not put its dominance before the coin.
        let order = symbols_of(vec![vec![binance("BTC", "USDT")], caps_found("bt")], "bt");
        assert_eq!(order, ["BTCUSDT", "BTC.D"]);
    }

    #[test]
    fn typing_the_start_of_usd_or_us_leaves_the_dollar_coins_before_the_indices() {
        for query in ["us", "usd"] {
            let order = symbols_of(
                vec![
                    vec![binance("USDC", "USDT")],
                    caps_found(query),
                    yahoo_found(query),
                ],
                query,
            );
            assert_eq!(order[0], "USDCUSDT", "{query}: {order:?}");
            assert_eq!(order[1], "USDT.D", "{query}: {order:?}");
        }
    }

    #[test]
    fn the_inside_of_an_indexs_name_ranks_nothing_before_the_coins_that_begin_with_it() {
        // `one` is in DOW JONES and `comp` begins Composite, which is no reason to list either
        // index above a coin of that name.
        assert!(yahoo_found("one").is_empty());
        let order = symbols_of(
            vec![vec![binance("ONE", "USDT")], yahoo_found("one")],
            "one",
        );
        assert_eq!(order, ["ONEUSDT"]);
        let order = symbols_of(
            vec![
                vec![binance("COMP", "USDT"), binance("COMP", "BTC")],
                yahoo_found("comp"),
                vec![pool("COMP", "WETH")],
            ],
            "comp",
        );
        assert_eq!(order[..2], ["COMPUSDT", "COMPBTC"]);
        assert_eq!(order.last().map(String::as_str), Some("0xpool"));
        assert!(order.iter().any(|symbol| symbol == "^IXIC"));
    }

    #[test]
    fn a_dex_pool_is_no_coin_pair_that_ranks_before_an_index_or_a_share() {
        // The pool of a token called AAPL leaves the share first, as nothing of that name does.
        let aapl = SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL");
        let hits = merge_ranked(vec![vec![pool("AAPL", "USDC")], vec![aapl]], "aapl");
        assert_eq!(hits[0].source, Alpaca);
        // A coin that an exchange lists still keeps its ticker before the share's.
        let hits = merge_ranked(
            vec![
                vec![binance("AAPL", "USDT")],
                vec![SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL")],
            ],
            "aapl",
        );
        assert_eq!(hits[0].source, Binance);
    }

    #[test]
    fn typing_a_coin_still_lists_its_dollar_markets_before_the_dominance_that_carries_its_name() {
        let btcd = cap("BTC.D", "Bitcoin Dominance");
        let total2 = cap("TOTAL2", "Crypto Total Market Cap Excluding BTC");
        let hits = merge_ranked(
            asked(
                vec![binance("BTC", "USDT"), binance("BTC", "TRY")],
                &[btcd, total2],
                vec![pool("BTC", "USDC")],
            ),
            "btc",
        );
        let symbols: Vec<String> = hits.iter().map(|hit| hit.full_symbol.clone()).collect();
        assert_eq!(symbols[0], "BTCUSDT");
        // The dollar markets of the coin, whoever lists them, come before its other quotes.
        let at = |name: &str| symbols.iter().position(|symbol| symbol == name).unwrap();
        assert!(at("BTCUSDT") < at("BTCTRY"));
    }

    #[test]
    fn the_asset_in_dollars_comes_before_odd_quotes_and_lookalikes() {
        let results = merge_ranked(
            vec![
                vec![
                    binance("ABTC", "USDT"),
                    binance("BTC", "TRY"),
                    binance("BTC", "EUR"),
                    binance("BTC", "USDC"),
                    binance("BTC", "USDT"),
                    binance("BTCB", "USDT"),
                ],
                vec![coinbase("BTC", "EUR"), coinbase("BTC", "USD")],
            ],
            "btc",
        );
        assert_eq!(
            symbols(&results),
            [
                "BTCUSDT", "BTCUSDC", "BTC-USD", "BTCTRY", "BTCEUR", "BTC-EUR", "BTCBUSDT",
                "ABTCUSDT"
            ]
        );
    }

    #[test]
    fn a_perpetual_follows_its_pair_before_the_next_quote() {
        let perp = |base: &str, quote: &str| {
            let symbol = format!("{base}{quote}.P");
            SearchResult::new(Binance, symbol.clone(), symbol).pair(base, quote)
        };
        let results = merge_ranked(
            vec![vec![
                perp("BTC", "USDC"),
                perp("BTC", "USDT"),
                binance("BTC", "USDC"),
                binance("BTC", "USDT"),
            ]],
            "btc",
        );
        assert_eq!(
            symbols(&results),
            ["BTCUSDT", "BTCUSDT.P", "BTCUSDC", "BTCUSDC.P"]
        );
    }

    #[test]
    fn every_spelling_of_a_market_finds_the_same_markets() {
        let hits = || {
            vec![
                vec![binance("BTC", "TRY"), binance("BTC", "USDT")],
                vec![coinbase("BTC", "USD"), coinbase("BTC", "EUR")],
            ]
        };
        for query in ["BTCUSD", "btc/usd", "BTC-USD", "btc usd"] {
            let results = merge_ranked(hits(), query);
            let top: Vec<&str> = symbols(&results).into_iter().take(2).collect();
            // The exact market leads, then its dollar lookalikes; the odd quotes trail.
            let expected = ["BTC-USD", "BTCUSDT"];
            assert_eq!(top, expected, "{query}");
        }
    }

    #[test]
    fn an_exact_market_beats_the_asset_in_a_better_quote() {
        let results = rank_results(
            vec![binance("BTC", "USDT"), binance("BTC", "EUR")],
            "btceur",
        );
        assert_eq!(symbols(&results), ["BTCEUR", "BTCUSDT"]);
    }

    #[test]
    fn exchanges_keep_the_order_they_were_asked_in_within_a_tier() {
        let results = merge_ranked(
            vec![vec![coinbase("ETH", "USD")], vec![binance("ETH", "USDT")]],
            "eth",
        );
        assert_eq!(symbols(&results), ["ETH-USD", "ETHUSDT"]);
    }

    #[test]
    fn a_coin_ranks_with_the_dollar_markets_and_a_share_with_its_ticker_leads() {
        let gecko = SearchResult::new(CoinGecko, "BTC", "bitcoin");
        let share = SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL");
        let results = merge_ranked(
            vec![
                vec![binance("BTC", "TRY"), binance("BTC", "USDT")],
                vec![gecko],
            ],
            "btc",
        );
        assert_eq!(symbols(&results), ["BTCUSDT", "BTC", "BTCTRY"]);

        // Binance lists AAPL as a perpetual only, which is no pair of a coin.
        let perpetual = SearchResult::new(Binance, "AAPLUSDT.P", "AAPLUSDT.P").pair("AAPL", "USDT");
        let results = merge_ranked(vec![vec![perpetual], vec![share]], "aapl");
        // The company, not the perpetual on a Binance market that carries its name.
        assert_eq!(symbols(&results)[0], "AAPL — Apple Inc.");
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn a_company_name_finds_its_shares() {
        let apple = SearchResult::new(Alpaca, "AAPL — Apple Inc.", "AAPL");
        let pineapple = SearchResult::new(Alpaca, "PAPL — Pineapple Holdings", "PAPL");
        let results = rank_results(vec![pineapple, apple], "apple");
        assert_eq!(results[0].full_symbol, "AAPL");
    }

    #[test]
    fn a_dex_pair_in_a_volatile_quote_trails_the_dollar_markets() {
        let dex = |quote: &str| {
            SearchResult::new(DexScreener, format!("PEPE/{quote}"), "0xpair").pair("PEPE", quote)
        };
        let results = rank_results(vec![dex("WETH"), dex("USDC")], "pepe");
        assert_eq!(symbols(&results), ["PEPE/USDC", "PEPE/WETH"]);
    }

    #[test]
    fn each_exchange_leads_with_its_main_dollar_quote() {
        let results = merge_ranked(
            vec![
                vec![
                    binance("BTC", "USD"),
                    binance("BTC", "USDC"),
                    binance("BTC", "USDT"),
                ],
                vec![coinbase("BTC", "USDT"), coinbase("BTC", "USD")],
            ],
            "btc",
        );
        assert_eq!(
            symbols(&results),
            ["BTCUSDT", "BTCUSD", "BTCUSDC", "BTC-USD", "BTC-USDT"]
        );
    }

    #[test]
    fn an_empty_query_keeps_the_providers_order() {
        let results = merge_ranked(
            vec![vec![binance("ETH", "BTC"), binance("BTC", "USDT")]],
            " ",
        );
        assert_eq!(symbols(&results), ["ETHBTC", "BTCUSDT"]);
    }

    #[test]
    fn a_venue_that_answered_in_its_own_order_keeps_it() {
        let hits = vec![binance("BTC", "TRY"), binance("BTC", "USDT")];
        let results = settle(Found::answered(hits));
        assert_eq!(symbols(&results), ["BTCTRY", "BTCUSDT"]);
    }

    #[test]
    fn hits_are_ranked_by_what_the_venue_looked_for() {
        let hits = || {
            vec![
                binance("WBTC", "USDT"),
                binance("BTC", "EUR"),
                binance("BTC", "USDT"),
            ]
        };
        let results = settle(Found::ranked(hits(), "btc", Cut::All));
        assert_eq!(symbols(&results), ["BTCUSDT", "BTCEUR", "WBTCUSDT"]);
        // Whatever was typed, the hits answer the name the venue matched.
        let results = settle(Found::ranked(hits(), "wbtc", Cut::All));
        assert_eq!(symbols(&results), ["WBTCUSDT", "BTCUSDT", "BTCEUR"]);
    }

    #[test]
    fn an_answered_order_is_cut_where_the_venue_says_without_ranking() {
        let hits = vec![
            binance("BTC", "TRY"),
            binance("BTC", "USDT"),
            binance("BTC", "EUR"),
        ];
        let kept = Found {
            cut: Cut::First(2),
            ..Found::answered(hits)
        };
        assert_eq!(symbols(&settle(kept)), ["BTCTRY", "BTCUSDT"]);
    }

    #[test]
    fn a_search_keeps_the_best_hits_and_the_cut_falls_on_the_worst() {
        let okx = |base: &str, quote: &str| {
            let symbol = format!("{base}-{quote}");
            SearchResult::new(DataSource::Okx, symbol.clone(), symbol).pair(base, quote)
        };
        let hits = || vec![okx("BTC", "EUR"), okx("BTC", "USDT"), okx("BTC", "USD")];
        let ranked = |cut| settle(Found::ranked(hits(), "btc", cut));
        // OKX's main dollar quote is USDT.
        assert_eq!(
            symbols(&ranked(Cut::First(20))),
            ["BTC-USDT", "BTC-USD", "BTC-EUR"]
        );
        assert_eq!(symbols(&ranked(Cut::First(2))), ["BTC-USDT", "BTC-USD"]);
        assert!(ranked(Cut::First(0)).is_empty());
    }

    #[test]
    fn the_cut_counts_each_kind_of_market_a_tab_lists_on_its_own() {
        let biquote = |symbol: &str| SearchResult::new(DataSource::Biquote, symbol, symbol);
        let hits = vec![
            biquote("EURUSD"),
            biquote("GBPUSD"),
            biquote("AUDUSD"),
            biquote("DXY"),
            biquote("BTCUSD"),
        ];
        let kept = Found {
            cut: Cut::First(2),
            ..Found::answered(hits)
        };
        // The currencies fill their two; the index and the coin are not crowded out by them.
        assert_eq!(
            symbols(&settle(kept)),
            ["EURUSD", "GBPUSD", "DXY", "BTCUSD"]
        );
    }

    #[test]
    fn the_funds_of_a_stock_venue_are_cut_apart_from_its_shares() {
        let share = |symbol: &str| SearchResult::new(DataSource::Alpaca, symbol, symbol);
        let fund = |symbol: &str| share(symbol).fund(true);
        let hits = vec![
            fund("GLD"),
            fund("GDX"),
            fund("GDXJ"),
            share("NEM"),
            share("GOLD"),
        ];
        let kept = Found {
            cut: Cut::First(2),
            ..Found::answered(hits)
        };
        // The Stocks tab keeps two shares though the funds came first, and the ETFs tab its two.
        assert_eq!(symbols(&settle(kept)), ["GLD", "GDX", "NEM", "GOLD"]);
    }

    #[test]
    fn each_market_keeps_its_own_best_before_they_are_ranked_together() {
        let perp = |base: &str, quote: &str| {
            let symbol = format!("{base}{quote}.P");
            SearchResult::new(Binance, symbol.clone(), symbol).pair(base, quote)
        };
        let hits = vec![
            binance("BTC", "TRY"),
            perp("BTC", "USDT"),
            binance("BTC", "USDT"),
            perp("BTC", "USDC"),
            binance("BTC", "USDC"),
            perp("BTC", "EUR"),
        ];
        // One spot and one perpetual survive, not the two best of all six.
        let results = settle(Found::ranked(hits, "btc", Cut::OfEachMarket(1)));
        assert_eq!(symbols(&results), ["BTCUSDT", "BTCUSDT.P"]);
    }

    #[test]
    fn a_stock_named_exactly_leads_the_crypto_that_carries_its_name_but_a_coin_keeps_its_place() {
        let perpetual = SearchResult::new(Binance, "AAPLUSDT.P", "AAPLUSDT.P").pair("AAPL", "USDT");
        let token = SearchResult::new(CoinGecko, "Apple Token", "apple-token");
        let stock =
            |source, ticker: &str| SearchResult::new(source, format!("{ticker} — Company"), ticker);
        let results = merge_ranked(
            vec![
                vec![perpetual.clone()],
                vec![token.clone()],
                vec![stock(DataSource::Yahoo, "AAPL")],
            ],
            "aapl",
        );
        assert_eq!(results[0].source, DataSource::Yahoo);
        // BTC is a coin before it is a trust's ticker.
        let results = merge_ranked(
            vec![
                vec![binance("BTC", "USDT")],
                vec![stock(DataSource::Yahoo, "BTC")],
            ],
            "btc",
        );
        assert_eq!(results[0].source, Binance);
    }

    #[test]
    fn a_token_with_a_spot_pair_keeps_its_place_before_a_stock_of_the_same_ticker() {
        let antero = SearchResult::new(DataSource::Yahoo, "AR — Antero Resources", "AR");
        let results = merge_ranked(vec![vec![binance("AR", "USDT")], vec![antero]], "ar");
        assert_eq!(results[0].source, Binance);
    }

    /// Yahoo's list answers `SPX` with `^GSPC`, whose own id says nothing of it.
    #[test]
    fn an_index_leads_for_the_ticker_people_know_it_by() {
        let other = SearchResult::new(DataSource::Yahoo, "SPXU — ProShares", "SPXU");
        let index = SearchResult::new(DataSource::Yahoo, "^GSPC — S&P 500", "^GSPC");
        let ranked = rank_results(vec![other, index], "spx");
        assert_eq!(ranked[0].full_symbol, "^GSPC");
    }
}
