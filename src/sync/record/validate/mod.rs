//! Remote records are untrusted input even though they come from the user's own iCloud: another
//! Mac may run a different version, a bug may have written garbage, and a malformed record must
//! never crash the app or reach a store. Everything here is structural and bounded; semantic
//! repair (broken chart references, duplicate ids) belongs to the merge and apply layers.

use super::policy::EntityKind;
use super::{FAVORITES_ID, MAX_RAW_PAYLOAD_BYTES, SCHEMA_VERSION, SyncRecord};
use crate::model::annotation::asset::StoredAsset;
use crate::service::annotation::ingest;
use serde_json::Value;

/// Same bound the Pine lexer enforces on a source (`Limits::source_characters`).
pub const MAX_SCRIPT_SOURCE_CHARS: usize = 500_000;
/// Older versions named scripts up to 250 bytes; the store shortens what is longer than its own.
pub const MAX_SCRIPT_NAME_CHARS: usize = 250;
/// Drawings keep their own anchor and text bounds (`model::drawings`).
pub const MAX_DRAWING_ARRAY: usize = crate::model::drawings::MAX_POINTS;
pub const MAX_DRAWING_STRING: usize = 10_000;
pub const MAX_CHARTS_PER_LAYOUT: usize = 64;
pub const MAX_WATCHLIST_ENTRIES: usize = crate::model::watchlist::MAX_ENTRIES_PER_LIST;
pub const MAX_NAME_CHARS: usize = crate::model::watchlist::MAX_NAME_CHARS;
/// A paper account's history is bounded by the record's size, this only stops absurd shapes.
pub const MAX_PAPER_ROWS: usize = 20_000;
pub const MAX_DEVICE_ID_CHARS: usize = 64;
pub const MAX_SETTING_BYTES: usize = 100_000;
pub const MAX_JSON_DEPTH: usize = 64;
/// Prices and timestamps in millisecond epochs stay far below this.
pub const MAX_ABS_NUMBER: f64 = 1e18;

