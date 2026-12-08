//! The push API: what a request asks and what is answered. A host serves HTTP, knows the token's
//! source and holds the limits, and hands the method, path, query and body here.
//!
//! Version 1 only ever gains: a field, a route or an error code is never removed or given another
//! meaning. A request is taken whole or not at all, and every refusal names its code.

mod observations;
mod symbols;

pub use observations::describe_observation;
pub use symbols::describe;

use degenview_data_core::{
    Observation, ObservationStore, StoreError, SymbolCode, SymbolDefinition,
};
use serde_json::{Value, json};

/// The most a request body may hold.
pub const MAX_BODY_BYTES: usize = 4 << 20;
/// The most observations of one request.
pub const MAX_OBSERVATIONS: usize = 10_000;
/// The most series one source may register.
pub const MAX_SYMBOLS: usize = 500;
/// The JSON Schemas of the request bodies.
pub const SCHEMA: &str = include_str!("../../schemas/push-v1.json");

/// Why a request was refused. `code` is stable; `message` is for a person and may change.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// What is wrong with which observation, by its place in the request (from 0).
    pub details: Vec<(usize, String)>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: Vec::new(),
        }
    }

    pub fn body(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if !self.details.is_empty() {
            error["details"] = self
                .details
                .iter()
                .map(|(index, message)| json!({ "index": index, "message": message }))
                .collect();
        }
        json!({ "error": error })
    }
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(400, "invalid_request", message)
}

fn stored(error: StoreError) -> ApiError {
    ApiError::new(503, "store_unavailable", error.to_string())
}

fn not_found() -> ApiError {
    ApiError::new(404, "not_found", "there is nothing at this address")
}

/// What the source may do besides adding and correcting data.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Permissions {
    /// Add series and change their descriptions.
    pub register: bool,
    /// Remove series, remove and replace history.
    pub delete: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
}

/// Who is asking, and what there is.
pub struct Context<'a> {
    /// The id of the source the request's token belongs to.
    pub source: &'a str,
    pub permissions: Permissions,
    /// Every series there is, of this source and of others.
    pub series: &'a [SymbolDefinition],
    pub store: &'a dyn ObservationStore,
    pub now_ms: i64,
}

impl Context<'_> {
    fn own(&self) -> impl Iterator<Item = &SymbolDefinition> {
        self.series
            .iter()
            .filter(|series| series.source == self.source)
    }

    /// The source's series `name`, `X` or `CUSTOM:X`.
    fn find(&self, name: &str) -> Result<&SymbolDefinition, ApiError> {
        let code = code(name)?;
        self.own()
            .find(|series| series.code == code)
            .ok_or_else(|| {
                ApiError::new(
                    404,
                    "unknown_symbol",
                    format!("this source has no series {code}"),
                )
            })
    }

    fn may(&self, allowed: bool, what: &str) -> Result<(), ApiError> {
        allowed.then_some(()).ok_or_else(|| {
            ApiError::new(
                403,
                "forbidden",
                format!("this source is not allowed to {what}"),
            )
        })
    }
}

/// What a request comes to. The host carries out what changes the catalog of series, and adds
/// what only it knows to a status.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Reply(Value),
    /// Observations were stored, changed or removed.
    Wrote {
        code: SymbolCode,
        body: Value,
    },
    /// Keep the series as described; `new` where there was none.
    Register {
        definition: Box<SymbolDefinition>,
        new: bool,
    },
    /// Remove the series and its data.
    Unregister(SymbolCode),
    /// The series of the source and what each holds.
    Status(Vec<Value>),
    Diagnostics,
}

fn code(name: &str) -> Result<SymbolCode, ApiError> {
    let name = name.trim();
    let bare = match name.split_once(':') {
        Some((namespace, bare)) if namespace.eq_ignore_ascii_case("custom") => bare,
        _ => name,
    };
    SymbolCode::parse(bare).map_err(|error| ApiError::new(400, "invalid_symbol", error.to_string()))
}

fn object(body: &[u8]) -> Result<serde_json::Map<String, Value>, ApiError> {
    match serde_json::from_slice(body) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(invalid("the body must be a JSON object")),
        Err(error) => Err(ApiError::new(400, "invalid_json", error.to_string())),
    }
}

/// The `from` and `until` of a query: the range `[from, until)`.
fn range(query: &str, definition: &SymbolDefinition) -> Result<(i64, i64), ApiError> {
    let mut from = None;
    let mut until = None;
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match name.as_ref() {
            "from" => &mut from,
            "until" => &mut until,
            other => return Err(invalid(format!("unknown parameter {other}"))),
        };
        let value = match value.parse::<i64>() {
            Ok(number) => Value::from(number),
            Err(_) => Value::from(value.into_owned()),
        };
        *slot = Some(observations::time(&value, definition).map_err(invalid)?);
    }
    let (Some(from), Some(until)) = (from, until) else {
        return Err(invalid("give both from and until"));
    };
    if from >= until {
        return Err(invalid("from must be before until"));
    }
    Ok((from, until))
}

