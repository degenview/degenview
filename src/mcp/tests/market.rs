//! Symbol search, quotes and watchlists over a real loopback socket. Search runs against canned
//! results and quotes against a recorded provider, so nothing here touches the network.

use super::{Harness, call, error_code, rpc, tool_names};
use crate::mcp::state::QuoteAccess;
use crate::model::mcp::Permission;
use crate::service::watchlist_quotes::{
    Config, QuoteProvider, Supply, WatchlistQuoteBook, WatchlistQuoteCoordinator,
};
use degenview_market::error::ProviderError;
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Listing};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const SEARCH: &[Permission] = &[Permission::MarketsRead];
const LISTS: &[Permission] = &[Permission::WatchlistsRead];

/// Prices BTCUSDT and nothing else, like a provider that does not know a symbol.
struct OneMarket;

impl QuoteProvider for OneMarket {
    fn supply(&self, _: degenview_market_core::Listing) -> Supply {
        Supply::Polled
    }

    fn quotes(
        &self,
        _listing: Listing,
        requests: &[QuoteRequest],
    ) -> Result<Outcome, ProviderError> {
        let quotes: HashMap<String, SourceQuote> = requests
            .iter()
            .filter(|request| request.symbol.as_str() == "BTCUSDT")
            .map(|request| {
                (
                    request.symbol.as_str().to_owned(),
                    SourceQuote {
                        price: 64_250.5,
                        previous_day_price: Some(63_000.0),
                        volume_24h: Some(1.5e9),
                        volume_kind: Some(
                            degenview_market_core::market::quote::VolumeKind::QuoteCurrency,
                        ),
                        timestamp_ms: None,
                        trade_time_unknown: false,
                        feed_delay: None,
                        extended: None,
                        market_closed: false,
                        own: Vec::new(),
                    },
                )
            })
            .collect();
        Ok(Outcome::from_quotes(quotes))
    }

    fn batch_size(&self, _listing: Listing) -> usize {
        usize::MAX
    }

    fn resolve_chain(&self, _source: DataSource, _address: &str) -> Option<String> {
        None
    }
}

/// Answers nothing, after a pause: a quote wait that is still open when a test changes grants.
struct SlowProvider;

impl QuoteProvider for SlowProvider {
    fn supply(&self, _: degenview_market_core::Listing) -> Supply {
        Supply::Polled
    }

    fn quotes(
        &self,
        _listing: Listing,
        _requests: &[QuoteRequest],
    ) -> Result<Outcome, ProviderError> {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        Ok(Outcome::from_quotes(HashMap::new()))
    }

    fn batch_size(&self, _listing: Listing) -> usize {
        usize::MAX
    }

    fn resolve_chain(&self, _source: DataSource, _address: &str) -> Option<String> {
        None
    }
}

/// Binance markets only in the tests that read quotes: a Coinbase market would open the feed's
/// real websocket and be priced from the network.
pub(super) fn feed() -> QuoteAccess {
    let book = WatchlistQuoteBook::default();
    let coordinator = WatchlistQuoteCoordinator::with_provider(
        book.clone(),
        Arc::new(|| {}),
        Arc::new(OneMarket),
        Config {
            poll_interval_ms: 50,
            ..Config::default()
        },
    );
    QuoteAccess { book, coordinator }
}

fn hit(source: DataSource, display: &str, full: &str) -> SearchResult {
    SearchResult {
        etf: false,
        symbol: display.into(),
        full_symbol: full.into(),
        source,
        price: None,
        event: None,
        base: None,
        quote: None,
        names: Default::default(),
    }
}

fn structured(result: &Value) -> &Value {
    assert_eq!(result["isError"], json!(false), "{result}");
    &result["structuredContent"]
}

fn rejected(url: &str, token: &str, name: &str, arguments: Value) -> bool {
    let reply = rpc(
        url,
        Some(token),
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    );
    let json = reply.json();
    json.get("error").is_some() || json["result"]["isError"] == json!(true)
}

#[test]
fn the_new_tools_are_listed_only_for_the_permissions_that_unlock_them() {
    let harness = Harness::start(&[
        ("markets", "m-tok", SEARCH),
        ("lists", "l-tok", LISTS),
        ("write", "w-tok", &[Permission::WatchlistsWrite]),
        ("delete", "d-tok", &[Permission::WatchlistsDelete]),
    ]);
    let url = harness.url();
    assert_eq!(
        tool_names(&url, "m-tok"),
        [
            "degenview_get_economic_events",
            "degenview_get_fear_greed",
            "degenview_get_fundamentals",
            "degenview_get_market_candles",
            "degenview_get_quotes",
            "degenview_search_symbols"
        ]
    );
    assert_eq!(
        tool_names(&url, "l-tok"),
        ["degenview_get_watchlist", "degenview_list_watchlists"]
    );
    assert_eq!(
        tool_names(&url, "w-tok"),
        ["degenview_create_watchlist", "degenview_update_watchlist"]
    );
    assert_eq!(tool_names(&url, "d-tok"), ["degenview_delete_watchlist"]);
}

#[test]
fn a_refused_yahoo_search_reports_it_and_still_lists_the_indices() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness.shared.set_market_search(Arc::new(|source, _| {
        Err(ProviderError::refused(source, "Too Many Requests"))
    }));
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        "degenview_search_symbols",
        json!({"query": "spx", "sources": ["yahoo"]}),
    );
    let found = structured(&result);
    assert_eq!(found["results"][0]["symbol"], "^GSPC", "{found}");
    assert_eq!(found["source_errors"][0]["source"], "yahoo");
}

