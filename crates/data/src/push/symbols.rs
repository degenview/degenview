//! Registering a series and describing one.

use super::{ApiError, Context, MAX_SYMBOLS, Outcome};
use degenview_data_core::{
    Availability, Classification, DataKind, FieldName, QuoteSide, SessionCalendar, SymbolCode,
    SymbolDefinition,
};
use degenview_market_core::Timeframe;
use serde::Deserialize;
use serde_json::{Value, json};

/// The longest names and notes kept.
const NAME_CHARS: usize = 80;
const DESCRIPTION_CHARS: usize = 500;
const UNIT_CHARS: usize = 12;
const MAX_FIELDS: usize = 32;

/// What a registration may say. What is left out stays as it is.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    name: Option<String>,
    description: Option<String>,
    kind: Option<DataKind>,
    class: Option<Classification>,
    currency: Option<String>,
    unit: Option<String>,
    decimals: Option<u8>,
    min_tick: Option<f64>,
    time_zone: Option<String>,
    calendar: Option<SessionCalendar>,
    resolution: Option<Timeframe>,
    fields: Option<Vec<FieldName>>,
    quote_side: Option<QuoteSide>,
    has_volume: Option<bool>,
    availability: Option<Availability>,
    update_every_secs: Option<u64>,
    stale_after_secs: Option<u64>,
    retention_days: Option<u32>,
}

/// A series as the API names it, in the words [`Spec`] takes.
pub fn describe(series: &SymbolDefinition) -> Value {
    json!({
        "symbol": format!("CUSTOM:{}", series.code),
        "name": series.name,
        "description": series.description,
        "kind": series.kind,
        "class": series.class,
        "currency": series.currency,
        "unit": series.unit,
        "decimals": series.decimals,
        "min_tick": series.min_tick,
        "time_zone": series.time_zone,
        "calendar": series.calendar,
        "resolution": series.resolution,
        "fields": series.fields,
        "quote_side": series.quote_side,
        "has_volume": series.has_volume,
        "availability": series.availability,
        "update_every_secs": series.update_every_secs,
        "stale_after_secs": series.stale_after_secs,
        "retention_days": series.retention_days,
    })
}

fn refused(message: impl Into<String>) -> ApiError {
    ApiError::new(400, "invalid_symbol", message)
}

fn short(text: String, most: usize, what: &str) -> Result<String, ApiError> {
    let text = text.trim().to_owned();
    if text.chars().count() > most || text.chars().any(char::is_control) {
        return Err(refused(format!(
            "{what} has at most {most} plain characters"
        )));
    }
    Ok(text)
}

/// Adds the series `code`, or changes its description. What the data already stored depends on
/// stays: the kind, the length of a candle, when values count as known, and the fields there are.
pub(super) fn register(
    code: SymbolCode,
    body: &[u8],
    context: &Context<'_>,
) -> Result<Outcome, ApiError> {
    context.may(context.permissions.register, "register series")?;
    let spec: Spec = serde_json::from_slice(body)
        .map_err(|error| ApiError::new(400, "invalid_json", error.to_string()))?;
    let held = context.series.iter().find(|series| series.code == code);
    if held.is_some_and(|series| series.source != context.source) {
        return Err(ApiError::new(
            409,
            "symbol_taken",
            format!("another source already has the series {code}"),
        ));
    }
    let new = held.is_none();
    let mut definition = match held {
        Some(series) => series.clone(),
        None => {
            if context.own().count() >= MAX_SYMBOLS {
                return Err(ApiError::new(
                    409,
                    "too_many_symbols",
                    format!("a source registers at most {MAX_SYMBOLS} series"),
                ));
            }
            let kind = spec
                .kind
                .ok_or_else(|| refused("a new series needs a kind"))?;
            let mut definition = SymbolDefinition::new(code.clone(), context.source, kind);
            definition.has_volume = matches!(kind, DataKind::Candles | DataKind::Trades);
            definition.resolution = spec.resolution;
            definition.availability = spec.availability.unwrap_or_default();
            definition
        }
    };
    let fixed = |what: &str| {
        Err(ApiError::new(
            409,
            "symbol_fixed",
            format!("{what} of a series cannot change; register another series"),
        ))
    };
    if spec.kind.is_some_and(|kind| kind != definition.kind) {
        return fixed("the kind");
    }
    if spec.resolution.is_some() && spec.resolution != definition.resolution {
        return fixed("the candle length");
    }
    if spec
        .availability
        .is_some_and(|from| from != definition.availability)
    {
        return fixed("the availability");
    }
    if let Some(fields) = spec.fields {
        if fields.len() > MAX_FIELDS {
            return Err(refused(format!("at most {MAX_FIELDS} fields")));
        }
        if !fields.starts_with(&definition.fields) {
            return fixed("an existing field");
        }
        definition.fields = fields;
    }
    if let Some(name) = spec.name {
        definition.name = short(name, NAME_CHARS, "name")?;
    }
    if let Some(description) = spec.description {
        definition.description = short(description, DESCRIPTION_CHARS, "description")?;
    }
    // An empty text takes the currency or unit away.
    if let Some(currency) = spec.currency {
        definition.currency =
            Some(short(currency, UNIT_CHARS, "currency")?).filter(|currency| !currency.is_empty());
    }
    if let Some(unit) = spec.unit {
        definition.unit = Some(short(unit, UNIT_CHARS, "unit")?).filter(|unit| !unit.is_empty());
    }
    definition.class = spec.class.unwrap_or(definition.class);
    definition.decimals = spec.decimals.or(definition.decimals);
    definition.min_tick = spec.min_tick.or(definition.min_tick);
    if let Some(zone) = spec.time_zone {
        definition.time_zone = zone;
    }
    definition.calendar = spec.calendar.unwrap_or(definition.calendar);
    definition.quote_side = spec.quote_side.unwrap_or(definition.quote_side);
    definition.has_volume = spec.has_volume.unwrap_or(definition.has_volume);
    definition.update_every_secs = spec.update_every_secs.or(definition.update_every_secs);
    definition.stale_after_secs = spec.stale_after_secs.or(definition.stale_after_secs);
    // 0 keeps everything again.
    if let Some(days) = spec.retention_days {
        let days = (days > 0).then_some(days);
        // Keeping history for less time removes what is older, as a delete does.
        let removes = !new
            && days.is_some_and(|days| definition.retention_days.is_none_or(|held| days < held));
        if removes {
            context.may(
                context.permissions.delete,
                "shorten how long history is kept",
            )?;
        }
        definition.retention_days = days;
    }
    if let Some(problem) = definition.problems().into_iter().next() {
        return Err(refused(problem.to_string()));
    }
    Ok(Outcome::Register {
        definition: Box::new(definition),
        new,
    })
}
