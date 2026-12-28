//! Symbol search: `v1/finance/search?q=` answers `{"quotes":[{"symbol","shortname","longname",
//! "quoteType","exchange"}]}`. US stocks and ETFs plus the supported listings abroad
//! ([`degenview_market_core::market::yahoo_listing`]) are kept from it. The indices, futures and
//! currency pairs are not asked for: they are the venue's own lists
//! ([`degenview_market_core::market::index`], [`degenview_market_core::market::contract`]), which
//! know the tickers Yahoo's search does not (`SPX` is `^GSPC`, `GOLD` is `GC=F`). Nor is an option
//! contract typed whole (`AAPL261218C00200000`): its symbol says what it is. Adapted from
//! yfinance-rs (MIT), see `NOTICE.md`.

use super::Yahoo;
use super::auth::Auth;
use super::wire::{
    LIST_STATUSES, QUOTE_URL, SEARCH_URL, exchange_name, is_charted, is_listed_abroad, is_symbol,
    is_us_stock, json,
};
use crate::error::ProviderError;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, StockListing, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::contract::{self, Contract};
use degenview_market_core::market::egx;
use degenview_market_core::market::index::{self, StockIndex};
use degenview_market_core::market::option::{self, OptionContract};
use degenview_market_core::market::yahoo_listing;
use serde_json::Value;
use std::collections::HashSet;

/// How many hits one search asks Yahoo for; the app ranks and cuts them.
const HITS: usize = 30;

impl SymbolSearch for Yahoo {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Found::none());
        }
        let mut found = self.known_tickers(query);
        found.hits.extend(self.search_listed(query)?);
        Ok(found)
    }

    /// The indices, futures and currency pairs: their lists are this venue's own, and their candles
    /// do not come through the search, so a search Yahoo refuses (a rate limit) need not hide them.
    fn known_tickers(&self, query: &str) -> Found {
        let query = query.trim();
        if query.is_empty() {
            return Found::none();
        }
        let hits = index::matching(query)
            .map(index_hit)
            .chain(contract::matching(DataSource::Yahoo, query).map(contract_hit))
            .chain(option::parse(query).map(|contract| option_hit(query, &contract)))
            .collect();
        Found::ranked(hits, query.to_uppercase(), Cut::First(HITS))
    }
}

impl Yahoo {
    /// The stocks and ETFs Yahoo's own search answers `query` with.
    fn search_listed(&self, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
        let url = format!(
            "{SEARCH_URL}?q={}&quotesCount={HITS}&newsCount=0&listsCount=0",
            crate::url::encode_component(query)
        );
        let body = self.send(&url, Auth::Crumb, LIST_STATUSES)?;
        let mut hits = parse_hits(&body)?;
        self.keep_confirmed_listings(&mut hits);
        // The EGX catalog: Yahoo's search knows some Cairo tickers by name and others not at all,
        // so a ticker or company in the catalog is always a hit.
        for equity in egx::equities_matching(query) {
            if hits.iter().any(|hit| {
                hit.source == DataSource::Yahoo
                    && hit.full_symbol.eq_ignore_ascii_case(equity.symbol)
            }) {
                continue;
            }
            let label = format!("{}{NAME_SEPARATOR}{}", equity.symbol, equity.name);
            hits.push(SearchResult::new(DataSource::Yahoo, label, equity.symbol));
        }
        Ok(hits)
    }

    /// Search names no currency, so a listing abroad is a hit only on its suffix. Its quote does:
    /// the ones that Yahoo prices in another currency than the suffix's (a dollar fund on a
    /// supported exchange) cannot be charted, and are dropped here rather than offered and refused.
    /// With no answer (a rate limit, a network failure) they are kept as they came: the chart
    /// checks the currency again, and a hiccup must not hide every listing abroad.
    fn keep_confirmed_listings(&self, hits: &mut Vec<SearchResult>) {
        let foreign: Vec<String> = hits
            .iter()
            .filter(|hit| is_foreign_listing(&hit.full_symbol))
            .map(|hit| crate::url::encode_component(&hit.full_symbol))
            .collect();
        if foreign.is_empty() {
            return;
        }
        let url = format!("{QUOTE_URL}?symbols={}", foreign.join(","));
        let confirmed = self
            .send(&url, Auth::Crumb, LIST_STATUSES)
            .ok()
            .and_then(|body| confirmed_symbols(&body).ok());
        retain_confirmed(hits, confirmed.as_ref());
    }