#[test]
fn search_returns_the_ids_other_tools_take_and_reports_a_failing_provider() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness.shared.set_market_search(Arc::new(|source, query| {
        assert_eq!(query, "btc");
        match source {
            DataSource::Binance => Ok(vec![
                hit(DataSource::Binance, "BTC/USDT", "BTCUSDT"),
                hit(DataSource::Binance, "BTC/USDC", "BTCUSDC"),
                // Not this provider's: never reported under it.
                hit(DataSource::Polymarket, "Will BTC...", "0xabc"),
            ]),
            DataSource::Coinbase => Err(ProviderError::refused(
                DataSource::Coinbase,
                "System is busy",
            )),
            _ => Ok(Vec::new()),
        }
    }));
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        "degenview_search_symbols",
        json!({"query": " btc ", "sources": ["binance", "coinbase", "binance"], "limit": 2}),
    );
    let found = structured(&result);
    assert_eq!(found["query"], "btc");
    let results = found["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{found}");
    assert_eq!(results[0]["source"], "binance");
    assert_eq!(results[0]["symbol"], "BTCUSDT");
    assert_eq!(results[0]["display"], "BTC/USDT");
    assert_eq!(results[0]["instrument"], "BINANCE:BTCUSDT");
    assert_eq!(found["truncated"], false);
    assert_eq!(found["source_errors"][0]["source"], "coinbase");
    assert_eq!(
        found["source_errors"][0]["message"],
        "Coinbase error: System is busy"
    );

    // Fewer than the hits: say so.
    let result = call(
        &url,
        "tok",
        "degenview_search_symbols",
        json!({"query": "btc", "sources": ["binance"], "limit": 1}),
    );
    assert_eq!(structured(&result)["truncated"], true);
}

#[test]
fn bad_search_and_quote_arguments_are_refused() {
    let harness = Harness::start(&[("c", "tok", &[Permission::MarketsRead])]);
    harness.shared.attach_quotes(feed());
    harness
        .shared
        .set_market_search(Arc::new(|_, _| panic!("a refused search must not run")));
    let url = harness.url();
    let search = "degenview_search_symbols";
    for arguments in [
        json!({"query": ""}),
        json!({"query": "   "}),
        json!({"query": "a\nb"}),
        json!({"query": "x".repeat(65)}),
        json!({"query": "btc", "limit": 0}),
        json!({"query": "btc", "limit": 26}),
        json!({"query": "btc", "sources": []}),
        json!({"query": "btc", "sources": ["polymarket"]}),
        json!({"query": "btc", "extra": 1}),
    ] {
        assert!(
            rejected(&url, "tok", search, arguments.clone()),
            "{arguments}"
        );
    }
    let quotes = "degenview_get_quotes";
    let many: Vec<Value> = (0..51)
        .map(|n| json!({"source": "alpaca", "symbol": format!("S{n}")}))
        .collect();
    for arguments in [
        json!({"markets": []}),
        json!({"markets": many}),
        json!({"markets": [{"source": "binance", "symbol": "BTC-USD"}]}),
        json!({"markets": [{"source": "coinbase", "symbol": "BTCUSD"}]}),
        json!({"markets": [{"source": "binance", "symbol": "BTCUSDT"}], "wait_seconds": 16}),
        json!({"markets": [{"source": "binance"}]}),
    ] {
        assert!(
            rejected(&url, "tok", quotes, arguments.clone()),
            "{arguments}"
        );
    }
}

#[test]
fn quotes_come_from_the_live_feed_and_the_demand_ends_with_the_call() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    let access = feed();
    harness.shared.attach_quotes(access.clone());
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        "degenview_get_quotes",
        json!({
            "markets": [
                {"source": "binance", "symbol": "btcusdt"},
                {"source": "binance", "symbol": "ETHUSDT"},
            ],
            "wait_seconds": 1,
        }),
    );
    let quotes = structured(&result);
    let rows = quotes["quotes"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["instrument"], "BINANCE:BTCUSDT");
    assert_eq!(rows[0]["last"], 64_250.5);
    assert_eq!(rows[0]["status"], "live");
    assert_eq!(rows[0]["change_basis"], "rolling_24h");
    assert_eq!(rows[0]["volume_unit"], "quote_currency");
    assert!((rows[0]["change"].as_f64().unwrap() - 1_250.5).abs() < 1e-6);
    // The provider did not know this one: still reported, as unavailable, with its reason, and
    // not left pending since waiting longer will not help.
    assert_eq!(rows[1]["instrument"], "BINANCE:ETHUSDT");
    assert_eq!(rows[1]["last"], Value::Null);
    assert_eq!(rows[1]["status"], "unavailable");
    assert!(rows[1]["note"].is_string(), "{}", rows[1]);
    assert_eq!(quotes["pending"], 0);
    assert!(
        !access.coordinator.has_subscriptions(),
        "the call must not leave its demand on the feed"
    );
}

#[test]
fn quotes_are_unavailable_until_the_app_has_a_feed() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    let result = call(
        &harness.url(),
        "tok",
        "degenview_get_quotes",
        json!({"markets": [{"source": "binance", "symbol": "BTCUSDT"}], "wait_seconds": 0}),
    );
    assert_eq!(error_code(&result), "APP_UNAVAILABLE");
}

