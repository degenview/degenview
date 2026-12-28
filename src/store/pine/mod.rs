//! Local Pine alert definitions, legacy backups, and persistent delivery history.

use crate::model::alert::AlertDeliveryState;
use crate::model::alert::pine::{
    PineAlertFrequency, PineAlertSelector, PineAlertState, PineAlertSubscription,
};
use crate::model::watchlist::new_id;
use crate::model::webhook::{WebhookDeliveryRecord, WebhookDeliverySource};
use crate::store::{Document, Store, undecodable};
use degenview_pine::runtime::state::AlertEvent;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

const PINE_ALERT_HISTORY_LIMIT: i64 = 5_000;
const PINE_ALERT_CLAIM_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

impl Document for PineAlertSubscription {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

/// The message and configuration facts captured when a Pine alert fired. History can still
/// describe a trigger after its definition is edited or deleted.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PineAlertHistoryEvent {
    pub id: u64,
    pub alert_id: u64,
    pub revision: u64,
    pub name: String,
    pub script_name: String,
    pub symbol_key: String,
    pub timeframe: String,
    pub timestamp_ms: i64,
    pub bar_time_ms: i64,
    pub site: usize,
    pub message: String,
    pub frequency: String,
    pub condition_frequency: Option<PineAlertFrequency>,
    pub confirmed: bool,
    pub realtime: bool,
    pub desktop_delivery: AlertDeliveryState,
    pub webhook_endpoint_ids: Vec<u64>,
    #[serde(skip)]
    pub webhook_deliveries: Vec<WebhookDeliveryRecord>,
}

/// The once-per-bar claim of a signal: the alert, the execution it belongs to (`identity_hash`),
/// the call site, the bar and the frequency. Before the identity was part of it a claim read
/// `alert|site|bar|frequency`; see [`legacy_claim_key`].
pub fn claim_key(
    subscription_id: u64,
    identity_hash: &str,
    site: usize,
    bar_time_ms: i64,
    frequency: &str,
) -> String {
    format!("{subscription_id}|{identity_hash}|{site}|{bar_time_ms}|{frequency}")
}

/// The claim an earlier build recorded for what `key` claims now: the same without the identity.
fn legacy_claim_key(key: &str) -> Option<String> {
    let mut parts = key.split('|');
    let (alert, _identity, rest) = (parts.next()?, parts.next()?, parts.collect::<Vec<_>>());
    (rest.len() == 3).then(|| format!("{alert}|{}", rest.join("|")))
}

/// A recorded trigger and where it is to be delivered: the stored definition's current
/// destinations (the runner's copy can be one edit behind), with the desktop notification still
/// pending only if the caller offered it and the stored definition asks for it.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedPineAlert {
    pub id: u64,
    pub webhook_endpoint_ids: Vec<u64>,
    pub desktop: bool,
    pub sound: bool,
}

impl PineAlertHistoryEvent {
    pub fn from_signal(
        subscription: &PineAlertSubscription,
        signal: &AlertEvent,
        now_ms: i64,
    ) -> Self {
        let snapshot = subscription.snapshot.as_ref();
        let name = snapshot
            .map(|snapshot| snapshot.name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&subscription.script_name);
        Self {
            id: 0,
            alert_id: subscription.id,
            revision: snapshot.map_or(0, |snapshot| snapshot.revision),
            name: name.to_owned(),
            script_name: subscription.script_name.clone(),
            symbol_key: subscription.symbol_key.clone(),
            timeframe: subscription.timeframe.clone(),
            timestamp_ms: now_ms,
            bar_time_ms: signal.time,
            site: signal.signal_site,
            message: signal.message.clone(),
            frequency: signal.frequency.pine_name().to_owned(),
            condition_frequency: snapshot.and_then(|snapshot| {
                matches!(snapshot.selector, PineAlertSelector::Condition(_))
                    .then_some(snapshot.frequency)
            }),
            confirmed: signal.is_confirmed,
            realtime: signal.is_realtime,
            desktop_delivery: if snapshot.is_none_or(|snapshot| snapshot.desktop) {
                AlertDeliveryState::Pending
            } else {
                AlertDeliveryState::Suppressed
            },
            webhook_endpoint_ids: subscription.webhook_endpoint_ids.clone(),
            webhook_deliveries: Vec::new(),
        }
    }
}

