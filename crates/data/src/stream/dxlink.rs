//! What dxFeed's dxLink protocol sends among the rows that is no data.
//!
//! It reads data asked for as objects (`FULL`), whose rows name their `eventFlags`. It goes by the
//! message itself, not by a setting, so that it holds for a source made by hand and for one saved
//! before this was known, as for one made with the dxFeed form.

use serde_json::Value;

/// The bit of `eventFlags` that says the event of this place is to be removed (dxFeed's API
/// reference, `IndexedEvent`).
const REMOVE_EVENT: u64 = 0x02;

/// Whether `event`, one of the rows of `message`, takes a bar back and holds none: the
/// server writes every price as `NaN`. A snapshot can end with one too, at the time asked from.
pub(super) fn is_removal(message: &Value, event: &Value) -> bool {
    message.get("type").and_then(Value::as_str) == Some("FEED_DATA")
        && event
            .get("eventFlags")
            .and_then(Value::as_u64)
            .is_some_and(|flags| flags & REMOVE_EVENT != 0)
}