#[test]
fn a_watchlist_can_be_created_edited_read_with_quotes_and_deleted() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[
            Permission::WatchlistsRead,
            Permission::WatchlistsWrite,
            Permission::WatchlistsDelete,
            Permission::MarketsRead,
        ],
    )]);
    harness.shared.attach_quotes(feed());
    let url = harness.url();

    let listed = call(&url, "tok", "degenview_list_watchlists", json!({}));
    let lists = structured(&listed)["watchlists"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(lists.len(), 1, "{lists:?}");
    assert_eq!(lists[0]["is_favorites"], true);
    assert_eq!(lists[0]["market_count"], 0);

    let created = call(
        &url,
        "tok",
        "degenview_create_watchlist",
        json!({"name": "  Majors ", "markets": [
            {"source": "binance", "symbol": "BTCUSDT"},
            {"source": "binance", "symbol": "btcusdt"},
        ]}),
    );
    let created = structured(&created);
    assert_eq!(created["status"], "created");
    assert_eq!(created["added"], json!(["BINANCE:BTCUSDT"]));
    assert_eq!(created["watchlist"]["name"], "Majors");
    let id = created["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let updated = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({
            "watchlist_id": id,
            "rename": "Core",
            "add": [
                {"source": "binance", "symbol": "BTCUSDT"},
                {"source": "binance", "symbol": "ETHUSDT"},
            ],
            "remove": [{"source": "binance", "symbol": "SOLUSDT"}],
        }),
    );
    let updated = structured(&updated);
    assert_eq!(updated["status"], "updated");
    assert_eq!(updated["added"], json!(["BINANCE:ETHUSDT"]));
    assert_eq!(updated["already_present"], json!(["BINANCE:BTCUSDT"]));
    assert_eq!(updated["not_present"], json!(["BINANCE:SOLUSDT"]));
    assert_eq!(updated["renamed_to"], "Core");
    assert_eq!(updated["watchlist"]["market_count"], 2);

    // The same request again changes nothing.
    let again = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({"watchlist_id": id, "rename": "Core", "add": [{"source": "binance", "symbol": "BTCUSDT"}]}),
    );
    assert_eq!(structured(&again)["status"], "unchanged");

    let read = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id, "include_quotes": true, "wait_seconds": 1}),
    );
    let read = structured(&read);
    let entries = read["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["kind"], "market");
    assert_eq!(entries[0]["source"], "binance");
    assert_eq!(entries[0]["symbol"], "BTCUSDT");
    assert_eq!(entries[0]["quote"]["last"], 64_250.5);
    assert_eq!(entries[1]["instrument"], "BINANCE:ETHUSDT");
    assert_eq!(entries[1]["quote"]["status"], "unavailable");

    // Without quotes the entries carry none, and paging works.
    let page = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id, "offset": 1, "limit": 1}),
    );
    let page = structured(&page);
    assert_eq!(page["entries"].as_array().unwrap().len(), 1);
    assert_eq!(page["entries"][0]["quote"], Value::Null);
    assert_eq!(page["total_entries"], 2);
    assert_eq!(page["truncated"], false);

    let removed = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({"watchlist_id": id, "remove": [{"source": "binance", "symbol": "BTCUSDT"}]}),
    );
    assert_eq!(structured(&removed)["removed"], json!(["BINANCE:BTCUSDT"]));

    let deleted = call(
        &url,
        "tok",
        "degenview_delete_watchlist",
        json!({"watchlist_id": id}),
    );
    assert_eq!(structured(&deleted)["status"], "deleted");
    let gone = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id}),
    );
    assert_eq!(error_code(&gone), "NOT_FOUND");

    // Favorites stays.
    let favorites = lists[0]["watchlist_id"].as_str().unwrap();
    let refused = call(
        &url,
        "tok",
        "degenview_delete_watchlist",
        json!({"watchlist_id": favorites}),
    );
    assert_eq!(error_code(&refused), "CONFLICT");
}

#[test]
fn a_refused_watchlist_edit_changes_nothing() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[Permission::WatchlistsRead, Permission::WatchlistsWrite],
    )]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_watchlist",
        json!({"name": "Keep", "markets": [{"source": "binance", "symbol": "BTCUSDT"}]}),
    );
    let id = structured(&created)["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The name is refused after the markets were fine: neither the removal nor the add happens.
    let refused = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({
            "watchlist_id": id,
            "rename": "bad\u{7}name",
            "add": [{"source": "binance", "symbol": "ETHUSDT"}],
            "remove": [{"source": "binance", "symbol": "BTCUSDT"}],
        }),
    );
    assert_eq!(error_code(&refused), "INVALID_ARGUMENT");
    let read = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id}),
    );
    let read = structured(&read);
    assert_eq!(read["name"], "Keep");
    assert_eq!(read["market_count"], 1);
    assert_eq!(read["entries"][0]["instrument"], "BINANCE:BTCUSDT");
}