impl Store {
    pub(super) fn create_pine_alert_schema(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS pine_alert_event (
                id TEXT PRIMARY KEY,
                subscription_id TEXT NOT NULL,
                dedupe_key TEXT UNIQUE,
                timestamp INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS pine_alert_event_on_subscription
                ON pine_alert_event (subscription_id, timestamp);
            CREATE TABLE IF NOT EXISTS pine_alert_history (
                rowid INTEGER PRIMARY KEY AUTOINCREMENT,
                id TEXT NOT NULL UNIQUE,
                timestamp INTEGER NOT NULL,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS pine_alert_history_on_timestamp
                ON pine_alert_history (timestamp);
            CREATE TABLE IF NOT EXISTS pine_alert_legacy (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );",
        )
    }

    pub fn pine_subscriptions(&self) -> Vec<PineAlertSubscription> {
        self.documents("pine_alert_subscription")
    }

    pub fn pine_subscriptions_strict(&self) -> rusqlite::Result<Vec<PineAlertSubscription>> {
        self.documents_strict("pine_alert_subscription")
    }

    #[cfg(test)]
    pub(crate) fn replace_pine_subscriptions(
        &self,
        subscriptions: &[PineAlertSubscription],
    ) -> rusqlite::Result<()> {
        self.replace_documents("pine_alert_subscription", subscriptions)
    }

    pub fn insert_pine_alert(&self, subscription: &PineAlertSubscription) -> rusqlite::Result<()> {
        let mut subscription = subscription.clone();
        set_revision(&mut subscription, 1)?;
        self.connection.execute(
            "INSERT INTO pine_alert_subscription (id, position, payload)
             SELECT ?1, COALESCE(MAX(position) + 1, 0), ?2 FROM pine_alert_subscription",
            params![subscription.id.to_string(), json(&subscription)?],
        )?;
        Ok(())
    }

    /// Commits a single row against the editor's last observed revision. A stale or missing row
    /// returns `false`; an unreadable row returns an error and stays intact.
    pub fn update_pine_alert(
        &self,
        subscription: &PineAlertSubscription,
        expected_revision: u64,
    ) -> rusqlite::Result<bool> {
        self.in_transaction(|| {
            let Some(current) = self.pine_alert(subscription.id)? else {
                return Ok(false);
            };
            if current.snapshot.as_ref().map(|snapshot| snapshot.revision)
                != Some(expected_revision)
            {
                return Ok(false);
            }
            let mut subscription = subscription.clone();
            subscription.created_at_ms = current.created_at_ms;
            set_revision(&mut subscription, next_revision(expected_revision)?)?;
            self.write_pine_alert(&subscription)?;
            Ok(true)
        })
    }

    pub fn delete_pine_alert(
        &self,
        id: u64,
        expected_revision: Option<u64>,
    ) -> rusqlite::Result<bool> {
        self.in_transaction(|| {
            let Some(current) = self.pine_alert(id)? else {
                return Ok(false);
            };
            if current.snapshot.map(|snapshot| snapshot.revision) != expected_revision {
                return Ok(false);
            }
            self.connection.execute(
                "DELETE FROM pine_alert_subscription WHERE id = ?1",
                [id.to_string()],
            )?;
            self.connection.execute(
                "DELETE FROM pine_alert_event WHERE subscription_id = ?1",
                [id.to_string()],
            )?;
            Ok(true)
        })
    }

    /// Reserve the original payload on first inspection. If the origin is ambiguous or the
    /// compiler fails, later launches must wait for explicit review even if the chart reappears.
    pub(crate) fn begin_pine_alert_migration(&self, id: u64) -> rusqlite::Result<bool> {
        self.connection
            .execute(
                "INSERT INTO pine_alert_legacy (id, payload)
             SELECT id, payload FROM pine_alert_subscription WHERE id = ?1
             ON CONFLICT(id) DO NOTHING",
                [id.to_string()],
            )
            .map(|count| count == 1)
    }

    /// The caller verifies the exact source and execution context of a live legacy alert. Keep
    /// its all-sites behavior and state, and never approve an ambiguous or stopped alert here.
    pub fn migrate_pine_alert(
        &self,
        original: &PineAlertSubscription,
        replacement: &PineAlertSubscription,
    ) -> rusqlite::Result<bool> {
        if !matches!(
            original.state,
            PineAlertState::Active | PineAlertState::Paused
        ) || !replacement
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.selector == PineAlertSelector::LegacyAll)
        {
            return Ok(false);
        }
        let mut replacement = replacement.clone();
        replacement.state = original.state;
        self.review_pine_alert(original, &replacement)
    }