fn availability(code: &SymbolCode, store: &dyn ObservationStore) -> Result<Value, ApiError> {
    Ok(match store.coverage(code).map_err(stored)? {
        Some(held) => json!({
            "symbol": format!("CUSTOM:{code}"),
            "count": held.count,
            "first": held.first_event_ms,
            "last": held.last_event_ms,
            "last_received": held.last_ingested_ms,
        }),
        None => json!({ "symbol": format!("CUSTOM:{code}"), "count": 0 }),
    })
}

fn written(
    code: &SymbolCode,
    accepted: usize,
    outcome: degenview_data_core::WriteOutcome,
) -> Outcome {
    Outcome::Wrote {
        code: code.clone(),
        body: json!({
            "symbol": format!("CUSTOM:{code}"),
            "accepted": accepted,
            "inserted": outcome.inserted,
            "replaced": outcome.replaced,
            "unchanged": outcome.unchanged,
        }),
    }
}

pub fn handle(request: Request<'_>, context: &Context<'_>) -> Result<Outcome, ApiError> {
    let mut parts = request.path.trim_matches('/').split('/');
    if parts.next() != Some("v1") {
        return Err(not_found());
    }
    let parts: Vec<&str> = parts.collect();
    let method = request.method;
    let wrong_method = || {
        Err(ApiError::new(
            405,
            "method_not_allowed",
            format!("{method} is not allowed here"),
        ))
    };
    match parts.as_slice() {
        ["health"] if method == "GET" => Ok(Outcome::Reply(json!({ "status": "ok", "api": "v1" }))),
        ["schema"] if method == "GET" => Ok(Outcome::Reply(
            serde_json::from_str(SCHEMA).unwrap_or_default(),
        )),
        ["status"] if method == "GET" => context
            .own()
            .map(|series| availability(&series.code, context.store))
            .collect::<Result<_, _>>()
            .map(Outcome::Status),
        ["diagnostics"] if method == "GET" => Ok(Outcome::Diagnostics),
        ["health" | "schema" | "status" | "diagnostics"] => wrong_method(),
        ["observations"] => match method {
            "POST" => push(request.body, context),
            _ => wrong_method(),
        },
        ["symbols"] => match method {
            "GET" => Ok(Outcome::Reply(json!({
                "symbols": context.own().map(describe).collect::<Vec<_>>(),
            }))),
            _ => wrong_method(),
        },
        ["symbols", name] => match method {
            "GET" => Ok(Outcome::Reply(describe(context.find(name)?))),
            "PUT" => symbols::register(code(name)?, request.body, context),
            "DELETE" => {
                context.may(context.permissions.delete, "remove series")?;
                Ok(Outcome::Unregister(context.find(name)?.code.clone()))
            }
            _ => wrong_method(),
        },
        ["symbols", name, "availability"] => match method {
            "GET" => availability(&context.find(name)?.code, context.store).map(Outcome::Reply),
            _ => wrong_method(),
        },
        ["symbols", name, "history"] => match method {
            "PUT" => replace(context.find(name)?, request, context),
            "DELETE" => {
                context.may(context.permissions.delete, "remove history")?;
                let series = context.find(name)?;
                let (from, until) = range(request.query, series)?;
                let removed = context
                    .store
                    .delete(&series.code, from, until)
                    .map_err(stored)?;
                Ok(Outcome::Wrote {
                    code: series.code.clone(),
                    body: json!({
                        "symbol": format!("CUSTOM:{}", series.code),
                        "removed": removed,
                    }),
                })
            }
            _ => wrong_method(),
        },
        _ => Err(not_found()),
    }
}

/// One observation or many, new ones and corrections alike.
fn push(body: &[u8], context: &Context<'_>) -> Result<Outcome, ApiError> {
    let mut body = object(body)?;
    let Some(Value::String(name)) = body.remove("symbol") else {
        return Err(invalid("name the series in \"symbol\""));
    };
    let series = context.find(&name)?;
    let batch = observations::parse(body, series, context.now_ms)?;
    let outcome = context.store.write(&series.code, &batch).map_err(stored)?;
    Ok(written(&series.code, batch.len(), outcome))
}

/// Puts the given observations in place of a range of history.
fn replace(
    series: &SymbolDefinition,
    request: Request<'_>,
    context: &Context<'_>,
) -> Result<Outcome, ApiError> {
    context.may(context.permissions.delete, "replace history")?;
    let (from, until) = range(request.query, series)?;
    let batch: Vec<Observation> =
        observations::parse(object(request.body)?, series, context.now_ms)?;
    if let Some(index) = batch
        .iter()
        .position(|observation| !(from..until).contains(&observation.event_ms))
    {
        let mut error = invalid("an observation lies outside from and until");
        error.details = vec![(index, "outside the range being replaced".to_owned())];
        return Err(error);
    }
    let outcome = context
        .store
        .replace(&series.code, from, until, &batch)
        .map_err(stored)?;
    Ok(written(&series.code, batch.len(), outcome))
}

#[cfg(test)]
mod tests;