#[test]
fn bad_watchlist_arguments_never_reach_the_app() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[
            Permission::WatchlistsRead,
            Permission::WatchlistsWrite,
            Permission::WatchlistsDelete,
        ],
    )]);
    let url = harness.url();
    let update = "degenview_update_watchlist";
    let btc = json!([{"source": "binance", "symbol": "BTCUSDT"}]);
    for (tool, arguments) in [
        (update, json!({"watchlist_id": "1"})),
        (update, json!({"watchlist_id": "x", "rename": "a"})),
        (
            update,
            json!({"watchlist_id": "1", "add": btc, "remove": btc}),
        ),
        (
            update,
            json!({"watchlist_id": "1", "add": [{"source": "binance", "symbol": "BTC-USD"}]}),
        ),
        (update, json!({"watchlist_id": "1", "rename": ""})),
        ("degenview_create_watchlist", json!({"name": ""})),
        (
            "degenview_create_watchlist",
            json!({"name": "a".repeat(201)}),
        ),
        (
            "degenview_create_watchlist",
            json!({"name": "ok", "markets": [{"source": "kalshi", "symbol": "X"}]}),
        ),
        (
            "degenview_get_watchlist",
            json!({"watchlist_id": "1", "limit": 0}),
        ),
        (
            "degenview_get_watchlist",
            json!({"watchlist_id": "1", "limit": 501}),
        ),
        ("degenview_get_watchlist", json!({"watchlist_id": "-1"})),
        ("degenview_delete_watchlist", json!({"watchlist_id": ""})),
    ] {
        assert!(
            rejected(&url, "tok", tool, arguments.clone()),
            "{tool} {arguments}"
        );
    }
    // Nothing was created by any of them.
    let listed = call(&url, "tok", "degenview_list_watchlists", json!({}));
    assert_eq!(
        structured(&listed)["watchlists"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn each_watchlist_and_market_permission_gates_only_its_own_tools() {
    let harness = Harness::start(&[
        ("read", "read-tok", LISTS),
        ("write", "write-tok", &[Permission::WatchlistsWrite]),
        ("delete", "delete-tok", &[Permission::WatchlistsDelete]),
        ("markets", "markets-tok", SEARCH),
    ]);
    harness.shared.attach_quotes(feed());
    harness
        .shared
        .set_market_search(Arc::new(|_, _| Ok(Vec::new())));
    let url = harness.url();
    let id = "1";
    let tools = [
        (
            "degenview_search_symbols",
            json!({"query": "btc", "sources": ["binance"]}),
            "markets-tok",
        ),
        (
            "degenview_get_quotes",
            json!({"markets": [{"source": "binance", "symbol": "BTCUSDT"}], "wait_seconds": 0}),
            "markets-tok",
        ),
        ("degenview_list_watchlists", json!({}), "read-tok"),
        (
            "degenview_get_watchlist",
            json!({"watchlist_id": id}),
            "read-tok",
        ),
        (
            "degenview_create_watchlist",
            json!({"name": "Mine"}),
            "write-tok",
        ),
        (
            "degenview_update_watchlist",
            json!({"watchlist_id": id, "rename": "Renamed"}),
            "write-tok",
        ),
        (
            "degenview_delete_watchlist",
            json!({"watchlist_id": id}),
            "delete-tok",
        ),
    ];
    for (tool, arguments, owner) in &tools {
        for token in ["read-tok", "write-tok", "delete-tok", "markets-tok"] {
            if token == *owner {
                continue;
            }
            let result = call(&url, token, tool, arguments.clone());
            assert_eq!(
                error_code(&result),
                "PERMISSION_DENIED",
                "{tool} by {token}"
            );
        }
    }
    // Quotes inside a watchlist need both: reading lists alone is refused.
    let result = call(
        &url,
        "read-tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id, "include_quotes": true}),
    );
    assert_eq!(error_code(&result), "PERMISSION_DENIED");
}

#[test]
fn a_watchlist_read_is_refused_if_its_grant_is_revoked_during_the_quote_wait() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[
            Permission::WatchlistsRead,
            Permission::WatchlistsWrite,
            Permission::MarketsRead,
        ],
    )]);
    let book = WatchlistQuoteBook::default();
    harness.shared.attach_quotes(QuoteAccess {
        book: book.clone(),
        coordinator: WatchlistQuoteCoordinator::with_provider(
            book,
            Arc::new(|| {}),
            Arc::new(SlowProvider),
            Config {
                poll_interval_ms: 50,
                ..Config::default()
            },
        ),
    });
    let url = harness.url();
    // The provider takes 1.5 s to answer, so the read is still waiting when the grant goes.
    let created = call(
        &url,
        "tok",
        "degenview_create_watchlist",
        json!({"name": "Waits", "markets": [{"source": "binance", "symbol": "ETHUSDT"}]}),
    );
    let id = structured(&created)["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let reader = {
        let url = url.clone();
        std::thread::spawn(move || {
            call(
                &url,
                "tok",
                "degenview_get_watchlist",
                json!({"watchlist_id": id, "include_quotes": true, "wait_seconds": 3}),
            )
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(400));
    // Lift the lists grant and keep the markets one.
    harness.shared.replace(
        harness.shared.clients(),
        crate::model::mcp::PermissionSet::of(
            Permission::ALL
                .iter()
                .copied()
                .filter(|permission| *permission != Permission::WatchlistsRead),
        ),
    );
    let result = reader.join().unwrap();
    assert_eq!(error_code(&result), "PERMISSION_DENIED", "{result}");
}

#[test]
fn update_watchlist_does_not_claim_to_be_idempotent() {
    // Sections are not deduplicated, so a retry is not harmless and a client must not be told so.
    let harness = Harness::start(&[("w", "tok", &[Permission::WatchlistsWrite])]);
    let reply = rpc(&harness.url(), Some("tok"), "tools/list", json!({}));
    let tools = reply.json()["result"]["tools"].clone();
    let update = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "degenview_update_watchlist")
        .expect("listed");
    assert_eq!(
        update["annotations"]["idempotentHint"],
        json!(false),
        "{update}"
    );
}