    /// Replaces a legacy alert after its original row has been reviewed. The original JSON stays
    /// available even after a later edit or deletion removes fields from the replacement.
    pub fn review_pine_alert(
        &self,
        original: &PineAlertSubscription,
        replacement: &PineAlertSubscription,
    ) -> rusqlite::Result<bool> {
        if original.snapshot.is_some() || original.id != replacement.id {
            return Ok(false);
        }
        self.in_transaction(|| {
            let id = original.id.to_string();
            let Some(payload) = self.pine_alert_payload(original.id)? else {
                return Ok(false);
            };
            let current =
                serde_json::from_str::<PineAlertSubscription>(&payload).map_err(undecodable)?;
            if current != *original {
                return Ok(false);
            }
            let mut replacement = replacement.clone();
            replacement.created_at_ms = original.created_at_ms;
            set_revision(&mut replacement, 1)?;
            self.connection.execute(
                "INSERT INTO pine_alert_legacy (id, payload) VALUES (?1, ?2)
                 ON CONFLICT(id) DO NOTHING",
                params![id, payload],
            )?;
            self.write_pine_alert(&replacement)?;
            Ok(true)
        })
    }

    /// Expires every due alert. The new state and revision make trigger claims and edits that
    /// were based on the active row fail.
    pub fn expire_pine_alerts(&self, now_ms: i64) -> rusqlite::Result<usize> {
        self.in_transaction(|| {
            let mut count = 0;
            for mut subscription in self.pine_subscriptions() {
                let Some(snapshot) = subscription.snapshot.as_ref() else {
                    continue;
                };
                if matches!(
                    subscription.state,
                    PineAlertState::Active | PineAlertState::Paused
                ) && snapshot
                    .expires_at_ms
                    .is_some_and(|expires| expires <= now_ms)
                {
                    let revision = next_revision(snapshot.revision)?;
                    subscription.state = PineAlertState::Expired;
                    set_revision(&mut subscription, revision)?;
                    self.write_pine_alert(&subscription)?;
                    count += 1;
                }
            }
            Ok(count)
        })
    }

