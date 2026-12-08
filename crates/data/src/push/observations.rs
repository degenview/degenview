//! Observations as the push API takes them: one shape per kind of series, with nothing mapped and
//! nothing guessed.

use super::{ApiError, MAX_OBSERVATIONS, invalid};
use crate::time::{TimeFormat, TimeReader};
use degenview_data_core::{
    Availability, DataKind, FieldName, Observation, SymbolDefinition, Values,
};
use serde_json::{Map, Value, json};

/// A number of milliseconds smaller than this is 1973 or earlier: a time in seconds, most likely.
const SMALLEST_MILLIS: i64 = 100_000_000_000;
/// The longest key kept.
const KEY_CHARS: usize = 64;
/// The most problems one refusal lists.
const DETAILS: usize = 20;

/// A time: Unix milliseconds as a number, or an ISO 8601 text. Text without an offset is read in
/// the series' time zone.
pub(super) fn time(value: &Value, series: &SymbolDefinition) -> Result<i64, String> {
    match value {
        Value::Number(number) => match number.as_i64() {
            Some(millis) if millis.unsigned_abs() >= SMALLEST_MILLIS.unsigned_abs() => Ok(millis),
            _ => Err(format!(
                "{number} is not a time in milliseconds; seconds must be multiplied by 1000"
            )),
        },
        Value::String(text) => TimeReader::new(TimeFormat::Iso8601, &series.time_zone)
            .and_then(|reader| reader.read(text))
            .map_err(|error| error.to_string()),
        _ => Err("a time is a number of milliseconds or an ISO 8601 text".to_owned()),
    }
}

/// An observation in the words [`parse`] takes, with the times in milliseconds: `received` is
/// added, and `published` where it differs from `time`.
pub fn describe_observation(observation: &Observation) -> Value {
    let mut record = match &observation.values {
        Values::Bar {
            open,
            high,
            low,
            close,
            volume,
        } => json!({
            "open": open, "high": high, "low": low, "close": close, "volume": volume,
        }),
        Values::Trade { price, size } => json!({ "price": price, "size": size }),
        Values::Tick { price } => json!({ "price": price }),
        Values::Quote {
            bid,
            ask,
            bid_size,
            ask_size,
        } => json!({ "bid": bid, "ask": ask, "bid_size": bid_size, "ask_size": ask_size }),
        Values::Fields(fields) => json!({
            "values": fields
                .iter()
                .map(|(name, value)| (name.to_string(), Value::from(*value)))
                .collect::<Map<_, _>>(),
        }),
    };
    record["time"] = observation.event_ms.into();
    record["received"] = observation.ingested_ms.into();
    if observation.available_ms != observation.event_ms {
        record["published"] = observation.available_ms.into();
    }
    if !observation.key.is_empty() {
        record["key"] = observation.key.as_str().into();
    }
    record
}

/// The observations of a body: the list under `observations`, or the body itself as one.
pub(super) fn parse(
    mut body: Map<String, Value>,
    series: &SymbolDefinition,
    now_ms: i64,
) -> Result<Vec<Observation>, ApiError> {
    let records = match body.remove("observations") {
        Some(Value::Array(records)) => {
            if let Some(extra) = body.keys().next() {
                return Err(invalid(format!("unknown field {extra}")));
            }
            records
        }
        Some(_) => return Err(invalid("\"observations\" must be a list")),
        None => vec![Value::Object(body)],
    };
    if records.len() > MAX_OBSERVATIONS {
        return Err(ApiError::new(
            413,
            "too_many_observations",
            format!("at most {MAX_OBSERVATIONS} observations in one request"),
        ));
    }
    let mut batch = Vec::with_capacity(records.len());
    let mut problems = Vec::new();
    for (index, record) in records.into_iter().enumerate() {
        match one(record, series, now_ms) {
            Ok(observation) => batch.push(observation),
            Err(problem) if problems.len() < DETAILS => problems.push((index, problem)),
            Err(_) => {}
        }
    }
    if problems.is_empty() {
        return Ok(batch);
    }
    let mut error = ApiError::new(
        400,
        "invalid_observation",
        "nothing was stored: some observations are not valid",
    );
    error.details = problems;
    Err(error)
}