fn bar(day: i64, close: f64) -> degenview_market_core::Kline {
    let open_time = 1_760_918_400_000 + day * 86_400_000;
    degenview_market_core::Kline {
        open_time,
        close_time: open_time + 86_399_999,
        open: close - 1.0,
        high: close + 2.0,
        low: close - 3.0,
        close,
        volume: 10.0 + day as f64,
    }
}

#[test]
fn candles_of_any_market_come_from_the_provider_with_no_chart() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let seen = seen.clone();
        harness
            .shared
            .set_candle_fetch(Arc::new(move |source, symbol, timeframe, limit| {
                seen.lock()
                    .unwrap()
                    .push(format!("{source:?} {symbol} {timeframe} {limit}"));
                Ok((0..5).map(|day| bar(day, 100.0 + day as f64)).collect())
            }));
    }
    let result = call(
        &harness.url(),
        "tok",
        "degenview_get_market_candles",
        json!({"source": "binance", "symbol": "btcusdt", "timeframe": "1D", "limit": 3}),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let out = &result["structuredContent"];
    assert_eq!(*seen.lock().unwrap(), ["Binance BTCUSDT 1D 3"]);
    assert_eq!(out["instrument"], "BINANCE:BTCUSDT");
    assert_eq!(out["timeframe"], "1D");
    assert_eq!(
        out["columns"],
        json!(["time", "open", "high", "low", "close", "volume"])
    );
    // The provider gave five; the newest three are returned, oldest first.
    assert_eq!(out["count"], 3);
    assert_eq!(out["bars"][0][4], 102.0);
    assert_eq!(out["bars"][2][4], 104.0);
    assert_eq!(out["summary"]["last_close"], 104.0);
    assert_eq!(out["summary"]["high"], 106.0);
    assert_eq!(out["summary"]["low"], 99.0);
    assert_eq!(out["range"]["to"], "2025-10-24T00:00:00Z");
}

#[test]
fn market_candles_take_any_timeframe_and_name_it_as_the_app_does() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness
        .shared
        .set_candle_fetch(Arc::new(|_, _, timeframe, _| {
            assert_eq!(timeframe.label(), "22m");
            Ok(vec![bar(0, 100.0)])
        }));
    let result = call(
        &harness.url(),
        "tok",
        "degenview_get_market_candles",
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "22m"}),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(result["structuredContent"]["timeframe"], "22m");
}

#[test]
fn a_provider_failure_and_an_empty_answer_are_reported_not_hidden() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    let url = harness.url();
    harness.shared.set_candle_fetch(Arc::new(|_, _, _, _| {
        Err(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "Binance is down",
        ))
    }));
    let args = json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "1H"});
    let failed = call(&url, "tok", "degenview_get_market_candles", args.clone());
    assert_eq!(error_code(&failed), "APP_UNAVAILABLE");
    assert!(
        failed["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("Binance is down")
    );
    harness
        .shared
        .set_candle_fetch(Arc::new(|_, _, _, _| Ok(Vec::new())));
    let empty = call(&url, "tok", "degenview_get_market_candles", args);
    assert_eq!(structured(&empty)["count"], 0);
    assert!(
        structured(&empty)["notes"]
            .to_string()
            .contains("no candles")
    );
}