    /// What Yahoo lists `ticker` as, for a chart's header: the company and, for US listings, the
    /// exchange as TradingView names it. `None` for a ticker outside the supported stock and ETF set.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let ticker = ticker.trim();
        if !is_symbol(ticker) {
            return Ok(None);
        }
        // An EGX listing in the catalog is named without a request, like a known index.
        if let Some(equity) = egx::equity_for_listing(DataSource::Yahoo, ticker) {
            return Ok(Some(StockListing {
                company: equity.name.to_owned(),
                exchange: Some("EGX".to_owned()),
            }));
        }
        // An index, a future or a currency pair is named by its list, an option by its symbol,
        // and none of them is listed on an exchange of its own.
        let named = index::find(ticker)
            .map(|index| index.name.to_owned())
            .or_else(|| {
                contract::find(DataSource::Yahoo, ticker).map(|contract| contract.name.to_owned())
            })
            .or_else(|| option::parse(ticker).map(|contract| contract.name()));
        if let Some(company) = named {
            return Ok(Some(StockListing {
                company,
                exchange: None,
            }));
        }
        let url = format!(
            "{SEARCH_URL}?q={}&quotesCount=10&newsCount=0&listsCount=0",
            crate::url::encode_component(ticker)
        );
        let body = self.send(&url, Auth::Crumb, LIST_STATUSES)?;
        parse_listing(&body, ticker)
    }
}

/// Whether `symbol` is a listing outside the US that the venue charts: a suffix, not a US share
/// class (`BRK.B`).
fn is_foreign_listing(symbol: &str) -> bool {
    yahoo_listing::find(symbol).is_some()
}

/// `hits` without the listings abroad that `confirmed` (what Yahoo answered, `None` for no
/// answer) does not hold.
fn retain_confirmed(hits: &mut Vec<SearchResult>, confirmed: Option<&HashSet<String>>) {
    let Some(confirmed) = confirmed else {
        return;
    };
    hits.retain(|hit| {
        !is_foreign_listing(&hit.full_symbol) || confirmed.contains(&hit.full_symbol)
    });
}

/// The symbols of a quote answer that are charted as Yahoo describes them, with the currency it
/// quotes them in.
fn confirmed_symbols(body: &str) -> Result<HashSet<String>, ProviderError> {
    let value = json(body)?;
    let results = value
        .pointer("/quoteResponse/result")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no quote result"))?;
    Ok(results
        .iter()
        .filter_map(|entry| {
            let text = |name: &str| entry.get(name).and_then(Value::as_str);
            let symbol = text("symbol")?;
            // A quote with no currency confirms nothing.
            text("currency")?;
            is_charted(
                symbol,
                text("exchange"),
                text("quoteType"),
                text("currency"),
            )
            .then(|| symbol.to_uppercase())
        })
        .collect())
}

/// A listed index as a hit, named as stocks are: `^GSPC — S&P 500`.
fn index_hit(index: &StockIndex) -> SearchResult {
    SearchResult::new(
        DataSource::Yahoo,
        format!("{}{NAME_SEPARATOR}{}", index.symbol, index.name),
        index.symbol,
    )
}

/// A listed future or currency pair as a hit: `GC=F — Gold`.
fn contract_hit(contract: &Contract) -> SearchResult {
    SearchResult::new(
        DataSource::Yahoo,
        format!("{}{NAME_SEPARATOR}{}", contract.symbol, contract.name),
        contract.symbol,
    )
}

/// An option contract as a hit: `AAPL261218C00200000 — AAPL Dec 18 2026 200 Call`.
fn option_hit(symbol: &str, contract: &OptionContract) -> SearchResult {
    let symbol = symbol.to_uppercase();
    SearchResult::new(
        DataSource::Yahoo,
        format!("{symbol}{NAME_SEPARATOR}{}", contract.name()),
        symbol,
    )
}

fn parse_listing(body: &str, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
    let value = json(body)?;
    let quotes = value
        .get("quotes")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no quotes"))?;
    Ok(quotes.iter().find_map(|quote| {
        let text = |name: &str| quote.get(name).and_then(Value::as_str).map(str::trim);
        if !text("symbol")?.eq_ignore_ascii_case(ticker) {
            return None;
        }
        let us_listing = is_us_stock(text("exchange"), text("quoteType"), Some("USD"));
        if !us_listing && !is_listed_abroad(ticker, text("quoteType"), text("currency")) {
            return None;
        }
        let name = text("longname")
            .or_else(|| text("shortname"))
            .filter(|name| !name.is_empty())?;
        Some(StockListing {
            company: company_name(name),
            exchange: if us_listing {
                text("exchange").map(exchange_name)
            } else {
                yahoo_listing::find(ticker).and_then(|listing| listing.exchange)
            }
            .map(str::to_owned),
        })
    }))
}