fn one(record: Value, series: &SymbolDefinition, now_ms: i64) -> Result<Observation, String> {
    let Value::Object(mut record) = record else {
        return Err("an observation is a JSON object".to_owned());
    };
    let event_ms = match record.remove("time") {
        Some(value) => time(&value, series)?,
        None => return Err("time is missing".to_owned()),
    };
    let published = match record.remove("published") {
        None | Some(Value::Null) => None,
        Some(value) => Some(time(&value, series)?),
    };
    let available_ms = match (series.availability, published) {
        (Availability::Published, Some(published)) => published,
        (Availability::Published, None) => {
            return Err("published is missing: this series says when each value was known".into());
        }
        (_, Some(_)) => {
            return Err("this series was not registered with published times".to_owned());
        }
        (Availability::Lag { ms }, None) => event_ms.saturating_add(ms),
        (Availability::EventTime, None) => event_ms,
    };
    let key = match record.remove("key") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) => number.to_string(),
        Some(_) => return Err("key is a text or a number".to_owned()),
    };
    if key.chars().count() > KEY_CHARS {
        return Err(format!("key has at most {KEY_CHARS} characters"));
    }
    let values = values(&mut record, series)?;
    if let Some(extra) = record.keys().next() {
        return Err(format!("unknown field {extra}"));
    }
    values
        .check(series.kind)
        .map_err(|error| error.to_string())?;
    Ok(Observation {
        event_ms,
        available_ms,
        ingested_ms: now_ms,
        key,
        values,
    })
}

fn optional(record: &mut Map<String, Value>, name: &str) -> Result<Option<f64>, String> {
    match record.remove(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{name} is not a number")),
    }
}

fn required(record: &mut Map<String, Value>, name: &str) -> Result<f64, String> {
    optional(record, name)?.ok_or_else(|| format!("{name} is missing"))
}

fn values(record: &mut Map<String, Value>, series: &SymbolDefinition) -> Result<Values, String> {
    Ok(match series.kind {
        DataKind::Candles => Values::Bar {
            open: required(record, "open")?,
            high: required(record, "high")?,
            low: required(record, "low")?,
            close: required(record, "close")?,
            volume: optional(record, "volume")?,
        },
        DataKind::Trades => Values::Trade {
            price: required(record, "price")?,
            size: optional(record, "size")?,
        },
        DataKind::Ticks => Values::Tick {
            price: required(record, "price")?,
        },
        DataKind::Quotes => Values::Quote {
            bid: optional(record, "bid")?,
            ask: optional(record, "ask")?,
            bid_size: optional(record, "bid_size")?,
            ask_size: optional(record, "ask_size")?,
        },
        DataKind::Values => Values::Fields(fields(record, series)?),
    })
}

/// `"values": {"score": 1}`, or `"value": 1` for a series of one field. A field left out has no
/// value at that time.
fn fields(
    record: &mut Map<String, Value>,
    series: &SymbolDefinition,
) -> Result<Vec<(FieldName, f64)>, String> {
    match record.remove("values") {
        Some(Value::Object(mut named)) => {
            let given: Vec<String> = named.keys().cloned().collect();
            let mut found = Vec::new();
            for name in given {
                let field = FieldName::parse(&name)
                    .ok()
                    .filter(|field| series.fields.contains(field))
                    .ok_or_else(|| format!("the series has no field {name}"))?;
                if let Some(value) = optional(&mut named, &name)? {
                    found.push((field, value));
                }
            }
            // In the order the series names them.
            found.sort_by_key(|(field, _)| series.fields.iter().position(|held| held == field));
            if found.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Err("a field is named twice".to_owned());
            }
            Ok(found)
        }
        Some(_) => Err("\"values\" is an object of field names and numbers".to_owned()),
        None => match series.fields.as_slice() {
            [only] => Ok(vec![(only.clone(), required(record, "value")?)]),
            _ => Err("give \"values\": the series has several fields".to_owned()),
        },
    }
}
