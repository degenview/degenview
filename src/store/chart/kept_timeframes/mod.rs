//! The own timeframes of charts, kept beside the rows that hold them.
//!
//! A build from before charts could have timeframes of their own drops them (and the layout's
//! switch) from every `tab` and `saved_view` row it writes: opening and quitting it rewrites the
//! session, saving one layout rewrites them all. It leaves a setting it does not know alone, so
//! each write of those tables also records what such a build would lose under [`KEY`], and a read
//! puts it back on a row that no longer says whether its timeframes are linked.
//!
//! A write by the app is the truth: its rows replace the table's records. A write that passes on
//! rows from elsewhere (iCloud Sync) may carry a stripped one, which must not erase what it is
//! to be restored from.
//!
//! This works on the stored JSON, so it needs no knowledge of the types and serves both tables.
//! The record is this machine's own and is never synced: it protects what this machine wrote,
//! including a copy an older build elsewhere stripped and synced back.

use serde_json::{Map, Value, json};

/// The setting the record is under: table, then document id.
pub const KEY: &str = "chart.keptTimeframes";

/// The tables whose rows hold charts.
pub fn keeps(table: &str) -> bool {
    table == "tab" || table == "saved_view"
}

/// What a stored row says about its timeframes.
pub enum Says {
    /// Unlinked: this is what an older build would lose.
    Unlinked(Value),
    /// Linked again after having been unlinked.
    Linked,
    /// Nothing: a row that was never unlinked, or one an older build stripped.
    Nothing,
}

pub fn says(row: &Value) -> Says {
    if row.pointer("/sync/timeframe_relinked").is_some()
        || row.pointer("/sync/timeframe") == Some(&Value::Bool(true))
    {
        return Says::Linked;
    }
    match record_of(row) {
        Some(record) => Says::Unlinked(record),
        None => Says::Nothing,
    }
}

/// What an older build would lose of `row`: `None` for a row whose timeframes are linked, which
/// loses nothing.
fn record_of(row: &Value) -> Option<Value> {
    if row.pointer("/sync/timeframe") != Some(&Value::Bool(false)) {
        return None;
    }
    let charts: Vec<Value> = row
        .get("charts")?
        .as_array()?
        .iter()
        .filter(|chart| chart.get("timeframe").is_some())
        .map(|chart| {
            json!({
                "id": chart.get("id"),
                "source": chart.get("source"),
                "symbol": chart.get("symbol"),
                "timeframe": chart.get("timeframe"),
            })
        })
        .collect();
    Some(json!({
        "shared": row.get("timeframe"),
        // Tab ids are reused: a tab that opened another layout since is another tab.
        "layout": row.get("active_view"),
        "charts": charts,
    }))
}

/// Puts `record` back on `row` if an older build wrote the row since: it says nothing about
/// linking. Not when the tab shows another layout, nor when the layout's shared timeframe has changed, which is the person's choice
/// made there, and only onto charts that are still of the same market.
pub fn restore(row: &mut Value, record: &Value) {
    if !matches!(says(row), Says::Nothing)
        || row.get("timeframe") != record.get("shared")
        || row.get("active_view").unwrap_or(&Value::Null)
            != record.get("layout").unwrap_or(&Value::Null)
    {
        return;
    }
    let Some(kept) = record.get("charts").and_then(Value::as_array) else {
        return;
    };
    let mut restored = 0;
    if let Some(charts) = row.get_mut("charts").and_then(Value::as_array_mut) {
        for chart in charts {
            let found = kept.iter().find(|kept| {
                ["id", "source", "symbol"]
                    .iter()
                    .all(|field| kept.get(field) == chart.get(field))
            });
            if let (Some(found), Some(chart)) = (found, chart.as_object_mut())
                && let Some(timeframe) = found.get("timeframe")
            {
                chart.insert("timeframe".into(), timeframe.clone());
                restored += 1;
            }
        }
    }
    // None of the charts it was about is left: the row stays as it is, linked.
    if restored == 0 && !kept.is_empty() {
        return;
    }
    if let Some(row) = row.as_object_mut() {
        let sync = row
            .entry("sync")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(sync) = sync.as_object_mut() {
            sync.insert("timeframe".into(), Value::Bool(false));
        }
    }
}

#[cfg(test)]
mod tests;