/// The rule a record broke. Nobody is shown these: they say in a test or a debugger what was wrong
/// with a record that waits in the inbox.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Rejection {
    #[error("schema version 0")]
    SchemaVersionZero,
    #[error("payload is {bytes} bytes")]
    PayloadTooLarge { bytes: usize },
    #[error("payload is not valid JSON")]
    NotJson,
    #[error("payload is nested too deeply")]
    NestedTooDeeply,
    #[error("a number is out of range")]
    NumberOutOfRange,
    #[error("payload is not an object")]
    NotAnObject,
    #[error("`{key}` is missing or not a list")]
    NotAList { key: &'static str },
    #[error("`{key}` is missing")]
    NameMissing { key: &'static str },
    #[error("`{key}` is too long")]
    NameTooLong { key: &'static str },
    #[error("{} has no numeric id", .kind.prefix())]
    NoNumericId { kind: EntityKind },
    #[error("{} id does not match its record name", .kind.prefix())]
    OtherId { kind: EntityKind },
    #[error("setting is not synced")]
    SettingNotSynced,
    #[error("setting is too large")]
    SettingTooLarge,
    #[error("layout has {count} charts")]
    TooManyCharts { count: usize },
    #[error("chart has no id")]
    ChartWithoutId,
    #[error("an applied Pine source is too long")]
    AppliedSourceTooLong,
    #[error("drawing record name is not layout.chart.drawing")]
    DrawingRecordName,
    #[error("drawing is missing")]
    DrawingMissing,
    #[error("a shared drawing names no market")]
    DrawingWithoutMarket,
    #[error("a shared drawing's market is not one")]
    DrawingMarket,
    #[error("a drawing has too many points")]
    DrawingTooManyPoints,
    #[error("a drawing has text that is too long")]
    DrawingTextTooLong,
    #[error("a picture record is malformed")]
    PictureMalformed,
    #[error("a picture's id is not its record's")]
    PictureOtherId,
    /// Not a PNG or JPEG of the size it says, or not the bytes its name is the hash of.
    #[error("a picture is not what its name says")]
    PictureContent,
    #[error("watchlist has {count} entries")]
    TooManyWatchlistEntries { count: usize },
    #[error("watchlist has a row this version does not know")]
    UnknownWatchlistRow,
    #[error("a section title is too long")]
    SectionTitleTooLong,
    #[error("transaction has no portfolio")]
    TransactionWithoutPortfolio,
    #[error("bundle has no account")]
    BundleWithoutAccount,
    #[error("bundle has no owner")]
    BundleWithoutOwner,
    #[error("bundle owner is not a device id")]
    BundleOwner,
    #[error("`{key}` has {count} rows")]
    TooManyRows { key: &'static str, count: usize },
    #[error("`{key}` has a row that is not an object")]
    RowNotAnObject { key: &'static str },
    #[error("script has no id")]
    ScriptWithoutId,
    #[error("script id does not match its record name")]
    ScriptOtherId,
    #[error("script id is not 32 hex digits")]
    ScriptIdShape,
    #[error("script has no name")]
    ScriptWithoutName,
    #[error("script name is not a legal file name")]
    ScriptName,
    #[error("script has no source")]
    ScriptWithoutSource,
    #[error("script source is too long")]
    ScriptSourceTooLong,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Safe to hand to the merge layer.
    Accept(Value),
    /// Written by a newer app: keep the raw record, apply after an update.
    NewerSchema,
    /// Unusable; keep the raw record for diagnostics, never apply.
    Reject(Rejection),
}

pub fn validate(record: &SyncRecord) -> Verdict {
    if record.schema_version == 0 {
        return Verdict::Reject(Rejection::SchemaVersionZero);
    }
    if record.schema_version > SCHEMA_VERSION {
        return Verdict::NewerSchema;
    }
    if record.payload.len() > MAX_RAW_PAYLOAD_BYTES {
        return Verdict::Reject(Rejection::PayloadTooLarge {
            bytes: record.payload.len(),
        });
    }
    let Ok(value) = serde_json::from_slice::<Value>(&record.payload) else {
        return Verdict::Reject(Rejection::NotJson);
    };
    match check(record, &value) {
        Ok(()) => Verdict::Accept(value),
        Err(reason) => Verdict::Reject(reason),
    }
}

fn check(record: &SyncRecord, value: &Value) -> Result<(), Rejection> {
    if depth(value) > MAX_JSON_DEPTH {
        return Err(Rejection::NestedTooDeeply);
    }
    check_numbers(value)?;
    let kind = record.name.kind;
    let id = record.name.id.as_str();
    match kind {
        EntityKind::Setting => {
            // A key this version keeps on the Mac (MCP, consent, AI preferences, the proxy, the update channel,
            // anything it does not know) is never written from iCloud, whoever put the record there.
            if !super::policy::setting_is_portable(id) {
                return Err(Rejection::SettingNotSynced);
            }
            if record.payload.len() > MAX_SETTING_BYTES {
                return Err(Rejection::SettingTooLarge);
            }
            Ok(())
        }
        EntityKind::Layout => {
            let object = object(value)?;
            id_matches_number(object, id, kind)?;
            name_ok(object, "name")?;
            let charts = array(object, "charts")?;
            if charts.len() > MAX_CHARTS_PER_LAYOUT {
                return Err(Rejection::TooManyCharts {
                    count: charts.len(),
                });
            }
            for chart in charts {
                let chart = self::object(chart)?;
                chart
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or(Rejection::ChartWithoutId)?;
                check_pine_sources(chart)?;
            }
            Ok(())
        }
        EntityKind::LayoutDrawing => {
            let object = object(value)?;
            if record.name.layout_drawing_parts().is_none() {
                return Err(Rejection::DrawingRecordName);
            }
            bound_collections(object.get("drawing").ok_or(Rejection::DrawingMissing)?)
        }
        EntityKind::SyncedDrawing => {
            let object = object(value)?;
            id_matches_number(object, id, kind)?;
            let market = object
                .get("market")
                .and_then(Value::as_str)
                .ok_or(Rejection::DrawingWithoutMarket)?;
            if market.is_empty() || market.chars().count() > MAX_NAME_CHARS {
                return Err(Rejection::DrawingMarket);
            }
            bound_collections(object.get("drawing").ok_or(Rejection::DrawingMissing)?)
        }
        EntityKind::DrawingAsset => {
            // Held to what a picture is before anything else looks at it: the bytes are decoded
            // and hashed here, so a record whose name is not the hash of its bytes, or which is
            // not a PNG or JPEG of the size it says, never reaches the store.
            let asset: StoredAsset =
                serde_json::from_value(value.clone()).map_err(|_| Rejection::PictureMalformed)?;
            if asset.id != id {
                return Err(Rejection::PictureOtherId);
            }
            ingest::verified_bytes(&asset)
                .map(|_| ())
                .ok_or(Rejection::PictureContent)
        }
        EntityKind::Watchlist => {
            let object = object(value)?;
            if id != FAVORITES_ID {
                id_matches_number(object, id, kind)?;
            }
            name_ok(object, "name")?;
            let entries = array(object, "entries")?;
            if entries.len() > MAX_WATCHLIST_ENTRIES {
                return Err(Rejection::TooManyWatchlistEntries {
                    count: entries.len(),
                });
            }
            // A row this build does not know (a newer shape) keeps the whole list in the
            // inbox unchanged, instead of being stripped when the list is merged.
            for entry in entries {
                let known = entry.as_object().is_some_and(|variant| {
                    variant.len() == 1
                        && (variant.contains_key("Instrument") || variant.contains_key("Section"))
                });
                if !known {
                    return Err(Rejection::UnknownWatchlistRow);
                }
                if let Some(title) = entry
                    .get("Section")
                    .and_then(|section| section.get("title"))
                    .and_then(Value::as_str)
                    && title.chars().count() > MAX_NAME_CHARS
                {
                    return Err(Rejection::SectionTitleTooLong);
                }
            }
            Ok(())
        }
        EntityKind::ChartTemplate
        | EntityKind::DrawingTemplate
        | EntityKind::EditorTheme
        | EntityKind::AppTheme => {
            let object = object(value)?;
            id_matches_number(object, id, kind)?;
            name_ok(object, "name")
        }
        EntityKind::Alert => {
            let object = object(value)?;
            id_matches_number(object, id, kind)
        }
        EntityKind::Portfolio => {
            let object = object(value)?;
            id_matches_number(object, id, kind)?;
            name_ok(object, "name")
        }
        EntityKind::PortfolioTransaction => {
            let object = object(value)?;
            id_matches_number(object, id, kind)?;
            object
                .get("portfolio_id")
                .and_then(Value::as_u64)
                .ok_or(Rejection::TransactionWithoutPortfolio)?;
            Ok(())
        }
        EntityKind::PaperAccount => {
            let object = object(value)?;
            let account = self::object(
                object
                    .get("account")
                    .ok_or(Rejection::BundleWithoutAccount)?,
            )?;
            id_matches_number(account, id, kind)?;
            name_ok(account, "name")?;
            let owner = object
                .get("owner")
                .and_then(Value::as_str)
                .ok_or(Rejection::BundleWithoutOwner)?;
            if owner.is_empty() || owner.chars().count() > MAX_DEVICE_ID_CHARS {
                return Err(Rejection::BundleOwner);
            }
            for (key, _) in super::paper::COLLECTIONS {
                let rows = array(object, key)?;
                if rows.len() > MAX_PAPER_ROWS {
                    return Err(Rejection::TooManyRows {
                        key,
                        count: rows.len(),
                    });
                }
                if rows.iter().any(|row| !row.is_object()) {
                    return Err(Rejection::RowNotAnObject { key });
                }
            }
            Ok(())
        }
        EntityKind::Script => {
            let object = object(value)?;
            let stored = object
                .get("id")
                .and_then(Value::as_str)
                .ok_or(Rejection::ScriptWithoutId)?;
            if stored != id {
                return Err(Rejection::ScriptOtherId);
            }
            if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(Rejection::ScriptIdShape);
            }
            script_name_ok(object.get("name").and_then(Value::as_str))?;
            let source = object
                .get("source")
                .and_then(Value::as_str)
                .ok_or(Rejection::ScriptWithoutSource)?;
            if source.chars().count() > MAX_SCRIPT_SOURCE_CHARS {
                return Err(Rejection::ScriptSourceTooLong);
            }
            Ok(())
        }
    }
}

fn object(value: &Value) -> Result<&serde_json::Map<String, Value>, Rejection> {
    value.as_object().ok_or(Rejection::NotAnObject)
}

fn array<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<&'a Vec<Value>, Rejection> {
    object
        .get(key)
        .and_then(Value::as_array)
        .ok_or(Rejection::NotAList { key })
}

fn id_matches_number(
    object: &serde_json::Map<String, Value>,
    id: &str,
    kind: EntityKind,
) -> Result<(), Rejection> {
    let stored = object
        .get("id")
        .and_then(Value::as_u64)
        .ok_or(Rejection::NoNumericId { kind })?;
    if stored.to_string() == id {
        Ok(())
    } else {
        Err(Rejection::OtherId { kind })
    }
}

fn name_ok(object: &serde_json::Map<String, Value>, key: &'static str) -> Result<(), Rejection> {
    let name = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or(Rejection::NameMissing { key })?;
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(Rejection::NameTooLong { key });
    }
    Ok(())
}

/// A script name becomes a file name, so it must not escape the Scripts folder.
fn script_name_ok(name: Option<&str>) -> Result<(), Rejection> {
    let name = name.ok_or(Rejection::ScriptWithoutName)?;
    let trimmed = name.trim();
    if trimmed.is_empty()
        || name.chars().count() > MAX_SCRIPT_NAME_CHARS
        || trimmed.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err(Rejection::ScriptName);
    }
    Ok(())
}