    /// The claim, trigger history, and OnlyOnce completion commit before any notification or
    /// webhook. The delivery follows the stored row, not the runner's copy: see
    /// [`RecordedPineAlert`]. Clearing visible history leaves the once-per-bar claims intact.
    ///
    /// `fired` is the runner's copy of the definition, which can be one edit behind the stored
    /// row. The trigger stands while the stored row is still active, unexpired and has the same
    /// execution identity: a rename or a destination edit landing at a bar close must not drop
    /// that close, which the reused controller will not emit again. The history records the
    /// copy the message was rendered with.
    pub fn record_pine_alert_event(
        &self,
        fired: &PineAlertSubscription,
        dedupe_key: Option<&str>,
        event: &PineAlertHistoryEvent,
    ) -> rusqlite::Result<Option<RecordedPineAlert>> {
        self.in_transaction(|| {
            let Some(mut subscription) = self.pine_alert(fired.id)? else {
                return Ok(None);
            };
            let Some(snapshot) = subscription.snapshot.as_ref() else {
                return Ok(None);
            };
            let identity = subscription.execution_identity();
            if !event.realtime
                || !subscription.is_active()
                || identity.is_none()
                || identity != fired.execution_identity()
                || Some(event.revision) != fired.snapshot.as_ref().map(|s| s.revision)
                || event.alert_id != fired.id
                || snapshot
                    .expires_at_ms
                    .is_some_and(|expires| expires <= event.timestamp_ms)
            {
                return Ok(None);
            }
            let alert_id = fired.id;
            let id = new_id();
            if let Some(key) = dedupe_key {
                // A bar an earlier build already claimed under the old key (an upgrade while a
                // once-per-bar alert had fired on the forming candle) is claimed.
                if let Some(legacy) = legacy_claim_key(key)
                    && self.connection.query_row(
                        "SELECT EXISTS (SELECT 1 FROM pine_alert_event WHERE dedupe_key = ?1)",
                        [legacy],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Ok(None);
                }
                if !self.insert_pine_alert_claim(id, alert_id, Some(key), event.timestamp_ms)? {
                    return Ok(None);
                }
            }
            // Where the trigger goes is read from the stored row, in this transaction: a delivery
            // edit that landed while the script was evaluating (a removed webhook, desktop
            // notifications switched off) applies to this trigger, not only to the next one.
            let recorded = RecordedPineAlert {
                id,
                webhook_endpoint_ids: subscription.webhook_endpoint_ids.clone(),
                desktop: snapshot.desktop && event.desktop_delivery == AlertDeliveryState::Pending,
                sound: snapshot.sound,
            };
            let mut event = event.clone();
            event.id = id;
            event.webhook_endpoint_ids = recorded.webhook_endpoint_ids.clone();
            if !recorded.desktop {
                event.desktop_delivery = AlertDeliveryState::Suppressed;
            }
            self.connection.execute(
                "INSERT INTO pine_alert_history (id, timestamp, payload) VALUES (?1, ?2, ?3)",
                params![id.to_string(), event.timestamp_ms, json(&event)?],
            )?;
            let oldest_row = self.connection.last_insert_rowid() - PINE_ALERT_HISTORY_LIMIT;
            self.connection.execute(
                "DELETE FROM pine_alert_history WHERE rowid <= ?1",
                [oldest_row],
            )?;
            // Claims outlive their visible history and stay valid for the current bar, including
            // long-lived synthetic bars. The runtime suppresses replay of older bars.
            let oldest_claim = event.bar_time_ms.min(
                event
                    .timestamp_ms
                    .saturating_sub(PINE_ALERT_CLAIM_RETENTION_MS),
            );
            self.connection.execute(
                "DELETE FROM pine_alert_event WHERE subscription_id = ?1 AND timestamp < ?2",
                params![alert_id.to_string(), oldest_claim],
            )?;
            let user_frequency = matches!(snapshot.selector, PineAlertSelector::Condition(_))
                || snapshot.language == crate::model::pine::script::ScriptLanguage::Mql5;
            if user_frequency && snapshot.frequency == PineAlertFrequency::OnlyOnce {
                let revision = next_revision(snapshot.revision)?;
                subscription.state = PineAlertState::Triggered;
                set_revision(&mut subscription, revision)?;
                self.write_pine_alert(&subscription)?;
            }
            Ok(Some(recorded))
        })
    }

    /// Seeds a claim as it appeared before Pine trigger history was persisted.
    #[cfg(test)]
    fn claim_pine_alert_event(
        &self,
        subscription_id: u64,
        dedupe_key: Option<&str>,
        timestamp_ms: i64,
    ) -> Option<u64> {
        let id = new_id();
        self.insert_pine_alert_claim(id, subscription_id, dedupe_key, timestamp_ms)
            .ok()
            .filter(|inserted| *inserted)
            .map(|_| id)
    }

