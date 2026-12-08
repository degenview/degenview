use super::*;
use degenview_data_core::{DataKind, MemoryStore, Range, Values};

struct Api {
    series: Vec<SymbolDefinition>,
    store: MemoryStore,
    permissions: Permissions,
}

impl Api {
    fn new() -> Self {
        Self {
            series: Vec::new(),
            store: MemoryStore::new(),
            permissions: Permissions {
                register: true,
                delete: true,
            },
        }
    }

    fn call(&mut self, method: &str, target: &str, body: &str) -> Result<Outcome, ApiError> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let outcome = handle(
            Request {
                method,
                path,
                query,
                body: body.as_bytes(),
            },
            &Context {
                source: "mine",
                permissions: self.permissions,
                series: &self.series,
                store: &self.store,
                now_ms: 1_800_000_000_000,
            },
        );
        if let Ok(Outcome::Register { definition, .. }) = &outcome {
            self.series.retain(|series| series.code != definition.code);
            self.series.push((**definition).clone());
        }
        outcome
    }

    fn register(&mut self, code: &str, body: &str) {
        self.call("PUT", &format!("/v1/symbols/{code}"), body)
            .unwrap();
    }

    fn prices(&self, code: &str) -> Vec<(i64, f64)> {
        self.store
            .read(&SymbolCode::parse(code).unwrap(), Range::default())
            .unwrap()
            .iter()
            .map(|observation| match &observation.values {
                Values::Tick { price } => (observation.event_ms, *price),
                Values::Fields(fields) => (observation.event_ms, fields[0].1),
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

fn refused(outcome: Result<Outcome, ApiError>) -> (u16, &'static str) {
    let error = outcome.unwrap_err();
    (error.status, error.code)
}

const AT: i64 = 1_700_000_000_000;

#[test]
fn a_series_is_registered_pushed_to_corrected_and_read_back() {
    let mut api = Api::new();
    api.register(
        "sentiment",
        r#"{"kind":"values","fields":["score"],"name":"BTC sentiment"}"#,
    );
    let one = format!(r#"{{"symbol":"CUSTOM:SENTIMENT","time":{AT},"value":0.5}}"#);
    let Ok(Outcome::Wrote { body, .. }) = api.call("POST", "/v1/observations", &one) else {
        panic!();
    };
    assert_eq!(
        (body["inserted"].as_u64(), body["accepted"].as_u64()),
        (Some(1), Some(1))
    );
    // The same time again corrects it.
    let many = format!(
        r#"{{"symbol":"sentiment","observations":[{{"time":{AT},"values":{{"SCORE":0.75}}}},
           {{"time":"2024-01-01T00:00:00Z","value":1}}]}}"#
    );
    api.call("POST", "/v1/observations", &many).unwrap();
    assert_eq!(
        api.prices("SENTIMENT"),
        [(AT, 0.75), (1_704_067_200_000, 1.0)]
    );
    let Ok(Outcome::Reply(held)) = api.call("GET", "/v1/symbols/SENTIMENT/availability", "") else {
        panic!();
    };
    assert_eq!(held["count"], 2);
    let Ok(Outcome::Status(symbols)) = api.call("GET", "/v1/status", "") else {
        panic!();
    };
    assert_eq!(symbols.len(), 1);
}

#[test]
fn a_request_with_a_faulty_observation_stores_nothing_and_says_which() {
    let mut api = Api::new();
    api.register("T", r#"{"kind":"ticks"}"#);
    let body = format!(
        r#"{{"symbol":"T","observations":[{{"time":{AT},"price":1}},{{"time":1700000000,"price":2}},
           {{"time":{AT},"price":"3"}},{{"time":{AT},"price":1,"volme":2}}]}}"#
    );
    let error = api.call("POST", "/v1/observations", &body).unwrap_err();
    assert_eq!((error.status, error.code), (400, "invalid_observation"));
    let indexes: Vec<usize> = error.details.iter().map(|(index, _)| *index).collect();
    assert_eq!(indexes, [1, 2, 3]);
    assert!(error.details[0].1.contains("seconds"));
    assert_eq!(
        error.body()["error"]["details"][2]["message"],
        "unknown field volme"
    );
    assert_eq!(api.prices("T"), []);
}