#[test]
fn bad_candle_requests_never_reach_the_provider() {
    let harness = Harness::start(&[
        ("c", "tok", SEARCH),
        ("n", "n-tok", &[Permission::ChartsRead]),
    ]);
    harness.shared.set_candle_fetch(Arc::new(|_, _, _, _| {
        panic!("a refused request must not fetch")
    }));
    let url = harness.url();
    let tool = "degenview_get_market_candles";
    for arguments in [
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "30s"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "0m"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "2000m"}),
        json!({"source": "binance", "symbol": "BTCUSDT"}),
        json!({"source": "binance", "symbol": "BTC-USD", "timeframe": "1D"}),
        json!({"source": "binance", "symbol": "", "timeframe": "1D"}),
        json!({"source": "polymarket", "symbol": "0xabc", "timeframe": "1D"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "1D", "limit": 0}),
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "1D", "limit": 1001}),
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "1D", "before": "2025-01-01T00:00:00Z"}),
    ] {
        assert!(
            rejected(&url, "tok", tool, arguments.clone()),
            "{arguments}"
        );
    }
    let denied = call(
        &url,
        "n-tok",
        tool,
        json!({"source": "binance", "symbol": "BTCUSDT", "timeframe": "1D"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

/// The index as CoinMarketCap serves it: taken on 2026-11-15, with a daily history that ends the
/// day before (it has no point for today yet), `days` points of it, 10 on the first day and 1 more
/// each day after.
fn fear_greed_reading(days: i64) -> degenview_market_core::market::cmc::LatestReading {
    use degenview_market_core::market::cmc::{Classification, LatestReading};
    const DAY: i64 = 86_400_000;
    let today = 1_794_700_800_000;
    LatestReading {
        value: 56.0,
        taken_ms: today + 8 * 3_600_000,
        classification: Classification::Greed,
        yearly_high: None,
        yearly_low: None,
        altcoin_market_cap: None,
        history: (0..days)
            .map(|day| (today - (days - day) * DAY, 10.0 + day as f64))
            .collect(),
    }
}

#[test]
fn the_fear_and_greed_index_comes_with_its_comparisons_and_the_days_asked_for() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let asked = asked.clone();
        harness
            .shared
            .set_fear_greed_fetch(Arc::new(move |with_history| {
                asked.lock().unwrap().push(with_history);
                Ok(fear_greed_reading(60))
            }));
    }
    let result = call(
        &harness.url(),
        "tok",
        "degenview_get_fear_greed",
        json!({"days": 7}),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let out = structured(&result);
    assert_eq!(*asked.lock().unwrap(), [true]);
    assert_eq!(out["source"], "coinmarketcap");
    assert_eq!(out["value"], 56.0);
    assert_eq!(out["classification"], "greed");
    assert_eq!(out["classification_label"], Value::Null);
    assert_eq!(out["updated"], "2026-11-15T08:00:00Z");
    // Taken on 15 November, the history ends on the 14th (69): yesterday is that point, a week is
    // the 8th (63) and a month the 16th of October (40), as CoinMarketCap's own page counts.
    assert_eq!(
        out["yesterday"],
        json!({"time": "2026-11-14T00:00:00Z", "value": 69.0})
    );
    assert_eq!(
        out["last_week"],
        json!({"time": "2026-11-08T00:00:00Z", "value": 63.0})
    );
    assert_eq!(
        out["last_month"],
        json!({"time": "2026-10-16T00:00:00Z", "value": 40.0})
    );
    assert_eq!(out["columns"], json!(["time", "value"]));
    // Seven days before the 15th: the 8th to the 14th, oldest first.
    assert_eq!(out["count"], 7);
    assert_eq!(out["history"][0], json!(["2026-11-08T00:00:00Z", 63.0]));
    assert_eq!(out["history"][6], json!(["2026-11-14T00:00:00Z", 69.0]));
    assert_eq!(
        out["summary"],
        json!({"low": 63.0, "high": 69.0, "average": 66.0})
    );
    assert_eq!(out["notes"], json!([]));
}

#[test]
fn fear_and_greed_defaults_to_thirty_days_and_zero_days_is_the_reading_alone() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness
        .shared
        .set_fear_greed_fetch(Arc::new(|_| Ok(fear_greed_reading(60))));
    let url = harness.url();
    let by_default = call(&url, "tok", "degenview_get_fear_greed", json!({}));
    assert_eq!(structured(&by_default)["count"], 30);
    let none = call(&url, "tok", "degenview_get_fear_greed", json!({"days": 0}));
    let out = structured(&none);
    assert_eq!(out["count"], 0);
    assert_eq!(out["history"], json!([]));
    assert_eq!(out["summary"], Value::Null);
    assert_eq!(out["value"], 56.0, "the reading is there without the rows");
    assert_eq!(out["yesterday"]["value"], 69.0);
}

#[test]
fn a_short_history_is_returned_whole_and_says_so() {
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness
        .shared
        .set_fear_greed_fetch(Arc::new(|_| Ok(fear_greed_reading(10))));
    let result = call(
        &harness.url(),
        "tok",
        "degenview_get_fear_greed",
        json!({"days": 30}),
    );
    let out = structured(&result);
    assert_eq!(out["count"], 10);
    assert_eq!(out["last_month"], Value::Null);
    assert!(out["notes"].to_string().contains("fewer than 30 days"));
}

#[test]
fn a_word_coinmarketcap_added_is_passed_on_as_other_with_its_label() {
    use degenview_market_core::market::cmc::Classification;
    let harness = Harness::start(&[("c", "tok", SEARCH)]);
    harness.shared.set_fear_greed_fetch(Arc::new(|_| {
        let mut reading = fear_greed_reading(3);
        reading.classification = Classification::Unlisted("Panic".to_owned());
        Ok(reading)
    }));
    let result = call(&harness.url(), "tok", "degenview_get_fear_greed", json!({}));
    let out = structured(&result);
    assert_eq!(out["classification"], "other");
    assert_eq!(out["classification_label"], "Panic");
}

#[test]
fn a_fear_and_greed_failure_is_reported_and_bad_requests_never_reach_the_provider() {
    let harness = Harness::start(&[
        ("c", "tok", SEARCH),
        ("n", "n-tok", &[Permission::ChartsRead]),
    ]);
    let url = harness.url();
    harness.shared.set_fear_greed_fetch(Arc::new(|_| {
        Err(ProviderError::refused(
            DataSource::CoinMarketCap,
            "CoinMarketCap is down",
        ))
    }));
    let failed = call(&url, "tok", "degenview_get_fear_greed", json!({}));
    assert_eq!(error_code(&failed), "APP_UNAVAILABLE");
    assert!(
        failed["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("CoinMarketCap is down")
    );
    harness
        .shared
        .set_fear_greed_fetch(Arc::new(|_| panic!("a refused request must not fetch")));
    for arguments in [
        json!({"days": 366}),
        json!({"days": -1}),
        json!({"days": "7"}),
        json!({"symbol": "cmc.fear_and_greed_latest"}),
    ] {
        assert!(
            rejected(&url, "tok", "degenview_get_fear_greed", arguments.clone()),
            "{arguments}"
        );
    }
    let denied = call(&url, "n-tok", "degenview_get_fear_greed", json!({}));
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn sections_are_made_filled_moved_renamed_and_deleted_through_the_update_tool() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[Permission::WatchlistsRead, Permission::WatchlistsWrite],
    )]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_watchlist",
        json!({"name": "Desk", "markets": [{"source": "binance", "symbol": "BTCUSDT"}]}),
    );
    let id = structured(&created)["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let result = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({
            "watchlist_id": id,
            "add_sections": ["Alts", "Stables"],
            "add": [
                {"source": "binance", "symbol": "ETHUSDT", "section": "alts"},
                {"source": "binance", "symbol": "USDCUSDT", "section": "Stables"},
            ],
        }),
    );
    let changed = structured(&result);
    assert_eq!(changed["sections_added"], json!(["Alts", "Stables"]));
    assert_eq!(changed["watchlist"]["section_count"], 2);
    assert_eq!(changed["watchlist"]["market_count"], 3);

    let read = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id}),
    );
    let entries = structured(&read)["entries"].as_array().unwrap().clone();
    let shape: Vec<_> = entries
        .iter()
        .map(|e| {
            format!(
                "{}:{}",
                e["kind"].as_str().unwrap(),
                e["title"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            "market:BTCUSDT",
            "section:Alts",
            "market:ETHUSDT",
            "section:Stables",
            "market:USDCUSDT"
        ]
    );
    assert_eq!(entries[2]["section"], "Alts");
    assert_eq!(entries[4]["section"], "Stables");
    let stables_id = entries[3]["entry_id"].as_str().unwrap().to_owned();

    // Rename by title, move BTC into the renamed section, delete Stables by its id.
    let result = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({
            "watchlist_id": id,
            "rename_sections": [{"section": "Alts", "title": "Altcoins"}],
            "move_markets": [
                {"source": "binance", "symbol": "BTCUSDT", "section": "Altcoins"},
                {"source": "binance", "symbol": "SOLUSDT"},
            ],
            "delete_sections": [stables_id],
        }),
    );
    let changed = structured(&result);
    assert_eq!(changed["sections_renamed"], json!(["Altcoins"]));
    assert_eq!(changed["moved"], json!(["BINANCE:BTCUSDT"]));
    assert_eq!(changed["not_present"], json!(["BINANCE:SOLUSDT"]));
    assert_eq!(changed["watchlist"]["section_count"], 1);
    assert_eq!(
        changed["watchlist"]["market_count"], 3,
        "deleting a header keeps its markets"
    );
}