fn parse_hits(body: &str) -> Result<Vec<SearchResult>, ProviderError> {
    let value = json(body)?;
    let quotes = value
        .get("quotes")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no quotes"))?;
    Ok(quotes.iter().filter_map(hit).collect())
}

/// A supported equity or ETF with a ticker, named by its long name, else its short.
fn hit(quote: &Value) -> Option<SearchResult> {
    let text = |name: &str| quote.get(name).and_then(Value::as_str).map(str::trim);
    let symbol = text("symbol").filter(|symbol| is_symbol(symbol))?;
    // The chart validates any currency Yahoo includes in the search result.
    if !(is_us_stock(text("exchange"), text("quoteType"), Some("USD"))
        || is_listed_abroad(symbol, text("quoteType"), text("currency")))
    {
        return None;
    }
    let symbol = symbol.to_uppercase();
    let label = match text("longname")
        .or_else(|| text("shortname"))
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{symbol}{NAME_SEPARATOR}{name}"),
        None => symbol.clone(),
    };
    Some(SearchResult::new(DataSource::Yahoo, label, symbol).fund(text("quoteType") == Some("ETF")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::yahoo::tests::{SEARCH, venue};

    #[test]
    fn only_us_stocks_and_etfs_are_hits_named_by_their_company() {
        let hits = parse_hits(SEARCH).expect("hits");
        let labels: Vec<_> = hits
            .iter()
            .map(|hit| (hit.symbol.as_str(), hit.full_symbol.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                ("AAPL — Apple Inc.", "AAPL"),
                ("SPY — SPDR S&P 500 ETF Trust", "SPY")
            ]
        );
        assert!(hits.iter().all(|hit| hit.source == DataSource::Yahoo));
        // Yahoo's own `quoteType` says which of them is a fund.
        assert_eq!(
            hits.iter().map(|hit| hit.etf).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn a_recognized_foreign_etf_is_a_search_hit_but_a_foreign_share_is_not() {
        let body = r#"{"quotes":[
            {"symbol":"DCAM.PA","shortname":"Ducalion Capital Acquisition","quoteType":"ETF","exchange":"PAR","currency":"EUR"},
            {"symbol":"VOD.L","shortname":"Vodafone Group","quoteType":"EQUITY","exchange":"LSE","currency":"GBP"}]}"#;
        let hits = parse_hits(body).expect("hits");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].full_symbol, "DCAM.PA");
        assert!(hits[0].etf);
    }

    #[test]
    fn a_quote_in_another_currency_than_the_suffixs_confirms_no_listing() {
        let body = r#"{"quoteResponse":{"result":[
            {"symbol":"DCAM.PA","exchange":"PAR","quoteType":"ETF","currency":"EUR"},
            {"symbol":"CSPX.AS","exchange":"AMS","quoteType":"ETF","currency":"USD"},
            {"symbol":"NOCUR.PA","exchange":"PAR","quoteType":"ETF"}]}}"#;
        let confirmed = confirmed_symbols(body).expect("quotes");
        assert!(confirmed.contains("DCAM.PA"));
        assert!(!confirmed.contains("CSPX.AS"));
        assert!(!confirmed.contains("NOCUR.PA"));
        let hit = |symbol: &str| SearchResult::new(DataSource::Yahoo, symbol.to_owned(), symbol);
        let mut hits = vec![hit("AAPL"), hit("DCAM.PA"), hit("CSPX.AS")];
        retain_confirmed(&mut hits, None);
        assert_eq!(hits.len(), 3, "no answer hides nothing");
        retain_confirmed(&mut hits, Some(&confirmed));
        let kept: Vec<_> = hits.iter().map(|hit| hit.full_symbol.as_str()).collect();
        assert_eq!(kept, ["AAPL", "DCAM.PA"]);
        assert!(is_foreign_listing("DCAM.PA"));
        assert!(!is_foreign_listing("BRK.B"));
    }

    /// As Yahoo answered `RY.TO`, `VDY` and `RY` on 2026-12-10: search names no currency, and the
    /// listings on exchanges the app does not know are left out.
    #[test]
    fn toronto_shares_and_etfs_are_hits_with_their_exchange() {
        let body = r#"{"quotes":[
            {"symbol":"RY.TO","longname":"Royal Bank of Canada","quoteType":"EQUITY","exchange":"TOR"},
            {"symbol":"VDY.TO","longname":"Vanguard FTSE Canadian High Dividend Yield Index ETF","quoteType":"ETF","exchange":"TOR"},
            {"symbol":"VML.V","shortname":"Viscount Mining Corp.","quoteType":"EQUITY","exchange":"VAN"},
            {"symbol":"VDY.NE","shortname":"VANGUARD FTSE CANADIAN HIGH DIV","quoteType":"ETF","exchange":"NEO"},
            {"symbol":"VDY.DU","shortname":"OneSpan Inc","quoteType":"EQUITY","exchange":"DUS"}]}"#;
        let hits = parse_hits(body).expect("hits");
        let symbols: Vec<_> = hits.iter().map(|hit| hit.full_symbol.as_str()).collect();
        assert_eq!(symbols, ["RY.TO", "VDY.TO", "VML.V"]);
        let listing = parse_listing(body, "RY.TO")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.company, "Royal Bank of Canada");
        assert_eq!(listing.exchange.as_deref(), Some("TSX"));
        let quotes = r#"{"quoteResponse":{"result":[
            {"symbol":"RY.TO","exchange":"TOR","quoteType":"EQUITY","currency":"CAD"},
            {"symbol":"DLR-U.TO","exchange":"TOR","quoteType":"ETF","currency":"USD"}]}}"#;
        let confirmed = confirmed_symbols(quotes).expect("quotes");
        assert_eq!(confirmed.len(), 2);
    }

    /// As Yahoo answered `2222.SR`, `aramco` and its quote on 2026-12-15: exchange `SAU`, riyals.
    #[test]
    fn saudi_shares_are_hits_with_their_exchange_when_their_currency_agrees() {
        let body = r#"{"quotes":[
            {"symbol":"2222.SR","longname":"Saudi Arabian Oil Company","shortname":"Saudi Arabian Oil Co.","quoteType":"EQUITY","exchange":"SAU"},
            {"symbol":"2223.SR","shortname":"LUBEREF","quoteType":"EQUITY","exchange":"SAU"},
            {"symbol":"2222.SR.X","shortname":"Not a listing","quoteType":"EQUITY","exchange":"SAU"}]}"#;
        let hits = parse_hits(body).expect("hits");
        let symbols: Vec<_> = hits.iter().map(|hit| hit.full_symbol.as_str()).collect();
        assert_eq!(symbols, ["2222.SR", "2223.SR"]);
        let listing = parse_listing(body, "2222.SR")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.company, "Saudi Arabian Oil Company");
        assert_eq!(listing.exchange.as_deref(), Some("TADAWUL"));
        assert!(is_foreign_listing("2222.SR"));
        let quotes = r#"{"quoteResponse":{"result":[
            {"symbol":"2222.SR","exchange":"SAU","quoteType":"EQUITY","currency":"SAR"},
            {"symbol":"2223.SR","exchange":"SAU","quoteType":"EQUITY","currency":"USD"}]}}"#;
        let confirmed = confirmed_symbols(quotes).expect("quotes");
        assert!(confirmed.contains("2222.SR") && !confirmed.contains("2223.SR"));
    }

    /// As Yahoo answered `ECOPETROL.CL` and its quote on 2026-12-17: exchange `BVC`, equity, pesos.
    #[test]
    fn colombian_shares_are_hits_with_their_exchange_when_their_currency_agrees() {
        let body = r#"{"quotes":[
            {"symbol":"ECOPETROL.CL","shortname":"ECOPETROL SA","longname":"Ecopetrol S.A.","quoteType":"EQUITY","exchange":"BVC"},
            {"symbol":"BVC.CL","shortname":"BOLSA DE VALORES DE COLOMBIA SA","quoteType":"EQUITY","exchange":"BVC"},
            {"symbol":"ECOPETROL.CL.X","shortname":"Not a listing","quoteType":"EQUITY","exchange":"BVC"}]}"#;
        let hits = parse_hits(body).expect("hits");
        let symbols: Vec<_> = hits.iter().map(|hit| hit.full_symbol.as_str()).collect();
        assert_eq!(symbols, ["ECOPETROL.CL", "BVC.CL"]);
        let listing = parse_listing(body, "ECOPETROL.CL")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.exchange.as_deref(), Some("BVC"));
        assert!(is_foreign_listing("ECOPETROL.CL"));
        let quotes = r#"{"quoteResponse":{"result":[
            {"symbol":"ECOPETROL.CL","exchange":"BVC","quoteType":"EQUITY","currency":"COP"},
            {"symbol":"BVC.CL","exchange":"BVC","quoteType":"EQUITY","currency":"USD"}]}}"#;
        let confirmed = confirmed_symbols(quotes).expect("quotes");
        assert!(confirmed.contains("ECOPETROL.CL") && !confirmed.contains("BVC.CL"));
    }

    #[test]
    fn a_stock_is_a_hit_whichever_code_yahoo_gives_its_exchange() {
        // As some of Yahoo's servers answer: Nasdaq as `NAS`, the NYSE as `NYSE`.
        let body = r#"{"quotes":[
            {"exchange":"NAS","shortname":"Costco Wholesale Corp","quoteType":"EQUITY","symbol":"COST","longname":"Costco Wholesale Corporation"},
            {"exchange":"NYSE","shortname":"Costamare Inc","quoteType":"EQUITY","symbol":"CMRE"},
            {"exchange":"MEX","shortname":"Costco Wholesale Corp","quoteType":"EQUITY","symbol":"COST.MX"}]}"#;
        let hits: Vec<_> = parse_hits(body)
            .expect("hits")
            .into_iter()
            .map(|hit| hit.full_symbol)
            .collect();
        assert_eq!(hits, ["COST", "CMRE"]);
        let listing = parse_listing(body, "COST")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.exchange.as_deref(), Some("NASDAQ"));
    }

    #[test]
    fn a_search_is_one_request_with_the_text_escaped_and_ranked_by_the_app() {
        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", SEARCH);
        let found = venue(&rig).search_tickers("  apple inc ").expect("found");
        assert_eq!(
            found.order,
            crate::venue::search::Order::ranked("APPLE INC")
        );
        assert_eq!(found.cut, Cut::First(HITS));
        let sent = rig.http.sent();
        assert_eq!(
            sent[0].url,
            "https://query2.finance.yahoo.com/v1/finance/search?q=apple%20inc&quotesCount=30&newsCount=0&listsCount=0"
        );
        assert!(
            venue(&rig)
                .search_tickers("   ")
                .expect("none")
                .hits
                .is_empty()
        );
    }

    #[test]
    fn an_index_is_found_by_a_ticker_yahoos_own_search_does_not_know() {
        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
        let found = venue(&rig).search_tickers("spx").expect("found");
        let hits: Vec<_> = found
            .hits
            .iter()
            .map(|hit| (hit.symbol.as_str(), hit.full_symbol.as_str()))
            .collect();
        assert_eq!(hits, [("^GSPC — S&P 500", "^GSPC")]);
    }

    #[test]
    fn a_search_yahoo_refuses_fails_and_still_knows_the_indices() {
        let rig = Rig::new();
        rig.http.on_raw("/v1/finance/search?", 429, "", &[]);
        // The refusal is told even where an index matches: `dow` also names a stock.
        assert!(
            venue(&rig)
                .search_tickers("spx")
                .unwrap_err()
                .is_rate_limited()
        );
        let known = venue(&rig).known_tickers(" spx ");
        assert_eq!(known.hits.len(), 1);
        assert_eq!(known.hits[0].full_symbol, "^GSPC");
        assert!(venue(&rig).known_tickers("apple").hits.is_empty());
        assert!(venue(&rig).known_tickers("  ").hits.is_empty());
    }

    #[test]
    fn an_index_is_named_without_a_request() {
        let rig = Rig::new();
        let listing = venue(&rig)
            .stock_listing("^gspc")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.company, "S&P 500");
        assert_eq!(listing.exchange, None);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn the_seeded_egx_equities_are_searchable_by_yahoo_symbol_and_company_name() {
        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
        let found = venue(&rig)
            .search_tickers("SWDY.CA")
            .expect("seeded ticker");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].full_symbol, "SWDY.CA");
        assert_eq!(found.hits[0].company(), Some("El Sewedy Electric Company"));

        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
        let yahoo = venue(&rig);
        let found = yahoo
            .search_tickers("El Sewedy Electric")
            .expect("seeded company name");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].full_symbol, "SWDY.CA");
        let listing = yahoo
            .stock_listing("SWDY.CA")
            .expect("seeded listing")
            .expect("a Cairo listing");
        assert_eq!(listing.company, "El Sewedy Electric Company");
        assert_eq!(listing.exchange.as_deref(), Some("EGX"));
    }

    #[test]
    fn an_egx_equity_is_searchable_by_its_common_ticker_without_the_market_suffix() {
        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
        let yahoo = venue(&rig);
        let found = yahoo.search_tickers("ADIB").expect("ADIB search");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].full_symbol, "ADIB.CA");
        assert_eq!(
            found.hits[0].company(),
            Some("Abu Dhabi Islamic Bank - Egypt - S.A.E")
        );
        let listing = yahoo
            .stock_listing("ADIB.CA")
            .expect("ADIB listing")
            .expect("a Cairo listing");
        assert_eq!(listing.exchange.as_deref(), Some("EGX"));
    }

    #[test]
    fn every_active_egx_listing_is_searchable_by_ticker_name_and_isin() {
        for (query, ticker, symbol, company) in [
            ("TAQA", "TAQA", "EGS490S1C014.CA", "TAQA Arabia"),
            ("MNT-Halan", "HALN", "EGS59231C018.CA", "MNT-Halan"),
            ("Banque du Caire", "BQDC", "EGS600K1C019.CA", "Banque du Caire"),
            ("EGS490S1C014", "TAQA", "EGS490S1C014.CA", "TAQA Arabia"),
            (
                "edita",
                "EFID",
                "EGS305I1C011.CA",
                "Edita Food Industries Company (S.A.E)",
            ),
        ] {
            let rig = Rig::new();
            rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
            let yahoo = venue(&rig);
            let found = yahoo.search_tickers(query).expect("EGX search");
            assert!(
                found.hits.iter().any(|hit| {
                    hit.full_symbol == symbol
                        && hit.company() == Some(company)
                        && hit.source == DataSource::Yahoo
                }),
                "{query} -> {ticker}: {:?}",
                found.hits
            );
            // The listing is named from the catalog; the chart asks for the ISIN symbol.
            let listing = yahoo
                .stock_listing(symbol)
                .expect("EGX listing")
                .expect("a Cairo listing");
            assert_eq!(listing.company, company);
            assert_eq!(listing.exchange.as_deref(), Some("EGX"));
            let listed = yahoo
                .stock_listing(&format!("{ticker}.CA"))
                .expect("EGX listing by ticker")
                .expect("a Cairo listing");
            assert_eq!(listed.company, company);
        }
    }

    #[test]
    fn known_egx_indexes_are_searchable_even_when_remote_search_misses_them() {
        let rig = Rig::new();
        rig.http.on("/v1/finance/search?", r#"{"quotes":[]}"#);
        let found = venue(&rig).search_tickers("EGX100").expect("index search");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].full_symbol, "^EGX100EWI.CA");
        assert_eq!(found.hits[0].company(), Some("EGX100 EWI"));
    }

    #[test]
    fn an_egx_quote_in_any_currency_label_still_lists_a_cairo_equity() {
        let body = r#"{"quotes":[
        {"symbol":"COMI.CA","exchange":"CAI","quoteType":"MUTUALFUND",
        "currency":"USD","longname":"Commercial International Bank Egypt (CIB) S.A.E."}]}"#;
        let hits = parse_hits(body).expect("EGX hits");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].full_symbol, "COMI.CA");
        let listing = parse_listing(body, "COMI.CA")
            .expect("listing")
            .expect("CIB listing");
        assert_eq!(listing.exchange.as_deref(), Some("EGX"));
    }

    #[test]
    fn a_ticker_is_listed_as_its_company_on_the_exchange_tradingview_names() {
        let listing = parse_listing(SEARCH, "aapl")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.company, "Apple Inc.");
        assert_eq!(listing.exchange.as_deref(), Some("NASDAQ"));
        let spy = parse_listing(SEARCH, "SPY")
            .expect("answer")
            .expect("listed");
        assert_eq!(spy.exchange.as_deref(), Some("AMEX"));
        // A London listing and an unknown ticker are no listing.
        assert_eq!(parse_listing(SEARCH, "APC.DE").expect("answer"), None);
        assert_eq!(parse_listing(SEARCH, "NOPE").expect("answer"), None);

        let paris = r#"{"quotes":[{"symbol":"DCAM.PA","longname":"Amundi ETF",
        "quoteType":"ETF","exchange":"PAR","currency":"EUR"}]}"#;
        let listing = parse_listing(paris, "DCAM.PA")
            .expect("answer")
            .expect("listed");
        assert_eq!(listing.company, "Amundi ETF");
        assert_eq!(listing.exchange, None);
    }
}