#[test]
fn history_is_replaced_and_removed_only_where_allowed() {
    let mut api = Api::new();
    api.register("T", r#"{"kind":"ticks"}"#);
    let body = |times: &[i64]| {
        let rows: Vec<String> = times
            .iter()
            .map(|time| format!(r#"{{"time":{time},"price":1}}"#))
            .collect();
        format!(r#"{{"observations":[{}]}}"#, rows.join(","))
    };
    api.call(
        "POST",
        "/v1/observations",
        &body(&[AT, AT + 10, AT + 20]).replacen('{', r#"{"symbol":"T","#, 1),
    )
    .unwrap();
    let range = format!("/v1/symbols/T/history?from={AT}&until={}", AT + 15);
    assert_eq!(
        refused(api.call("PUT", &range, &body(&[AT + 20]))),
        (400, "invalid_request")
    );
    api.call("PUT", &range, &body(&[AT + 5])).unwrap();
    assert_eq!(api.prices("T"), [(AT + 5, 1.0), (AT + 20, 1.0)]);
    api.call("DELETE", &range, "").unwrap();
    assert_eq!(api.prices("T"), [(AT + 20, 1.0)]);

    api.permissions = Permissions::default();
    assert_eq!(refused(api.call("DELETE", &range, "")), (403, "forbidden"));
    assert_eq!(
        refused(api.call("PUT", &range, &body(&[]))),
        (403, "forbidden")
    );
    assert_eq!(
        refused(api.call("DELETE", "/v1/symbols/T", "")),
        (403, "forbidden")
    );
    assert_eq!(
        refused(api.call("PUT", "/v1/symbols/U", r#"{"kind":"ticks"}"#)),
        (403, "forbidden")
    );
}

#[test]
fn what_stored_data_depends_on_cannot_change_and_codes_stay_with_their_source() {
    let mut api = Api::new();
    api.register("V", r#"{"kind":"values","fields":["a"]}"#);
    api.register("V", r#"{"fields":["a","b"],"unit":"%"}"#);
    for body in [
        r#"{"kind":"ticks"}"#,
        r#"{"fields":["b"]}"#,
        r#"{"availability":{"from":"published"}}"#,
    ] {
        assert_eq!(
            refused(api.call("PUT", "/v1/symbols/V", body)),
            (409, "symbol_fixed"),
            "{body}"
        );
    }
    let mut other = SymbolDefinition::new(
        SymbolCode::parse("THEIRS").unwrap(),
        "other",
        DataKind::Ticks,
    );
    other.name = "theirs".to_owned();
    api.series.push(other);
    assert_eq!(
        refused(api.call("PUT", "/v1/symbols/THEIRS", r#"{"name":"mine"}"#)),
        (409, "symbol_taken")
    );
    assert_eq!(
        refused(api.call("GET", "/v1/symbols/THEIRS", "")),
        (404, "unknown_symbol")
    );
    assert_eq!(
        refused(api.call("PUT", "/v1/symbols/C", r#"{"kind":"candles"}"#)),
        (400, "invalid_symbol")
    );
    assert_eq!(
        refused(api.call("PUT", "/v1/symbols/C", r#"{"kind":"ticks","token":1}"#)),
        (400, "invalid_json")
    );
}

#[test]
fn published_values_say_when_they_were_known() {
    let mut api = Api::new();
    api.register(
        "CPI",
        r#"{"kind":"values","fields":["v"],"availability":{"from":"published"}}"#,
    );
    let without = format!(r#"{{"symbol":"CPI","time":{AT},"value":1}}"#);
    assert_eq!(
        refused(api.call("POST", "/v1/observations", &without)),
        (400, "invalid_observation")
    );
    let with = format!(
        r#"{{"symbol":"CPI","time":{AT},"published":{},"value":1}}"#,
        AT + 1000
    );
    api.call("POST", "/v1/observations", &with).unwrap();
    let held = api
        .store
        .read(&SymbolCode::parse("CPI").unwrap(), Range::default())
        .unwrap();
    assert_eq!((held[0].event_ms, held[0].available_ms), (AT, AT + 1000));
}

#[test]
fn addresses_methods_and_bodies_that_are_not_the_apis_are_named() {
    let mut api = Api::new();
    assert_eq!(
        refused(api.call("GET", "/v2/health", "")),
        (404, "not_found")
    );
    assert_eq!(
        refused(api.call("POST", "/v1/health", "")),
        (405, "method_not_allowed")
    );
    assert_eq!(
        refused(api.call("POST", "/v1/observations", "[1]")),
        (400, "invalid_request")
    );
    assert_eq!(
        refused(api.call("POST", "/v1/observations", "{")),
        (400, "invalid_json")
    );
    api.register("T", r#"{"kind":"ticks"}"#);
    let many = vec![format!(r#"{{"time":{AT},"price":1}}"#); MAX_OBSERVATIONS + 1].join(",");
    assert_eq!(
        refused(api.call(
            "POST",
            "/v1/observations",
            &format!(r#"{{"symbol":"T","observations":[{many}]}}"#)
        )),
        (413, "too_many_observations")
    );
}

#[test]
fn the_schema_names_what_the_api_takes() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let described = describe(&SymbolDefinition::new(
        SymbolCode::parse("X").unwrap(),
        "s",
        DataKind::Ticks,
    ));
    let taken = schema["$defs"]["symbol"]["properties"].as_object().unwrap();
    let mut written: Vec<&String> = described.as_object().unwrap().keys().collect();
    written.retain(|name| *name != "symbol");
    assert_eq!(written, taken.keys().collect::<Vec<_>>());
    assert_eq!(
        schema["$defs"]["push"]["properties"]["observations"]["maxItems"],
        MAX_OBSERVATIONS
    );
}

#[test]
fn keeping_history_for_less_time_needs_the_permission_to_remove() {
    let mut api = Api::new();
    api.register("KEPT", r#"{"kind":"ticks"}"#);
    api.permissions.delete = false;
    let shorter = |api: &mut Api, days: u32| {
        api.call(
            "PUT",
            "/v1/symbols/KEPT",
            &format!(r#"{{"retention_days":{days}}}"#),
        )
        .map(|_| ())
        .map_err(|error| error.status)
    };
    assert_eq!(shorter(&mut api, 1), Err(403));
    // A new series has nothing to lose, and keeping longer removes nothing.
    api.register("FRESH", r#"{"kind":"ticks","retention_days":1}"#);
    api.permissions.delete = true;
    assert_eq!(shorter(&mut api, 5), Ok(()));
    api.permissions.delete = false;
    assert_eq!(shorter(&mut api, 30), Ok(()));
    assert_eq!(shorter(&mut api, 0), Ok(()));
}