fn check_pine_sources(chart: &serde_json::Map<String, Value>) -> Result<(), Rejection> {
    let Some(instances) = chart.get("pine_instances").and_then(Value::as_array) else {
        return Ok(());
    };
    for instance in instances {
        let source = instance.get("source").and_then(Value::as_str).unwrap_or("");
        if source.chars().count() > MAX_SCRIPT_SOURCE_CHARS {
            return Err(Rejection::AppliedSourceTooLong);
        }
    }
    Ok(())
}

/// Drawing geometry is bounded by array length and string length, whatever the tool.
fn bound_collections(value: &Value) -> Result<(), Rejection> {
    match value {
        Value::Array(items) => {
            if items.len() > MAX_DRAWING_ARRAY {
                return Err(Rejection::DrawingTooManyPoints);
            }
            items.iter().try_for_each(bound_collections)
        }
        Value::Object(map) => map.values().try_for_each(bound_collections),
        Value::String(text) if text.chars().count() > MAX_DRAWING_STRING => {
            Err(Rejection::DrawingTextTooLong)
        }
        _ => Ok(()),
    }
}

fn check_numbers(value: &Value) -> Result<(), Rejection> {
    match value {
        // Integers are always fine (entity ids are nanosecond timestamps near 1.7e18); only
        // floating-point prices and coordinates need a sanity bound.
        Value::Number(number) if number.is_f64() => match number.as_f64() {
            Some(float) if float.is_finite() && float.abs() <= MAX_ABS_NUMBER => Ok(()),
            _ => Err(Rejection::NumberOutOfRange),
        },
        Value::Array(items) => items.iter().try_for_each(check_numbers),
        Value::Object(map) => map.values().try_for_each(check_numbers),
        _ => Ok(()),
    }
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Object(map) => 1 + map.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests;