    /// Read new events in delivery order without joining the webhook log on each UI refresh.
    /// Keep a timestamp alongside rowid because clearing the history can recycle row numbers.
    pub(crate) fn pine_since(
        &self,
        timestamp: i64,
        rowid: i64,
    ) -> rusqlite::Result<Vec<(i64, PineAlertHistoryEvent)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT rowid, payload FROM pine_alert_history WHERE (timestamp, rowid) > (?1, ?2)
             ORDER BY timestamp, rowid LIMIT 256",
        )?;
        query
            .query_map(params![timestamp, rowid], |row| {
                let raw = row.get::<_, String>(1)?;
                let event = serde_json::from_str(&raw).map_err(undecodable)?;
                Ok((row.get(0)?, event))
            })?
            .collect()
    }

    pub fn pine_alert_history(&self) -> rusqlite::Result<Vec<PineAlertHistoryEvent>> {
        let mut events: Vec<PineAlertHistoryEvent> = self.payloads_strict(
            "SELECT payload FROM pine_alert_history ORDER BY timestamp DESC, rowid DESC",
        )?;
        let ids: Vec<_> = events.iter().map(|event| event.id).collect();
        let mut webhooks = self.webhook_deliveries(&ids);
        for event in &mut events {
            if let Some(mut deliveries) = webhooks.remove(&event.id) {
                deliveries.retain(|delivery| delivery.source == WebhookDeliverySource::Pine);
                event.webhook_deliveries = deliveries;
            }
        }
        Ok(events)
    }

    pub fn clear_pine_alert_history(&self) -> rusqlite::Result<()> {
        self.connection
            .execute("DELETE FROM pine_alert_history", [])?;
        Ok(())
    }

    pub fn finish_pine_notification(&self, event_id: u64, success: bool) -> rusqlite::Result<()> {
        let outcome = if success {
            AlertDeliveryState::Delivered
        } else {
            AlertDeliveryState::Failed
        };
        self.update_pine_notification(event_id, AlertDeliveryState::Pending, outcome)
    }

    /// Settles what an earlier owner of the Pine runtime recorded but did not finish delivering:
    /// it quit or crashed between committing a trigger and sending it. Called by a new owner
    /// before it evaluates anything, so every unfinished notification belongs to an earlier one
    /// (an owner finishes its notifications before it lets go of the runtime).
    ///
    /// One transaction, so a second caller finds nothing left: every pending desktop notification
    /// is marked failed, and those recorded at or after `redeliver_since_ms` are returned for the
    /// caller to send now and settle with [`Self::redelivered_pine_notification`]. Pending Pine
    /// webhook attempts are marked interrupted and never resent, because the request may have
    /// reached the server; a request the earlier owner is still finishing records its real outcome.
    pub fn take_interrupted_pine_deliveries(
        &self,
        redeliver_since_ms: i64,
    ) -> rusqlite::Result<Vec<PineAlertHistoryEvent>> {
        use crate::model::webhook::{WebhookDeliveryError, WebhookDeliveryState};
        self.in_transaction(|| {
            self.connection.execute(
                "UPDATE webhook_delivery SET state = ?1, error = ?2
                 WHERE source = ?3 AND state = ?4",
                params![
                    WebhookDeliveryState::Failed.as_str(),
                    WebhookDeliveryError::Interrupted.as_str(),
                    WebhookDeliverySource::Pine.as_str(),
                    WebhookDeliveryState::Pending.as_str(),
                ],
            )?;
            // The pattern only narrows the scan; each payload is decoded before it is changed.
            let pattern = format!(
                "%\"desktop_delivery\":{}%",
                json(&AlertDeliveryState::Pending)?
            );
            let rows = {
                let mut query = self.connection.prepare(
                    "SELECT id, payload FROM pine_alert_history WHERE payload LIKE ?1
                     ORDER BY timestamp, rowid",
                )?;
                query
                    .query_map([pattern], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            let mut owed = Vec::new();
            for (id, payload) in rows {
                let mut event =
                    serde_json::from_str::<PineAlertHistoryEvent>(&payload).map_err(undecodable)?;
                if event.desktop_delivery != AlertDeliveryState::Pending {
                    continue;
                }
                event.desktop_delivery = AlertDeliveryState::Failed;
                self.connection.execute(
                    "UPDATE pine_alert_history SET payload = ?1 WHERE id = ?2",
                    params![json(&event)?, id],
                )?;
                if event.timestamp_ms >= redeliver_since_ms {
                    owed.push(event);
                }
            }
            Ok(owed)
        })
    }

    /// Records how sending a notification [`Self::take_interrupted_pine_deliveries`] handed out
    /// ended. One that still fails stays failed.
    pub fn redelivered_pine_notification(
        &self,
        event_id: u64,
        outcome: AlertDeliveryState,
    ) -> rusqlite::Result<()> {
        self.update_pine_notification(event_id, AlertDeliveryState::Failed, outcome)
    }

    /// Moves a trigger's desktop delivery from `from` to `to`; any other state stays.
    fn update_pine_notification(
        &self,
        event_id: u64,
        from: AlertDeliveryState,
        to: AlertDeliveryState,
    ) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            let id = event_id.to_string();
            let payload: Option<String> = self
                .connection
                .query_row(
                    "SELECT payload FROM pine_alert_history WHERE id = ?1",
                    [&id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(payload) = payload else {
                return Ok(());
            };
            let mut event =
                serde_json::from_str::<PineAlertHistoryEvent>(&payload).map_err(undecodable)?;
            if event.desktop_delivery == from && from != to {
                event.desktop_delivery = to;
                self.connection.execute(
                    "UPDATE pine_alert_history SET payload = ?1 WHERE id = ?2",
                    params![json(&event)?, id],
                )?;
            }
            Ok(())
        })
    }

    fn insert_pine_alert_claim(
        &self,
        id: u64,
        subscription_id: u64,
        dedupe_key: Option<&str>,
        timestamp_ms: i64,
    ) -> rusqlite::Result<bool> {
        let inserted = self.connection.execute(
            "INSERT INTO pine_alert_event (id, subscription_id, dedupe_key, timestamp)
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT(dedupe_key) DO NOTHING",
            params![
                id.to_string(),
                subscription_id.to_string(),
                dedupe_key,
                timestamp_ms
            ],
        )?;
        Ok(inserted == 1)
    }

    fn pine_alert_payload(&self, id: u64) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT payload FROM pine_alert_subscription WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn pine_alert(&self, id: u64) -> rusqlite::Result<Option<PineAlertSubscription>> {
        let Some(payload) = self.pine_alert_payload(id)? else {
            return Ok(None);
        };
        let subscription: PineAlertSubscription =
            serde_json::from_str(&payload).map_err(undecodable)?;
        if subscription.id != id {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Pine alert id differs from its row key",
                )),
            ));
        }
        Ok(Some(subscription))
    }

    fn write_pine_alert(&self, subscription: &PineAlertSubscription) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE pine_alert_subscription SET payload = ?1 WHERE id = ?2",
            params![json(subscription)?, subscription.id.to_string()],
        )?;
        Ok(())
    }
}

fn next_revision(revision: u64) -> rusqlite::Result<u64> {
    revision
        .checked_add(1)
        .ok_or_else(|| invalid("Pine alert revision exhausted"))
}

fn set_revision(subscription: &mut PineAlertSubscription, revision: u64) -> rusqlite::Result<()> {
    if subscription.source.trim().is_empty() {
        return Err(invalid("Pine alert source is required"));
    }
    let snapshot = subscription
        .snapshot
        .as_mut()
        .ok_or_else(|| invalid("Pine alert snapshot is required"))?;
    snapshot.revision = revision;
    // Only a named condition has a frequency to choose; an `alert()` call carries its own, and
    // a stored OnlyOnce or OncePerBar on it would otherwise read as a promise that is not kept.
    if !matches!(snapshot.selector, PineAlertSelector::Condition(_)) {
        snapshot.frequency = PineAlertFrequency::All;
    }
    Ok(())
}

fn invalid(message: &'static str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        message,
    )))
}

fn json<T: Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

#[cfg(test)]
pub(super) mod tests;
