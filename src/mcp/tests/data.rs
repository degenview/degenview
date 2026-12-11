//! The data tools, and the permission every other tool needs before it shows the user's own data.

use super::*;
use crate::ingest::Tally;
use crate::mcp::data::DataWorld;
use crate::service::custom::Standing;
use degenview_data::mapping::Mapping;
use degenview_data::push::ApiError;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    DataKind, MemoryStore, ObservationStore, StoreError, SymbolCode, SymbolDefinition,
};
use std::collections::BTreeMap;

pub(super) struct World {
    sources: Vec<SourceDefinition>,
    pub(super) series: Mutex<Vec<SymbolDefinition>>,
    store: Arc<MemoryStore>,
    read: Mutex<Vec<String>>,
}

fn source(id: &str, connector: Connector) -> SourceDefinition {
    SourceDefinition {
        id: id.to_owned(),
        name: format!("{id} source"),
        enabled: true,
        connector,
        mapping: Mapping::unused(),
        aliases: BTreeMap::new(),
    }
}

fn push_source(id: &str, register: bool) -> SourceDefinition {
    source(
        id,
        Connector::Push {
            token_sha256: "5ec2e7".repeat(10),
            register,
            delete: true,
        },
    )
}

fn world() -> Arc<World> {
    let request = serde_json::from_value(json!({
        "url": "https://user:hunter2@api.example.test:8443/v1/KEY123/rows?token=s3cret",
    }))
    .expect("request settings");
    let series = SymbolDefinition::new(
        SymbolCode::parse("SIGNAL").expect("code"),
        "bot",
        DataKind::Ticks,
    );
    Arc::new(World {
        sources: vec![
            push_source("bot", true),
            push_source("closed", false),
            source(
                "web",
                Connector::Rest {
                    request,
                    format: degenview_data::decode::Format::Ndjson,
                },
            ),
        ],
        series: Mutex::new(vec![series]),
        store: Arc::new(MemoryStore::default()),
        read: Mutex::new(Vec::new()),
    })
}

impl DataWorld for World {
    fn sources(&self) -> Arc<[SourceDefinition]> {
        self.sources.clone().into()
    }

    fn series(&self) -> Arc<[SymbolDefinition]> {
        self.series.lock().unwrap().clone().into()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        Ok(self.store.clone())
    }

    fn standing(&self, _source: &SourceDefinition, _received_ms: Option<i64>) -> Standing {
        Standing::default()
    }

    fn requests(&self, _source: &str) -> Tally {
        Tally::default()
    }

    fn record(&self, _source: &str, _outcome: Result<u64, &ApiError>) {}

    fn read_now(&self, source: &str) -> bool {
        self.read.lock().unwrap().push(source.to_owned());
        true
    }

    fn undisturbed(&self, work: &mut dyn FnMut()) {
        work();
    }

    fn keep_for_test(&self, definition: SymbolDefinition) {
        self.series.lock().unwrap().push(definition);
    }
}

fn harness(grants: &[Permission]) -> (Harness, Arc<World>) {
    let harness = Harness::start(&[("d", "tok", grants)]);
    let world = world();
    harness.shared.set_data(world.clone());
    (harness, world)
}

fn code_of(result: &Value) -> &str {
    result["structuredContent"]["error"].as_str().unwrap_or("")
}

#[test]
fn naming_the_custom_source_needs_data_sources_read_whatever_the_tool() {
    let everything_else: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|permission| *permission != Permission::DataSourcesRead)
        .collect();
    let (harness, _) = harness(&everything_else);
    let url = harness.url();
    let market = json!({"source": "custom", "symbol": "SIGNAL"});
    for (tool, arguments) in [
        (
            "degenview_get_market_candles",
            json!({"source": "custom", "symbol": "SIGNAL", "timeframe": "1D"}),
        ),
        ("degenview_get_quotes", json!({"markets": [market]})),
        (
            "degenview_search_symbols",
            json!({"query": "sig", "sources": ["binance", "custom"]}),
        ),
        (
            "degenview_add_chart",
            json!({"workspace_id": "1", "source": "custom", "symbol": "SIGNAL"}),
        ),
        (
            "degenview_create_watchlist",
            json!({"name": "Mine", "markets": [market]}),
        ),
        (
            "degenview_create_price_alert",
            json!({"source": "custom", "symbol": "SIGNAL", "condition": "crosses_above", "price": 1}),
        ),
    ] {
        let result = call(&url, "tok", tool, arguments);
        assert_eq!(code_of(&result), "PERMISSION_DENIED", "{tool}: {result}");
        assert!(result.to_string().contains("data_sources.read"), "{tool}");
    }
    assert!(harness.added.lock().unwrap().is_empty());
}