#[test]
fn a_bad_section_changes_nothing_and_bad_section_arguments_are_refused() {
    let harness = Harness::start(&[(
        "c",
        "tok",
        &[Permission::WatchlistsRead, Permission::WatchlistsWrite],
    )]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_watchlist",
        json!({"name": "Desk"}),
    );
    let id = structured(&created)["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let unknown = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({
            "watchlist_id": id,
            "add_sections": ["New"],
            "add": [{"source": "binance", "symbol": "BTCUSDT", "section": "Nope"}],
        }),
    );
    assert_eq!(error_code(&unknown), "NOT_FOUND");
    let read = call(
        &url,
        "tok",
        "degenview_get_watchlist",
        json!({"watchlist_id": id}),
    );
    assert_eq!(
        structured(&read)["total_entries"],
        0,
        "no 'New' section was kept"
    );

    call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({"watchlist_id": id, "add_sections": ["Same", "same"]}),
    );
    let ambiguous = call(
        &url,
        "tok",
        "degenview_update_watchlist",
        json!({"watchlist_id": id, "add": [{"source": "binance", "symbol": "BTCUSDT", "section": "SAME"}]}),
    );
    assert_eq!(error_code(&ambiguous), "INVALID_ARGUMENT");

    for extra in [
        json!({"add": [{"source": "binance", "symbol": "BTCUSDT", "section": ""}]}),
        json!({"add_sections": ["a\nb"]}),
        json!({"rename_sections": [{"section": "x", "title": ""}]}),
        json!({"move_markets": [{"source": "binance", "symbol": "BTC-USD"}]}),
        json!({"add": [{"source": "binance", "symbol": "BTCUSDT"}], "remove": [{"source": "binance", "symbol": "BTCUSDT"}]}),
        json!({"add": [{"source": "binance", "symbol": "BTCUSDT"}], "move_markets": [{"source": "binance", "symbol": "BTCUSDT"}], "remove": [{"source": "binance", "symbol": "BTCUSDT"}]}),
        json!({"delete_sections": [""]}),
    ] {
        let mut args = json!({"watchlist_id": id});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(
            rejected(&url, "tok", "degenview_update_watchlist", args.clone()),
            "{args}"
        );
    }
}