#[test]
fn a_search_of_every_source_includes_own_data_only_with_the_permission() {
    for (grants, searched) in [
        (vec![Permission::MarketsRead], false),
        (
            vec![Permission::MarketsRead, Permission::DataSourcesRead],
            true,
        ),
    ] {
        let (harness, _) = harness(&grants);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = asked.clone();
        harness.shared.set_market_search(Arc::new(move |source, _| {
            record.lock().unwrap().push(source);
            Ok(Vec::new())
        }));
        call(
            &harness.url(),
            "tok",
            "degenview_search_symbols",
            json!({"query": "sig"}),
        );
        assert_eq!(
            asked
                .lock()
                .unwrap()
                .contains(&degenview_market_core::DataSource::Custom),
            searched
        );
    }
}

#[test]
fn each_permission_lists_only_its_own_data_tools() {
    for (permission, tools) in [
        (
            Permission::DataSourcesRead,
            vec![
                "degenview_get_data_diagnostics",
                "degenview_get_data_observations",
                "degenview_list_data_sources",
                "degenview_list_data_symbols",
            ],
        ),
        (
            Permission::DataSourcesSymbolsWrite,
            vec!["degenview_register_data_symbol"],
        ),
        (
            Permission::DataSourcesIngest,
            vec!["degenview_add_data_observations"],
        ),
        (
            Permission::DataSourcesSync,
            vec!["degenview_read_data_source"],
        ),
    ] {
        let (harness, _) = harness(&[permission]);
        assert_eq!(tool_names(&harness.url(), "tok"), tools);
    }
}

#[test]
fn listing_sources_gives_no_secret_path_or_token() {
    let (harness, _) = harness(&[Permission::DataSourcesRead]);
    let url = harness.url();
    let listed = call(&url, "tok", "degenview_list_data_sources", json!({}));
    let text = listed.to_string();
    for secret in ["hunter2", "KEY123", "s3cret", "5ec2e7"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    assert!(text.contains("https://api.example.test:8443"), "{text}");
    let diagnosed = call(
        &url,
        "tok",
        "degenview_get_data_diagnostics",
        json!({"source_id": "web"}),
    )
    .to_string();
    assert!(!diagnosed.contains("s3cret"), "{diagnosed}");
}

#[test]
fn a_client_registers_a_symbol_adds_to_it_and_reads_it_back() {
    let (harness, _) = harness(&[
        Permission::DataSourcesRead,
        Permission::DataSourcesSymbolsWrite,
        Permission::DataSourcesIngest,
    ]);
    let url = harness.url();
    let registered = call(
        &url,
        "tok",
        "degenview_register_data_symbol",
        json!({"source_id": "bot", "symbol": "EQUITY",
               "definition": {"kind": "values", "fields": ["value"], "currency": "USD"}}),
    );
    assert_eq!(
        registered["structuredContent"]["status"], "added",
        "{registered}"
    );
    let added = call(
        &url,
        "tok",
        "degenview_add_data_observations",
        json!({"symbol": "CUSTOM:EQUITY", "observations": [
            {"time": 1_700_000_000_000_i64, "value": 10.5},
            {"time": "2023-11-15T00:00:00Z", "value": 11},
        ]}),
    );
    assert_eq!(added["structuredContent"]["inserted"], 2, "{added}");
    let read = call(
        &url,
        "tok",
        "degenview_get_data_observations",
        json!({"symbol": "CUSTOM:EQUITY", "limit": 1}),
    );
    let body = &read["structuredContent"];
    assert_eq!(body["more"], true, "{read}");
    assert_eq!(body["observations"][0]["values"]["VALUE"], 11.0);
    let listed = call(
        &url,
        "tok",
        "degenview_list_data_symbols",
        json!({"symbol": "EQUITY"}),
    );
    assert_eq!(
        listed["structuredContent"]["symbols"][0]["count"], 2,
        "{listed}"
    );
}

#[test]
fn only_a_push_source_that_allows_it_takes_changes() {
    let (harness, world) = harness(&[
        Permission::DataSourcesSymbolsWrite,
        Permission::DataSourcesIngest,
        Permission::DataSourcesSync,
    ]);
    let url = harness.url();
    let register = |source: &str| {
        call(
            &url,
            "tok",
            "degenview_register_data_symbol",
            json!({"source_id": source, "symbol": "NEW", "definition": {"kind": "ticks"}}),
        )
    };
    assert_eq!(code_of(&register("closed")), "PERMISSION_DENIED");
    assert_eq!(code_of(&register("web")), "UNSUPPORTED");
    assert_eq!(code_of(&register("nowhere")), "NOT_FOUND");
    assert_eq!(world.series.lock().unwrap().len(), 1);

    let bad = call(
        &url,
        "tok",
        "degenview_add_data_observations",
        json!({"symbol": "SIGNAL", "observations": [{"time": 5, "price": 1}]}),
    );
    assert_eq!(code_of(&bad), "INVALID_ARGUMENT", "{bad}");

    let read = |source: &str| {
        call(
            &url,
            "tok",
            "degenview_read_data_source",
            json!({"source_id": source}),
        )
    };
    assert_eq!(read("web")["structuredContent"]["status"], "requested");
    assert_eq!(code_of(&read("bot")), "UNSUPPORTED");
    assert_eq!(*world.read.lock().unwrap(), vec!["web".to_owned()]);
}