#[test]
fn watchlist_quotes_leave_out_formulas_of_own_data_without_permission() {
    let writer: &[Permission] = &[
        Permission::WatchlistsWrite,
        Permission::WatchlistsRead,
        Permission::DataSourcesRead,
    ];
    let reader: &[Permission] = &[Permission::WatchlistsRead, Permission::MarketsRead];
    let harness = Harness::start(&[("writer", "w", writer), ("reader", "r", reader)]);
    harness.shared.attach_quotes(feed());
    let url = harness.url();
    let created = call(
        &url,
        "w",
        "degenview_create_watchlist",
        json!({
            "name": "Mixed",
            "markets": [
                {"source": "binance", "symbol": "BTCUSDT"},
                {"source": "formula", "symbol": "CUSTOM:GOLD/BINANCE:BTCUSDT"},
            ],
        }),
    );
    let id = structured(&created)["watchlist"]["watchlist_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = call(
        &url,
        "r",
        "degenview_get_watchlist",
        json!({"watchlist_id": id, "include_quotes": true, "wait_seconds": 1}),
    );
    let entries = structured(&read)["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["quote"]["last"], 64_250.5);
    assert!(
        entries[1].get("quote").is_none() || entries[1]["quote"].is_null(),
        "formula made with own data must not be priced without data_sources.read: {}",
        entries[1]
    );
}

/// What search returns is what every tool that names a market takes: open interest, a dxFeed
/// future, a coin with a Chinese name and a DEX pool, none of which is letters and digits alone.
#[test]
fn every_tool_takes_a_market_as_search_returns_it() {
    let harness = Harness::start(&[("c", "tok", &Permission::ALL)]);
    harness.shared.attach_quotes(feed());
    let pool = "0xfd3f72a5285b0fe46be4930bde4fa4746505b7b7783ddfc56fea640efae7a905-\
                0x5d4b302506645c37ff133b98c4b50a5ae14841659738d6d733d59d0d217a93bf::coin::COIN";
    let listed = [
        (DataSource::Binance, "binance", "BTCUSDT.P_OI"),
        (DataSource::Bybit, "bybit", "BTCUSDT.P_OI"),
        (DataSource::DxFeed, "dxfeed", "/ESH27:XCME"),
        (DataSource::Binance, "binance", "币安人生USDT"),
        (DataSource::Mexc, "mexc", "GOLD(XAUT)USDT"),
        (DataSource::DexScreener, "dexscreener", pool),
    ];
    harness.shared.set_market_search(Arc::new(move |source, _| {
        Ok(listed
            .iter()
            .filter(|(of, ..)| *of == source)
            .map(|(of, _, symbol)| hit(*of, symbol, symbol))
            .collect())
    }));
    let fetched = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let fetched = fetched.clone();
        harness
            .shared
            .set_candle_fetch(Arc::new(move |source, symbol, _, _| {
                fetched.lock().unwrap().push((source, symbol.to_owned()));
                Ok(vec![bar(0, 100.0)])
            }));
    }
    harness
        .shared
        .set_calendar_fetch(Arc::new(|_, _, _, _| Ok(Vec::new())));
    let url = harness.url();
    let account = harness
        .paper()
        .create_account(
            "Main",
            crate::model::paper::PaperCurrency::Usd,
            100_000.0,
            crate::model::paper::PaperAccountSettings::default(),
        )
        .unwrap()
        .to_string();

    let search = call(
        &url,
        "tok",
        "degenview_search_symbols",
        json!({"query": "x", "sources": ["binance", "bybit", "dxfeed", "mexc", "dexscreener"]}),
    );
    let results = structured(&search)["results"].as_array().unwrap().clone();
    assert_eq!(results.len(), listed.len(), "{search}");

    for found in results {
        let (source, symbol) = (&found["source"], &found["symbol"]);
        let market = json!({"source": source, "symbol": symbol});
        let name = found["instrument"].as_str().unwrap();
        let open_interest = symbol.as_str().unwrap().ends_with("_OI");
        let ok = |tool: &str, arguments: Value| {
            let result = call(&url, "tok", tool, arguments);
            assert_eq!(result["isError"], json!(false), "{tool} {name}: {result}");
            result["structuredContent"].clone()
        };

        let candles = ok(
            "degenview_get_market_candles",
            json!({"source": source, "symbol": symbol, "timeframe": "1H"}),
        );
        assert_eq!(candles["instrument"], name);
        assert_eq!(
            fetched
                .lock()
                .unwrap()
                .last()
                .map(|(_, symbol)| symbol.clone()),
            symbol.as_str().map(str::to_owned)
        );
        ok("degenview_set_symbol", market.clone());
        assert!(
            harness
                .draw_calls()
                .last()
                .is_some_and(|call| call.ends_with(name)),
            "{name}: {:?}",
            harness.draw_calls()
        );
        ok(
            "degenview_add_chart",
            json!({"workspace_id": "1", "source": source, "symbol": symbol}),
        );
        ok(
            "degenview_create_price_alert",
            json!({"source": source, "symbol": symbol, "condition": "crosses_above",
                   "target_price": "70000"}),
        );
        ok(
            "degenview_get_quotes",
            json!({"markets": [market.clone()], "wait_seconds": 0}),
        );
        ok(
            "degenview_create_watchlist",
            json!({"name": name.chars().take(40).collect::<String>(), "markets": [market]}),
        );

        // The calendar and company data may have nothing for a market, but they read its name.
        for (tool, arguments) in [
            (
                "degenview_get_economic_events",
                json!({"source": source, "symbol": symbol}),
            ),
            (
                "degenview_get_fundamentals",
                json!({"source": source, "symbol": symbol}),
            ),
        ] {
            let result = call(&url, "tok", tool, arguments);
            assert_ne!(
                result["structuredContent"]["error"], "INVALID_ARGUMENT",
                "{tool} {name}: {result}"
            );
            assert!(
                !result.to_string().contains("unsupported characters"),
                "{tool} {name}: {result}"
            );
        }

        let order = call(
            &url,
            "tok",
            "degenview_place_paper_order",
            json!({"account_id": account, "source": source, "symbol": symbol, "side": "buy",
                   "order_type": "market", "quantity": 1.0, "dry_run": true}),
        );
        // A count of open contracts is no price to trade at.
        assert_eq!(
            order.to_string().contains("no tradable price"),
            open_interest,
            "{name}: {order}"
        );
        if !open_interest {
            assert_ne!(
                order["structuredContent"]["error"], "INVALID_ARGUMENT",
                "{name}: {order}"
            );
        }
    }
}
